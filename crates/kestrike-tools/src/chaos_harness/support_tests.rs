use std::fs;
use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process, kill_process_group};

use crate::paths::tests::Scratch;
use crate::process::{Held, answered};
use crate::restart::{fork_handlers_registered, rerun, started_again, watcher_answered};

pub(crate) const STARTED: &str = "KESTRIKE_CHAOS_HARNESS_ALONE";

/// [`alone`] uses this panic message when the process that claims the start gets `false` from
/// `watcher_answered()`.
pub(crate) const UNWATCHED: &str = "no watcher answered at the start of the process that runs the \
                                    case alone, so no process ends the commands the case leaves";

/// [`alone`] uses this panic message when the process that claims the start gets `false` from
/// `fork_handlers_registered()`.
pub(crate) const UNHANDLED: &str = "the fork handlers did not register at the start of the process \
                                    that runs the case alone, so a command the case forks reaches \
                                    no watcher";

/// `built` uses the digest from the case's judge table as a stand-in for a source-derived digest.
pub(crate) fn built(_top: &Path, judge: &super::Judge<'_>) -> Result<String, crate::json::Text> {
    Ok(judge.digest.to_owned())
}

/// `absent` returns false for an unreaped zombie because the kernel retains its `/proc` entry.
pub(crate) fn absent(pid: &str) -> bool {
    match fs::read(Path::new("/proc").join(pid.trim()).join("stat")) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => true,
        Err(error) => panic!("the record of process {pid}: {error}"),
    }
}

/// Whether the process at `pid` ended: it is absent, or a zombie that its parent has yet to reap.
pub(crate) fn gone(pid: &str) -> bool {
    let stat = fs::read(Path::new("/proc").join(pid.trim()).join("stat"));
    let zombie = |stat: Vec<u8>| {
        let state = stat.windows(2).rposition(|pair| pair == b") ");
        state.is_some_and(|at| stat.get(at + 2) == Some(&b'Z'))
    };
    absent(pid) || stat.is_ok_and(zombie)
}

/// `wait_gone` checks `gone(pid)` once more after polling stops, so it can report an exit after the
/// 30 s cutoff.
pub(crate) fn wait_gone(pid: &str) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(30);
    while !gone(pid) && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(20));
    }
    gone(pid)
}

pub(crate) fn childless() -> bool {
    let any = answered(libc::P_ALL, 0, libc::WNOHANG | libc::__WNOTHREAD);
    matches!(any, Ok(Held::Gone))
}

pub(crate) fn uptime(text: &str) -> Option<Duration> {
    let (whole, cents) = text.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || !digits(cents) || cents.len() != 2 {
        return None;
    }
    let cents: u32 = cents.parse().ok()?;
    Some(Duration::new(whole.parse().ok()?, cents * 10_000_000))
}

pub(crate) fn up() -> Duration {
    let read = fs::read_to_string("/proc/uptime").expect("the kernel's uptime");
    let first = read.split(' ').next().and_then(uptime);
    first.unwrap_or_else(|| panic!("/proc/uptime holds {read:?}"))
}

pub(crate) fn occupied(directory: &Path) -> bool {
    occupied_in(Path::new("/proc"), directory)
}

/// `occupied_in` returns whether a numbered entry of `table` holds a `cwd` link to `directory`.
/// It follows a link only where the link's text is the canonical path of `directory`, and
/// counts the link where it leads to the device and inode of `directory`. `occupied_in` skips
/// the entry when `read_link` returns `NotFound`, `ESRCH`, `PermissionDenied`, or
/// `ENAMETOOLONG`.
///
/// # Panics
///
/// `occupied_in` panics if metadata lookup or canonicalization fails for `directory`, if opening
/// `table` fails, or if iteration yields an entry error. It panics on every other `read_link`
/// error, and on a metadata error other than `NotFound` and `ESRCH` for a followed link.
pub(crate) fn occupied_in(table: &Path, directory: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let place = |path: &Path| fs::metadata(path).map(|found| (found.dev(), found.ino()));
    let here = place(directory).expect("the directory");
    let named = fs::canonicalize(directory).expect("the directory's path");
    let ended = |error: &io::Error| {
        error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
    };
    let within = |id: u32| {
        let link = table.join(id.to_string()).join("cwd");
        match fs::read_link(&link) {
            Ok(text) if text == named => {}
            Ok(_) => return false,
            Err(error) if ended(&error) => return false,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return false,
            Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => return false,
            Err(error) => panic!("the working directory of process {id}: {error}"),
        }
        match place(&link) {
            Ok(there) => there == here,
            Err(error) if ended(&error) => false,
            Err(error) => panic!("the working directory of process {id}: {error}"),
        }
    };
    let listed = fs::read_dir(table).expect("the process table");
    let mut ids = listed.filter_map(|entry| {
        let name = entry.expect("the process table").file_name();
        name.to_str()?.parse::<u32>().ok()
    });
    ids.any(within)
}

/// `vacated` checks `occupied(directory)` once more after polling stops, so it can report a
/// directory that emptied after the 30 s cutoff.
pub(crate) fn vacated(directory: &Path) -> bool {
    let cutoff = Instant::now() + Duration::from_secs(30);
    while occupied(directory) && Instant::now() < cutoff {
        std::thread::sleep(Duration::from_millis(20));
    }
    !occupied(directory)
}

/// `alone` returns true in the process that runs the case `name` of `module` alone, and starts that
/// process otherwise. A case runs its body in a process to prevent a concurrent fork
/// from inheriting a descriptor the body holds: a writable descriptor for an executable the body
/// then starts, or a descriptor that holds a file lock the body then takes again.
///
/// A case of [`WITNESSED`] has its process started through [`judged`], beside a witness of how
/// late the host is for its stand-in. Every other case has its process started once, and starts
/// no witness.
///
/// # Panics
///
/// In the process that claims the start, `alone` panics with [`UNWATCHED`] when
/// `watcher_answered()` returns `false`.
pub(crate) fn alone(module: &str, name: &str) -> bool {
    if started_again(STARTED).is_some() {
        assert!(watcher_answered(), "{UNWATCHED}");
        assert!(fork_handlers_registered(), "{UNHANDLED}");
        return true;
    }
    let launcher = || Command::new(std::env::current_exe().expect("the test executable"));
    let Some((_, steps)) = WITNESSED.iter().find(|(case, _)| *case == name) else {
        rerun(launcher(), module, name, STARTED);
        return false;
    };
    let place = Scratch::new("chaos-harness-witness");
    judged(name, &place.0, steps, || {
        let run = || rerun(launcher(), module, name, STARTED);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
    });
    false
}

/// One row for each case of `stopper_tests.rs` that compares a count of lines, which its
/// stand-in's trap wrote, behind a deadline or a stop wait of the stopper: a host that holds the
/// stand-in past that time fails the case under a right stopper. A row holds the case's name and
/// the [`Steps`] of its witness. Each number of a row is the case's own, so a change of a case's
/// deadline, stop wait or pause changes its row.
static WITNESSED: [(&str, Steps); 4] = [
    (
        "under_an_ignored_sigchld_the_stop_kills_the_group_reads_exit_0_and_keeps_the_action",
        Steps::of("0.05", Some(1000), 1, 400),
    ),
    (
        "the_deadline_sends_sigterm_to_the_command_alone_and_later_sigkill_to_its_group",
        Steps::of("0.05", Some(1000), 1, 400),
    ),
    (
        "a_signal_behind_the_deadline_is_the_runs_reason_and_leaves_the_deadline_fired",
        Steps::of("0.05", Some(1000), 2, 1200),
    ),
    (
        "each_delivery_sends_one_sigterm_and_the_last_signal_is_the_runs_as_in_the_script",
        Steps::of("0.25", None, 4, 1500),
    ),
];

/// The steps of a case's stand-in under a right stopper, which its [`Witness`] goes through.
struct Steps {
    /// The `sleep` the stand-in's shell runs in the foreground: its trap runs behind it.
    pause: &'static str,
    /// The time from the start of the case's process to the first SIGTERM: the case's deadline.
    /// `None` where the stand-in asks for its first SIGTERM at its start.
    first: Option<Duration>,
    /// The SIGTERMs a right stopper sends, each next one behind the line of the one before.
    signals: usize,
    /// The time from the first SIGTERM in which the case requires every line: its stop wait.
    bound: Duration,
}

impl Steps {
    const fn of(pause: &'static str, first: Option<u64>, signals: usize, bound: u64) -> Self {
        let first = match first {
            Some(millis) => Some(Duration::from_millis(millis)),
            None => None,
        };
        let bound = Duration::from_millis(bound);
        Self {
            pause,
            first,
            signals,
            bound,
        }
    }
}

/// The time the witness's stand-in has to set its trap, ahead of the start of the case's
/// process. The deadline of the three cases that have one leaves their stand-in as long.
const READY: Duration = Duration::from_secs(1);

/// The runs [`judged`] makes before it fails a case that no run gave a verdict on.
const RUNS: usize = 3;

/// What a [`Witness`] saw of the host.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    /// Nothing that counts: its shell did not start or had ended, a signal or a read failed,
    /// its thread unwound, or the run ended before a line was overdue.
    Nothing,
    /// Every line stood inside the case's bound: the time from the first SIGTERM to the last line.
    InTime(Duration),
    /// The shell lived, and `ready` did not stand inside [`READY`] or a line did not stand
    /// inside the case's bound: the time that took, or had taken when the run ended.
    Late(Duration),
}

/// `judged` calls `run`, which starts the process of the case `name` and returns its panic where
/// it fails, beside a [`Witness`] of `steps` in the directory `place`, at most [`RUNS`] times.
///
/// A first run that passes is a pass, as it is with no witness. A run that fails beside a
/// witness that was not late is a verdict: `judged` prints what the witness saw and panics with
/// the run's own panic. A run that fails beside a late witness gives no verdict: the stand-in of
/// a right stopper would have been as late. Behind a run with no verdict a pass counts only
/// beside a witness that was in time: a pass beside a late witness, or beside one that saw
/// nothing, gives no verdict either. A witness that saw nothing was not late: nothing that goes
/// wrong with a witness forgives a failure.
///
/// # Panics
///
/// Beside the panic of a run that fails with a verdict, `judged` panics where no run of [`RUNS`]
/// gave one, with what the witness saw in each: the time the host held its stand-in.
fn judged(
    name: &str,
    place: &Path,
    steps: &'static Steps,
    mut run: impl FnMut() -> std::thread::Result<()>,
) {
    let mut held = Vec::new();
    while held.len() < RUNS {
        let witness = Witness::beside(place, steps);
        match (run(), witness.seen()) {
            (Ok(()), Seen::InTime(_)) => return,
            (Ok(()), _) if held.is_empty() => return,
            (Err(failure), seen @ (Seen::InTime(_) | Seen::Nothing)) => {
                eprintln!("{name}: the run failed, and its witness saw {seen:?}");
                std::panic::resume_unwind(failure);
            }
            (ran, seen) => {
                let ended = if ran.is_ok() { "passed" } else { "failed" };
                eprintln!("{name}: no verdict: the run {ended}, and its witness saw {seen:?}");
                held.push(seen);
            }
        }
    }
    panic!("{name}: the host gave no verdict in {RUNS} runs: its witness saw {held:?}");
}

/// A `Witness` is a case's stand-in under a right stopper's signals, which no stopper starts or
/// signals: the cases' shell and trap and the case's own foreground `sleep`, in a group of its
/// own and in the directory it is given. [`Witness::beside`] returns once the stand-in's `ready`
/// stands or [`READY`] has passed, and the caller then starts the case's process. A thread sends
/// the first SIGTERM at the moment the case's first is due, and each next one behind the line of
/// the one before. The witness was in time where every line stood inside the case's bound. The
/// thread ends the shell once the last line stands, and the shell's loop ends by itself behind
/// 600 pauses, so a shell whose test process was killed does not run on.
struct Witness {
    over: Arc<AtomicBool>,
    following: Option<std::thread::JoinHandle<Seen>>,
}

/// The witness's shell. Its drop kills the group the shell leads and reaps the shell.
struct Shell(Child);

impl Shell {
    fn lives(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = kill_process_group(Pid::from_child(&self.0), Signal::KILL);
        let _ = self.0.wait();
    }
}

impl Witness {
    fn beside(place: &Path, steps: &'static Steps) -> Self {
        let over = Arc::new(AtomicBool::new(false));
        let (ready, terms) = (place.join("ready"), place.join("terms"));
        for left in [&ready, &terms] {
            let _ = fs::remove_file(left);
        }
        let stand_in = format!(
            "trap 'echo term >> \"$PWD/terms\"' TERM\n: > \"$PWD/ready\"\n\
             i=0; while [ \"$i\" -lt 600 ]; do /usr/bin/sleep {}; i=$((i+1)); done",
            steps.pause
        );
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &stand_in]).current_dir(place);
        command.stdin(Stdio::null()).process_group(0);
        let shell = command.spawn().ok().map(Shell);
        let started = Instant::now();
        while shell.is_some() && !ready.exists() && started.elapsed() < READY {
            std::thread::sleep(Duration::from_millis(5));
        }
        let (stood, told) = (ready.exists(), Arc::clone(&over));
        let following = std::thread::spawn(move || {
            let Some(mut shell) = shell else {
                return Seen::Nothing;
            };
            match (stood, shell.lives()) {
                (true, _) => Self::followed(shell, &terms, steps, &told),
                (false, true) => Seen::Late(started.elapsed()),
                (false, false) => Seen::Nothing,
            }
        });
        Self {
            over,
            following: Some(following),
        }
    }

    /// `followed` sends the signals of `steps` to `shell` until `over` and returns what it saw
    /// in `terms`.
    fn followed(mut shell: Shell, terms: &Path, steps: &Steps, over: &AtomicBool) -> Seen {
        let began = Instant::now();
        let running = || !over.load(Ordering::SeqCst);
        let pause = || std::thread::sleep(Duration::from_millis(5));
        while running() && steps.first.is_some_and(|first| began.elapsed() < first) {
            pause();
        }
        let sent = Instant::now();
        let mut due = 0;
        while running() && due < steps.signals {
            if kill_process(Pid::from_child(&shell.0), Signal::TERM).is_err() {
                return Seen::Nothing;
            }
            due += 1;
            while running() {
                match fs::read(terms) {
                    Ok(written) if written.iter().filter(|&&byte| byte == b'\n').count() >= due => {
                        break;
                    }
                    Err(unread) if unread.kind() != io::ErrorKind::NotFound => {
                        return Seen::Nothing;
                    }
                    _ => pause(),
                }
            }
        }
        let took = sent.elapsed();
        match (shell.lives(), took > steps.bound, running()) {
            (true, true, _) => Seen::Late(took),
            (true, false, true) => Seen::InTime(took),
            _ => Seen::Nothing,
        }
    }

    /// `seen` ends the witness and returns what its thread saw, and [`Seen::Nothing`] where the
    /// thread unwound.
    fn seen(mut self) -> Seen {
        self.ended()
    }

    fn ended(&mut self) -> Seen {
        self.over.store(true, Ordering::SeqCst);
        let following = self.following.take();
        following.map_or(Seen::Nothing, |thread| {
            thread.join().unwrap_or(Seen::Nothing)
        })
    }
}

impl Drop for Witness {
    fn drop(&mut self) {
        let _ = self.ended();
    }
}

/// A `Tracer` owns a thread of this process that traces one process.
pub(crate) struct Tracer {
    release: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<String>,
}

impl Tracer {
    /// `attach` starts a thread that reads the process id a stand-in writes as one line into
    /// `file`, polls `/proc/<id>/stat` until it names the program `sleep` in the state `S`, then
    /// attaches to the process with `PTRACE_ATTACH`, which stops it by SIGSTOP, and traces it
    /// until [`Tracer::release`]. A wait of any thread of this process on that id then reports
    /// the stop. `sleep` is the program the stand-in ends in, and it sleeps once its `execve` is
    /// done: an attach ahead of that would queue the SIGTRAP of an `execve` under a tracer
    /// beside the SIGSTOP.
    ///
    /// # Panics
    ///
    /// The thread panics where the id or the sleeping program has not come within 30 seconds and
    /// where the attach fails.
    pub(crate) fn attach(file: std::path::PathBuf) -> Self {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let cutoff = Instant::now() + Duration::from_secs(30);
            let id = loop {
                match fs::read_to_string(&file) {
                    Ok(line) if line.ends_with('\n') => break line.trim().to_owned(),
                    _ if Instant::now() >= cutoff => panic!("the stand-in wrote no id"),
                    _ => std::thread::sleep(Duration::from_millis(5)),
                }
            };
            let record = Path::new("/proc").join(&id).join("stat");
            let sleeps = |stat: String| stat.contains(" (sleep) S ");
            while !fs::read_to_string(&record).is_ok_and(sleeps) {
                assert!(Instant::now() < cutoff, "the stand-in started no sleep");
                std::thread::sleep(Duration::from_millis(5));
            }
            let pid: libc::pid_t = id.parse().expect("a process id");
            // SAFETY: `PTRACE_ATTACH` takes the process id and reads no memory of the caller.
            let attached = unsafe {
                let unused = std::ptr::null_mut::<libc::c_void>();
                libc::ptrace(libc::PTRACE_ATTACH, pid, unused, unused)
            };
            assert_eq!(attached, 0, "{}", io::Error::last_os_error());
            let _ = held.recv();
            id
        });
        Self { release, thread }
    }

    /// `release` ends the tracing thread and returns the process id it traced.
    pub(crate) fn release(self) -> String {
        drop(self.release);
        self.thread.join().expect("the tracer attached")
    }
}

/// [`alone`] tells a witnessed case by its name, so a name of [`WITNESSED`] that no case of
/// `stopper_tests.rs` carries would leave that case with no witness and say nothing.
#[test]
fn each_witnessed_name_is_a_case_of_the_stoppers_file() {
    let cases = include_str!("stopper_tests.rs");
    for (name, _) in &WITNESSED {
        assert!(
            cases.contains(&format!("#[test]\nfn {name}() {{\n")),
            "{name} is no case of stopper_tests.rs"
        );
    }
}

/// The case plays the host: a run that `holds` stops the witness's shell from the start of the
/// run to past the bound of its one line. `judged` takes a run that passes, a run that fails
/// beside a witness in time, a failure beside a held witness with a pass behind it, and three runs
/// of which the two that pass give no verdict either: one beside a held witness, and one that
/// ends ahead of the witness's first signal, beside a witness that so saw nothing.
#[test]
fn no_process_of_the_witness_is_left_behind_a_pass_a_failure_a_second_run_and_a_panic() {
    static PLAYED: Steps = Steps::of("0.05", Some(100), 1, 200);
    let place = Scratch::new("chaos-harness-witnessed");
    let here = fs::canonicalize(&place.0).expect("the scratch directory");
    let members = || {
        let listed = fs::read_dir("/proc").expect("the process table");
        let ids = listed.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok());
        let within = |id: &i32| fs::read_link(format!("/proc/{id}/cwd")).is_ok_and(|at| at == here);
        ids.filter(within)
            .filter_map(Pid::from_raw)
            .collect::<Vec<_>>()
    };
    let lasts = |long: u64| std::thread::sleep(Duration::from_millis(long));
    let holds = || {
        let stopped = members();
        assert!(
            !stopped.is_empty(),
            "the witness's shell runs in its directory"
        );
        for (signal, long) in [(Signal::STOP, 400), (Signal::CONT, 0)] {
            for member in &stopped {
                let _ = kill_process(*member, signal);
            }
            lasts(long);
        }
    };
    let failed = || Err(Box::new("the run's own panic") as Box<dyn std::any::Any + Send>);
    let runs = std::cell::Cell::new(0);
    let counted = |ran: std::thread::Result<()>| {
        runs.set(runs.get() + 1);
        ran
    };
    let ended = |run: &mut dyn FnMut() -> std::thread::Result<()>| {
        runs.set(0);
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            judged("a case", &place.0, &PLAYED, run);
        }));
        let said = ended.err().map(|panic| {
            let line = panic.downcast_ref::<String>().map(String::as_str);
            line.or(panic.downcast_ref::<&str>().copied())
                .unwrap_or_default()
                .to_owned()
        });
        assert!(vacated(&place.0), "a process of the witness is left");
        (runs.get(), said)
    };
    let passed = ended(&mut || {
        lasts(300);
        counted(Ok(()))
    });
    assert_eq!(passed, (1, None), "a run that passes is a pass");
    let verdict = ended(&mut || {
        lasts(300);
        counted(failed())
    });
    let own = Some("the run's own panic".to_owned());
    assert_eq!(verdict, (1, own), "a failure beside a witness in time");
    let second = ended(&mut || {
        if runs.get() == 0 {
            holds();
            return counted(failed());
        }
        lasts(300);
        counted(Ok(()))
    });
    assert_eq!(second, (2, None), "a pass behind a run with no verdict");
    let (made, said) = ended(&mut || {
        if runs.get() < 2 {
            holds();
        }
        counted(if runs.get() == 0 { failed() } else { Ok(()) })
    });
    assert_eq!(made, RUNS, "a pass beside no witness in time gives none");
    assert!(
        said.as_deref()
            .is_some_and(|line| line.contains("gave no verdict in 3 runs")),
        "{said:?}"
    );
}
