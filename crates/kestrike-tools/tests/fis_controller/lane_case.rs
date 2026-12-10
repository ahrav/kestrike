//! The real start of the lane's case over a stand-in named by its whole path: `/bin/sh`, started
//! through `env` with SIGTERM at its default and unblocked, with a script the case writes, which
//! records its words, the five variables, its `PATH` and the paths of its open
//! descriptors, writes to both streams, which go to the start's log, and waits for a signal for
//! [`TURNS`] sleeps of 0.02 s, four times [`LIMIT`] at the least; a case that fails kills and reaps
//! its stand-in as it drops what it started. The
//! shell reads the script, so no start waits on another thread's child that still holds the script
//! open for writing.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::ops::{Deref, DerefMut};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Case, Failure, LaneCase, LaneStart, Launch};
use kestrike_tools::hardware_host::{Reservation, reserve_host};
use kestrike_tools::host_stop::{Delivered, Record};

use crate::fis_support::process::LIMIT;
use crate::fis_support::starts::{Gives, added, bases, unlaunchable};
use crate::fis_support::window::{
    ignores, nocldwait, passed, role, window, window_with_input, window_with_paths,
};
use crate::fis_support::{Scratch, absent};

const VARIABLES: [&str; 5] = [
    "KESTRIKE_FIS_TIMEOUT_US",
    "KESTRIKE_FIS_STARTED",
    "KESTRIKE_FIS_ENDED",
    "KESTRIKE_FIS_ABANDONED",
    "KESTRIKE_FIS_DEADLINE_SECONDS",
];

/// The `PATH` of the base a stand-in starts under, which names a directory no runner's `PATH`
/// holds.
const BASE_PATH: &str = "/usr/bin:/bin:/kestrike-lane-case-base";

/// The sleeps of 0.02 s a stand-in makes before it ends by itself: four times [`LIMIT`], so a
/// stand-in that stood outlives the waits of [`LIMIT`] a case makes for two later stand-ins, and one
/// whose case died still ends.
const TURNS: u64 = 4 * LIMIT.as_secs() * 50;

/// The stand-in, with `TURNS` for [`TURNS`]: `$1` is its state directory and `$2` is `stays` for a
/// stand-in that ignores SIGTERM, else the code it exits with at SIGTERM.
const STAND_IN: &str = r#"#!/bin/sh
state="$1"
printf '%s\n' "$@" > "$state/words"
for name in KESTRIKE_FIS_TIMEOUT_US KESTRIKE_FIS_STARTED KESTRIKE_FIS_ENDED KESTRIKE_FIS_ABANDONED KESTRIKE_FIS_DEADLINE_SECONDS; do
    eval "printf '%s=%s\n' \"\$name\" \"\${$name}\""
done > "$state/variables"
printf '%s\n' "$PATH" > "$state/path"
for fd in /proc/$$/fd/*; do /usr/bin/readlink "$fd"; done > "$state/descriptors"
read -r stat < /proc/$$/stat
printf '%s\n' "$stat" > "$state/stat"
if [ "$2" = stays ]; then
    trap '' TERM
else
    trap '/usr/bin/touch "$state/terminated"; exit '"$2" TERM
fi
echo "to standard output"
echo "to standard error" >&2
/usr/bin/touch "$state/standing"
turns=0
while [ "$turns" -lt TURNS ]; do /bin/sleep 0.02; turns=$((turns + 1)); done
"#;

/// `script` with each `TURNS` written as the number [`TURNS`].
fn timed(script: &str) -> String {
    script.replace("TURNS", &TURNS.to_string())
}

fn stand_in(scratch: &Scratch) -> PathBuf {
    let path = scratch.path().join("lane");
    crate::stand_in::executable_private(&path, &timed(STAND_IN));
    path
}

/// Waits up to [`LIMIT`] for `path` to stand while `case` runs.
///
/// # Panics
///
/// Where `case` has ended and `path` does not stand: the stand-in makes `path` before its sleeps, so
/// no later turn would find it.
fn stands(path: &Path, case: &mut LaneCase) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < LIMIT {
        if path.exists() {
            return true;
        }
        if let Some(code) = case.ended().expect("the look reads") {
            assert!(
                path.exists(),
                "the case ended with {code} before {} stood",
                path.display()
            );
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

/// A case that drop kills and reaps, so a case that fails leaves no child behind. The kill signals a
/// case the handle still holds unreaped, and one that has ended keeps its code.
#[derive(Debug)]
struct Held(LaneCase);

impl Drop for Held {
    fn drop(&mut self) {
        let delivered = Delivered::new();
        let _ = self.0.kill(&mut Record::new(&delivered));
    }
}

impl Deref for Held {
    type Target = LaneCase;

    fn deref(&self) -> &LaneCase {
        &self.0
    }
}

impl DerefMut for Held {
    fn deref_mut(&mut self) -> &mut LaneCase {
        &mut self.0
    }
}

/// A stand-in that stands. The case is the first field, so drop ends it before the scratch
/// directory goes.
struct Started {
    case: Held,
    state: PathBuf,
    log: PathBuf,
    _scratch: Scratch,
}

fn started(
    label: &str,
    mode: &str,
    reservation: Option<&Reservation>,
    scratch: Scratch,
) -> Started {
    let program = stand_in(&scratch);
    let (case, state, log) = begin(label, mode, reservation, &scratch, &program);
    let mut started = Started {
        case: Held(case.expect("the case starts")),
        state,
        log,
        _scratch: scratch,
    };
    assert!(
        stands(&started.state.join("standing"), &mut started.case),
        "the stand-in stands"
    );
    started
}

/// Starts the stand-in in `mode` under `scratch`: the start's result, the stand-in's state directory
/// and the start's log. The launch's words start the stand-in's shell through `env`, which sets
/// SIGTERM to its default and unblocks it and then becomes the shell, so the stand-in's trap runs
/// whatever the test process's own disposition and mask of SIGTERM are. The launch's base holds
/// [`BASE_PATH`] alone.
fn begin(
    label: &str,
    mode: &str,
    reservation: Option<&Reservation>,
    scratch: &Scratch,
    program: &Path,
) -> (std::io::Result<LaneCase>, PathBuf, PathBuf) {
    let state = scratch.path().join("state");
    fs::create_dir(&state).expect("the state directory is made");
    let log = scratch.path().join("case.log");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&log)
        .expect("the log opens");
    let words: Vec<OsString> = [
        "/usr/bin/env".as_ref(),
        "--default-signal=TERM".as_ref(),
        "/bin/sh".as_ref(),
        program.as_os_str(),
        state.as_os_str(),
        mode.as_ref(),
        label.as_ref(),
    ]
    .iter()
    .map(|word| word.to_os_string())
    .collect();
    let environment: Vec<(OsString, OsString)> = VARIABLES
        .iter()
        .enumerate()
        .map(|(at, name)| (OsString::from(name), OsString::from(format!("value {at}"))))
        .collect();
    let base = vec![(OsString::from("PATH"), OsString::from(BASE_PATH))];
    let launch = Launch {
        words: &words,
        base: &base,
        environment: &environment,
        log: &file,
        reservation,
    };
    let case = LaneStart.start(&launch);
    drop(file);
    (case, state, log)
}

/// The process group and the session of a `/proc/<pid>/stat` line: the third and the fourth field
/// behind the command's closing parenthesis.
fn group_and_session(stat: &str) -> (String, String) {
    let behind = &stat[stat.rfind(')').expect("the line names its command") + 1..];
    let mut fields = behind.split_whitespace().skip(2);
    let mut next = || fields.next().expect("the line holds the field").to_owned();
    (next(), next())
}

/// The case starts with the launch's words, its five variables added to the environment and both
/// streams in the log; SIGTERM reaches it, and the wait reads its exit code.
#[test]
fn the_real_case_starts_with_its_words_variables_and_log_and_ends_at_sigterm() {
    let scratch = Scratch::new("lane-case");
    let mut run = started("e1", "4", None, scratch);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    assert_eq!(
        run.case.ended().expect("the look reads"),
        None,
        "the case runs"
    );
    let stat = fs::read_to_string(run.state.join("stat")).expect("the stat reads");
    let own = fs::read_to_string("/proc/self/stat").expect("the test's own stat reads");
    assert_eq!(
        group_and_session(&stat),
        group_and_session(&own),
        "the case gets no process group and no session of its own"
    );
    let words = fs::read_to_string(run.state.join("words")).expect("the words read");
    assert_eq!(words, format!("{}\n4\ne1\n", run.state.display()));
    let variables = fs::read_to_string(run.state.join("variables")).expect("the variables read");
    let expected: String = VARIABLES
        .iter()
        .enumerate()
        .map(|(at, name)| format!("{name}=value {at}\n"))
        .collect();
    assert_eq!(variables, expected);
    let path = fs::read_to_string(run.state.join("path")).expect("the path reads");
    assert_eq!(
        path,
        format!("{BASE_PATH}\n"),
        "the case takes the launch's base beside the five variables"
    );
    run.case.terminate().expect("SIGTERM is sent");
    let code = run.case.wait(&mut record, LIMIT).expect("the wait reads");
    assert_eq!(code, Some(4), "the stand-in's TERM handler ended it");
    assert!(run.state.join("terminated").exists());
    assert_eq!(run.case.ended().expect("the look reads"), Some(4));
    run.case
        .terminate()
        .expect("a reaped case gets no signal and no error");
    let log = fs::read_to_string(&run.log).expect("the log reads");
    assert_eq!(log, "to standard output\nto standard error\n");
}

/// A case that ignores SIGTERM outlives a bounded wait, which returns none, and SIGKILL ends it with
/// the code -9.
#[test]
fn the_real_case_outlives_a_bounded_wait_and_ends_at_sigkill() {
    let scratch = Scratch::new("lane-kill");
    let mut run = started("e1", "stays", None, scratch);
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    run.case.terminate().expect("SIGTERM is sent");
    let begun = Instant::now();
    let code = run
        .case
        .wait(&mut record, Duration::from_millis(300))
        .expect("the wait reads");
    assert_eq!(code, None, "the bound passed with the case standing");
    assert!(
        begun.elapsed() >= Duration::from_millis(300),
        "the wait returned none only once its bound had passed: {:?}",
        begun.elapsed()
    );
    assert_eq!(
        run.case.kill(&mut record).expect("SIGKILL ends the case"),
        -9
    );
    assert_eq!(run.case.ended().expect("the look reads"), Some(-9));
}

/// The case started with the reservation holds the reservation's lock file open; the same start
/// without one holds no such descriptor.
#[test]
fn the_real_case_holds_the_reservation_only_where_the_start_passes_it() {
    for reserved in [true, false] {
        let scratch = Scratch::new("lane-reserve");
        let custody = scratch.path().join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let reservation = reserve_host(&custody)
            .expect("the reservation opens")
            .expect("the host is free");
        let mut run = started("e1", "4", reserved.then_some(&reservation), scratch);
        let descriptors = fs::read_to_string(run.state.join("descriptors")).expect("reads");
        let lock = custody.join("fis.lock").display().to_string();
        assert_eq!(
            descriptors.lines().any(|line| line == lock),
            reserved,
            "the case holds the lock exactly where the start passes it: {descriptors}"
        );
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        run.case.terminate().expect("SIGTERM is sent");
        assert_eq!(
            run.case.wait(&mut record, LIMIT).expect("the wait reads"),
            Some(4)
        );
        drop(run);
        drop(reservation);
    }
}

/// The real case keeps the contract of a phase's case: one that ignores SIGTERM outlives a bounded
/// wait and ends at SIGKILL with `-9`, one set to exit 7 at SIGTERM does so, and one that ended with
/// 3 keeps its code through a kill, with the record read ahead of an ended case's code.
#[test]
fn the_real_case_keeps_the_case_contract() {
    let mut case = started("e1", "stays", None, Scratch::new("lane-contract"));
    let mut closing = started("e1", "7", None, Scratch::new("lane-contract"));
    let mut ended = started("e1", "3", None, Scratch::new("lane-contract"));
    super::fakes::case_contract(
        &mut *case.case,
        &mut *closing.case,
        &mut *ended.case,
        |ended| {
            ended.terminate().expect("SIGTERM is sent");
        },
        LIMIT,
    );
}

/// `launched` uses the reservation when supplied and writes the log in `scratch`.
fn launched(
    base: Environ,
    words: &[OsString],
    added: &[(OsString, OsString)],
    reservation: Option<&Reservation>,
    scratch: &Scratch,
    log: &str,
) -> std::io::Result<LaneCase> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(scratch.path().join(log))
        .expect("the log opens");
    let launch = Launch {
        words,
        base: &base,
        environment: added,
        log: &file,
        reservation,
    };
    LaneStart.start(&launch)
}

/// The start of [`launched`], with the case held from the start's return on.
fn start_under(
    base: Environ,
    words: &[OsString],
    added: &[(OsString, OsString)],
    reservation: Option<&Reservation>,
    scratch: &Scratch,
    log: &str,
) -> std::io::Result<Held> {
    launched(base, words, added, reservation, scratch, log).map(Held)
}

/// Starts `words` under the test process's environment, as [`launched`] does. The case comes bare:
/// a caller whose case the kernel may reap sends it no signal at drop.
fn start_of(
    words: &[OsString],
    reservation: Option<&Reservation>,
    scratch: &Scratch,
    log: &str,
) -> std::io::Result<LaneCase> {
    launched(
        std::env::vars_os().collect(),
        words,
        &[],
        reservation,
        scratch,
        log,
    )
}

/// A program file with no interpreter line fails its start with `ENOEXEC` and nothing runs: with
/// and without the reservation, named by its path and as a bare name found on the environment's
/// `PATH`. The same file behind an interpreter line starts in every arm. Under glibc, the standard
/// library's own start of the file behind a hook that does nothing runs its body under `/bin/sh`.
#[test]
fn a_program_with_no_interpreter_line_fails_its_start_with_enoexec() {
    use std::os::unix::process::CommandExt;
    for (interpreter, reserved, bare) in [
        (true, true, false),
        (true, false, false),
        (false, true, false),
        (false, false, false),
        (true, true, true),
        (true, false, true),
        (false, false, true),
        (false, true, true),
    ] {
        let scratch = Scratch::new("lane-enoexec");
        let custody = scratch.path().join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let reservation = reserve_host(&custody)
            .expect("the reservation opens")
            .expect("the host is free");
        let body = "/usr/bin/touch \"$1/ran\"\n";
        let text = if interpreter {
            format!("#!/bin/sh\n{body}")
        } else {
            body.to_owned()
        };
        let program = scratch.path().join("program");
        crate::restart::executable(&program, &text);
        let first = if bare {
            OsString::from("program")
        } else {
            program.into_os_string()
        };
        let words = [first, scratch.path().as_os_str().to_os_string()];
        let base: Environ = vec![(
            OsString::from("PATH"),
            scratch.path().as_os_str().to_os_string(),
        )];
        let case = start_under(
            base,
            &words,
            &[],
            reserved.then_some(&reservation),
            &scratch,
            "log",
        );
        let ran = scratch.path().join("ran");
        let arm = format!("interpreter line {interpreter}, reserved {reserved}, bare {bare}");
        let delivered = Delivered::new();
        if interpreter {
            let mut case = case.unwrap_or_else(|error| panic!("{arm}: {error}"));
            let code = case.wait(&mut Record::new(&delivered), LIMIT);
            assert_eq!(code.expect("the wait reads"), Some(0), "{arm}");
            assert!(ran.exists(), "{arm}: the program's body ran");
            continue;
        }
        let error = match case {
            Err(error) => error,
            Ok(case) => {
                drop(case);
                panic!("{arm}: the start returned a case");
            }
        };
        assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC), "{arm}");
        assert!(absent(&ran), "{arm}: nothing ran");
        if cfg!(not(target_env = "gnu")) {
            continue;
        }
        let mut library = Command::new(&words[0]);
        library
            .arg(&words[1])
            .env_clear()
            .env("PATH", scratch.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: the hook calls nothing.
        unsafe {
            library.pre_exec(|| Ok(()));
        }
        let mut shell = library.spawn().expect("the library's start runs a shell");
        let limit = Instant::now() + LIMIT;
        let status = loop {
            match shell.try_wait().expect("the shell's status reads") {
                Some(status) => break status,
                None if Instant::now() < limit => thread::sleep(Duration::from_millis(5)),
                None => {
                    shell.kill().expect("the shell is killed");
                    shell.wait().expect("the shell is reaped");
                    panic!("{arm}: the shell outlived {LIMIT:?}");
                }
            }
        };
        assert!(status.success(), "{arm}: {status}");
        assert!(ran.exists(), "{arm}: a shell ran the program's body");
    }
}

/// Whether this process has no child, running or unreaped: a wait for any child fails with `ECHILD`.
fn childless() -> bool {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to a
    // local that lives across the call; `WNOHANG` returns at once, and `WNOWAIT` leaves each child
    // waitable.
    let waited = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_ALL,
            0,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    waited == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
}

/// Under SIGCHLD ignored, or set with `SA_NOCLDWAIT`, the start is refused with and without the
/// reservation and no stand-in runs: the window holds no child, and the stand-in, which writes its
/// words first and then waits for a signal, wrote none. Under the default disposition the same starts
/// run the stand-in. Each arm is a window of its own, so the test executable's other cases keep
/// their SIGCHLD.
#[test]
fn a_start_under_an_auto_reaping_sigchld_is_refused_and_starts_no_case() {
    const PROGRAM: &str = "KESTRIKE_FIS_CHLD_LANE";
    let name = "fis_controller::lane_case::a_start_under_an_auto_reaping_sigchld_is_refused_and_starts_no_case";
    let Some(role) = role() else {
        let scratch = Scratch::new("lane-chld-program");
        let program = stand_in(&scratch);
        for (role, option) in [
            ("ignored", "--ignore-signal=CHLD"),
            ("nocldwait", "--default-signal=CHLD"),
            ("default", "--default-signal=CHLD"),
        ] {
            let output =
                window_with_paths(name, role, &[option], &[(PROGRAM, program.as_os_str())]);
            passed(role, &output);
        }
        return;
    };
    let program = PathBuf::from(std::env::var_os(PROGRAM).expect("the parent installed the lane"));
    if role == "nocldwait" {
        nocldwait();
    }
    assert_eq!(
        ignores(libc::SIGCHLD),
        role == "ignored",
        "the window starts with SIGCHLD as its role names"
    );
    for reserved in [false, true] {
        let scratch = Scratch::new("lane-chld");
        let custody = scratch.path().join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let reservation = reserve_host(&custody)
            .expect("the reservation opens")
            .expect("the host is free");
        let (case, state, _) = begin(
            "e1",
            "4",
            reserved.then_some(&reservation),
            &scratch,
            &program,
        );
        if role == "default" {
            let mut case = Held(case.expect("the case starts"));
            assert!(stands(&state.join("standing"), &mut case));
            assert!(!childless(), "reserved {reserved}: the stand-in runs");
            assert_eq!(
                case.ended().expect("the look reads"),
                None,
                "reserved {reserved}: the case is held unreaped"
            );
            continue;
        }
        let error = case.expect_err("the start is refused");
        assert!(error.to_string().contains("SIGCHLD"), "{error}");
        assert!(childless(), "reserved {reserved}: no child was started");
        assert!(
            absent(&state.join("words")),
            "reserved {reserved}: no stand-in ran: it writes its words first"
        );
    }
}

/// A shell program, with `TURNS` for [`TURNS`], that writes its process id to `$1/id`, then waits
/// that many sleeps of 0.02 s for `$1/go` to stand and exits 0.
const GATED: &str = r#"printf '%s\n' "$$" > "$1/id"
turns=0
while [ ! -e "$1/go" ] && [ "$turns" -lt TURNS ]; do /bin/sleep 0.02; turns=$((turns + 1)); done
"#;

/// A case the kernel reaped, because SIGCHLD came to carry `SA_NOCLDWAIT` behind its start, is lost
/// at the look that fails with `ECHILD`: each later look returns `ECHILD`, SIGTERM is not sent,
/// though the id names no process and a signal to it would fail, and a kill returns `ECHILD` with no
/// wait. The case is sent no signal while it may be reaped: it ends by itself once the case makes its
/// gate file, and the looks run until the first fails.
#[test]
fn a_case_the_kernel_reaped_is_lost_and_gets_no_signal() {
    let name = "fis_controller::lane_case::a_case_the_kernel_reaped_is_lost_and_gets_no_signal";
    let Some(role) = role() else {
        passed(
            "lost",
            &window(name, "lost", &["--default-signal=CHLD"], &[]),
        );
        return;
    };
    assert_eq!(role, "lost", "the window's one role");
    let scratch = Scratch::new("lane-lost");
    let words: Vec<OsString> = [
        OsString::from("/bin/sh"),
        OsString::from("-c"),
        OsString::from(timed(GATED)),
        OsString::from("sh"),
        scratch.path().as_os_str().to_os_string(),
    ]
    .into();
    let mut case = start_of(&words, None, &scratch, "log").expect("the case starts");
    let id_file = scratch.path().join("id");
    let begun = Instant::now();
    let id: libc::pid_t = loop {
        let written = match crate::process_support::marker(&id_file) {
            Ok(written) => written,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("{}: {error}", id_file.display()),
        };
        if let Some(digits) = written.strip_suffix(b"\n") {
            let canonical =
                !digits.is_empty() && digits[0] != b'0' && digits.iter().all(u8::is_ascii_digit);
            assert!(canonical, "the case wrote no process ID: {written:?}");
            let digits = std::str::from_utf8(digits).expect("digits are UTF-8");
            break digits.parse().expect("the process ID fits");
        }
        assert!(
            begun.elapsed() < LIMIT,
            "the case writes its id: {written:?}"
        );
        let ended = case.ended().expect("the look reads");
        assert_eq!(ended, None, "the case ended before it wrote its id");
        thread::sleep(Duration::from_millis(10));
    };
    // SAFETY: `pidfd_open` takes the PID and flags by value.
    let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, id, 0) };
    assert!(
        opened >= 0,
        "a descriptor names the case's process: {}",
        std::io::Error::last_os_error()
    );
    let process = libc::c_int::try_from(opened).expect("a descriptor is a C int");
    assert_eq!(case.ended().expect("the look reads"), None, "the case runs");
    nocldwait();
    fs::write(scratch.path().join("go"), "").expect("the gate opens");
    let begun = Instant::now();
    let error = loop {
        match case.ended() {
            Ok(None) => {
                assert!(begun.elapsed() < LIMIT, "the kernel reaps the case");
                thread::sleep(Duration::from_millis(10));
            }
            Ok(Some(code)) => panic!("the case was reaped by the look with {code}"),
            Err(error) => break error,
        }
    };
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
    let again = case.ended().expect_err("the look finds no child");
    assert_eq!(again.raw_os_error(), Some(libc::ECHILD));
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal 0 and the flags by value, and a
    // null `siginfo_t` pointer that selects kernel-generated signal information.
    let probe = || unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            process,
            0,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    let begun = Instant::now();
    while probe() == 0 {
        assert!(
            begun.elapsed() < LIMIT,
            "the kernel releases the case's process"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH),
        "the case's process is gone, so a signal to it would fail"
    );
    // SAFETY: `process` is a descriptor this case opened and closes once.
    unsafe { libc::close(process) };
    case.terminate()
        .expect("no signal is sent to a lost case, so none fails");
    let delivered = Delivered::new();
    let begun = Instant::now();
    let Err(Failure::System(error)) = case.kill(&mut Record::new(&delivered)) else {
        panic!("a kill of a lost case returns the look's error");
    };
    assert_eq!(error.errno(), Some(libc::ECHILD));
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "the kill does not wait"
    );
}

/// The case runs under the environment the start holds and nothing of the process's own: a
/// `KESTRIKE_MAPPINGS` that differs from the test process's reaches it, a name held twice gives its
/// first entry, the launch's variable is added and takes the place of the base's entry of the same
/// name, and a variable of the test process alone is absent, with the reservation and without. A
/// held name with `=` behind its first byte refuses the start, and the case's report is not written.
#[test]
fn the_real_case_runs_under_the_start_s_environment_alone() {
    let name = "fis_controller::lane_case::the_real_case_runs_under_the_start_s_environment_alone";
    if role().is_none() {
        passed(
            "own",
            &window(name, "own", &[], &[("KESTRIKE_FIS_OWN", "own")]),
        );
        return;
    }
    for (held_bad, reserved) in [(false, false), (false, true), (true, false), (true, true)] {
        let scratch = Scratch::new("lane-environment");
        let custody = scratch.path().join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let reservation = reserve_host(&custody)
            .expect("the reservation opens")
            .expect("the host is free");
        let out = scratch.path().join("seen");
        let script = "printf '%s|%s|%s|%s\\n' \"$KESTRIKE_MAPPINGS\" \"$TWICE\" \"$KESTRIKE_FIS_STARTED\" \"${KESTRIKE_FIS_OWN-unset}\" > \"$1\"\n";
        assert_eq!(
            std::env::var_os("KESTRIKE_FIS_OWN"),
            Some(OsString::from("own")),
            "the test process holds a variable the base lacks"
        );
        let words: Vec<OsString> = [
            OsString::from("/bin/sh"),
            OsString::from("-c"),
            OsString::from(script),
            OsString::from("sh"),
            out.as_os_str().to_os_string(),
        ]
        .into();
        let mut base: Environ = [
            ("PATH", "/usr/bin:/bin"),
            ("KESTRIKE_MAPPINGS", "/the/base/mappings"),
            ("TWICE", "first"),
            ("TWICE", "second"),
            ("KESTRIKE_FIS_STARTED", "sta\0le"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .into();
        if held_bad {
            base.push((OsString::from("BAD=KEY"), OsString::from("v")));
        }
        let added = [(
            OsString::from("KESTRIKE_FIS_STARTED"),
            OsString::from("mark"),
        )];
        let case = start_under(
            base,
            &words,
            &added,
            reserved.then_some(&reservation),
            &scratch,
            "case.log",
        );
        if held_bad {
            let error = case.expect_err("the start is refused");
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
            assert!(absent(&out), "no case ran");
            continue;
        }
        let mut case = case.expect("the case starts");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let code = case.wait(&mut record, LIMIT).expect("the wait reads");
        assert_eq!(code, Some(0), "reserved {reserved}");
        assert_eq!(
            fs::read_to_string(&out).expect("the case reports"),
            "/the/base/mappings|first|mark|unset\n",
            "reserved {reserved}"
        );
    }
}

fn real_start_gives(
    label: &str,
    base: Vec<(OsString, OsString)>,
    words: &[OsString],
    added: &[(OsString, OsString)],
    scratch: &Scratch,
    marker: &std::path::Path,
) -> Gives {
    let mut held = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    held.extend(base);
    match start_under(held, words, added, None, scratch, "log") {
        Ok(mut case) => {
            let delivered = Delivered::new();
            let code = case
                .wait(&mut Record::new(&delivered), LIMIT)
                .expect("the wait reads");
            assert_eq!(code, Some(0), "{label}");
            assert!(marker.exists(), "{label}: the program ran");
            Gives::Starts
        }
        Err(error) => {
            assert!(absent(marker), "{label}: nothing ran");
            match error.raw_os_error() {
                Some(errno) => Gives::Errno(errno),
                None => Gives::Kind(error.kind()),
            }
        }
    }
}

#[test]
fn the_real_start_refuses_the_launches_the_fake_start_refuses() {
    for (label, words, environment, gives) in unlaunchable(&[
        OsString::from("/bin/sh"),
        OsString::from("-c"),
        OsString::from("/usr/bin/touch \"$0\""),
    ]) {
        let scratch = Scratch::new("lane-unlaunchable");
        let marker = scratch.path().join("ran");
        let mut words = words;
        if words.len() == 3 {
            words.push(marker.as_os_str().to_os_string());
        } else if words.len() == 4 {
            words.insert(3, marker.as_os_str().to_os_string());
        }
        let got = real_start_gives(label, Vec::new(), &words, &environment, &scratch, &marker);
        assert_eq!(got, gives, "{label}");
    }
}

#[test]
fn the_real_start_refuses_the_bases_the_fake_start_refuses() {
    for (label, base, starts) in bases() {
        let scratch = Scratch::new("lane-bases");
        let marker = scratch.path().join("ran");
        let words = [
            OsString::from("/bin/sh"),
            OsString::from("-c"),
            OsString::from("/usr/bin/touch \"$0\""),
            marker.as_os_str().to_os_string(),
        ];
        let got = real_start_gives(label, base, &words, &added(), &scratch, &marker);
        let gives = if starts {
            Gives::Starts
        } else {
            Gives::Kind(std::io::ErrorKind::InvalidInput)
        };
        assert_eq!(got, gives, "{label}");
    }
}

#[test]
fn the_real_case_inherits_the_controller_s_standard_input() {
    let name = "fis_controller::lane_case::the_real_case_inherits_the_controller_s_standard_input";
    let Some(role) = role() else {
        let scratch = Scratch::new("lane-stdin");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(scratch.path().join("input"))
            .expect("the input is made");
        let output = window_with_input(name, "stdin", &[], &[], std::process::Stdio::from(file));
        passed("stdin", &output);
        return;
    };
    assert_eq!(role, "stdin", "the window's one role");
    let inherited = std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .expect("the window's standard input is duplicated");
    let mut inherited = fs::File::from(inherited);
    inherited
        .write_all(b"one\ntwo\n")
        .expect("the window writes its standard input's file");
    for reserved in [false, true] {
        let scratch = Scratch::new("lane-stdin");
        let custody = scratch.path().join("custody");
        fs::create_dir(&custody).expect("the custody directory is made");
        let reservation = reserve_host(&custody)
            .expect("the reservation opens")
            .expect("the host is free");
        inherited
            .seek(SeekFrom::Start(4))
            .expect("the shared offset stands behind the first line");
        let line = scratch.path().join("line");
        let words: Vec<OsString> = [
            OsString::from("/bin/sh"),
            OsString::from("-c"),
            OsString::from("IFS= read -r line; printf '%s\\n' \"$line\" > \"$1\"\n"),
            OsString::from("sh"),
            line.as_os_str().to_os_string(),
        ]
        .into();
        let mut case = Held(
            start_of(&words, reserved.then_some(&reservation), &scratch, "log")
                .expect("the case starts"),
        );
        let delivered = Delivered::new();
        let code = case
            .wait(&mut Record::new(&delivered), LIMIT)
            .expect("the wait reads");
        assert_eq!(code, Some(0), "reserved {reserved}");
        assert_eq!(
            fs::read_to_string(&line).expect("the case reports"),
            "two\n",
            "reserved {reserved}: the case reads from the offset the window left"
        );
        assert_eq!(
            inherited.stream_position().expect("the offset reads"),
            8,
            "reserved {reserved}: the case's read moved the window's own offset"
        );
    }
}

#[test]
fn the_real_case_receives_an_empty_added_name_and_the_last_entry_of_a_name() {
    let pair = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
    for (label, added, prefix, entry) in [
        ("empty", vec![pair("", "v")], &b"="[..], &b"=v"[..]),
        (
            "replaced",
            vec![pair("GOOD", "v\0w"), pair("GOOD", "v")],
            &b"GOOD="[..],
            &b"GOOD=v"[..],
        ),
    ] {
        let scratch = Scratch::new("lane-environment-entries");
        let words = ["/usr/bin/cat", "/proc/self/environ"].map(OsString::from);
        let mut case = start_under(Vec::new(), &words, &added, None, &scratch, "environ")
            .expect("the case starts");
        let delivered = Delivered::new();
        let code = case
            .wait(&mut Record::new(&delivered), LIMIT)
            .expect("the wait reads");
        assert_eq!(code, Some(0), "{label}");
        let written = fs::read(scratch.path().join("environ")).expect("the case reports");
        let entries: Vec<&[u8]> = written
            .split(|byte| *byte == 0)
            .filter(|entry| entry.starts_with(prefix))
            .collect();
        assert_eq!(entries, [entry], "{label}: {written:?}");
    }
}

#[test]
fn a_start_s_debug_text_holds_no_value_of_its_environment() {
    let base = vec![(
        OsString::from("AWS_SECRET_ACCESS_KEY"),
        OsString::from("sentinel-value-4711"),
    )];
    let log = fs::File::open("/dev/null").expect("the log opens");
    let start = Launch {
        words: &[],
        base: &base,
        environment: &base,
        log: &log,
        reservation: None,
    };
    let text = format!("{start:?}");
    assert!(!text.contains("sentinel-value-4711"), "{text}");
    assert!(text.contains("base_variables: 1"), "{text}");
    assert!(text.contains(" variables: 1"), "{text}");
}

/// An invocation's debug text names how many variables its environment holds and none of their
/// values.
#[test]
fn an_invocation_s_debug_text_holds_no_value_of_its_environment() {
    let environ = vec![(
        OsString::from("AWS_SECRET_ACCESS_KEY"),
        OsString::from("sentinel-value-4711"),
    )];
    let lane = kestrike_tools::json::Text::from("/usr/bin/env lane");
    let invocation = kestrike_tools::fis_controller::Invocation {
        episode: "e1".as_ref(),
        observer: "observer".as_ref(),
        artifacts: "artifacts".as_ref(),
        custody: "custody".as_ref(),
        hardware_manifest: Path::new("manifest.json"),
        lane: &lane,
        aws_seconds: 60.0,
        poll: 0.05,
        top: Path::new("."),
        environ: &environ,
        reservation: None,
        profiles_sha256: None,
    };
    let text = format!("{invocation:?}");
    assert!(!text.contains("sentinel-value-4711"), "{text}");
    assert!(text.contains("variables: 1"), "{text}");
    assert!(text.contains("e1"), "{text}");
}
