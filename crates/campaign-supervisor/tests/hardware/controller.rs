//! The controller's stand-in: two role cases that this test executable
//! takes when it is started again. A case's lane, whose text [`lane`]
//! gives, starts the executable at
//! [`a_lane_starts_this_case_as_the_controller`] with
//! `FAKE_ROLE=controller` in its environment, and the controller starts
//! its group member at [`the_controller_starts_this_case_as_its_member`]
//! with `FAKE_ROLE=member`. Under any other start, the harness's own run
//! among them, each role case returns at once.
//!
//! The controller stands for a hardware lane's sweep. It checks the run's
//! records, leaves the files the cases read, and ends as `FAKE_MODE` and
//! `FAKE_EXIT` say.
//!
//! Invariants:
//!
//! - The parent-death signal is read once, on the process's first thread
//!   and ahead of `main`. A role case runs on a thread the harness starts,
//!   and a thread reads its own setting, which is 0 from its start.
//! - The SIGTERM handler makes async-signal-safe calls alone and creates
//!   its file at the first signal. A signal whose line cannot be written
//!   ends the process with status 101: a lost line would read as no
//!   signal.
//! - A failed check of a role ends the process with status 101, the
//!   harness's status for a failed case. SIGXFSZ is ignored, so a write
//!   past a file-size limit is such a failure: the supervisor classes a
//!   death by any signal as held.
//! - A process started at a role runs its role case alone. [`words`] ends
//!   the process where the start's words select otherwise, and `Case`
//!   refuses to be made in such a process.
//! - This file holds the two role cases alone, and
//!   `every_test_makes_a_case` holds it to that count. A case that starts
//!   a process in the harness's own run makes a `Case` and stands in one
//!   of the target's other three sources, which that case reads.

use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The variable that names the role of a process started again. A lane's
/// text sets it to `controller`, the controller sets it to `member` for
/// its member, and the harness's own run holds neither value.
pub(super) const ROLE: &str = "FAKE_ROLE";

/// Whether this process was started again at a role: [`ROLE`] holds
/// `controller` or `member`. Any other value starts no role.
pub(super) fn in_role() -> bool {
    started_as("controller") || started_as("member")
}

/// The controller's role case, by the name the harness lists it under.
pub(super) const CONTROLLER: &str = "controller::a_lane_starts_this_case_as_the_controller";

/// The member's role case, by the name the harness lists it under.
pub(super) const MEMBER: &str = "controller::the_controller_starts_this_case_as_its_member";

/// The pause between two looks at a file that a role waits on.
const PAUSE: Duration = Duration::from_millis(10);

/// The parent-death signal of the process's first thread as
/// [`read_parent_death`] found it, or -1 where the read failed. The
/// supervisor's gate clears the signal on its one thread, and the gate,
/// `bash` and the lane's text each exec in place, so that thread is this
/// process's first: a controller behind the gate holds 0 here.
static PARENT_DEATH: AtomicI32 = AtomicI32::new(-1);

extern "C" fn read_parent_death() {
    let mut signal: libc::c_int = -1;
    let none: libc::c_ulong = 0;
    // SAFETY: `PR_GET_PDEATHSIG` writes one `c_int` through the pointer to
    // `signal`, which outlives the call.
    let read = unsafe { libc::prctl(libc::PR_GET_PDEATHSIG, &raw mut signal, none, none, none) };
    if read == 0 {
        PARENT_DEATH.store(signal, Ordering::SeqCst);
    }
}

// SAFETY: the C library calls each function of `.init_array` once, on the
// process's first thread, before `main`. `read_parent_death` ignores the
// arguments the C library passes, makes one `prctl` call and stores one
// atomic.
#[used]
#[unsafe(link_section = ".init_array")]
static READ_PARENT_DEATH: extern "C" fn() = read_parent_death;

/// The NUL-terminated path of the file the SIGTERM handler appends to:
/// null until [`record_sigterm`] sets it, and never freed.
static RECORD: AtomicPtr<libc::c_char> = AtomicPtr::new(std::ptr::null_mut());

/// Whether the SIGTERM handler ends the process with status 3 behind its
/// line.
static EXITS: AtomicBool = AtomicBool::new(false);

/// SIGTERM's number as the line the handler appends.
const LINE: &[u8] = b"15\n";
const _: () = assert!(libc::SIGTERM == 15);

extern "C" fn on_sigterm(_signal: libc::c_int) {
    let flags = libc::O_WRONLY | libc::O_APPEND | libc::O_CREAT | libc::O_CLOEXEC;
    let mode: libc::c_uint = 0o666;
    let record = RECORD.load(Ordering::SeqCst);
    // SAFETY: `__errno_location`, `open`, `write`, `close` and `_exit` are
    // async-signal-safe, and the handler loads two atomics beside them.
    // `record` is null or a NUL-terminated string that `record_sigterm`
    // leaked, and the handler opens it only where it is a string. `LINE`
    // is a constant. The handler closes only a descriptor it opened, and
    // it restores the error number of the thread it interrupts.
    unsafe {
        let error = *libc::__errno_location();
        if !record.is_null() {
            let file = libc::open(record, flags, mode);
            let written = file >= 0
                && libc::write(file, LINE.as_ptr().cast(), LINE.len()) == LINE.len().cast_signed();
            if !written || libc::close(file) != 0 {
                libc::_exit(101);
            }
        }
        if EXITS.load(Ordering::SeqCst) {
            libc::_exit(3);
        }
        *libc::__errno_location() = error;
    }
}

/// Installs a SIGTERM handler that appends the signal's number as one
/// line to `path`, a file the first signal creates. Where `exits`, the
/// handler ends the process with status 3 behind the line. Where the line
/// cannot be written whole, the handler ends the process with status 101.
fn record_sigterm(path: &Path, exits: bool) {
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    RECORD.store(path.into_raw(), Ordering::SeqCst);
    EXITS.store(exits, Ordering::SeqCst);
    // SAFETY: all-zero bytes are a value of `sigaction`, with an empty
    // mask and no flags.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = on_sigterm as extern "C" fn(libc::c_int) as libc::sighandler_t;
    action.sa_flags = libc::SA_RESTART;
    // SAFETY: `sigaction` reads `action`, which lives through the call.
    // `on_sigterm` takes the one `c_int` of a handler installed without
    // `SA_SIGINFO`, makes async-signal-safe calls alone and reads the two
    // statics set above.
    let handled =
        unsafe { libc::sigaction(libc::SIGTERM, &raw const action, std::ptr::null_mut()) };
    assert_eq!(handled, 0, "the role installs its SIGTERM handler");
}

/// The shell text of a case's lane. It ends with status 97 unless its
/// first word is `hardware-lane`, drops that word, and starts this test
/// executable again at the controller's role case, with the controller's
/// arguments behind `--` and the role's marker in the environment. The
/// harness's own lines go to the null device, so the run's `stdout`
/// record holds what the controller writes: nothing.
pub(super) fn lane() -> String {
    let executable = std::env::current_exe().unwrap();
    let executable = executable
        .to_str()
        .expect("the test executable's path is UTF-8")
        .replace('\'', "'\\''");
    format!(
        "[ \"$1\" = hardware-lane ] || exit 97\nshift\n{ROLE}=controller exec '{executable}' \
         --exact {CONTROLLER} --nocapture -- \"$@\" > /dev/null\n"
    )
}

/// Whether this process was started again at `role`.
fn started_as(role: &str) -> bool {
    std::env::var_os(ROLE).is_some_and(|marker| marker == role)
}

/// This process's role arguments: the words behind the first `--` of its
/// command line. The harness reads them as filters. Under `--exact` a
/// filter selects a case only where it is the case's whole name; without
/// the word, each role argument selects every case whose name holds it,
/// to run in the role's process.
///
/// Where the words ahead of the first `--` are other than `--exact`,
/// `case` and `--nocapture`, `words` writes them to standard error and
/// ends the process with status 101, which ends every case the start
/// selected. It writes to the stream itself: the harness captures what a
/// case prints unless the start says `--nocapture`, and the exit drops
/// what it captured.
fn words(case: &str) -> Vec<String> {
    let mut words = std::env::args().skip(1);
    let selection: Vec<String> = words.by_ref().take_while(|word| word != "--").collect();
    if selection != ["--exact", case, "--nocapture"] {
        let told =
            format!("a role's start selects its case alone ({ROLE} is set): {selection:?}\n");
        let _ = std::io::stderr().write_all(told.as_bytes());
        std::process::exit(101);
    }
    words.collect()
}

/// The variable `name` of this process, or `default` where it is unset.
fn variable(name: &str, default: &str) -> String {
    std::env::var_os(name).map_or_else(
        || default.to_owned(),
        |value| value.into_string().expect("a role's variable is UTF-8"),
    )
}

/// Leaves a custody marker in the directory `custody`, which it creates
/// with its parents where absent, and returns the marker's path.
fn hold(custody: &Path) -> PathBuf {
    fs::create_dir_all(custody).unwrap();
    let marker = custody.join("held.json");
    fs::write(&marker, "custody remains").unwrap();
    marker
}

/// Waits five seconds at the most for the member's exit.
///
/// The file `member-awaited` tells a case that the released controller
/// found its member running, and the returned status tells it that the
/// member ended ahead of the controller.
fn reap(mut member: Child, root: &Path) -> ExitStatus {
    let began = Instant::now();
    loop {
        if let Some(status) = member.try_wait().unwrap() {
            return status;
        }
        let awaited = root.join("member-awaited");
        if !awaited.exists() {
            fs::write(awaited, "the controller waits for its member").unwrap();
        }
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the member outlives its release by five seconds"
        );
        std::thread::sleep(PAUSE);
    }
}

/// What the controller does between its `ready` file and its exit: the
/// word `FAKE_MODE` holds, and `exit` where the variable is unset.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Exit,
    Linger,
    TermExit,
    LingerMarker,
    Marker,
    Transient,
    Chmod,
    ReplaceCustody,
    RemoveCustody,
    ControllerRecords,
    Signal,
}

impl Mode {
    /// The mode that `FAKE_MODE` names.
    ///
    /// # Panics
    ///
    /// For a word that names no mode. The role reads its mode ahead of
    /// its first file, so a misspelled mode fails its case with no
    /// `ready` file.
    fn read() -> Self {
        match variable("FAKE_MODE", "exit").as_str() {
            "exit" => Self::Exit,
            "linger" => Self::Linger,
            "term-exit" => Self::TermExit,
            "linger-marker" => Self::LingerMarker,
            "marker" => Self::Marker,
            "transient" => Self::Transient,
            "change-mode" => Self::Chmod,
            "replace-custody" => Self::ReplaceCustody,
            "remove-custody" => Self::RemoveCustody,
            "controller-records" => Self::ControllerRecords,
            "signal" => Self::Signal,
            other => panic!("the controller has no mode {other}"),
        }
    }
}

/// Does what `mode` names between the controller's `ready` file and its
/// exit. `flag` gives the path behind one of the controller's options.
fn act(mode: Mode, root: &Path, flag: &dyn Fn(&str) -> PathBuf, member: Option<Child>) {
    match mode {
        Mode::Exit => {}
        Mode::Linger | Mode::TermExit | Mode::LingerMarker => {
            if mode == Mode::LingerMarker {
                hold(&flag("--custody"));
            }
            let began = Instant::now();
            while !root.join("release").exists() {
                fs::write(root.join("alive"), began.elapsed().as_nanos().to_string()).unwrap();
                std::thread::sleep(PAUSE);
            }
            let behind = member.map_or_else(String::new, |member| {
                format!(" behind its member ({})", reap(member, root))
            });
            let marker = format!("controller released itself{behind}");
            fs::write(root.join("exit-marker"), marker).unwrap();
        }
        Mode::Marker | Mode::Transient => {
            let marker = hold(&flag("--custody"));
            if mode == Mode::Transient {
                std::thread::sleep(Duration::from_millis(150));
                fs::remove_file(marker).unwrap();
            }
        }
        Mode::Chmod => {
            let custody = flag("--custody");
            fs::create_dir_all(&custody).unwrap();
            let bits = u32::from_str_radix(&variable("FAKE_CUSTODY_MODE", "777"), 8).unwrap();
            fs::set_permissions(&custody, fs::Permissions::from_mode(bits)).unwrap();
        }
        Mode::ReplaceCustody => {
            let custody = flag("--custody");
            fs::rename(&custody, custody.with_file_name("custody-old")).unwrap();
            fs::DirBuilder::new().mode(0o700).create(&custody).unwrap();
        }
        Mode::RemoveCustody => fs::remove_dir(flag("--custody")).unwrap(),
        Mode::ControllerRecords => {
            let artifacts = flag("--artifacts");
            fs::create_dir(&artifacts).unwrap();
            let pipe = CString::new(artifacts.join("close.pipe").as_os_str().as_bytes()).unwrap();
            // SAFETY: `mkfifo` reads the NUL-terminated path `pipe`, which
            // outlives the call.
            assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o666) }, 0);
            let receipt = b"{\"controller\":\"authoritative\"}\n";
            fs::write(artifacts.join("receipt.json"), receipt).unwrap();
        }
        Mode::Signal => {
            // SAFETY: `raise` takes the signal by value.
            let raised = unsafe { libc::raise(libc::SIGUSR1) };
            assert_eq!(raised, 0, "the controller raises SIGUSR1");
        }
    }
}

#[test]
fn a_lane_starts_this_case_as_the_controller() {
    if !started_as("controller") {
        return;
    }
    // A write past a file-size limit returns an error where SIGXFSZ is
    // ignored, and the role then fails as a case. Under the signal's
    // default action the role would end by the signal, and the supervisor
    // classes a death by any signal as held.
    // SAFETY: `signal` takes its arguments by value, and `SIG_IGN`
    // installs no handler.
    let ignored = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
    assert_ne!(ignored, libc::SIG_ERR, "the controller ignores SIGXFSZ");
    let words = words(CONTROLLER);
    let mode = Mode::read();
    let flag = |name: &str| {
        let at = words.iter().position(|word| word == name);
        let at = at.unwrap_or_else(|| panic!("the controller's arguments hold {name}"));
        PathBuf::from(&words[at + 1])
    };
    let artifacts = flag("--artifacts");
    let root = artifacts.parent().unwrap();
    for phase in ["intent", "started"] {
        let record = fs::read(root.join(phase))
            .unwrap_or_else(|error| panic!("the record {phase} is unread: {error}"));
        let record: Value = serde_json::from_slice(&record).unwrap();
        assert_eq!(
            record["record"]["phase"], phase,
            "the record {phase} holds its phase"
        );
    }
    assert!(
        !root.join("finished").exists(),
        "the run is unfinished at the controller's start"
    );
    // `fs::write` creates a file with mode 0o666 less the umask, and a
    // case reads the launcher's umask from the mode of `cwd`.
    let directory = std::env::current_dir().unwrap();
    fs::write(root.join("cwd"), directory.as_os_str().as_bytes()).unwrap();
    let platform = variable("KESTRIKE_HARDWARE_PLATFORM", "");
    fs::write(root.join("platform"), platform).unwrap();
    record_sigterm(&root.join("signals"), mode == Mode::TermExit);
    assert_eq!(
        PARENT_DEATH.load(Ordering::SeqCst),
        0,
        "the controller starts with no parent-death signal"
    );
    let member = (!variable("FAKE_MEMBER", "").is_empty()).then(|| {
        let mut member = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", MEMBER, "--nocapture", "--"])
            .arg(root)
            .env(ROLE, "member")
            .spawn()
            .unwrap();
        let ready = root.join("member-ready");
        while !ready.exists() {
            if let Some(status) = member.try_wait().unwrap() {
                assert!(
                    ready.exists(),
                    "the member ended ahead of member-ready: {status}"
                );
                break;
            }
            std::thread::sleep(PAUSE);
        }
        let id = member.id().to_string();
        fs::write(root.join("member-id"), id).unwrap();
        member
    });
    let argv = serde_json::to_string(&words).unwrap();
    fs::write(root.join("argv.json"), argv).unwrap();
    let roles = variable("KESTRIKE_HARDWARE_ROLES", "");
    fs::write(root.join("roles"), roles).unwrap();
    fs::write(root.join("ready"), std::process::id().to_string()).unwrap();
    act(mode, root, &flag, member);
    std::process::exit(variable("FAKE_EXIT", "0").parse().unwrap());
}

#[test]
fn the_controller_starts_this_case_as_its_member() {
    if !started_as("member") {
        return;
    }
    let root = PathBuf::from(&words(MEMBER)[0]);
    record_sigterm(&root.join("member-signals"), false);
    fs::write(root.join("member-ready"), "ready").unwrap();
    while !root.join("release").exists() {
        std::thread::sleep(PAUSE);
    }
    fs::write(root.join("member-exit"), "ended").unwrap();
    std::process::exit(0);
}
