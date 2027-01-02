//! Each case starts its child through [`Lane::supervise`]: the test executable again, under the
//! role `role_of_the_supervised_cases`, which reads its mode from the directory `ROLE` names and
//! writes `ran` there. The lane reads the live `/proc`; the custody directory, the boot identity
//! and the observer directory stand in the case's scratch directory. [`Reaped`] kills the group of
//! a child still held unreaped and reaps it within [`LIMIT`], on return and on unwinding.
//!
//! The hardware lane script produced the `supervise` rows in `supervise_recorded.json` at the
//! commit and the blobs named in the fixture's head. When replay behavior intentionally differs
//! from a recorded script rule, maintainers remove the rows governed by that rule, identify each
//! removed row and the reason for removal, and set `Family.rows` to the remaining row count.

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use super::{Ended, Start, Supervised};
use crate::environ::Environ;
use crate::hardware_host::{Clocks, ObserverError, System};
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::failure;
use crate::hardware_run::lane::tests::{
    Hooked, Place, case, entry, lane_in, recorded, role, text_of,
};
use crate::hardware_run::recorded::output;
use crate::hardware_run::{Error, Host, Lane, Role};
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
/// `ready-err` prints `READY` on standard error, `late-ready` prints `READY` after half a second,
/// and `observe-three` prints three observations; `wait`, `ready`, `ready-err`, `late-ready`,
/// `observe`, `observe-three` and `fork-wait` then
/// sleep for 120 seconds unless the case first kills their group. `exit` exits 3, `ready-exit`
/// prints the readiness line and exits 0, `observe-exit` prints one observation on each stream and
/// exits 0, `observe-out-exit` prints one observation on standard output and exits 0,
/// `ready-observe-exit` prints `READY` and one observation and exits 0, `fork` runs
/// [`fork_a_watched_member`] and exits 0, `fork-wait` runs [`fork_a_watched_member`] with its
/// sleep of 120 seconds, `kill` raises SIGKILL on itself,
/// `fsize` runs [`past_the_size_limit`], and `pass` returns. `watch` runs [`watch`] ahead of the
/// parent-death signal, since its parent is the `fork` role, which exits, or the `fork-wait` role,
/// which the case ends. Ahead of every mode the role writes to `death` the number of the
/// parent-death signal it started with, 0 for none.
/// `ready-held` prints `READY` and then writes a custody notice of one line of cause to standard
/// error ([`notice`]), `ready-held-two` prints `READY` and then writes a notice of two lines of
/// cause, `held-ready` writes the notice of one line and then `READY`, both to standard error, and
/// `ready-held-out` writes a line of its own to standard error and then `READY` and the notice of
/// one line to standard output. Each of the four waits for the case's cue ([`cued`]) between its
/// last line ahead of the second thing of the two, the readiness line and the notice, and that
/// second thing, so the case sets the two apart by a turn of the lane; the four then sleep for
/// 120 seconds as `ready` does.
#[test]
fn role_of_the_supervised_cases() {
    let tester = std::os::unix::process::parent_id();
    if started_again(STARTED).is_none() {
        return;
    }
    let directory = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let mode = fs::read_to_string(directory.join("mode")).expect("the mode is read");
    let death = crate::restart::inherited_death_signal();
    fs::write(directory.join("death"), death.to_string())
        .expect("the role records its parent-death signal");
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
    // A parent that died between the token's claim and `prctl` never sends the signal, so the role
    // exits with status 1 where its parent's id differs from `tester`, read before `started_again`.
    if std::os::unix::process::parent_id() != tester {
        std::process::exit(1);
    }
    fs::write(directory.join("ran"), "").expect("the role records its run");
    match mode.as_str() {
        "pass" => return,
        "exit" => std::process::exit(3),
        "ready-exit" => {
            println!("READY");
            std::process::exit(0);
        }
        "cued-exit" => {
            cued(&directory);
            std::process::exit(0);
        }
        "fork" => fork_a_watched_member(&directory, tester, Duration::ZERO),
        "fork-wait" => fork_a_watched_member(&directory, tester, Duration::from_secs(120)),
        "ready" => println!("READY"),
        "ready-err" => eprintln!("READY"),
        "ready-held" => {
            println!("READY");
            cued(&directory);
            wrote(std::io::stderr().lock(), &notice(CAUSE));
        }
        "ready-held-two" => {
            println!("READY");
            cued(&directory);
            let cause = format!("{CAUSE}\nkestrike: the case's port may reach it too");
            wrote(std::io::stderr().lock(), &notice(&cause));
        }
        "held-ready" => {
            wrote(std::io::stderr().lock(), &notice(CAUSE));
            cued(&directory);
            wrote(std::io::stderr().lock(), "READY\n");
        }
        "ready-held-out" => {
            wrote(std::io::stderr().lock(), "the role's own line\n");
            println!("READY");
            cued(&directory);
            wrote(std::io::stdout().lock(), &notice(CAUSE));
        }
        "observe-out-exit" => {
            println!("\nobserve: one 1");
            std::process::exit(0);
        }
        "ready-observe-exit" => {
            println!("READY\nobserve: x y");
            std::process::exit(0);
        }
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

/// The C library's `syscall` takes each operand as a long word.
type Word = libc::c_long;

/// The cause a role names in its custody notice.
const CAUSE: &str = "the case's device may still reach memory";

/// The line a park writes behind the line or lines of its cause, in the same attempt.
const SECOND: &str = "kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained";

/// A custody notice as a park of the cache crate writes it: `kestrike: ` and `cause`, then `; ` and
/// [`super::NOTICE_END`], which end the line, and [`SECOND`] on the line behind it. A `cause` of two
/// lines gives a notice whose first line does not end with those words.
fn notice(cause: &str) -> String {
    format!("kestrike: {cause}; {}\n{SECOND}\n", super::NOTICE_END)
}

/// `wrote` hands `text` to `stream` in one write and flushes it, so a reader of the role's file
/// that finds the text's last bytes finds all of it.
fn wrote(mut stream: impl std::io::Write, text: &str) {
    let written = stream.write_all(text.as_bytes());
    written
        .and_then(|()| stream.flush())
        .expect("the role's lines are written");
}

/// The name of the cue in a role's directory: the file a case makes to let the role write the
/// second of its readiness line and its notice.
const CUE: &str = "cue";

/// `cued` returns once the role's directory holds the cue. A role whose case gives none within
/// [`LIMIT`] panics, so it ends with no second write and its case fails on a leader that ended.
fn cued(directory: &Path) {
    let begun = Instant::now();
    while !directory.join(CUE).exists() {
        assert!(
            begun.elapsed() < LIMIT,
            "role_of_the_supervised_cases: no cue within its limit"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

/// `pidfd_open` opens a pidfd for the process that holds `pid` through the test support's checked
/// open, which owns the value the kernel's `pidfd_open` returns once `/proc` shows it as a pidfd of
/// that process, a child of the caller or not.
fn pidfd_open(pid: u32) -> OwnedFd {
    let id = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    let opened = crate::process_support::opened(id);
    assert!(opened.is_ok(), "pidfd_open({pid}): {opened:?}");
    opened.expect("the open's descriptor")
}

/// `pidfd_send_signal` asks the kernel to send `signal` to the process that the pidfd `fd` names
/// and returns the kernel's answer, 0 where it accepted the request. The signal number 0 checks
/// the right to signal that process and sends nothing.
fn pidfd_send_signal(fd: BorrowedFd<'_>, signal: libc::c_int) -> libc::c_long {
    // SAFETY: the number selects `pidfd_send_signal(pidfd, sig, info, flags)`, which takes a
    // descriptor, a signal number, a `siginfo_t` pointer, here null, and a flag word, and reads no
    // memory of the caller. The kernel's `pidfd_send_signal` reads the first four of the six long
    // words.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            Word::from(fd.as_raw_fd()),
            Word::from(signal),
            0 as Word,
            0 as Word,
            0 as Word,
            0 as Word,
        )
    }
}

/// `fork_a_watched_member` starts `/usr/bin/sleep 120` in the role's group and then the test
/// executable again in the mode `watch`, in a session of its own, with a pidfd of the test process
/// as descriptor 3 and a pidfd of the sleep as descriptor 4. The test process holds the role
/// unreaped; the role reads its parent's id again behind `pidfd_open` to check that `testers`
/// refers to the test process. Once `watch` has written `ran`, the role sleeps for `stay` and exits
/// 0.
fn fork_a_watched_member(directory: &Path, tester: u32, stay: Duration) -> ! {
    let member = crate::restart::exempt(|| {
        std::process::Command::new("/usr/bin/sleep")
            .arg("120")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    })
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
    // where one fails. `from_testers` and `from_members` are 10 or above, so neither is the target 3
    // or 4 of `dup2`, and `testers` and `members` keep them open until `spawn` returns.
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
    crate::restart::exempt(|| command.spawn()).expect("the watch starts");
    let begun = Instant::now();
    while !watched.join("ran").exists() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        watched.join("ran").exists(),
        "the watch holds its descriptors"
    );
    let death = fs::read_to_string(watched.join("death"));
    assert_eq!(
        death.expect("the watch records its parent-death signal"),
        "0",
        "the watch starts under crate::restart::exempt, so no fork handler requests SIGKILL for it"
    );
    drop(token);
    thread::sleep(stay);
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
/// member of the `fork` or `fork-wait` role, with a timeout of twice [`LIMIT`]. Where `revents` of
/// descriptor 4 is zero at the end of the poll, `watch` asks for SIGKILL through that pidfd; it
/// then exits 0.
fn watch(directory: &Path) -> ! {
    // SAFETY: the role that started `watch` placed its pidfd of the member at descriptor 4 with
    // `dup2` before exec, and `watch` keeps descriptor 4 open until exit.
    let member = unsafe { BorrowedFd::borrow_raw(4) };
    let probed = pidfd_send_signal(member, 0);
    assert_eq!(probed, 0, "the watch may signal the member");
    let (naming, named) = (directory.join("ran.new"), directory.join("ran"));
    fs::write(&naming, std::process::id().to_string()).expect("the watch records its run");
    fs::rename(&naming, &named).expect("the watch publishes its run");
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
        pidfd_send_signal(member, libc::SIGKILL);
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
            ("TMPDIR".into(), place.scratch.0.clone().into_os_string()),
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
    let host = place.host(observer.as_os_str());
    match Lane::new(&host, role, interrupt, clocks) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made over the live table: {error}"),
    }
}

/// The name of the lane's fence in a case of this process: the sentinel of the start.
fn fence() -> String {
    format!("starting-{}.json", std::process::id())
}

/// The row under group 0 of a fence that stays for the cause `why`, over an entry that names
/// no mappings file.
fn fenced(why: &str) -> (u32, Text) {
    let row = format!(
        "unknown: the stop of the case's device functions is unproven: {why}; no mappings file \
         names its port; the host is left for an operator"
    );
    (0, Text::from(row))
}

/// The cause of a fence that stays where the ending step holds the case's group and no road
/// of the lane left another.
const GROUP_HELD: &str = "the ending step holds the case's process group";

/// The cause of a fence that stays where the ending step ended with `error` and no road of
/// the lane left another.
fn step_failed(error: &dyn std::fmt::Display) -> String {
    format!("the ending step ended with an error: {error}")
}

/// The `custody` that the fence in the custody directory of `place` holds.
fn fence_custody(place: &Place) -> Value {
    let fence = fs::read_to_string(place.custody.join(fence())).expect("the fence reads");
    let Value::Object(fence) = json::parse(&fence).expect("the fence is JSON") else {
        panic!("the fence is an object");
    };
    member(&fence, "custody")
}

/// `held_at_the_end` asserts that `run.armed()` is true, calls `lane.end`, and checks that it left
/// the group stopped under its marker with the leader in the `/proc` state `leader`, the fence
/// standing beside that marker with its row ahead of the group's and its cause in the file, and
/// `seconds` recorded.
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
    assert_eq!(
        lane.held(),
        [fenced(GROUP_HELD), (pid, Text::from(custody.as_str()))]
    );
    assert_eq!(member(entry, "custody"), string(&custody));
    assert_eq!(state(pid), leader, "the leader's state under its hold");
    let marker = fs::read_to_string(place.custody.join(format!("{pid}.json"))).expect("the marker");
    let Value::Object(marker) = json::parse(&marker).expect("the marker is JSON") else {
        panic!("the marker is an object");
    };
    assert_eq!(member(&marker, "custody"), string(&custody));
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), fence()],
        "the fence stands beside the group's marker"
    );
    assert_eq!(
        fence_custody(place),
        Value::String(fenced(GROUP_HELD).1),
        "the fence holds its cause"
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
    let death = fs::read_to_string(run.directory.join("death"));
    assert_eq!(
        death.expect("the role records its parent-death signal"),
        libc::SIGKILL.to_string(),
        "a role started outside crate::restart::exempt starts with the fork handler's request \
         for SIGKILL"
    );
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

/// A case that exits with the status 3 and leaves no member is reaped, and its sentinel stays:
/// an exit other than 0 shows nothing of the case's device functions, so the ending step
/// leaves the fence with that cause and holds its row under group 0.
#[test]
fn a_case_that_exits_with_status_3_leaves_no_process_and_keeps_its_sentinel() {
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
        [format!("{pid}.json"), fence()],
        "the sentinel stays behind an exit other than 0"
    );
    let rows = lane.held();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (group, custody) = (rows[0].0, rows[0].1.to_string());
    assert_eq!(group, 0, "{rows:?}");
    let ended = "the case ended by itself with status 3, which shows no stop";
    assert!(custody.contains(ended), "{custody}");
    let marker = fs::read_to_string(place.custody.join(format!("{pid}.json"))).expect("read");
    let running = format!("running: process group {pid} started the::case; its supervisor");
    assert!(marker.contains(&running), "{marker}");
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
        std::slice::from_ref(&sentinel),
        "the ending step leaves the sentinel"
    );
    let stood = fs::read(place.custody.join(&sentinel)).expect("the sentinel reads");
    let next = Run::new(&place, "exit");
    let mut entry = crate::hardware_run::lane::tests::entry();
    // The sentinel stands for a case whose group has no marker, so the lane's guard stands:
    // the next start is refused ahead of any write, and the lane holds the sentinel's row.
    match lane.supervise(&case("60"), &mut entry, &next.start(&place)) {
        Ok(supervised) => panic!("the next start is refused, and did not give {supervised:?}"),
        Err(Error::Refused { reason, .. }) => {
            let reason = reason.to_string();
            assert!(reason.contains("sentinel guards"), "{reason}");
        }
        Err(other) => panic!("the next start is refused for the file, not {other}"),
    }
    assert_eq!(
        place.markers(),
        std::slice::from_ref(&sentinel),
        "the refused start leaves the sentinel alone"
    );
    let stands = fs::read(place.custody.join(&sentinel)).expect("the sentinel reads");
    assert_eq!(
        stands, stood,
        "the refused start leaves the file as it stood"
    );
    assert_eq!(lane.held().len(), 1, "{:?}", lane.held());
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
        2,
        "a case that ran and exited with the status 3 leaves its group's marker and its \
         sentinel: {markers:?}"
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
        // The start time that a fence gives for its supervisor is this process's, which the
        // recorded script's sentinel did not hold: the member is held to it and taken out.
        let started = fs::read_to_string("/proc/self/stat").expect("the record reads");
        let (_, fields) = started
            .rsplit_once(") ")
            .expect("the record holds a command");
        let started = fields.split(' ').nth(19).expect("a start time");
        text.replace(&format!("starting-{own}"), "starting-<pid>")
            .replace(&format!(", \"supervisor_started\": {started}"), "")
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
    let files = match output(row, "files") {
        Value::Null => return None,
        Value::Object(files) => files,
        other => panic!("the recorded files are an object or null, not {other:?}"),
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
    let Value::Object(result) = output(row, "result") else {
        panic!("the row holds a refusal");
    };
    text_of(result, "reason")
}

fn custody_of(entry: &Object) -> String {
    text_of(entry, "custody")
}

fn words_of(row: &Object, member: &str) -> Option<Vec<String>> {
    match output(row, member) {
        Value::Null => None,
        Value::Array(words) => Some(
            words
                .iter()
                .map(|word| match word {
                    Value::String(word) => word.to_string(),
                    other => panic!("a recorded word of {member} is a text, not {other:?}"),
                })
                .collect(),
        ),
        other => panic!("the recorded {member} is a list or null, not {other:?}"),
    }
}

/// `started_row` starts the row's recorded command with `left` and compares what the start left with
/// the row through `basics`.
fn started_row(row: &Object, entry: Object, arrange: &dyn Fn(&Place, &Interrupt)) -> Left {
    let argv = words_of(row, "argv").expect("the row holds its command");
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let run = left(&argv, entry, arrange);
    basics(&run, row);
    run
}

/// `basics` compares a start with its recorded row: whether the command ran, whether the role holds
/// a first failure, a refusal's code, the names of the custody files against the recorded listing,
/// and each recorded file and each recorded sentinel against the marker texts the row records as
/// written.
fn basics(run: &Left, row: &Object) {
    let name = text_of(row, "name");
    assert_eq!(&Value::Bool(run.ran), output(row, "ran"), "{name}: ran");
    match output(row, "first_failure") {
        Value::Null => assert_eq!(run.failure, None, "{name}: the first failure"),
        Value::String(_) => assert!(run.failure.is_some(), "{name}: the first failure"),
        other => panic!("{name}: the recorded first failure is {other:?}"),
    }
    match (output(row, "result"), output(row, "raises")) {
        (Value::Object(result), Value::Null) => {
            let Err(Error::Refused { code, .. }) = &run.outcome else {
                panic!("{name}: the start is refused, not {:?}", run.outcome);
            };
            let code = Value::Integer(
                u64::try_from(*code)
                    .expect("a refusal code is positive")
                    .into(),
            );
            assert_eq!(&code, output(result, "code"), "{name}: the code");
        }
        (Value::Integer(status), Value::Null) => {
            let Ok(Ended::Exited { status: exited, .. }) = &run.outcome else {
                panic!("{name}: the case exits, not {:?}", run.outcome);
            };
            assert_eq!(exited.to_string(), status.to_string(), "{name}: the exit");
        }
        (Value::Null, Value::String(_)) => {
            assert!(run.outcome.is_err(), "{name}: the start fails");
        }
        other => panic!("{name}: the row records {other:?}"),
    }
    let names = |files: &Vec<(String, String)>| -> Vec<String> {
        files.iter().map(|(name, _)| name.clone()).collect()
    };
    assert_eq!(
        run.files.as_ref().map(names),
        words_of(row, "listing"),
        "{name}: the custody directory's listing"
    );
    let Value::Object(written) = output(row, "written") else {
        panic!("{name}: the row records its written markers");
    };
    let text = |stem: &str| match written.get(stem) {
        Some(Value::String(text)) => Some(text.to_string()),
        _ => None,
    };
    for (file, body) in files_of(row).unwrap_or_default() {
        let stem = file.strip_suffix(".json").expect("a marker's name");
        assert_eq!(text(stem), Some(body), "{name}: {file} is a written marker");
    }
    let kept = files_of(&row_named("a group marker that fails")).expect("the sentinel stays");
    assert_eq!(kept.len(), 1, "{kept:?}");
    let sentinel = text("starting-<pid>");
    assert_eq!(
        sentinel.is_some(),
        output(row, "files") != &Value::Null,
        "{name}: the sentinel is written where the custody directory stands"
    );
    if let Some(sentinel) = sentinel {
        assert_eq!(sentinel, kept[0].1, "{name}: the sentinel's text");
    }
}

/// The fault the recorder's stand-in raises from the write of a group's marker.
const SCRIPT_FAULT: &str = "[Errno 28] no space for the group's marker";
/// The fault of a marker whose case id nests past the depth a marker holds, and the name the
/// sentence gives that id.
const NESTS: &str = "'case' nests 1000 levels or more, so no custody marker is written";
const DEEP_ID: &str = "the case whose id nests 1000 levels or more";

/// The sentinel of a case whose group's marker the start did not write stays behind the case's
/// end, as the recorded script left it, and the ending step writes its hold into it: the
/// file's one name and each member but `custody` and `held` are the recorded script's, `held`
/// is true, and the custody names the marker's write that did not pass.
fn held_sentinel(files: Option<Vec<(String, String)>>, recorded: Option<Vec<(String, String)>>) {
    let record = |files: Option<Vec<(String, String)>>| {
        let files = files.expect("the custody directory stands");
        assert_eq!(files.len(), 1, "{files:?}");
        let body = files[0].1.replace("<pid>", "0");
        let Value::Object(record) = json::parse(&body).expect("JSON") else {
            panic!("a marker is an object");
        };
        (files[0].0.clone(), record)
    };
    let (name, left) = record(files);
    let (recorded_name, recorded) = record(recorded);
    assert_eq!(name, recorded_name, "the sentinel stays");
    assert_eq!(left.get("held"), Some(&Value::Bool(true)), "{left:?}");
    let custody = custody_of(&left);
    assert!(
        custody.contains("the write of the marker of the case's process group did not pass"),
        "{custody}"
    );
    assert_eq!(
        left.without("custody").without("held"),
        recorded.without("custody"),
        "the sentinel's other members"
    );
}

#[test]
fn every_recorded_start_row_gives_the_script_s_markers_and_sentences() {
    let row = row_named("a signal recorded by the sentinel's write");
    let run = started_row(&row, entry(), &|_, interrupt| {
        interrupt.record(libc::SIGTERM)
    });
    match &run.outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(*code, INTERRUPTED);
            assert_eq!(reason.to_string(), reason_of(&row));
        }
        other => panic!("the start is refused, not {other:?}"),
    }
    assert_eq!((run.files, run.ran), (files_of(&row), false));

    let row = row_named("a sentinel that cannot be written");
    let run = started_row(&row, entry(), &|place, _| {
        fs::write(&place.custody, "").expect("a file takes the directory's name");
    });
    match &run.outcome {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(*code, REJECTED);
            assert_eq!(reason.to_string(), reason_of(&row));
        }
        other => panic!("the start is refused, not {other:?}"),
    }
    assert_eq!((run.files, run.ran), (files_of(&row), false));

    let row = row_named("a case that exits");
    let run = started_row(&row, entry(), &|_, _| {});
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(run.outcome.ok(), Some(exited));
    assert_eq!(&Value::Object(run.entry), output(&row, "entry"));
    let marker = |files: Option<Vec<(String, String)>>| {
        let files = files.expect("the custody directory stands");
        assert_eq!(files.len(), 1, "{files:?}");
        // The marker of the start names the process that supervises the case, which the
        // recorded script's marker did not: the member is held to this process and taken out.
        let body = files[0].1.replace("<pgid>", "0").replace("<pid>", "0");
        let Value::Object(marker) = json::parse(&body).expect("JSON") else {
            panic!("a marker is an object");
        };
        (
            files[0].0.clone(),
            marker.without("members").without("supervisor"),
        )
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
    let run = started_row(&row, held, &|_, _| {});
    assert!(matches!(run.outcome, Ok(Ended::Exited { status: 0, .. })));
    let Value::Object(recorded_entry) = output(&row, "entry") else {
        panic!("the row holds its entry");
    };
    assert_eq!(
        custody_of(&run.entry),
        custody_of(recorded_entry).replace(SCRIPT_FAULT, NESTS)
    );
    assert_eq!(run.failure, None);
    held_sentinel(run.files, files_of(&row));

    let row = row_named("a group marker that fails");
    let mut failed = Object::new();
    failed.insert("id", deep());
    let run = started_row(&row, failed, &|_, _| {});
    assert!(matches!(run.outcome, Ok(Ended::Exited { status: 0, .. })));
    let recorded_failure = text_of(&row, "first_failure");
    assert_eq!(
        run.failure.expect("a first failure"),
        recorded_failure
            .replace(SCRIPT_FAULT, NESTS)
            .replacen("the::case", DEEP_ID, 1)
    );
    held_sentinel(run.files, files_of(&row));

    let row = row_named("a spawn that fails");
    let place = Place::new("run-unrunnable");
    let recorded_program = words_of(&row, "argv").expect("the row holds its command");
    let [recorded_program] = recorded_program.as_slice() else {
        panic!("the row's command is one word");
    };
    let under = recorded_program
        .strip_prefix("<scratch>/")
        .expect("the program stands under the scratch directory");
    let program = place.scratch.0.join(under);
    fs::create_dir(program.parent().expect("a directory holds the program"))
        .expect("the program's directory is made");
    fs::write(&program, "#!/bin/sh\n").expect("the program is written");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
    fs::set_permissions(&program, mode).expect("the program takes its mode");
    let path = program.display().to_string();
    let run = left(&[path.as_str()], entry(), &|_, _| {});
    basics(&run, &row);
    assert_eq!(text_of(&row, "raises"), "PermissionError");
    let denied = format!(
        "[Errno {}] Permission denied: '{recorded_program}'",
        libc::EACCES
    );
    assert_eq!(text_of(&row, "text"), denied);
    match &run.outcome {
        Err(Error::Unstarted(error)) => {
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("the spawn fails, not {other:?}"),
    }
    assert_eq!(run.files, files_of(&row), "the sentinel went");
    assert_eq!(
        recorded("supervise").len(),
        6,
        "each recorded start row ran"
    );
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
    let failed = ending.expect_err("the ending step fails");
    assert_eq!(
        lane.held(),
        [fenced(&step_failed(&failed))],
        "a hold that fails for a member its entry lacks adds no row for the group, and the \
         fence stays with its row"
    );
    assert_eq!(place.markers(), [sentinel], "the sentinel guards the host");
}

/// A record of the process table that fails to read with an error that is no absence, a directory
/// at its name in the built table, ends the census of the case's start: the process may be a
/// member, so the group's marker is not written with a list that leaves it out. The sentinel
/// stays and guards the host, and the case goes to the ending step, whose hold stops the group,
/// meets the same record and sends no kill. That hold did not establish custody of the group, so
/// the lane holds a row for the group that names the read that failed, and the fence stays: its
/// row names that read as well, and the sentinel holds the same words.
#[test]
fn a_start_whose_census_cannot_read_a_record_keeps_the_sentinel_and_writes_no_group_marker() {
    let place = Place::new("run-census-unread");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let host = place.host(place.observer.as_os_str());
    let record = place.proc.join("7/stat");
    fs::create_dir_all(&record).expect("a record that is no file");
    let mut lane = match Lane::new_over(&host, &place.proc, role("owner", "{}"), &interrupt, System)
    {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let unread = |error: &crate::hardware_host::StopError| {
        matches!(error, crate::hardware_host::StopError::Processes(
            crate::hardware_host::CustodyError::Unread(path, error),
        ) if *path == record && error.raw_os_error() == Some(libc::EISDIR))
    };
    assert!(
        matches!(reaped.0.ended(), Err(Error::Custody(error)) if unread(error)),
        "{:?}",
        reaped.0.ended()
    );
    let sentinel = format!("starting-{}.json", std::process::id());
    assert_eq!(
        place.markers(),
        std::slice::from_ref(&sentinel),
        "the sentinel stays, and no marker of the group is written"
    );
    assert!(run.armed(), "the role arms its parent-death signal");
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(
        matches!(&ending, Err(Error::Custody(error)) if unread(error)),
        "{ending:?}"
    );
    let pid = reaped.0.pid();
    let begun = Instant::now();
    while state(pid) != "T" && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        state(pid),
        "T",
        "the ending step's hold stopped the group and sent no kill"
    );
    let fault = format!(
        "{} cannot be read: {}",
        record.display(),
        std::io::Error::from_raw_os_error(libc::EISDIR)
    );
    let unproven = format!(
        "unknown: the stop of process group {pid} is not proven: {fault}; the group is left for \
         an operator"
    );
    let fence = fenced(&format!(
        "the ending step did not prove the stop of the case's process group: {fault}"
    ));
    assert_eq!(
        lane.held(),
        [fence.clone(), (pid, Text::from(unproven))],
        "the hold that proved no stop leaves the group's custody unknown, and the fence stays"
    );
    assert_eq!(
        place.markers(),
        [sentinel],
        "the sentinel guards the host, and no marker of the group is written"
    );
    assert_eq!(fence_custody(&place), Value::String(fence.1));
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
    // The role exits 0 by itself and leaves no member: the end that lifts the case's fence,
    // behind which the lane starts its next case.
    let run = Run::new(&place, "pass");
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
    let run = Run::new(&place, "pass");
    let mut entry = self::entry();
    let mut next = started(&mut lane, &place, &run, "60", &mut entry);
    if let Err(error) = lane.end(&mut next.0, &mut entry) {
        panic!("behind the ending step the next case runs and ends: {error}");
    }
}

#[test]
fn a_leader_another_waiter_reaped_gives_echild_and_gets_nothing() {
    crate::restart::passes_under(
        module_path!(),
        "reaped_elsewhere_alone",
        &[&format!("{ALONE}=1")],
    );
}

const ALONE: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_ALONE";

#[test]
fn reaped_elsewhere_alone() {
    if std::env::var_os(ALONE).is_none() {
        return;
    }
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
    let gone = Error::Process(std::io::Error::from_raw_os_error(libc::ECHILD));
    assert_eq!(
        lane.held(),
        [fenced(&step_failed(&gone))],
        "the fence stays behind a step that read no end of the case"
    );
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

/// Each `step` places the turn behind the 20th or the 40th sleep 0.0005 seconds past the deadline, a
/// decimal tie at the third place: Python's `round` of 1.0005 gives 1.0 and of 2.0005 gives 2.001.
/// Each sleep is near one poll, so the hold's stop proof keeps its count of polls.
#[test]
fn the_seconds_round_a_tie_as_python_rounds_the_same_float() {
    for (step, deadline, rounded) in [(50_025_000, "1", 1.0), (50_012_500, "2", 2.001)] {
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
    assert_eq!(observed_names(&entry), [string("out"), string("err")]);
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    let ordinals: Vec<(Value, Value)> = log
        .lines()
        .map(|line| match json::parse(line).expect("a line is JSON") {
            Value::Object(event) => (member(&event, "name"), member(&event, "ordinal")),
            other => panic!("a line is an object, not {other:?}"),
        })
        .collect();
    let ordinal = |at: u64| Value::Integer(at.into());
    assert_eq!(
        ordinals,
        [(string("out"), ordinal(1)), (string("err"), ordinal(2))],
        "standard output relays ahead of standard error"
    );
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
    let failed = ending.expect_err("the ending step fails");
    assert_eq!(
        lane.held(),
        [fenced(&step_failed(&failed))],
        "the hold adds no row for the group, and the fence stays"
    );
    assert_eq!(
        beside(pid),
        ["T"],
        "the member is left stopped in its group"
    );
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
                reason.to_string().contains("another case of its lane runs"),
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
fn a_failed_ending_step_behind_a_written_marker_refuses_the_lane_s_next_case() {
    let place = Place::new("run-marked-unheld");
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
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let pid = reaped.0.pid();
    let marker = format!("{pid}.json");
    assert_eq!(
        place.markers(),
        [marker.clone(), fence()],
        "the marker was written, and the fence stands beside it"
    );
    assert!(run.armed(), "the role arms its parent-death signal");
    let ending = lane.end(&mut reaped.0, &mut Object::new());
    assert!(matches!(ending, Err(Error::Custody(_))), "{ending:?}");
    let failed = ending.expect_err("the ending step fails");
    assert_eq!(
        lane.held(),
        [fenced(&step_failed(&failed))],
        "a hold that fails for a member its entry lacks adds no row for the group, and the \
         fence stays with its row"
    );
    refused_as_busy(&mut lane, "run-marked-unheld-next");
    assert_eq!(
        place.markers(),
        [marker, fence()],
        "the first group's marker and the fence stand"
    );
    assert_eq!(
        held(pid).ok(),
        Some(Held::Running),
        "the first leader stays"
    );
}

#[test]
fn an_earlier_row_with_the_leader_s_number_is_no_custody_of_the_present_case() {
    let place = Place::new("run-earlier-row");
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
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let pid = reaped.0.pid();
    lane.held.push((pid, Text::from("held: an earlier case")));
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step holds the group: {error}");
    }
    assert_eq!(
        lane.held().len(),
        3,
        "the present hold adds its own row, and the fence that stays its row"
    );
    assert_eq!(state(pid), "T", "the present case's leader is stopped");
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
    let refusal = " names a case of another lane";
    let foreign = |ending: Result<(), Error>| match ending {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            assert!(reason.to_string().ends_with(refusal), "{reason}");
        }
        other => panic!("another lane's case is refused, not {other:?}"),
    };
    foreign(other.end(&mut reaped.0, &mut entry));
    assert_eq!(entry, after);
    assert!(other.held().is_empty() && second.markers().is_empty());
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Running));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&first, &run), "T");
    let held_here = entry.clone();
    foreign(other.end(&mut reaped.0, &mut entry));
    assert_eq!(
        entry, held_here,
        "a passed case of another lane is refused too"
    );
    assert!(
        lane.end(&mut reaped.0, &mut entry).is_ok(),
        "its own lane repeats at no cost"
    );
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
                        let released = fs::OpenOptions::new()
                            .read(true)
                            .write(true)
                            .custom_flags(libc::O_NONBLOCK)
                            .open(&place.boot);
                        replace_the_pipe(&place);
                        drop(released);
                        panic!("the sentinel's write reads the boot identity: {error}")
                    }
                }
            };
            interrupt.record(libc::SIGTERM);
            boot.write_all(format!("{}\n", crate::hardware_run::lane::tests::BOOT).as_bytes())
                .expect("the boot identity is written");
            replace_the_pipe(&place);
            drop(boot);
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

fn replace_the_pipe(place: &Place) {
    let file = place.scratch.0.join("boot");
    let identity = format!("{}\n", crate::hardware_run::lane::tests::BOOT);
    fs::write(&file, identity).expect("a file stands in for the boot identity");
    fs::rename(&file, &place.boot).expect("the file replaces the pipe");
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

/// The script's turn relays every waiting observation before it reads the deadline, so a case past
/// its deadline still records the observations its output holds; the lane keeps that order.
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

/// `gated` holds the clock's first reading until `ready` holds or [`LIMIT`] passes, then asserts
/// `ready`; `Lane::supervise` returns the assertion's panic as `Error::Panicked` with the leader held.
fn gated<'h>(clocks: &mut Hooked<'h>, ready: impl Fn() -> bool + 'h) {
    clocks.on_read = Box::new(move |at| {
        if at != 0 {
            return;
        }
        let begun = Instant::now();
        while !ready() && begun.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(ready(), "the first turn's gate opens within its limit");
    });
}

fn printed(path: &Path, needle: &'static str) -> impl Fn() -> bool + 'static {
    let path = path.to_owned();
    move || fs::read_to_string(&path).is_ok_and(|out| out.contains(needle))
}

fn kill_edge<'h>(place: &Place, mode: &str, deadline: &str, clocks: Hooked<'h>) -> Ended {
    let interrupt = Interrupt::new();
    let run = Run::new(place, mode);
    let declared = role("owner", r#"{"ready": "READY", "kill": 0.1}"#);
    let mut lane = live(place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, place, &run, deadline, &mut entry);
    let ended = ended(&reaped, Held::Running);
    assert_eq!(
        lane.clocks.slept, 2,
        "the kill point falls due on the third turn"
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (place, &run), "T");
    ended
}

/// The jump moves every reading behind the ready event's append 0.06 seconds on, so the kill point
/// counted from the event's own stamp would fall due a turn earlier.
#[test]
fn the_kill_point_counts_from_the_reading_behind_the_ready_append() {
    let place = Place::new("run-kill-base");
    let mut clocks = stepped(&place, 50_000_000);
    gated(&mut clocks, printed(place.stdout(), "READY"));
    let appended = printed(&place.observer.join("e1.jsonl"), "\"kind\": \"ready\"");
    clocks.jump = Box::new(move || if appended() { 60_000_000 } else { 0 });
    assert_eq!(kill_edge(&place, "ready", "60", clocks), Ended::Kill);
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    assert!(
        log.contains("\"monotonic_ns\": 0,"),
        "the ready event is stamped at 0: {log}"
    );
}

#[test]
fn a_signal_on_the_turn_the_kill_point_falls_due_stops_the_case_as_a_lane_signal() {
    let place = Place::new("run-kill-signal");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready");
    let mut clocks = stepped(&place, 50_000_000);
    gated(&mut clocks, printed(place.stdout(), "READY"));
    clocks.on_sleep = Box::new(|earlier| {
        if earlier == 1 {
            interrupt.record(libc::SIGTERM);
        }
    });
    let declared = role("owner", r#"{"ready": "READY", "kill": 0.1}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Text::from("lane signal 15");
    assert_eq!(ended(&reaped, Held::Running), Ended::Stopped(stop.clone()));
    assert_eq!(member(&entry, "stop"), Value::String(stop));
    assert_eq!(lane.clocks.slept, 2);
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn a_deadline_passed_on_the_turn_the_kill_point_falls_due_stops_the_case_as_a_deadline() {
    let place = Place::new("run-kill-deadline");
    let mut clocks = stepped(&place, 50_000_000);
    gated(&mut clocks, printed(place.stdout(), "READY"));
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(kill_edge(&place, "ready", "0.05", clocks), stop);
}

/// What a case of the kill point sets apart by a turn of the lane. `first` stands ahead of the
/// lane's first turn: the case holds the clock's first reading until it holds. In the lane's
/// sleep `at`, counted from 0, the case runs `between`, gives the role its cue ([`cued`]) and
/// waits until `second` holds, so what `second` waits for stands from the turn behind that
/// sleep on and on no turn ahead of it. With `at` 0 that is the lane's second turn; with `at`
/// one below the count of sleeps ahead of the turn the kill point falls due, it is that turn
/// alone.
struct Steps {
    first: Box<dyn Fn() -> bool>,
    between: Box<dyn Fn()>,
    second: Box<dyn Fn() -> bool>,
    at: usize,
}

impl Steps {
    /// The steps of a role that writes `first` to the file at `early`, waits for its cue and
    /// writes `second` to the file at `late`.
    fn printed(early: &Path, first: &'static str, late: &Path, second: &'static str) -> Self {
        Self {
            first: Box::new(printed(early, first)),
            between: Box::new(|| ()),
            second: Box::new(printed(late, second)),
            at: 0,
        }
    }
}

/// `withheld_at_the_kill_point` starts the role in `mode` under a kill point of 0.1 seconds behind
/// its readiness, on the stepped clock, and takes the case through its two [`Steps`]. It requires
/// that the watch withholds the kill under `sentence` behind `sleeps` sleeps of the lane, the
/// turn the kill point falls due: the third turn where the first step holds the readiness line,
/// and the fourth where the second step does. The case then ends as a supervision stop with the
/// sentence, the entry's `stop` holds it, the role's failure names it behind the case's id, the
/// readiness was recorded once, and the ending step holds the group with the stop standing.
///
/// Each wait has the bound [`LIMIT`], and a bound that runs out fails the case under `mode`: the
/// supervision returns the hook's panic as the case's end.
fn withheld_at_the_kill_point(
    place: &Place,
    mode: &'static str,
    steps: Steps,
    sleeps: usize,
    sentence: &str,
) {
    let interrupt = Interrupt::new();
    let run = Run::new(place, mode);
    let mut clocks = stepped(place, 50_000_000);
    let Steps {
        first,
        between,
        second,
        at,
    } = steps;
    gated(&mut clocks, first);
    let cue = run.directory.join(CUE);
    clocks.on_sleep = Box::new(move |earlier| {
        if earlier != at {
            return;
        }
        between();
        fs::write(&cue, "").expect("the cue is given");
        let begun = Instant::now();
        while !second() && begun.elapsed() < LIMIT {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(second(), "{mode}: the second step stands within its limit");
    });
    let declared = role("owner", r#"{"ready": "READY", "kill": 0.1}"#);
    let mut lane = live(place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, place, &run, "60", &mut entry);
    let stop = Text::from(sentence);
    assert_eq!(
        ended(&reaped, Held::Running),
        Ended::Stopped(stop.clone()),
        "{mode}"
    );
    assert_eq!(member(&entry, "stop"), Value::String(stop), "{mode}");
    let failure = lane.first_failure().map(ToString::to_string);
    assert_eq!(failure, Some(format!("the::case: {sentence}")), "{mode}");
    assert_eq!(
        lane.clocks.slept, sleeps,
        "{mode}: the kill is withheld on the turn the kill point falls due"
    );
    assert_eq!(observer_events(place, "ready"), 1, "{mode}");
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (place, &run), "T");
    assert_eq!(
        member(&entry, "stop"),
        string(sentence),
        "{mode}: a stop that stands"
    );
}

/// A case whose output holds a custody notice when its kill point falls due keeps its process. Each
/// row's output holds the readiness line and one notice, with the leader running: a notice of one
/// line of cause on standard error, behind the readiness line on standard output; a notice of two
/// lines of cause, whose first line does not end with the notice's words; a notice ahead of the
/// readiness line, both on standard error, an order that no case of the committed manifest
/// produces and that withholds the kill as well, since a park is for good wherever its notice
/// stands; and a notice on standard output, beside a line of the role's own on standard error.
/// Each row sets the readiness line and the notice apart by a turn of the lane
/// ([`withheld_at_the_kill_point`]): the role writes the second of the two on the case's cue,
/// behind the turn that read the first, and the watch ends the row as a supervision stop with
/// the notice's sentence.
///
/// The case rejects a watch that chooses the kill from the clock alone: it ends each row as
/// [`Ended::Kill`], and its caller then sends SIGKILL to a process that keeps custody. Its third
/// row rejects a read that looks for a notice only behind the readiness line of a stream, and its
/// fourth a read of standard error alone. Its first, second and fourth rows reject a watch that
/// keeps what it read of the output on the turn it noted the readiness: the notice stands in no
/// stream on that turn, so such a watch finds none when the kill point falls due. In its last
/// row the role writes the notice in the lane's last sleep ahead of the turn the kill point
/// falls due, with the files of both streams standing whole at their names: that row rejects a
/// watch that reads the output anew only where a stream's file changed, and otherwise uses
/// what it read on the turn ahead of the due one, on which no notice stood.
#[test]
fn the_kill_point_withholds_the_kill_of_a_case_whose_output_holds_a_custody_notice() {
    const ENDS: &str = "none of them proves the device contained\n";
    for (label, mode, on_error, notice_first, at) in [
        ("run-kill-held", "ready-held", true, false, 0),
        ("run-kill-held-two", "ready-held-two", true, false, 0),
        ("run-kill-held-first", "held-ready", true, true, 0),
        ("run-kill-held-out", "ready-held-out", false, false, 0),
        ("run-kill-held-late", "ready-held", true, false, 1),
    ] {
        let place = Place::new(label);
        let noticed = if on_error {
            place.stderr()
        } else {
            place.stdout()
        };
        let (mut steps, sleeps) = if notice_first {
            let steps = Steps::printed(noticed, ENDS, place.stderr(), "READY\n");
            (steps, 3)
        } else {
            let steps = Steps::printed(place.stdout(), "READY\n", noticed, ENDS);
            (steps, 2)
        };
        steps.at = at;
        let sentence = "kill withheld: the case's output holds a custody notice";
        withheld_at_the_kill_point(&place, mode, steps, sleeps, sentence);
    }
}

/// A case whose output the lane cannot read when its kill point falls due keeps its process as
/// well: the lane knows nothing of what such a case wrote. The role prints the readiness line on
/// standard output, and the case unlinks the file of one of its streams behind the turn that
/// noted the readiness, so that stream gives no text from then on. The rows take each stream in
/// turn, standard error and standard output, and unlink it in the lane's first sleep and in its
/// last sleep ahead of the turn the kill point falls due. The watch ends each row as a
/// supervision stop with a sentence of its own.
///
/// The case rejects a read that takes a stream it cannot read for an empty one: it finds no notice
/// and ends the case as [`Ended::Kill`]. It rejects a watch that keeps what it read of the output
/// on the turn it noted the readiness as well: both streams gave their text on that turn. The
/// rows of standard output reject a watch that holds standard error alone to its file, and the
/// rows of the last sleep one that keeps what it read on the turn ahead of the due one, on which
/// both streams still gave their text.
#[test]
fn the_kill_point_withholds_the_kill_of_a_case_whose_output_cannot_be_read() {
    for (label, output, at) in [
        ("run-kill-unread", false, 0),
        ("run-kill-unread-out", true, 0),
        ("run-kill-unread-late", false, 1),
        ("run-kill-unread-out-late", true, 1),
    ] {
        let place = Place::new(label);
        let stream = if output {
            place.stdout()
        } else {
            place.stderr()
        };
        let (unlinked, gone) = (stream.to_owned(), stream.to_owned());
        let steps = Steps {
            first: Box::new(printed(place.stdout(), "READY\n")),
            between: Box::new(move || {
                fs::remove_file(&unlinked).expect("the stream's file is unlinked");
            }),
            second: Box::new(move || !gone.exists()),
            at,
        };
        let sentence = "kill withheld: the case's output cannot be read";
        withheld_at_the_kill_point(&place, "ready", steps, 2, sentence);
    }
}

/// The kill point reads the files the lane made for the case, whatever stands at their names.
/// The role prints the readiness line on standard output. Behind the turn that noted the
/// readiness the case moves the file of one of the role's streams to another name and puts a
/// file of its own, one line that is no notice, at the stream's name; the role then writes its
/// custody notice to the file it was given, on the case's cue. When the kill point falls due
/// the stream's name so holds a file that reads and holds no notice, and the notice stands in
/// the file the lane made. The rows take standard error and standard output in turn, and
/// replace the file in the lane's first sleep and in its last sleep ahead of the turn the kill
/// point falls due. The watch takes the stream as one that gives no text and withholds the kill
/// under the sentence of an output that cannot be read.
///
/// The case rejects a watch that reads the streams by their names: both reads succeed, neither
/// holds the notice, and the watch ends the case as [`Ended::Kill`], whose caller sends SIGKILL
/// to a process that keeps custody. The rows of standard output reject a watch that holds
/// standard error alone to the file the lane made, and the rows of the last sleep one that keeps
/// what it read on the turn ahead of the due one, on which each name still held the lane's file.
#[test]
fn the_kill_point_withholds_the_kill_of_a_case_whose_stream_s_name_holds_another_file() {
    const ENDS: &str = "none of them proves the device contained\n";
    const OTHER: &str = "a line of another file\n";
    for (label, output, at) in [
        ("run-kill-replaced", false, 0),
        ("run-kill-replaced-out", true, 0),
        ("run-kill-replaced-late", false, 1),
        ("run-kill-replaced-out-late", true, 1),
    ] {
        let place = Place::new(label);
        let (stream, mode, ahead) = if output {
            let harness = format!("\nrunning 1 test\ntest {CASE} ... READY\n");
            (place.stdout(), "ready-held-out", harness)
        } else {
            (place.stderr(), "ready-held", String::new())
        };
        let (name, moved) = (stream.to_owned(), place.scratch.0.join("stream.moved"));
        let given = moved.clone();
        let steps = Steps {
            first: Box::new(printed(place.stdout(), "READY\n")),
            between: Box::new(move || {
                fs::rename(&name, &moved).expect("the stream's file takes another name");
                fs::write(&name, OTHER).expect("another file takes the stream's name");
            }),
            second: Box::new(printed(&given, ENDS)),
            at,
        };
        let sentence = "kill withheld: the case's output cannot be read";
        withheld_at_the_kill_point(&place, mode, steps, 2, sentence);
        let at_the_name = fs::read_to_string(stream).expect("the stream's name reads");
        assert_eq!(at_the_name, OTHER, "{label}: the file at the stream's name");
        let given = fs::read_to_string(&given).expect("the file the case was given reads");
        let written = format!("{ahead}{}", notice(CAUSE));
        assert_eq!(given, written, "{label}: the file the case was given");
    }
}

/// A custody notice in one stream withholds the kill under the notice's sentence also where
/// the other stream gives no text. The role prints the readiness line on standard output. In
/// the lane's last sleep ahead of the turn the kill point falls due the case unlinks the file
/// of the stream that will hold no notice, and the role then writes its notice to the other
/// stream, on the case's cue: to standard error beside an unlinked standard output in the
/// first row, and to standard output beside an unlinked standard error in the second.
///
/// The case rejects a watch that decides on a stream that gives no text ahead of a notice it
/// read: it withholds the kill under the sentence of an output that cannot be read, and the
/// close's marker then names no custody notice where the case wrote one.
#[test]
fn the_kill_point_names_a_custody_notice_beside_a_stream_that_gives_no_text() {
    const ENDS: &str = "none of them proves the device contained\n";
    for (label, mode, on_error) in [
        ("run-kill-held-beside-out", "ready-held", true),
        ("run-kill-held-beside-err", "ready-held-out", false),
    ] {
        let place = Place::new(label);
        let (noticed, peer) = if on_error {
            (place.stderr(), place.stdout())
        } else {
            (place.stdout(), place.stderr())
        };
        let unlinked = peer.to_owned();
        let steps = Steps {
            first: Box::new(printed(place.stdout(), "READY\n")),
            between: Box::new(move || {
                fs::remove_file(&unlinked).expect("the peer's file is unlinked");
            }),
            second: Box::new(printed(noticed, ENDS)),
            at: 1,
        };
        let sentence = "kill withheld: the case's output holds a custody notice";
        withheld_at_the_kill_point(&place, mode, steps, 2, sentence);
        assert!(!peer.exists(), "{label}: the peer's name holds no file");
    }
}

/// The park of the cache crate ends the last line of its cause with the words the kill point
/// reads: outside its comments, the park's file holds on exactly one line the format text of a
/// notice, `kestrike: {why}; `, then [`super::NOTICE_END`], a line feed and the line the park
/// writes behind its cause.
///
/// The case rejects a lane whose words differ from the park's by a word: such a lane finds no
/// notice in the output of a parked case and kills it at its kill point, on a hardware host alone,
/// where no case of a worker runs a park.
#[test]
fn the_park_ends_its_notice_s_line_with_the_words_the_kill_point_reads() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/storage/device/spdk/connect.rs");
    let file = fs::read_to_string(&source).expect("the park's file reads");
    let code = crate::rust_text::code_text(&file, &source).expect("the file's comments close");
    let written = format!("\"kestrike: {{why}}; {}\\n{{ENDS}}\"", super::NOTICE_END);
    let lines = code.lines().filter(|line| line.contains(&written)).count();
    assert_eq!(
        lines,
        1,
        "{} writes {written} on one line",
        source.display()
    );
}

#[test]
fn the_ending_step_reads_its_seconds_before_the_cleanup() {
    let place = Place::new("run-seconds-first");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let armed = Cell::new(false);
    let ending_reads = Cell::new(0_usize);
    let mut clocks = stepped(&place, 50_000_000);
    clocks.jump = Box::new(|| {
        if !armed.get() {
            return 0;
        }
        ending_reads.set(ending_reads.get() + 1);
        if ending_reads.get() > 1 {
            1_000_000_000
        } else {
            0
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
    assert_eq!(
        ended(&reaped, Held::Running),
        Ended::Stopped(Text::from("deadline"))
    );
    armed.set(true);
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
    assert!(
        ending_reads.get() > 1,
        "the hold reads the clock behind the seconds"
    );
    assert_eq!(seconds_at(&entry), 0.15);
}

#[test]
fn one_turn_appends_the_readiness_ahead_of_the_observation_beside_it() {
    let place = Place::new("run-ready-then-observe");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe");
    let mut clocks = stepped(&place, 50_000_000);
    gated(&mut clocks, printed(place.stdout(), "observe: x y"));
    clocks.on_sleep = Box::new(|_| interrupt.record(libc::SIGTERM));
    let declared = role("owner", r#"{"ready": "observe: x y"}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let log = fs::read_to_string(place.observer.join("e1.jsonl")).expect("the log reads");
    let kinds: Vec<(Value, Value)> = log
        .lines()
        .map(|line| match json::parse(line).expect("a line is JSON") {
            Value::Object(event) => (member(&event, "kind"), member(&event, "ordinal")),
            other => panic!("a line is an object, not {other:?}"),
        })
        .collect();
    let ordinal = |at: u64| Value::Integer(at.into());
    assert_eq!(
        kinds,
        [
            (string("ready"), ordinal(1)),
            (string("observed"), ordinal(2))
        ]
    );
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn a_failed_readiness_ends_the_turn_ahead_of_the_relay() {
    let place = Place::new("run-ready-fails-first");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe");
    let mut clocks = stepped(&place, 50_000_000);
    gated(&mut clocks, printed(place.stdout(), "observe: x y"));
    clocks.fault = Box::new(|at| (at == 1).then(|| std::io::Error::other("the readiness's clock")));
    let declared = role("owner", r#"{"ready": "observe: x y"}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let Ended::Stopped(stop) = ended(&reaped, Held::Running) else {
        panic!("the readiness's failure stops the case");
    };
    assert!(stop.to_string().contains("the readiness's clock"), "{stop}");
    let failure = lane.first_failure().expect("a first failure").to_string();
    assert!(
        failure.starts_with("the::case could not record its readiness: "),
        "{failure}"
    );
    assert_eq!(lane.clocks.reads.get(), 2, "the relay read no clock");
    assert_eq!(entry.get("observed"), None);
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

#[test]
fn behind_the_exit_both_notes_run_and_the_readiness_failure_stays_first() {
    let place = Place::new("run-exit-two-faults");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready-observe-exit");
    let mut clocks = exited_first(&place);
    clocks.fault = Box::new(|at| match at {
        1 => Some(std::io::Error::other("fault one")),
        2 => Some(std::io::Error::other("fault two")),
        _ => None,
    });
    let declared = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    let failure = lane.first_failure().expect("a first failure").to_string();
    assert!(
        failure.starts_with("the::case could not record its readiness: ")
            && failure.contains("fault one"),
        "{failure}"
    );
    let stop = member(&entry, "stop");
    assert!(format!("{stop:?}").contains("fault two"), "{stop:?}");
    assert_eq!(entry.get("ready"), None);
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
}

#[test]
fn a_readiness_line_on_standard_error_is_noted() {
    let place = Place::new("run-ready-err");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "ready-err");
    let mut clocks = stepped(&place, 50_000_000);
    gated(&mut clocks, printed(place.stderr(), "READY"));
    clocks.on_sleep = Box::new(|_| interrupt.record(libc::SIGTERM));
    let declared = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let Some(Value::Object(ready)) = entry.get("ready") else {
        panic!("the readiness on standard error is recorded");
    };
    assert_eq!(member(ready, "kind"), string("ready"));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

/// A turn searches the bytes of a stream that stand behind the turn before it, with that turn's
/// last bytes kept ahead of them. The role prints nothing to standard error, and the case writes
/// that stream between the turns. Three texts stand there that no turn may note: `READY` written
/// in place over bytes a turn has passed, which a search from the stream's first byte notes; the
/// same text at the head of a stream cut to less than the search's place, which a search that
/// starts over at a shorter stream notes; and the stream's own growth up to that place. The
/// text that is noted is the one two turns cut, `REA` behind the place and `DY` a turn later,
/// which a search of a turn's new bytes alone never notes.
#[test]
fn a_turn_searches_the_bytes_behind_the_turn_before_it_and_notes_a_text_two_turns_cut() {
    let place = Place::new("run-ready-turns");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let noted = || observer_events(&place, "ready") > 0;
    let (passed, cut, grown, whole) = (
        Cell::new(false),
        Cell::new(false),
        Cell::new(false),
        Cell::new(None),
    );
    let append = |text: &str| {
        let stream = fs::OpenOptions::new().append(true).open(place.stderr());
        wrote(stream.expect("the stream opens"), text);
    };
    let mut clocks = stepped(&place, 50_000_000);
    clocks.on_sleep = Box::new(|slept| match slept {
        0 => {
            assert!(run.armed(), "the role runs");
            fs::write(place.stderr(), "0123456789").expect("the stream is written");
        }
        1 => {
            let stream = fs::OpenOptions::new().write(true).open(place.stderr());
            let written = stream.and_then(|stream| stream.write_all_at(b"READY", 0));
            written.expect("the passed bytes are written over");
        }
        2 => {
            passed.set(noted());
            fs::write(place.stderr(), "READY\n").expect("the stream is cut");
        }
        3 => {
            cut.set(noted());
            append("abcdREA");
        }
        4 => {
            grown.set(noted());
            append("DY\n");
        }
        turn => {
            if noted() && whole.get().is_none() {
                whole.set(Some(turn));
            }
            if whole.get().is_some() || turn == 12 {
                interrupt.record(libc::SIGTERM);
            }
        }
    });
    let declared = role("owner", r#"{"ready": "READY"}"#);
    let mut lane = live(&place, &place.observer, declared, &interrupt, clocks);
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(!passed.get(), "a text in bytes a turn has passed is noted");
    assert!(
        !cut.get(),
        "a text ahead of the place in a cut stream is noted"
    );
    assert!(!grown.get(), "half of the text is noted");
    assert_eq!(
        whole.get(),
        Some(5),
        "the turn behind the text's second half"
    );
    let Some(Value::Object(ready)) = entry.get("ready") else {
        panic!("the text that two turns cut is recorded");
    };
    assert_eq!(member(ready, "kind"), string("ready"));
    assert_eq!(observer_events(&place, "ready"), 1);
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

/// A stream that holds more than the budget of a transcript gives the readiness search nothing,
/// as it gives the whole reader nothing: the turn whose read shows that the stream passed the
/// budget finds no text, also in the bytes within the budget, and the stream is searched no
/// more. A stream of exactly the budget is searched to its end. Each stream of the case reaches
/// its length between two turns, with the text in the bytes of the second: the first holds it
/// right behind the first turn's bytes and is one byte longer than the budget, the second is of
/// the budget's length and holds it so that the text's last byte is the stream's last. A search
/// that reads the budget's count of bytes behind its place notes the first; one that takes a
/// stream of the budget for one past it, and one that stops a byte short of the budget, miss
/// the second.
#[test]
fn a_stream_past_the_budget_gives_the_search_nothing_and_one_of_the_budget_is_searched_to_its_end()
{
    let place = Place::new("run-ready-budget");
    let ready = Text::from("READY");
    let budget = u64::try_from(crate::hardware_host::TRANSCRIPT_BYTES).expect("the budget fits");
    let turns = |name: &str, length: u64, at: u64| {
        let stream = place.scratch.0.join(name);
        fs::write(&stream, "a line ahead of the text\n").expect("the stream is written");
        let mut sought = super::Sought::of((stream.clone(), 0));
        assert!(
            !sought.holds(&ready),
            "{name}: the first turn holds no text"
        );
        let file = fs::File::options().write(true).open(&stream);
        let file = file.expect("the stream opens");
        crate::hit_gate::test_support::sparse(&file, length);
        file.write_all_at(b"READY", at)
            .expect("the text is written");
        let found = sought.holds(&ready);
        crate::hit_gate::test_support::sparse(&file, length + 6);
        file.write_all_at(b"READY\n", length)
            .expect("the text is written behind the stream's end");
        (found, sought.holds(&ready))
    };
    assert_eq!(
        turns("past", budget + 1, 25),
        (false, false),
        "a stream past the budget: the text within the budget, then one behind it"
    );
    assert_eq!(
        turns("whole", budget, budget - 5),
        (true, false),
        "a stream of the budget: the text ends at its last byte, then one behind the budget"
    );
}

#[test]
fn one_file_for_both_streams_relays_its_observation_once() {
    let place = Place::new("run-one-stream");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "observe-out-exit");
    let both = place.stdout().to_owned();
    let start = Start {
        stderr: &both,
        ..run.start(&place)
    };
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        exited_first(&place),
    );
    let mut entry = entry();
    let supervised = match lane.supervise(&case("60"), &mut entry, &start) {
        Ok(supervised) => supervised,
        Err(error) => panic!("the case starts: {error}"),
    };
    let mut reaped = Reaped::new(supervised);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    assert_eq!(observed_names(&entry), [string("one")]);
    assert_eq!(observer_events(&place, "observed"), 1);
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
}

/// `end_the_group` lists the members beside the leader `pid`, sends SIGKILL to the group, reaps
/// each listed member that is a child of this process, and waits within [`LIMIT`] until the leader
/// has exited and no member stands beside it. A member whose parent exited is a child of this
/// process where this process is a subreaper.
fn end_the_group(pid: u32) -> usize {
    let members = members_of(pid);
    let mut reaped = 0;
    let group = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    // SAFETY: `killpg` takes two integers. The case holds the leader `pid` unreaped, so `group`
    // names its group.
    unsafe { libc::killpg(group, libc::SIGKILL) };
    let begun = Instant::now();
    for member in members {
        let member = libc::pid_t::try_from(member).expect("a pid fits pid_t");
        loop {
            // SAFETY: `waitpid` takes a PID, a null status pointer and an option word. `member` was
            // listed in the held leader's group ahead of the signal; as this process's child its PID
            // stays reserved until this wait, and as another's the call fails with `ECHILD`.
            match unsafe { libc::waitpid(member, std::ptr::null_mut(), libc::WNOHANG) } {
                0 if begun.elapsed() < LIMIT => thread::sleep(Duration::from_millis(2)),
                found => {
                    reaped += usize::from(found == member);
                    break;
                }
            }
        }
    }
    let gone = || matches!(held(pid), Ok(Held::Ended(_))) && beside(pid).is_empty();
    while !gone() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(gone(), "the group ends");
    reaped
}

/// The hook ends the group at the second reading behind `target`'s setting, the first of the hold's
/// stop proof, which `end`'s own reading precedes.
fn ended_in_the_hold<'h>(
    target: &'h Cell<Option<u32>>,
    seen: &'h Cell<usize>,
    members: &'h Cell<usize>,
) -> Hooked<'h> {
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(move |_| {
        let Some(pid) = target.get() else {
            return;
        };
        seen.set(seen.get() + 1);
        if seen.get() == 2 {
            members.set(end_the_group(pid));
        }
    });
    clocks
}

#[test]
fn a_hold_that_finds_a_running_leader_s_group_gone_lets_the_ending_step_reap_it() {
    let place = Place::new("run-hold-gone");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let (target, seen, members) = (Cell::new(None), Cell::new(0), Cell::new(0));
    let clocks = ended_in_the_hold(&target, &seen, &members);
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    target.set(Some(reaped.0.pid()));
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(ending.is_ok(), "{ending:?}");
    assert!(seen.get() >= 2, "the hold read the clock");
    assert!(reaped.gone(), "the ending step reaped the leader");
    // The watch stopped the case and no close of it was claimed: the group's end in the
    // hold shows nothing of the case's device functions, so the fence stays with its row.
    let rows = lane.held();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (group, custody) = (rows[0].0, rows[0].1.to_string());
    assert_eq!(group, 0, "{rows:?}");
    let unclaimed = "the watch of the case stopped for deadline, and no close of the case was \
                     claimed";
    assert!(custody.contains(unclaimed), "{custody}");
    assert_eq!(entry.get("custody"), None);
    // A sweep of another episode that then asks admission is refused for the fence.
    let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
    crate::hardware_run::sweep::tests::fenced_at(root, Some(unclaimed));
}

#[test]
fn a_hold_that_finds_an_exited_leader_s_member_gone_lets_the_ending_step_reap_it() {
    let executable = std::env::current_exe().expect("the test executable is named");
    crate::restart::rerun(
        std::process::Command::new(executable),
        module_path!(),
        "member_gone_under_a_subreaper",
        SUBREAPER,
    );
}

const SUBREAPER: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_SUBREAPER";

/// The case runs in a test process of its own, which it makes a subreaper: the `fork` role's member
/// becomes this process's child at the role's exit, and `end_the_group` reaps it by its PID.
#[test]
fn member_gone_under_a_subreaper() {
    if started_again(SUBREAPER).is_none() {
        return;
    }
    let (one, zero): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its four `c_ulong` operands after the option and no memory of the
    // caller.
    let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, one, zero, zero, zero) };
    assert_eq!(set, 0, "this process is made a subreaper");
    let place = Place::new("run-member-gone");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "fork");
    let (target, seen, members) = (Cell::new(None), Cell::new(0), Cell::new(0));
    let clocks = ended_in_the_hold(&target, &seen, &members);
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: true,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    target.set(Some(reaped.0.pid()));
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(ending.is_ok(), "{ending:?}");
    assert!(seen.get() >= 2, "the hold read the clock");
    assert_eq!(members.get(), 1, "the hook reaped the member");
    assert!(reaped.gone(), "the ending step reaped the leader");
    // The step's first read of the group found the member, and the hold that followed it
    // found none: the step passes, and the member that it read once keeps the fence.
    let rows = lane.held();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (group, custody) = (rows[0].0, rows[0].1.to_string());
    assert_eq!(group, 0, "{rows:?}");
    let read = "the ending step read a member of the case's group behind its leader's end";
    assert!(custody.contains(read), "{custody}");
}

/// The lane's process table is the scratch one, which holds no record of the group, so the census
/// behind the leader's exit finds no member while the `fork` role's member runs. The control arm
/// runs the `exit` role, whose group holds no member, over a table of the same kind.
#[test]
fn the_reap_behind_an_empty_census_sends_the_group_no_signal() {
    let place = Place::new("run-reap-silent");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "fork");
    let host = place.host(place.observer.as_os_str());
    let made = Lane::new_over(&host, &place.proc, role("owner", "{}"), &interrupt, System);
    let mut lane = match made {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 0,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(0)), exited);
    let pid = reaped.0.pid();
    let members = members_of(pid);
    assert_eq!(members.len(), 1, "the member runs in the leader's group");
    let member = pidfd_open(members[0]);
    let ending = lane.end(&mut reaped.0, &mut entry);
    let silent = ends_within(&member, 1_000);
    let standing = state(members[0]);
    let markers = place.markers();
    let sent = pidfd_send_signal(member.as_fd(), libc::SIGKILL);
    assert_eq!(sent, 0, "the member takes a signal");
    let signalled = ends_within(
        &member,
        i32::try_from(LIMIT.as_millis()).expect("the limit fits"),
    );
    assert!(reaped.gone(), "the ending step reaped the leader");
    assert_eq!(silent, 0, "the member runs on for a second behind the reap");
    assert_ne!(standing, "T", "the member is not stopped");
    assert_eq!(
        signalled, 1,
        "the same wait sees the member end by a signal"
    );
    match ending {
        Err(Error::Process(error)) => {
            let named = format!("stands in the case's group {pid} behind");
            assert!(error.to_string().contains(&named), "{error}");
        }
        other => panic!("a member the census left out fails the ending step, not {other:?}"),
    }
    assert_eq!(
        markers,
        [format!("{pid}.json"), fence()],
        "the group's marker and the fence remain"
    );
    refused_as_busy(&mut lane, "run-reap-silent-next");

    let place = Place::new("run-reap-silent-control");
    let run = Run::new(&place, "exit");
    let host = place.host(place.observer.as_os_str());
    let made = Lane::new_over(&host, &place.proc, role("owner", "{}"), &interrupt, System);
    let mut lane = match made {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let mut entry = self::entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("a group with no member ends well: {error}");
    }
    assert!(reaped.gone(), "the ending step reaped the leader");
}

#[test]
fn a_census_that_fails_outranks_the_hold_that_fails_behind_it() {
    let place = Place::new("run-census-fails");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "exit");
    let host = place.host(place.observer.as_os_str());
    let mut lane = match Lane::new_over(
        &host,
        &place.proc,
        role("owner", "{}"),
        &interrupt,
        Hooked::new(),
    ) {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let exited = Ended::Exited {
        status: 3,
        descendants: false,
    };
    assert_eq!(ended(&reaped, Held::Ended(3)), exited);
    let pid = reaped.0.pid();
    fs::create_dir_all(place.proc.join(format!("{pid}/stat"))).expect("a record that is no file");
    let before = lane.clocks.reads.get();
    let ending = lane.end(&mut reaped.0, &mut entry);
    assert!(matches!(ending, Err(Error::Processes(_))), "{ending:?}");
    assert!(
        lane.clocks.reads.get() > before + 1,
        "the hold ran behind the census"
    );
    assert_eq!(
        held(pid).ok(),
        Some(Held::Ended(3)),
        "the leader stays unreaped"
    );
    let fault = format!(
        "{} cannot be read: Is a directory (os error 21)",
        place.proc.join(format!("{pid}/stat")).display()
    );
    let unproven = format!(
        "unknown: the stop of process group {pid} is not proven: {fault}; the group is left for \
         an operator"
    );
    let fence = fenced(&format!(
        "the ending step did not prove the stop of the case's process group: {fault}"
    ));
    assert_eq!(
        lane.held(),
        [fence.clone(), (pid, Text::from(unproven))],
        "the hold that proved no stop leaves the group's custody unknown, and the fence stays"
    );
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), self::fence()],
        "the fence stands beside the group's marker"
    );
    assert_eq!(fence_custody(&place), Value::String(fence.1));
}

#[test]
fn a_noted_marker_guards_the_lane_through_a_passing_hold_and_keeps_its_claim() {
    let place = Place::new("run-noted");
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
    entry.insert("id", deep());
    entry.insert("custody", string("held: earlier"));
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let sentinel = place
        .custody
        .join(format!("starting-{}.json", std::process::id()));
    let written = fs::read(&sentinel).expect("the sentinel stays beside a noted marker");
    let link = place.scratch.0.join("linked");
    std::os::unix::fs::symlink(&place.custody, &link).expect("the link is made");
    for spelled in [place.custody.join("."), link] {
        let host = Host {
            custody: &spelled,
            ..place.host(place.observer.as_os_str())
        };
        match Lane::new(&host, role("client", "{}"), &interrupt, System) {
            Err(Error::Refused { reason, .. }) => {
                assert!(
                    reason.to_string().contains("held by another lane"),
                    "{spelled:?}: {reason}"
                );
            }
            Err(error) => panic!("{spelled:?}: the claim stands, not {error}"),
            Ok(_) => panic!("{spelled:?}: a second lane took the live case's directory"),
        }
    }
    assert_eq!(
        fs::read(&sentinel).ok().as_ref(),
        Some(&written),
        "the live case's sentinel keeps its bytes behind the refused lanes"
    );
    assert!(run.armed(), "the role arms its parent-death signal");
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step holds the group: {error}");
    }
    assert_eq!(
        lane.held().len(),
        2,
        "the hold passed, and the fence that stays has its row"
    );
    interrupt.record(libc::SIGTERM);
    let next = Run::new(&place, "exit");
    match lane.supervise(
        &case("60"),
        &mut crate::hardware_run::lane::tests::entry(),
        &next.start(&place),
    ) {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            assert!(
                reason.to_string().contains("custody sentinel guards"),
                "{reason}"
            );
        }
        Err(error) => panic!("the next case is refused, not {error}"),
        Ok(next) => panic!("the next case is refused, not started as {}", next.pid()),
    }
    assert_eq!(
        fence_custody(&place),
        Value::String(fenced(GROUP_HELD).1),
        "the sentinel stands, with the cause of the fence that the passing hold left"
    );
    assert_eq!(state(reaped.0.pid()), "T", "the first group stays stopped");
    drop(lane);
    let host = place.host(place.observer.as_os_str());
    match Lane::new(&host, role("owner", "{}"), &interrupt, System) {
        Err(Error::Refused { reason, .. }) => {
            assert!(
                reason.to_string().contains("held by another lane"),
                "{reason}"
            );
        }
        Err(error) => panic!("the claim stands, not {error}"),
        Ok(_) => panic!("a guarded lane keeps its claim behind its drop"),
    }
}

#[test]
fn a_lane_dropped_with_its_case_open_keeps_its_custody_directory_claimed() {
    let place = Place::new("run-dropped-open");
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
    let reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    drop(lane);
    let host = place.host(place.observer.as_os_str());
    match Lane::new(&host, role("owner", "{}"), &interrupt, System) {
        Err(Error::Refused { reason, .. }) => {
            assert!(
                reason.to_string().contains("held by another lane"),
                "{reason}"
            );
        }
        Err(error) => panic!("the claim stands, not {error}"),
        Ok(_) => panic!("a lane with an open case keeps its claim behind its drop"),
    }
}

/// `ends_within` passes `millis` to `poll` as its timeout in milliseconds and returns `poll`'s
/// answer: 1 when the pidfd `member` signals its process's exit, 0 on timeout and -1 on error.
fn ends_within(member: &OwnedFd, millis: i32) -> i32 {
    let mut ended = libc::pollfd {
        fd: member.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `ended` is one live `pollfd`, the count `poll` is given.
    unsafe { libc::poll(&mut ended, 1, millis) }
}

/// `hooked_at` returns a clock that moves one second a sleep and sleeps for no time. Ten one-second
/// steps reach the reap's bound before the extra clock jump. When the sleep count matches `tenth`,
/// the clock calls `inside` and then moves one second more, so the reading behind that sleep
/// stands a second past the bound.
fn hooked_at<'h>(tenth: &'h Cell<Option<usize>>, mut inside: impl FnMut() + 'h) -> Hooked<'h> {
    let late = Rc::new(Cell::new(0));
    let woken = Rc::clone(&late);
    let mut clocks = Hooked::new();
    clocks.step = Some(1_000_000_000);
    clocks.sleeps = false;
    clocks.on_sleep = Box::new(move |slept| {
        if Some(slept) == tenth.get() {
            inside();
            late.set(1_000_000_000);
        }
    });
    clocks.jump = Box::new(move || woken.get());
    clocks
}

/// `unmarked` returns an entry whose `id` nests to the reader's depth, so the write of the group's
/// marker fails and the lane's guard stays set when the ending step starts. The ending step
/// leaves that guard and the sentinel, which holds for the group that has no marker.
fn unmarked() -> Object {
    let mut entry = Object::new();
    entry.insert("id", deep());
    entry
}

/// The second tuple member is `None` on any sentinel read error.
fn sentinel_alone(place: &Place) -> (Vec<String>, Option<Vec<u8>>) {
    let sentinel = format!("starting-{}.json", std::process::id());
    let bytes = fs::read(place.custody.join(sentinel)).ok();
    (place.markers(), bytes)
}

/// `end_the_leader` sends SIGKILL to the leader `pid` alone and waits within [`LIMIT`] until it has
/// exited.
fn end_the_leader(pid: u32) {
    let leader = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
    // SAFETY: `kill` takes two integers. The case holds the leader `pid` unreaped, so `leader`
    // names that one process.
    unsafe { libc::kill(leader, libc::SIGKILL) };
    let exited = || matches!(held(pid), Ok(Held::Ended(_)));
    let begun = Instant::now();
    while !exited() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(exited(), "the leader ends");
}

/// The leader ends inside the reap's tenth sleep, and the reading behind that sleep stands a second
/// past the reap's bound, so the post-wait check is the first to find the leader ended. The
/// lane's guard stands until that check has reaped the leader and the group probe reports the
/// group gone. The sentinel of the case, whose group's marker was not written, stands behind
/// the step at the name of the lane's fence, and the lane's next start is refused for it.
#[test]
fn a_leader_that_exits_inside_the_reap_s_last_sleep_is_reaped_and_its_sentinel_refuses_the_next_start()
 {
    let place = Place::new("run-reap-late-exit");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let (leader, tenth) = (Cell::new(None), Cell::new(None));
    let clocks = hooked_at(&tenth, || {
        end_the_group(leader.get().expect("the leader is named"));
    });
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, clocks);
    let mut entry = unmarked();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let pid = reaped.0.pid();
    leader.set(Some(pid));
    assert_eq!(lane.guarded, Some(pid), "the sentinel guards the group");
    let slept = lane.clocks.slept;
    tenth.set(Some(slept + 9));
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("a leader that exits inside the reap's last sleep is reaped: {error}");
    }
    assert_eq!(
        lane.clocks.slept,
        slept + 10,
        "the reap slept ten times, a second of the lane's clock each"
    );
    assert!(
        reaped.gone(),
        "the check behind the bound reaped the leader"
    );
    assert_eq!(
        lane.guarded,
        Some(pid),
        "the guard stands behind the reap: the case's group has no marker, and its sentinel stays"
    );
    lane.clocks.step = None;
    lane.clocks.sleeps = true;
    let next = Run::new(&place, "exit");
    let mut entry = self::entry();
    match lane.supervise(&case("60"), &mut entry, &next.start(&place)) {
        Err(Error::Refused { reason, .. }) => {
            let reason = reason.to_string();
            assert!(reason.contains("sentinel guards"), "{reason}");
        }
        other => panic!("the next start is refused for the standing sentinel, not {other:?}"),
    }
    assert_eq!(
        place.markers(),
        [fence()],
        "the refused start leaves the sentinel alone"
    );
}

#[test]
fn a_leader_that_runs_at_the_check_behind_the_reap_s_bound_stays_unreaped_under_the_guard() {
    let place = Place::new("run-reap-late-run");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let tenth = Cell::new(None);
    let clocks = hooked_at(&tenth, || {});
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, clocks);
    let mut entry = unmarked();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let pid = reaped.0.pid();
    assert_eq!(lane.guarded, Some(pid), "the sentinel guards the group");
    let standing = sentinel_alone(&place);
    let sentinel = format!("starting-{}.json", std::process::id());
    assert_eq!(standing.0, [sentinel], "the sentinel is the one marker");
    assert!(standing.1.is_some(), "the sentinel reads");
    let slept = lane.clocks.slept;
    tenth.set(Some(slept + 9));
    match lane.end(&mut reaped.0, &mut entry) {
        Err(Error::Process(error)) => assert!(error.to_string().contains("outlived"), "{error}"),
        other => panic!("a leader that runs at the last check is an error, not {other:?}"),
    }
    assert_eq!(
        sentinel_alone(&place).0,
        standing.0,
        "the sentinel stands alone behind the failed ending step"
    );
    let outlived = Error::Process(std::io::Error::other(
        "the case's leader outlived the reap's bound",
    ));
    assert_eq!(
        fence_custody(&place),
        Value::String(fenced(&step_failed(&outlived)).1),
        "the sentinel holds the step's error as the cause of the fence that stays"
    );
    assert_eq!(
        lane.clocks.slept,
        slept + 10,
        "the reap slept ten times, a second of the lane's clock each"
    );
    assert_eq!(
        held(pid).ok(),
        Some(Held::Running),
        "the leader stays unreaped"
    );
    assert_eq!(lane.guarded, Some(pid), "the sentinel's guard stands");
    refused_as_busy(&mut lane, "run-reap-late-run-next");
}

/// The `fork-wait` role's member stays in the leader's group, and the lane's scratch process table
/// represents the group as gone. The leader alone exits during the reap's tenth sleep, so the
/// final check reaps it and the probe behind the reap finds the member. The leader is the member's
/// parent and waits for no child, so a leader that still runs behind the open of the member's
/// pidfd shows that the listed number named the member from the listing through the open.
#[test]
fn a_member_left_behind_the_leader_reaped_at_the_last_check_fails_the_end_under_the_guard() {
    let place = Place::new("run-reap-late-member");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "fork-wait");
    let (leader, tenth) = (Cell::new(None), Cell::new(None));
    let clocks = hooked_at(&tenth, || {
        end_the_leader(leader.get().expect("the leader is named"));
    });
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, clocks);
    let mut entry = unmarked();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    let watching = run.directory.join("watch/ran");
    let begun = Instant::now();
    while !watching.exists() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        watching.exists(),
        "the role started its member and the watch"
    );
    let pid = reaped.0.pid();
    let members = members_of(pid);
    assert_eq!(members.len(), 1, "the member runs in the leader's group");
    let member = pidfd_open(members[0]);
    assert_eq!(
        held(pid).ok(),
        Some(Held::Running),
        "the member's parent ran through the open of the member's pidfd"
    );
    assert_eq!(members_of(pid), members, "the group holds the one member");
    assert_eq!(ends_within(&member, 0), 0, "the pinned member runs");
    leader.set(Some(pid));
    assert_eq!(lane.guarded, Some(pid), "the sentinel guards the group");
    let standing = sentinel_alone(&place);
    let sentinel = format!("starting-{}.json", std::process::id());
    assert_eq!(standing.0, [sentinel], "the sentinel is the one marker");
    assert!(standing.1.is_some(), "the sentinel reads");
    let slept = lane.clocks.slept;
    tenth.set(Some(slept + 9));
    let ending = lane.end(&mut reaped.0, &mut entry);
    let left = sentinel_alone(&place);
    let runs_on = ends_within(&member, 1_000);
    let stopped = (runs_on == 0).then(|| state(members[0]));
    let sent = pidfd_send_signal(member.as_fd(), libc::SIGKILL);
    let limit = i32::try_from(LIMIT.as_millis()).expect("the limit fits");
    let signalled = ends_within(&member, limit);
    assert_eq!(
        runs_on, 0,
        "the member stands for a second behind the leader's reap"
    );
    assert_eq!(
        stopped.as_deref(),
        Some("T"),
        "the member stays stopped as the hold left it"
    );
    assert_eq!(sent, 0, "the member takes a signal");
    assert_eq!(signalled, 1, "the member ends by the case's signal");
    match ending {
        Err(Error::Process(error)) => {
            let named = format!("stands in the case's group {pid} behind");
            assert!(error.to_string().contains(&named), "{error}");
        }
        other => panic!("a member left behind the reap fails the ending step, not {other:?}"),
    }
    assert_eq!(
        lane.clocks.slept,
        slept + 10,
        "the reap slept ten times, a second of the lane's clock each"
    );
    assert!(
        reaped.gone(),
        "the check behind the bound reaped the leader"
    );
    assert_eq!(lane.guarded, Some(pid), "the sentinel's guard stands");
    assert_eq!(
        left.0, standing.0,
        "the sentinel stands alone behind the failed ending step"
    );
    let member_left = Error::Process(std::io::Error::other(format!(
        "a process stands in the case's group {pid} behind its leader's reap"
    )));
    assert_eq!(
        fence_custody(&place),
        Value::String(fenced(&step_failed(&member_left)).1),
        "the sentinel holds the step's error as the cause of the fence that stays"
    );
    refused_as_busy(&mut lane, "run-reap-late-member-next");
}

#[test]
fn a_leader_another_waiter_reaped_inside_the_reap_s_last_sleep_gives_echild_under_the_guard() {
    crate::restart::passes_under(
        module_path!(),
        "reaped_elsewhere_in_the_last_sleep_alone",
        &[&format!("{ALONE}=1")],
    );
}

/// The case runs in a test process of its own, where no other thread starts a child that could
/// take the leader's number behind the hook's reap.
#[test]
fn reaped_elsewhere_in_the_last_sleep_alone() {
    if std::env::var_os(ALONE).is_none() {
        return;
    }
    let place = Place::new("run-reap-late-elsewhere");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let (leader, tenth) = (Cell::new(None), Cell::new(None));
    let clocks = hooked_at(&tenth, || {
        let pid = leader.get().expect("the leader is named");
        end_the_leader(pid);
        let child = libc::pid_t::try_from(pid).expect("a pid fits pid_t");
        // SAFETY: `waitpid` takes a PID, a null status pointer and an option word. The leader is
        // this process's child and has exited, so the call returns its id.
        let waited = unsafe { libc::waitpid(child, std::ptr::null_mut(), libc::WNOHANG) };
        assert_eq!(waited, child, "the hook reaped the leader");
    });
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, clocks);
    let mut entry = unmarked();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let pid = reaped.0.pid();
    leader.set(Some(pid));
    assert_eq!(lane.guarded, Some(pid), "the sentinel guards the group");
    let slept = lane.clocks.slept;
    tenth.set(Some(slept + 9));
    match lane.end(&mut reaped.0, &mut entry) {
        Err(Error::Process(error)) => assert_eq!(error.raw_os_error(), Some(libc::ECHILD)),
        other => panic!("the last check reports the reap elsewhere, not {other:?}"),
    }
    assert_eq!(
        lane.clocks.slept,
        slept + 10,
        "the reap slept ten times, a second of the lane's clock each"
    );
    assert_eq!(lane.guarded, Some(pid), "the sentinel's guard stands");
}

/// The lane's clock gives one reading for the whole case, so the count of turns ends the reap's
/// wait.
#[test]
fn a_leader_that_exits_inside_the_last_sleep_of_the_reap_s_count_of_turns_is_reaped() {
    let place = Place::new("run-reap-frozen-exit");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let (leader, last) = (Cell::new(None), Cell::new(None));
    let mut clocks = Hooked::new();
    clocks.step = Some(0);
    clocks.sleeps = false;
    clocks.on_sleep = Box::new(|slept| {
        interrupt.record(libc::SIGTERM);
        if Some(slept) == last.get() {
            end_the_group(leader.get().expect("the leader is named"));
        }
    });
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, clocks);
    let mut entry = unmarked();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let pid = reaped.0.pid();
    leader.set(Some(pid));
    assert_eq!(lane.guarded, Some(pid), "the sentinel guards the group");
    let slept = lane.clocks.slept;
    last.set(Some(slept + 200));
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("a leader that exits inside the last sleep of the count is reaped: {error}");
    }
    assert_eq!(
        lane.clocks.slept,
        slept + 201,
        "the reap slept once a turn: ten seconds over a poll of 50 ms, and one"
    );
    assert!(
        reaped.gone(),
        "the check behind the count reaped the leader"
    );
    assert_eq!(
        lane.guarded,
        Some(pid),
        "the guard stands behind the reap: the case's group has no marker, and its sentinel stays"
    );
}

/// The lane's clock gives one reading for the whole case, so the reap's bound never passes on it and
/// the count of turns ends the wait.
#[test]
fn a_reap_on_a_clock_that_does_not_move_ends_at_its_count_of_turns() {
    let place = Place::new("run-reap-frozen");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = Hooked::new();
    clocks.step = Some(0);
    clocks.sleeps = false;
    clocks.on_sleep = Box::new(|_| interrupt.record(libc::SIGTERM));
    let host = place.host(place.observer.as_os_str());
    let made = Lane::new_over(&host, &place.proc, role("owner", "{}"), &interrupt, clocks);
    let mut lane = match made {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    let stop = Ended::Stopped(Text::from("lane signal 15"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let slept = lane.clocks.slept;
    match lane.end(&mut reaped.0, &mut entry) {
        Err(Error::Process(error)) => assert!(error.to_string().contains("outlived"), "{error}"),
        other => panic!("a leader that runs through every turn is an error, not {other:?}"),
    }
    assert_eq!(
        lane.clocks.slept,
        slept + 201,
        "the reap slept once a turn: ten seconds over a poll of 50 ms, and one"
    );
    assert_eq!(
        held(reaped.0.pid()).ok(),
        Some(Held::Running),
        "the leader stays unreaped"
    );
}

/// `refused_as_busy` asserts that `lane` refuses a case of a `Place` of its own because its last
/// case has not passed its ending step.
fn refused_as_busy<C: crate::hardware_host::Clocks>(lane: &mut Lane<'_, C>, label: &str) {
    let place = Place::new(label);
    let next = Run::new(&place, "exit");
    match lane.supervise(&case("60"), &mut self::entry(), &next.start(&place)) {
        Err(Error::Refused { code, reason }) => {
            assert_eq!(code, REJECTED);
            assert!(
                reason.to_string().contains("another case of its lane runs"),
                "{reason}"
            );
        }
        Err(error) => panic!("the next case is refused, not {error}"),
        Ok(supervised) => {
            let started = Reaped::new(supervised);
            panic!(
                "the next case is refused, not started as {}",
                started.0.pid()
            );
        }
    }
    assert!(!next.ran(), "no second case ran");
}

/// The lane's process table is the scratch one, which holds no record of the group, so the hold
/// finds the group gone while the leader runs. The lane's clock moves one second a sleep and
/// sleeps for no time.
#[test]
fn a_leader_that_runs_past_the_reap_s_bound_stays_unreaped_and_fails_the_ending_step() {
    let place = Place::new("run-reap-bound");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = Hooked::new();
    clocks.step = Some(1_000_000_000);
    clocks.sleeps = false;
    let host = place.host(place.observer.as_os_str());
    let mut lane = match Lane::new_over(&host, &place.proc, role("owner", "{}"), &interrupt, clocks)
    {
        Ok(lane) => lane,
        Err(error) => panic!("the lane is made: {error}"),
    };
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    assert!(run.armed(), "the role arms its parent-death signal");
    let pid = reaped.0.pid();
    let slept = lane.clocks.slept;
    match lane.end(&mut reaped.0, &mut entry) {
        Err(Error::Process(error)) => assert!(error.to_string().contains("outlived"), "{error}"),
        other => panic!("a leader that outlives the reap's bound is an error, not {other:?}"),
    }
    assert_eq!(
        lane.clocks.slept,
        slept + 10,
        "the reap slept ten times, a second of the lane's clock each"
    );
    assert_eq!(
        held(pid).ok(),
        Some(Held::Running),
        "the leader stays unreaped"
    );
    let outlived = Error::Process(std::io::Error::other(
        "the case's leader outlived the reap's bound",
    ));
    assert_eq!(lane.held(), [fenced(&step_failed(&outlived))]);
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), fence()],
        "the marker and the fence stand"
    );
    refused_as_busy(&mut lane, "run-reap-bound-next");
}

#[test]
fn a_panic_behind_the_start_returns_the_case_held_for_its_ending_step() {
    let place = Place::new("run-panic-start");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|at| assert!(at != 0, "the start's reading panics"));
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    match reaped.0.ended() {
        Err(Error::Panicked(message)) => {
            assert!(
                message.to_string().contains("the start's reading panics"),
                "{message}"
            );
        }
        other => panic!("the panic returns as the case's error, not {other:?}"),
    }
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Running));
    refused_as_busy(&mut lane, "run-panic-start-next");
    assert!(run.armed(), "the role arms its parent-death signal");
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step holds the group: {error}");
    }
    assert_eq!(lane.held().len(), 2, "the group's row and the fence's");
    assert_eq!(state(reaped.0.pid()), "T");
    assert_eq!(
        entry.get("seconds"),
        None,
        "a start with no reading has no seconds"
    );
}

#[test]
fn a_panic_behind_the_start_s_reading_keeps_the_seconds_for_the_ending_step() {
    let place = Place::new("run-panic-later");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let now = Cell::new(0);
    let mut clocks = Hooked::new();
    clocks.step = Some(0);
    clocks.on_read = Box::new(|at| {
        assert!(at != 1, "the first turn's reading panics");
        now.set(if at == 0 {
            1_000_000_000
        } else {
            3_345_600_000
        });
    });
    clocks.jump = Box::new(|| now.get());
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert!(
        matches!(reaped.0.ended(), Err(Error::Panicked(_))),
        "{:?}",
        reaped.0.ended()
    );
    assert!(run.armed(), "the role arms its parent-death signal");
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step holds the group: {error}");
    }
    assert_eq!(
        entry.get("seconds"),
        Some(&Value::Float(2.346)),
        "the seconds run from the start's reading, 1 s, to the ending step's, 3.3456 s"
    );
}

/// A case whose watch failed keeps its fence, also where its leader then exits 0 and leaves
/// no member. The role runs until the case gives its cue. The lane's clock panics at the
/// first reading of the watch's first turn, behind
/// the start's reading and the write of the group's marker, so the watch ends with that
/// error and reads nothing of the case's end. The case then gives the cue: the leader exits
/// 0 by itself, the ending step
/// reaps it and passes, and the fence stays with the watch's error as its cause, under its
/// row of group 0: an exit that the watch did not read shows no stop. A sweep of another
/// episode that then asks admission is refused for the fence.
///
/// The case rejects an end that lifts the fence of each case for which no close and no
/// containment was attempted where the ending step passes: the role then holds no row, and
/// the next admission finds no file.
#[test]
fn a_case_whose_watch_failed_keeps_its_fence_behind_a_leader_that_exits_0() {
    let place = Place::new("run-watch-failed");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "cued-exit");
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|at| assert!(at != 1, "the first turn's reading panics"));
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "60", &mut entry);
    assert!(
        matches!(reaped.0.ended(), Err(Error::Panicked(_))),
        "{:?}",
        reaped.0.ended()
    );
    let pid = reaped.0.pid();
    assert_eq!(
        held(pid).ok(),
        Some(Held::Running),
        "the leader runs behind the watch's error"
    );
    fs::write(run.directory.join(CUE), "").expect("the cue is given");
    let begun = Instant::now();
    while held(pid).ok() != Some(Held::Ended(0)) && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        held(pid).ok(),
        Some(Held::Ended(0)),
        "the leader exits 0 by itself"
    );
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step reaps the case: {error}");
    }
    assert!(reaped.gone(), "the ending step reaped the leader");
    let rows = lane.held();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let (group, custody) = (rows[0].0, rows[0].1.to_string());
    assert_eq!(group, 0, "{rows:?}");
    assert!(
        custody.contains("the watch of the case ended with an error: ")
            && custody.contains("the first turn's reading panics"),
        "{custody}"
    );
    assert_eq!(
        place.markers(),
        [format!("{pid}.json"), fence()],
        "the fence stands beside the group's marker"
    );
    // A sweep of another episode that then asks admission is refused for the fence, whose
    // file holds the cause of the lane's row.
    let head = "unknown: the stop of the case's device functions is unproven: ";
    let tail = "; no mappings file names its port; the host is left for an operator";
    let why = custody
        .strip_prefix(head)
        .and_then(|rest| rest.strip_suffix(tail));
    let why = why.unwrap_or_else(|| panic!("the row names its cause: {custody}"));
    let root = place.scratch.0.to_str().expect("the scratch path is UTF-8");
    crate::hardware_run::sweep::tests::fenced_at(root, Some(why));
}

#[test]
fn a_second_ending_step_behind_one_that_unwound_writes_no_second_duration() {
    let place = Place::new("run-seconds-once");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let armed = Cell::new(0);
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|_| match armed.get() {
        1 => armed.set(2),
        2 => {
            armed.set(0);
            panic!("the hold's first reading panics");
        }
        _ => {}
    });
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    armed.set(1);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lane.end(&mut reaped.0, &mut entry)
    }));
    assert!(unwound.is_err(), "the first ending step unwinds");
    let first = entry.get("seconds").cloned();
    assert!(matches!(first, Some(Value::Float(_))), "{first:?}");
    thread::sleep(Duration::from_millis(50));
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
    assert_eq!(
        entry.get("seconds").cloned(),
        first,
        "the second call keeps the first duration"
    );
}

static PAYLOAD_DROPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `Unwinding` is a panic payload whose drop records its run and panics with a [`Second`].
struct Unwinding;

impl Drop for Unwinding {
    fn drop(&mut self) {
        PAYLOAD_DROPPED.store(true, std::sync::atomic::Ordering::SeqCst);
        std::panic::panic_any(Second);
    }
}

/// `Second` is a panic payload whose drop panics.
struct Second;

impl Drop for Second {
    fn drop(&mut self) {
        panic!("the second payload's drop panics");
    }
}

#[test]
fn a_panic_whose_payload_panics_in_its_drop_returns_the_case_held_for_its_ending_step() {
    let place = Place::new("run-panic-payload");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let mut clocks = Hooked::new();
    clocks.on_read = Box::new(|at| {
        if at == 0 {
            std::panic::panic_any(Unwinding);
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
    let supervised = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lane.supervise(&case("60"), &mut entry, &run.start(&place))
    }));
    let mut reaped = match supervised {
        Ok(Ok(supervised)) => Reaped::new(supervised),
        Ok(Err(error)) => panic!("the case starts: {error}"),
        Err(payload) => {
            std::mem::forget(payload);
            panic!("supervise unwound behind the start and returned no handle");
        }
    };
    assert!(
        matches!(reaped.0.ended(), Err(Error::Panicked(_))),
        "{:?}",
        reaped.0.ended()
    );
    assert!(
        !PAYLOAD_DROPPED.load(std::sync::atomic::Ordering::SeqCst),
        "the payload's drop ran"
    );
    assert_eq!(held(reaped.0.pid()).ok(), Some(Held::Running));
    assert!(run.armed(), "the role arms its parent-death signal");
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step holds the group: {error}");
    }
    assert_eq!(lane.held().len(), 2, "the group's row and the fence's");
    assert_eq!(state(reaped.0.pid()), "T");
}

#[test]
fn a_panic_in_the_ending_step_leaves_the_case_open_for_a_second_call() {
    let place = Place::new("run-panic-end");
    let interrupt = Interrupt::new();
    let run = Run::new(&place, "wait");
    let armed = Cell::new(false);
    let mut clocks = Hooked::new();
    clocks.on_read =
        Box::new(|_| assert!(!armed.replace(false), "the ending step's reading panics"));
    let mut lane = live(
        &place,
        &place.observer,
        role("owner", "{}"),
        &interrupt,
        clocks,
    );
    let mut entry = entry();
    let mut reaped = started(&mut lane, &place, &run, "0.3", &mut entry);
    let stop = Ended::Stopped(Text::from("deadline"));
    assert_eq!(ended(&reaped, Held::Running), stop);
    armed.set(true);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lane.end(&mut reaped.0, &mut entry)
    }));
    assert!(unwound.is_err(), "the first ending step unwinds");
    refused_as_busy(&mut lane, "run-panic-end-next");
    held_at_the_end(&mut lane, &mut reaped, &mut entry, (&place, &run), "T");
}

const DRIVER: &str = "KESTRIKE_TOOLS_HARDWARE_RUN_DRIVER";
const DRIVER_CASE: &str = "hardware_run::supervise::tests::driver_of_an_abrupt_end";

fn members_of(leader: u32) -> Vec<u32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&pid| pid != leader)
        .filter(|pid| {
            fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                let fields: Vec<&str> = stat
                    .rsplit_once(')')
                    .map_or(Vec::new(), |(_, rest)| rest.split_whitespace().collect());
                fields.get(2) == Some(&leader.to_string().as_str())
            })
        })
        .collect()
}

/// The driver runs the `fork` case to its hold, writes the member's id to `member` in its start
/// directory, waits within [`LIMIT`] for `pinned` there, and then raises SIGKILL, so it ends with
/// the member stopped, bypassing `Reaped::drop`. Where `pinned` is missing at the limit, the driver
/// panics, and `Reaped::drop` ends the group.
#[test]
fn driver_of_an_abrupt_end() {
    let Some(directory) = started_again(DRIVER) else {
        return;
    };
    let place = Place::new("run-driver");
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
    let mut reaped = crate::restart::exempt(|| started(&mut lane, &place, &run, "60", &mut entry));
    if let Err(error) = lane.end(&mut reaped.0, &mut entry) {
        panic!("the ending step holds the group: {error}");
    }
    let [member] = members_of(reaped.0.pid())[..] else {
        panic!("one member stands beside the leader");
    };
    fs::copy(run.directory.join("watch/ran"), directory.join("watch")).expect("the watch is named");
    let death = fs::read_to_string(run.directory.join("death"));
    assert_eq!(
        death.expect("the role records its parent-death signal"),
        "0",
        "the driver starts its role under crate::restart::exempt, so no fork handler requests \
         SIGKILL for it"
    );
    let naming = directory.join("member.new");
    fs::write(&naming, member.to_string()).expect("the member is named");
    fs::rename(&naming, directory.join("member")).expect("the name is published");
    let begun = Instant::now();
    while !directory.join("pinned").exists() && begun.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(
        directory.join("pinned").exists(),
        "the outer case pinned the member"
    );
    // SAFETY: `raise` takes a signal number and reads no memory of the caller; SIGKILL ends the
    // driver immediately, bypassing the `killpg` call in `Reaped::drop`.
    unsafe { libc::raise(libc::SIGKILL) };
}

#[test]
fn a_held_member_ends_when_its_test_process_dies_abruptly() {
    use std::os::unix::process::ExitStatusExt;
    let scratch = crate::paths::tests::Scratch::new("run-abrupt");
    let token = Token::new(DRIVER);
    let mut driver =
        std::process::Command::new(std::env::current_exe().expect("the test executable is named"))
            .args(["--exact", DRIVER_CASE, "--test-threads=1"])
            .env(DRIVER, token.place())
            .env("TMPDIR", &scratch.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the driver starts");
    let named = token.place().join("member");
    let begun = Instant::now();
    while !named.exists() && begun.elapsed() < LIMIT {
        if let Ok(Some(status)) = driver.try_wait() {
            panic!("the driver ended ahead of its hold: {status}");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let member: u32 = fs::read_to_string(&named)
        .expect("the driver names the member")
        .parse()
        .expect("a pid");
    let pinned = pidfd_open(member);
    let command = fs::read(format!("/proc/{member}/cmdline")).expect("the member's command reads");
    assert_eq!(command, b"/usr/bin/sleep\x00120\x00");
    assert_eq!(
        state(member),
        "T",
        "the member stands stopped under the hold"
    );
    let watch: u32 = fs::read_to_string(token.place().join("watch"))
        .expect("the driver names the watch")
        .parse()
        .expect("a pid");
    let watching = pidfd_open(watch);
    let role = fs::read(format!("/proc/{watch}/cmdline")).expect("the watch's command reads");
    assert!(
        role.windows(CASE.len()).any(|part| part == CASE.as_bytes()),
        "the watch runs the role: {}",
        String::from_utf8_lossy(&role)
    );
    assert_eq!(
        ends_within(&watching, 0),
        0,
        "the watch runs on behind the exit of the role that started it"
    );
    fs::write(token.place().join("pinned"), "").expect("the driver is told");
    let begun = Instant::now();
    let status = loop {
        match driver.try_wait().expect("the driver's state reads") {
            Some(status) => break status,
            None if begun.elapsed() < LIMIT => thread::sleep(Duration::from_millis(5)),
            None => panic!("the driver ends"),
        }
    };
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    let ended = ends_within(&pinned, 10_000) == 1;
    if !ended {
        pidfd_send_signal(pinned.as_fd(), libc::SIGKILL);
    }
    assert!(ended, "the watch ended the stopped member");
}

/// Each arm calls [`Lane::supervise`] with either the path to `case` or its name along a `PATH`
/// of its directory alone. The text writes its own `/proc` record to `marker` beside its file and
/// one line to each standard stream. With no interpreter line the start is [`Error::Unstarted`]
/// with the kernel's refusal, the sentinel is gone, both output files are empty and no marker
/// stands; behind `#!/bin/sh` the same text runs as the leader of its session and group, writes
/// the two files and leaves its group's marker.
#[test]
fn a_case_without_an_interpreter_line_is_unstarted_and_no_shell_runs_it() {
    let body = "read -r record < /proc/self/stat\necho \"$record\" > \"${0%/*}/marker\"\necho out\n\
                echo err >&2\n";
    for (interpreter, named) in [(false, true), (false, false), (true, true), (true, false)] {
        let arm = format!("interpreter line {interpreter}, named by a path {named}");
        let place = Place::new("run-unrunnable-text");
        let bin = place.scratch.0.join("bin");
        fs::create_dir(&bin).expect("the directory is made");
        let line = if interpreter { "#!/bin/sh\n" } else { "" };
        crate::fixtures::tests::script(&bin.join("case"), &format!("{line}{body}"));
        let program = if named {
            bin.join("case").into_os_string()
        } else {
            OsString::from("case")
        };
        let argv = [program];
        let environ: Environ = vec![("PATH".into(), bin.clone().into_os_string())];
        let start = Start {
            argv: &argv,
            environ: &environ,
            cwd: Some(&place.scratch.0),
            stdout: place.stdout(),
            stderr: place.stderr(),
        };
        let interrupt = Interrupt::new();
        let mut lane = live(
            &place,
            &place.observer,
            role("owner", "{}"),
            &interrupt,
            System,
        );
        let mut entry = entry();
        let outcome = lane
            .supervise(&case("60"), &mut entry, &start)
            .map(|supervised| {
                let mut reaped = Reaped::new(supervised);
                let exited = ended(&reaped, Held::Ended(0));
                let finished = lane.end(&mut reaped.0, &mut entry);
                assert!(
                    finished.is_ok(),
                    "{arm}: the ending step reaps: {finished:?}"
                );
                (reaped.0.pid().to_string(), exited)
            });
        let written = |file: &Path| fs::read_to_string(file).expect("the output is read");
        let marker = bin.join("marker");
        let stands = marker.try_exists().expect("the marker's entry reads");
        assert_eq!(stands, interpreter, "{arm}");
        let streams = (written(place.stdout()), written(place.stderr()));
        match outcome {
            Ok((leader, exited)) => {
                assert!(interpreter, "{arm}: the start returned a case");
                let ran = Ended::Exited {
                    status: 0,
                    descendants: false,
                };
                assert_eq!(exited, ran, "{arm}");
                let record = written(&marker);
                let pid = record.split_whitespace().next().expect("the record's id");
                let fields: Vec<&str> = record
                    .rsplit_once(')')
                    .expect("the record names its command")
                    .1
                    .split_whitespace()
                    .collect();
                assert_eq!(
                    [pid, fields[2], fields[3]],
                    [leader.as_str(); 3],
                    "{arm}: the program is the case and leads its group and session"
                );
                assert_eq!(streams, ("out\n".to_owned(), "err\n".to_owned()), "{arm}");
                assert_eq!(place.markers(), [format!("{leader}.json")], "{arm}");
            }
            Err(error) => {
                assert!(!interpreter, "{arm}: the start fails: {error}");
                assert_eq!(
                    error.to_string(),
                    "the case cannot be started: Exec format error (os error 8)",
                    "{arm}"
                );
                match error {
                    Error::Unstarted(error) => {
                        assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC), "{arm}");
                    }
                    other => panic!("{arm}: the spawn fails, not {other:?}"),
                }
                assert_eq!(streams, (String::new(), String::new()), "{arm}");
                assert_eq!(place.markers(), Vec::<String>::new(), "{arm}");
            }
        }
    }
}

/// The read at the kill point stops at the lane's budget of a transcript. With standard output a
/// hole of one byte past the budget and no notice on standard error, the kill is withheld by the
/// sentence of an output that cannot be read: the lane has read no part of that stream, so it
/// knows nothing of a notice in it. A read with no bound takes the hole as text with no notice
/// and lets the kill go out. Both streams within the budget and with no notice withhold nothing.
/// The case holds each stream's file open, as the lane holds the files it made.
#[test]
fn a_transcript_past_the_budget_withholds_the_kill_as_an_output_that_cannot_be_read() {
    let place = Place::new("run-kill-budget");
    let environ = Environ::new();
    let start = Start {
        argv: &[],
        environ: &environ,
        cwd: None,
        stdout: place.stdout(),
        stderr: place.stderr(),
    };
    fs::write(place.stdout(), "READY\n").expect("the stream is written");
    fs::write(place.stderr(), "a line\n").expect("the stream is written");
    let made = [place.stdout(), place.stderr()].map(|stream| {
        let opened = File::open(stream);
        opened.expect("the stream's file opens")
    });
    assert_eq!(
        super::withheld([start.stdout, start.stderr], Some(&made)),
        None
    );
    let past = u64::try_from(crate::hardware_host::TRANSCRIPT_BYTES).expect("the budget fits") + 1;
    let hole = fs::File::options().write(true).open(place.stdout());
    crate::hit_gate::test_support::sparse(&hole.expect("the stream opens"), past);
    let unread = "kill withheld: the case's output cannot be read";
    assert_eq!(
        super::withheld([start.stdout, start.stderr], Some(&made)),
        Some(unread)
    );
}
