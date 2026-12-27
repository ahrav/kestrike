use std::fs::{self, File};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use super::*;
use crate::paths::tests::Scratch;
use crate::process::Held;

const PATIENT: Patience = Patience {
    term: Duration::from_secs(30),
    kill: Duration::from_secs(30),
    drain: Duration::from_secs(30),
};
const QUICK: Patience = Patience {
    drain: Duration::from_millis(300),
    ..PATIENT
};
const LOOP: &str = "while [ -e \"$1\" ]; do sleep 0.05; done";
const REAP: Duration = Duration::from_secs(60);

/// `drop` sends SIGKILL through the process descriptor that `of` opens, which names the
/// bystander alone.
struct Bystander(u32, OwnedFd);

impl Bystander {
    fn sleeping() -> Self {
        let sleeper = || {
            Command::new("sleep")
                .arg("600")
                .stdin(Stdio::null())
                .spawn()
        };
        Self::of(sleeper).expect("the bystander starts")
    }

    fn of(spawn: impl FnOnce() -> io::Result<Child>) -> io::Result<Self> {
        Self::opened(spawn, process::pidfd)
    }

    fn opened(
        spawn: impl FnOnce() -> io::Result<Child>,
        open: impl FnOnce(u32) -> io::Result<OwnedFd>,
    ) -> io::Result<Self> {
        process::refuse_ignored_sigchld().map_err(io::Error::other)?;
        let mut child = spawn()?;
        let descriptor = opened_on(&mut child, open)?;
        Ok(Self(child.id(), descriptor))
    }
}

fn opened_on(
    child: &mut Child,
    open: impl FnOnce(u32) -> io::Result<OwnedFd>,
) -> io::Result<OwnedFd> {
    open(child.id()).inspect_err(|_| {
        let _ = child.kill();
        let _ = process::exited_within(child, REAP, None);
    })
}

impl Drop for Bystander {
    fn drop(&mut self) {
        let _ = process::killed_through(&self.1);
        let _ = reaped_through(&self.1);
    }
}

fn reaped_through(descriptor: &OwnedFd) -> io::Result<Held> {
    reaped_by(descriptor, consumed)
}

fn reaped_by(
    descriptor: &OwnedFd,
    mut wait: impl FnMut(&OwnedFd) -> io::Result<Option<Held>>,
) -> io::Result<Held> {
    let reaped = process::polled(REAP, POLL, &|| false, || wait(descriptor))?;
    Ok(reaped.unwrap_or(Held::Running))
}

fn consumed(descriptor: &OwnedFd) -> io::Result<Option<Held>> {
    let through = libc::id_t::try_from(descriptor.as_raw_fd()).map_err(io::Error::other)?;
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer
    // to a local that outlives the call; `si_status` reads the field `waitid` set for a
    // child, or the zero it left. `descriptor` stays open across the call.
    let (found, signal, code, status) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOHANG;
        let found = libc::waitid(libc::P_PIDFD, through, &raw mut info, options);
        (found, info.si_signo, info.si_code, info.si_status())
    };
    if found == 0 {
        return Ok(match code {
            _ if signal == 0 => None,
            libc::CLD_EXITED => Some(Held::Ended(status)),
            libc::CLD_KILLED | libc::CLD_DUMPED => Some(Held::Ended(status.saturating_neg())),
            _ => None,
        });
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ECHILD) => Ok(Some(Held::Gone)),
        Some(libc::EINTR) => Ok(None),
        _ => Err(error),
    }
}

fn held_through(descriptor: &OwnedFd) -> io::Result<Held> {
    let through = libc::id_t::try_from(descriptor.as_raw_fd()).map_err(io::Error::other)?;
    process::answered(libc::P_PIDFD, through, libc::WNOHANG)
}

/// A case's start pins its child by opening a process descriptor while it holds the child
/// unreaped. The descriptor names that child after its reap, when the kernel can reuse its id.
#[derive(Clone, Default)]
struct Made(Arc<OnceLock<(u32, OwnedFd)>>);

impl Made {
    /// The caller holds `child` unreaped across the call.
    fn pin(&self, child: &mut Child) -> io::Result<()> {
        self.pin_by(child, process::pidfd)
    }

    fn pin_by(
        &self,
        child: &mut Child,
        open: impl FnOnce(u32) -> io::Result<OwnedFd>,
    ) -> io::Result<()> {
        let descriptor = opened_on(child, open)?;
        let pinned = self.0.set((child.id(), descriptor));
        assert!(pinned.is_ok(), "a case pins one child");
        Ok(())
    }

    fn id(&self) -> Option<u32> {
        self.0.get().map(|(id, _)| *id)
    }

    /// `reap` returns `None` before `pin`.
    fn reap(&self) -> io::Result<Option<Held>> {
        let pinned = self.0.get();
        pinned
            .map(|(_, descriptor)| reaped_through(descriptor))
            .transpose()
    }

    /// `held` preserves the child's wait status when querying the descriptor. It returns `None`
    /// before `pin` and `Held::Gone` after the child's reap.
    fn held(&self) -> io::Result<Option<Held>> {
        match self.0.get() {
            None => Ok(None),
            Some((_, descriptor)) => held_through(descriptor).map(Some),
        }
    }
}

fn shell(script: &str, marks: &[&Path], output: Stdio) -> Child {
    Command::new("/bin/sh")
        .args(["-c", script, "sh"])
        .args(marks)
        .stdin(Stdio::null())
        .stdout(output)
        .spawn()
        .expect("the shell starts")
}

fn own(child: Child) -> Started {
    Started::of(child, "own", &PATIENT).expect("the child holds a process descriptor")
}

fn soon() -> Instant {
    Instant::now() + Duration::from_millis(100)
}

fn ready(mark: &Path) {
    let begun = Instant::now();
    while !mark.exists() {
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the child set no trap"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn later() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

pub(in super::super) const HANG: Duration = Duration::from_secs(60);
const STILL_OUT: &str = "the thread of a start the command left still runs ";
const CUT: &str = "the start of the supervisor of own did not return ahead of signal 15";

fn far() -> Instant {
    Instant::now() + HANG * 3
}

pub(in super::super) fn released(gate: &mpsc::Receiver<()>) -> io::Result<()> {
    released_within(gate, HANG)
}

fn released_within(gate: &mpsc::Receiver<()>, limit: Duration) -> io::Result<()> {
    match gate.recv_timeout(limit) {
        Ok(()) => Ok(()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "the case ended ahead of the gate's opening",
        )),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the case did not open the gate",
        )),
    }
}

type Launched = Result<(Child, Sender<()>), String>;

fn gated(launch: impl FnOnce(&Starts) -> Launched + Send + 'static) -> (Launched, Starts) {
    let (begun, wait) = (Instant::now(), HANG.saturating_mul(2));
    let (gives, given) = mpsc::channel();
    std::thread::spawn(move || {
        let starts = Starts::default();
        let launched = launch(&starts);
        gives.send((launched, starts))
    });
    match given.recv_timeout(wait.saturating_sub(begun.elapsed())) {
        Ok(given) => given,
        Err(mpsc::RecvTimeoutError::Timeout) => panic!(
            "the launch of a start held at its gate did not return {} s behind the launch's \
             start",
            wait.as_secs()
        ),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("the launch of a start held at its gate ended with no result")
        }
    }
}

#[test]
fn a_gate_opens_at_its_message_and_refuses_a_start_whose_case_dropped_it() {
    let (release, gate) = mpsc::channel::<()>();
    let (shut, gate) =
        crate::gameday::test_support::within_deadline("the reading of a shut gate", move || {
            let shut = released_within(&gate, Duration::from_millis(50));
            (shut.map_err(|error| error.kind()), gate)
        });
    assert_eq!(shut, Err(io::ErrorKind::TimedOut), "the gate is shut");
    release.send(()).expect("the gate stands");
    assert!(released(&gate).is_ok());
    drop(release);
    let refused = released(&gate).expect_err("no case holds the gate");
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionAborted);
}

#[test]
fn a_child_at_its_bound_gets_sigterm_through_its_descriptor_and_a_bystander_keeps_running() {
    let scratch = Scratch::new("measure-raw-children-bound");
    let (set, mark) = (scratch.0.join("a set"), scratch.0.join("a term"));
    let bystander = Bystander::sleeping();
    let script = format!("trap 'echo term > \"$2\"; exit 0' TERM; : > \"$1\"; {LOOP}");
    let own = own(shell(&script, &[&set, &mark], Stdio::null()));
    ready(&set);
    let reason = ended(own, soon(), &Interrupt::new(), &PATIENT).expect_err("the bound is passed");
    assert_eq!(
        reason,
        "own passed the bound the command holds it to; it ended behind SIGTERM"
    );
    assert_eq!(fs::read_to_string(&mark).expect("the mark reads"), "term\n");
    assert_eq!(
        held_through(&bystander.1).expect("the kernel answers"),
        Held::Running,
        "the bystander got no signal"
    );
}

#[test]
fn a_child_that_ignores_sigterm_gets_sigkill_through_the_same_descriptor() {
    let scratch = Scratch::new("measure-raw-children-ignored");
    let set = scratch.0.join("a set");
    let patience = Patience {
        term: Duration::from_millis(300),
        ..PATIENT
    };
    let script = format!("trap '' TERM; : > \"$1\"; {LOOP}");
    let own = own(shell(&script, &[&set], Stdio::null()));
    ready(&set);
    let begun = Instant::now();
    let reason = ended(own, soon(), &Interrupt::new(), &patience).expect_err("the bound");
    assert_eq!(
        reason,
        "own passed the bound the command holds it to; its supervisor ended behind the command's \
         SIGKILL, so the supervisor's own stop of the step may be unfinished and the step may still \
         run"
    );
    assert!(begun.elapsed() >= Duration::from_millis(300), "{reason}");
}

#[test]
fn a_child_whose_process_descriptor_does_not_open_is_stopped_by_its_id_and_reaped() {
    let scratch = Scratch::new("measure-raw-children-unopened");
    let (set, mark) = (scratch.0.join("a set"), scratch.0.join("a term"));
    let refused = |_: u32| Err(io::Error::from_raw_os_error(libc::EMFILE));
    let script = format!("trap 'echo term > \"$2\"; exit 0' TERM; : > \"$1\"; {LOOP}");
    let child = shell(&script, &[&set, &mark], Stdio::null());
    let id = child.id();
    ready(&set);
    let Err(reason) = Started::opened(child, "own", &PATIENT, &refused) else {
        panic!("a child with no process descriptor is refused");
    };
    let open = io::Error::from_raw_os_error(libc::EMFILE);
    assert_eq!(
        reason,
        format!(
            "own gets no process descriptor ({open}), so the command stopped it by its id: it \
             ended behind SIGTERM"
        )
    );
    assert_eq!(fs::read_to_string(&mark).expect("the mark reads"), "term\n");
    assert_eq!(
        process::held(id).expect("the kernel answers"),
        Held::Gone,
        "the child is reaped"
    );

    let patience = Patience {
        term: Duration::from_millis(300),
        ..PATIENT
    };
    fs::remove_file(&set).expect("the first child's mark goes");
    let script = format!("trap '' TERM; : > \"$1\"; {LOOP}");
    let child = shell(&script, &[&set], Stdio::null());
    let id = child.id();
    ready(&set);
    let Err(reason) = Started::opened(child, "own", &patience, &refused) else {
        panic!("a child with no process descriptor is refused");
    };
    assert!(
        reason.ends_with(
            "so the command stopped it by its id: its supervisor ended behind the command's \
             SIGKILL, so the supervisor's own stop of the step may be unfinished and the step \
             may still run"
        ),
        "{reason}"
    );
    assert_eq!(process::held(id).expect("the kernel answers"), Held::Gone);
}

#[test]
fn a_recorded_signal_stops_the_child_ahead_of_its_bound() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let own = own(shell("exec sleep 600", &[], Stdio::null()));
    let begun = Instant::now();
    let reason = ended(own, later(), &interrupt, &PATIENT).expect_err("the signal ends the wait");
    assert_eq!(
        reason,
        "signal 15 arrived while own ran; it ended behind SIGTERM"
    );
    assert!(begun.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_child_s_exit_code_comes_back_with_its_kept_standard_output() {
    let own = own(shell("echo line; exit 7", &[], Stdio::piped()));
    let ended = ended(own, later(), &Interrupt::new(), &PATIENT);
    assert_eq!(ended, Ok((7, b"line\n".to_vec())));
    let own = self::own(shell("exit 3", &[], Stdio::null()));
    assert_eq!(
        super::ended(own, later(), &Interrupt::new(), &PATIENT),
        Ok((3, Vec::new()))
    );
}

#[test]
fn a_child_that_a_signal_ends_is_refused_with_its_status() {
    let own = own(shell("kill -KILL $$", &[], Stdio::null()));
    let reason = ended(own, later(), &Interrupt::new(), &PATIENT).expect_err("a signal's end");
    assert!(
        reason.starts_with("the supervisor of own ended with signal: 9"),
        "{reason}"
    );
}

#[test]
fn a_standard_output_held_open_behind_the_child_s_exit_is_refused_inside_the_drain_wait() {
    let own = own(shell("sleep 4 & echo line", &[], Stdio::piped()));
    let begun = Instant::now();
    let reason = ended(own, later(), &Interrupt::new(), &QUICK).expect_err("the pipe stays open");
    assert_eq!(
        reason,
        "the standard output of own stays open 300 ms behind its exit: another process holds it"
    );
    assert!(
        begun.elapsed() < Duration::from_secs(3),
        "{:?}",
        begun.elapsed()
    );
}

#[test]
fn a_standard_output_above_its_bound_is_refused() {
    let script = "head -c 70000 /dev/zero; exit 0";
    let own = own(shell(script, &[], Stdio::piped()));
    let reason = ended(own, later(), &Interrupt::new(), &PATIENT).expect_err("the output is long");
    assert_eq!(reason, "own wrote more than 65536 bytes to standard output");
}

fn answering(scratch: &Scratch, body: &str) -> String {
    let program = scratch.0.join("program");
    crate::stand_in::executable(&program, &format!("#!/bin/sh\n{body}\n"));
    program.to_str().expect("UTF-8").to_owned()
}

#[test]
fn an_asked_program_s_standard_output_comes_back_behind_its_exit_0_alone() {
    let scratch = Scratch::new("measure-raw-children-asked");
    let quiet = Interrupt::new();
    let home = scratch.0.join("home");
    fs::create_dir(&home).expect("the working directory is made");
    let held = File::open(&home).expect("the working directory opens");
    let name = format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(&held));
    let ask = |program: &str| asked(program, "--word", &name, "own", (later(), &quiet), &PATIENT);
    let said = answering(
        &scratch,
        "echo \"$# $1\"; readlink /proc/self/fd/0; readlink /proc/self/cwd",
    );
    let resolved = fs::canonicalize(&home).expect("the working directory resolves");
    assert_eq!(
        ask(&said).map(String::from_utf8),
        Ok(Ok(format!("1 --word\n/dev/null\n{}\n", resolved.display()))),
        "the program runs in the directory the held descriptor names"
    );
    let failed = answering(&scratch, "echo line; exit 3");
    assert_eq!(
        ask(&failed),
        Err("own ended with exit status: 3".to_owned())
    );
    let killed = answering(&scratch, "kill -KILL $$");
    let reason = ask(&killed).expect_err("a signal's end");
    assert!(reason.starts_with("own ended with signal: 9"), "{reason}");
    let absent = scratch.0.join("absent");
    let reason = ask(absent.to_str().expect("UTF-8")).expect_err("no program");
    assert!(reason.starts_with("own does not start: "), "{reason}");
    let nowhere = scratch.0.join("nowhere");
    let nowhere = nowhere.to_str().expect("UTF-8");
    let reason = asked(&said, "--word", nowhere, "own", (later(), &quiet), &PATIENT);
    let reason = reason.expect_err("no working directory");
    assert!(reason.starts_with("own does not start: "), "{reason}");
}

#[test]
fn an_asked_program_that_runs_at_its_bound_or_at_a_signal_is_stopped_and_refused() {
    let scratch = Scratch::new("measure-raw-children-asked-late");
    let stalled = answering(&scratch, "echo line; exec sleep 600");
    let quiet = Interrupt::new();
    let reason = asked(&stalled, "--word", ".", "own", (soon(), &quiet), &PATIENT);
    assert_eq!(
        reason,
        Err("own passed the bound the command holds it to; it ended behind SIGTERM".to_owned())
    );
    let heard = Interrupt::new();
    heard.record(libc::SIGTERM);
    let reason = asked(&stalled, "--word", ".", "own", (later(), &heard), &PATIENT);
    assert_eq!(
        reason,
        Err("signal 15 arrived while own ran; it ended behind SIGTERM".to_owned())
    );
    let deaf = answering(&scratch, "trap '' TERM; echo line; exec sleep 600");
    let brief = Patience {
        term: Duration::from_millis(500),
        ..PATIENT
    };
    let trapped = Instant::now() + Duration::from_secs(5);
    let reason = asked(&deaf, "--word", ".", "own", (trapped, &quiet), &brief);
    assert_eq!(
        reason,
        Err(
            "own passed the bound the command holds it to; it ended behind the command's \
             SIGKILL"
                .to_owned()
        )
    );
}

#[test]
fn a_start_that_passes_its_bound_is_left_on_its_thread_which_stops_the_child_it_hands_back() {
    let made = Made::default();
    let seen = made.clone();
    let (release, gate) = mpsc::channel::<()>();
    let start = move || {
        released(&gate)?;
        let mut child = Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .spawn()?;
        seen.pin(&mut child)?;
        Ok(child)
    };
    let (refused, starts) =
        gated(move |starts| launched(start, "own", soon(), &Interrupt::new(), &PATIENT, starts));
    let Err(reason) = refused else {
        panic!("a start behind its bound is refused");
    };
    assert_eq!(
        reason,
        "the start of the supervisor of own did not return by the bound the command holds own \
         to; the command left the start on its thread, which stops a supervisor that the start \
         still hands back"
    );
    assert!(starts.out(), "the left start runs on its thread");
    let _ = release.send(());
    let reaped = || Ok((made.held()? == Some(Held::Gone)).then_some(()));
    let stopped = process::polled(Duration::from_secs(60), POLL, &|| false, reaped);
    assert_eq!(
        stopped.expect("the poll runs"),
        Some(()),
        "the child the late start handed back is stopped and reaped"
    );
    settled(&starts);
    assert_eq!(
        starts.unstopped(),
        Vec::<String>::new(),
        "a stop that ended the child behind SIGTERM leaves no reason"
    );
}

/// `reaped` waits for the end of the child `id` that a case made and left unreaped, and reaps
/// it.
fn reaped(id: u32) {
    let ended = || Ok(matches!(process::held(id)?, Held::Ended(_)).then_some(()));
    let ended = process::polled(Duration::from_secs(60), POLL, &|| false, ended);
    assert_eq!(ended.expect("the poll runs"), Some(()), "the child ends");
    let own = libc::pid_t::try_from(id).expect("an id");
    let mut status: libc::c_int = 0;
    // SAFETY: `status` is a live `c_int` that `waitpid` writes for the child it reaps.
    let reaped = unsafe { libc::waitpid(own, &mut status, libc::WNOHANG) };
    assert_eq!(reaped, own, "the case reaps the child it made");
}

fn settled(starts: &Starts) {
    let ended = || Ok((!starts.out()).then_some(()));
    let ended = process::polled(Duration::from_secs(60), POLL, &|| false, ended);
    assert_eq!(
        ended.expect("the poll runs"),
        Some(()),
        "the thread of the left start ends"
    );
}

#[test]
fn a_left_start_s_thread_stops_by_its_id_a_supervisor_with_no_process_descriptor_that_answers() {
    let scratch = Scratch::new("measure-raw-children-late-unopened");
    type Opener = fn(u32) -> io::Result<OwnedFd>;
    let refused: Opener = |_| Err(io::Error::from_raw_os_error(libc::EMFILE));
    let other: Opener = |_| File::open("/dev/null").map(OwnedFd::from);
    let rows = [
        ("an open that fails", refused),
        ("a descriptor of no process", other),
    ];
    for (at, (row, open)) in rows.into_iter().enumerate() {
        let set = scratch.0.join(format!("set-{at}"));
        let mark = scratch.0.join(format!("term-{at}"));
        let made = Made::default();
        let (seen, ready_at, term_at) = (made.clone(), set.clone(), mark.clone());
        let (release, gate) = mpsc::channel::<()>();
        let start = move || {
            released(&gate)?;
            let script = format!("trap 'echo term > \"$2\"; exit 0' TERM; : > \"$1\"; {LOOP}");
            let mut child = shell(&script, &[&ready_at, &term_at], Stdio::null());
            seen.pin(&mut child)?;
            ready(&ready_at);
            Ok(child)
        };
        let (refused, starts) = gated(move |starts| {
            let quiet = Interrupt::new();
            launched_by(start, "own", soon(), &quiet, &PATIENT, starts, open)
        });
        let Err(reason) = refused else {
            panic!("{row}: a start behind its bound is refused");
        };
        assert!(starts.out(), "{row}: {reason}");
        let _ = release.send(());
        settled(&starts);
        let held = made.held().expect("the kernel answers");
        assert!(held.is_some(), "{row}: the start handed back a child");
        assert_eq!(
            fs::read_to_string(&mark).ok().as_deref(),
            Some("term\n"),
            "{row}: the supervisor got SIGTERM by its id"
        );
        assert_eq!(
            held,
            Some(Held::Gone),
            "{row}: the thread reaped the supervisor ahead of its end"
        );
        assert_eq!(
            starts.unstopped(),
            Vec::<String>::new(),
            "{row}: a stop that ended the supervisor leaves no reason"
        );
    }
}

#[test]
fn the_reason_of_a_late_stop_that_fails_is_read_once_behind_the_end_of_its_thread() {
    let scratch = Scratch::new("measure-raw-children-late-failed");
    let set = scratch.0.join("a set");
    let bystander = Bystander::sleeping();
    let handle = bystander
        .1
        .try_clone()
        .expect("the bystander's descriptor is copied");
    // The descriptor names another child of the case, so both signals of the stop reach that
    // child and the supervisor runs through both waits.
    let open = move |_: u32| handle.try_clone();
    let made = Arc::new(AtomicU32::new(0));
    let (seen, ready_at) = (Arc::clone(&made), set.clone());
    let (release, gate) = mpsc::channel::<()>();
    let start = move || {
        released(&gate)?;
        let child = shell(&format!(": > \"$1\"; {LOOP}"), &[&ready_at], Stdio::null());
        ready(&ready_at);
        seen.store(child.id(), Ordering::Release);
        Ok(child)
    };
    let patience = Patience {
        term: Duration::from_millis(200),
        kill: Duration::from_millis(200),
        ..PATIENT
    };
    let (refused, starts) = gated(move |starts| {
        let quiet = Interrupt::new();
        launched_by(start, "own", soon(), &quiet, &patience, starts, open)
    });
    let Err(reason) = refused else {
        panic!("a start behind its bound is refused");
    };
    assert!(starts.out(), "{reason}");
    assert_eq!(
        starts.unstopped(),
        Vec::<String>::new(),
        "a thread that still runs gives no reason"
    );
    let _ = release.send(());
    settled(&starts);
    assert_eq!(
        starts.unstopped(),
        [
            "the supervisor that the left start of own handed back is not stopped: own still \
             runs 0 s behind its SIGKILL"
        ]
    );
    assert_eq!(
        starts.unstopped(),
        Vec::<String>::new(),
        "a reason is read once"
    );
    let ended = reaped_through(&bystander.1).expect("the kernel answers");
    assert!(
        matches!(ended, Held::Ended(signal) if signal < 0),
        "the stop's signals ended the bystander: {ended:?}"
    );
    let id = made.load(Ordering::Acquire);
    assert_eq!(
        process::held(id).expect("the kernel answers"),
        Held::Running,
        "the supervisor got no signal"
    );
    fs::remove_file(&set).expect("the supervisor's mark goes");
    reaped(id);
}

#[test]
fn a_signal_reads_as_ignored_under_sig_ign_alone() {
    let signal = libc::SIGWINCH;
    // SAFETY: `signal` sets the disposition of SIGWINCH, which leaves the process running under
    // both dispositions the case sets, and the case sets back the one it found.
    let found = unsafe { libc::signal(signal, libc::SIG_IGN) };
    assert_ne!(found, libc::SIG_ERR);
    let under_ign = ignored(signal).map_err(|error| error.kind());
    // SAFETY: as above.
    assert_ne!(
        unsafe { libc::signal(signal, libc::SIG_DFL) },
        libc::SIG_ERR
    );
    let under_dfl = ignored(signal).map_err(|error| error.kind());
    // SAFETY: as above.
    assert_ne!(unsafe { libc::signal(signal, found) }, libc::SIG_ERR);
    assert_eq!(under_ign, Ok(true));
    assert_eq!(under_dfl, Ok(false));
    let none = ignored(-1).map_err(|error| error.raw_os_error());
    assert_eq!(none, Err(Some(libc::EINVAL)), "a number of no signal");
}

#[test]
fn a_start_is_cut_by_a_recorded_signal_and_one_inside_its_bound_hands_its_child_over() {
    let interrupt = Arc::new(Interrupt::new());
    interrupt.record(libc::SIGTERM);
    let opened = Arc::new(AtomicBool::new(false));
    let (heard, passed) = (Arc::clone(&interrupt), Arc::clone(&opened));
    let (release, gate) = mpsc::channel::<()>();
    let slow = move || {
        released(&gate)?;
        passed.store(true, Ordering::Release);
        Err(io::Error::from_raw_os_error(libc::ENOENT))
    };
    let (refused, starts) =
        gated(move |starts| launched(slow, "own", far(), &heard, &PATIENT, starts));
    let Err(reason) = refused else {
        panic!("a start behind a recorded signal is refused");
    };
    assert!(reason.starts_with(CUT), "{reason}");
    assert!(starts.out(), "the thread of the cut start still runs");
    let _ = release.send(());
    let ended = || Ok((!starts.out()).then_some(()));
    let ended = process::polled(Duration::from_secs(60), POLL, &|| false, ended);
    assert_eq!(
        ended.expect("the poll runs"),
        Some(()),
        "the thread of a cut start ends once the start has failed"
    );
    assert!(
        opened.load(Ordering::Acquire),
        "the start left its gate at the case's message"
    );

    let starts = Starts::default();
    let quick = || Command::new("true").stdin(Stdio::null()).spawn();
    let Ok((mut child, alive)) =
        launched(quick, "own", later(), &Interrupt::new(), &PATIENT, &starts)
    else {
        panic!("a start inside its bound hands its child over");
    };
    assert!(child.wait().expect("the child is reaped").success());
    drop(alive);

    let absent = || Err(io::Error::from_raw_os_error(libc::ENOENT));
    let Err(reason) = launched(absent, "own", later(), &Interrupt::new(), &PATIENT, &starts) else {
        panic!("a start that fails is refused");
    };
    let error = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        reason,
        format!("the supervisor of own does not start: {error}")
    );
    assert!(
        !starts.out(),
        "a start that returns to its caller is left on no thread"
    );
}

#[test]
fn the_last_wait_calls_no_wait_while_a_left_start_s_thread_runs_and_refuses_one_at_its_end() {
    let interrupt = Arc::new(Interrupt::new());
    interrupt.record(libc::SIGTERM);
    let opened = Arc::new(AtomicBool::new(false));
    let (heard, passed) = (Arc::clone(&interrupt), Arc::clone(&opened));
    let (release, gate) = mpsc::channel::<()>();
    let start = move || {
        released(&gate)?;
        passed.store(true, Ordering::Release);
        Err(io::Error::from_raw_os_error(libc::ENOENT))
    };
    let (refused, starts) =
        gated(move |starts| launched(start, "own", far(), &heard, &PATIENT, starts));
    let Err(reason) = refused else {
        panic!("a start behind a recorded signal is refused");
    };
    assert!(reason.starts_with(CUT), "{reason}");
    let calls = std::cell::Cell::new(0_u32);
    let mut waits = [Wait::Running, Wait::Reaped, Wait::Childless].into_iter();
    let mut wait = || {
        calls.set(calls.get() + 1);
        Ok(waits.next().expect("no wait behind the childless answer"))
    };
    let (begun, grace) = (Instant::now(), Duration::from_millis(100));
    let reason = reaped_to(
        later(),
        &interrupt,
        (grace, Duration::ZERO),
        &starts,
        &mut wait,
    )
    .expect_err("the start is out at the end of the grace");
    assert_eq!(
        reason,
        "the thread of a start the command left still runs 0 s behind signal 15: the start has \
         not returned, or the thread still stops the supervisor the start handed back, so that \
         supervisor may run; the command reaped no process of the run"
    );
    assert_eq!(
        calls.get(),
        0,
        "a wait for any child ran with the start out"
    );
    assert!(begun.elapsed() >= grace, "{:?}", begun.elapsed());

    let _ = release.send(());
    let alone = reaped_to(
        later(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &starts,
        &mut wait,
    );
    assert_eq!(
        alone,
        Ok(1),
        "behind the thread's end the wait reads the children"
    );
    assert_eq!(calls.get(), 3);
    assert!(
        opened.load(Ordering::Acquire),
        "the start left its gate at the case's message"
    );
}

#[test]
fn the_last_wait_runs_no_wait_until_a_left_start_s_thread_has_stopped_the_child_it_hands_back() {
    let interrupt = Arc::new(Interrupt::new());
    interrupt.record(libc::SIGTERM);
    let heard = Arc::clone(&interrupt);
    let made = Made::default();
    let seen = made.clone();
    let (release, gate) = mpsc::channel::<()>();
    let start = move || {
        released(&gate)?;
        let mut child = Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .spawn()?;
        seen.pin(&mut child)?;
        Ok(child)
    };
    let (refused, starts) =
        gated(move |starts| launched(start, "own", far(), &heard, &PATIENT, starts));
    let Err(reason) = refused else {
        panic!("a start behind a recorded signal is refused");
    };
    assert!(reason.starts_with(CUT), "{reason}");
    let mut wait = || {
        let held = made.held()?;
        assert!(
            held.is_some(),
            "a wait for any child ran ahead of the start's return"
        );
        assert_eq!(
            held,
            Some(Held::Gone),
            "a wait ran while the thread held its child"
        );
        Ok(Wait::Childless)
    };
    let out = reaped_to(
        soon(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &starts,
        &mut wait,
    )
    .expect_err("the start is out at the bound");
    assert!(out.starts_with(STILL_OUT), "{out}");
    let _ = release.send(());
    let alone = reaped_to(
        later(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &starts,
        &mut wait,
    );
    assert_eq!(alone, Ok(0));
    assert_eq!(
        starts.unstopped(),
        Vec::<String>::new(),
        "a stop that ended the child behind SIGTERM leaves no reason"
    );
}

/// A gate error makes `held_true` reap `true`, which exits by itself, and return that error.
///
/// # Errors
///
/// If SIGCHLD is ignored or carries `SA_NOCLDWAIT`, `held_true` returns an error before spawning.
fn held_true(made: &Made, gate: &mpsc::Receiver<()>) -> io::Result<Child> {
    held_true_at(made, exiting, || released(gate))
}

fn exiting() -> io::Result<Child> {
    Command::new("true").stdin(Stdio::null()).spawn()
}

fn held_true_at(
    made: &Made,
    spawn: impl FnOnce() -> io::Result<Child>,
    gate: impl FnOnce() -> io::Result<()>,
) -> io::Result<Child> {
    process::refuse_ignored_sigchld().map_err(io::Error::other)?;
    let mut child = spawn()?;
    made.pin(&mut child)?;
    if let Err(error) = gate() {
        let _ = made.reap();
        return Err(error);
    }
    Ok(child)
}

#[test]
fn a_start_whose_gate_errs_reaps_its_child_and_returns_the_gate_s_error() {
    let made = Made::default();
    let (release, gate) = mpsc::channel::<()>();
    drop(release);
    let refused = held_true(&made, &gate).expect_err("no case holds the gate");
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionAborted);
    assert_eq!(
        made.held().expect("the kernel answers"),
        Some(Held::Gone),
        "the start reaped the child it made"
    );
}

#[test]
fn a_child_whose_process_descriptor_does_not_open_behind_its_spawn_is_ended_and_reaped() {
    let sleeper = || {
        Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .spawn()
    };
    let refused = |_: u32| Err(io::Error::from_raw_os_error(libc::EMFILE));
    let mut watched = None;
    let watching = || {
        let child = sleeper()?;
        watched = Some(process::pidfd(child.id())?);
        Ok(child)
    };
    let unopened = Bystander::opened(watching, refused).err();
    assert_eq!(
        unopened.and_then(|error| error.raw_os_error()),
        Some(libc::EMFILE)
    );
    let watched = watched.expect("the bystander's spawn ran");
    assert_eq!(
        held_through(&watched).expect("the kernel answers"),
        Held::Gone,
        "the bystander is ended and reaped"
    );

    let made = Made::default();
    let mut child = sleeper().expect("the child starts");
    let watched = process::pidfd(child.id()).expect("the case's own descriptor opens");
    let unpinned = made.pin_by(&mut child, refused).err();
    assert_eq!(
        unpinned.and_then(|error| error.raw_os_error()),
        Some(libc::EMFILE)
    );
    assert_eq!(
        held_through(&watched).expect("the kernel answers"),
        Held::Gone,
        "the child is ended and reaped"
    );
    assert_eq!(made.held().expect("the kernel answers"), None);
}

#[test]
fn a_pinned_child_is_read_through_its_descriptor_and_left_to_its_holder() {
    let (reaped, ()) = pinned(|_| ());
    assert_eq!(
        reaped,
        Held::Ended(0),
        "the reads left the status to its holder"
    );
}

/// `pinned` calls `reused` with the id of its pinned child once the pin reads the child's end,
/// ahead of the holder's reap, and returns what the reap finds and what `reused` gives.
fn pinned<T>(reused: impl FnOnce(u32) -> T) -> (Held, T) {
    process::refuse_ignored_sigchld().expect("the case needs a waitable SIGCHLD");
    let made = Made::default();
    assert_eq!(made.held().expect("the kernel answers"), None);
    let spawned = Command::new("true").stdin(Stdio::null()).spawn();
    let mut child = spawned.expect("the child starts");
    made.pin(&mut child).expect("the child is pinned");
    let ended = || Ok(matches!(made.held()?, Some(Held::Ended(_))).then_some(()));
    let ended = process::polled(Duration::from_secs(60), POLL, &|| false, ended);
    assert_eq!(ended.expect("the poll runs"), Some(()), "the child ends");
    let planted = reused(child.id());
    let reaped = made.reap().expect("the kernel answers");
    assert_eq!(
        made.held().expect("the kernel answers"),
        Some(Held::Gone),
        "behind its reap the descriptor names no child of the process"
    );
    (reaped.expect("the child is pinned"), planted)
}

const REAPING: [(libc::sighandler_t, libc::c_int, &str); 2] = [
    (libc::SIG_IGN, 0, process::SIGCHLD_IGNORED),
    (
        libc::SIG_DFL,
        libc::SA_NOCLDWAIT,
        process::SIGCHLD_NOCLDWAIT,
    ),
];

/// `reran_alone` returns true in the dedicated test process of the case `name`, which may set
/// SIGCHLD's action. Otherwise, `reran_alone` reruns the case in a dedicated process and returns
/// false after the case passes.
fn reran_alone(name: &str, role: &str) -> bool {
    let test = crate::restart::case_id(module_path!(), name);
    if crate::restart::started_alone(role, &test).is_some() {
        return true;
    }
    let executable = Command::new(std::env::current_exe().expect("the test executable"));
    crate::restart::rerun(executable, module_path!(), name, role);
    false
}

const REAPED_ROLE: &str = "KESTRIKE_MEASURE_RAW_CHILDREN_REAPED";

/// The gate is open before the call, so a `held_true` that spawns returns its child.
#[test]
fn a_start_held_at_its_gate_starts_no_child_under_a_sigchld_action_that_reaps_it() {
    const NAME: &str =
        "a_start_held_at_its_gate_starts_no_child_under_a_sigchld_action_that_reaps_it";
    if !reran_alone(NAME, REAPED_ROLE) {
        return;
    }
    for (handler, flags, sentence) in REAPING {
        crate::restart::sigchld_set(handler, flags).expect("the action is set");
        let made = Made::default();
        let (release, gate) = mpsc::channel::<()>();
        release.send(()).expect("the gate stands");
        let spawned = std::cell::Cell::new(false);
        let spawn = || {
            spawned.set(true);
            exiting()
        };
        let started = held_true_at(&made, spawn, || released(&gate));
        assert_eq!(
            started
                .map(|child| child.id())
                .map_err(|error| error.to_string()),
            Err(sentence.to_owned()),
            "the fixture refuses ahead of its spawn"
        );
        assert!(!spawned.get(), "{sentence}: the fixture ran its spawn");
        assert_eq!(
            made.held().expect("the kernel answers"),
            None,
            "{sentence}: the fixture started a child"
        );
    }
}

const BYSTANDER_ROLE: &str = "KESTRIKE_MEASURE_RAW_CHILDREN_BYSTANDER";

#[test]
fn a_bystander_starts_no_child_under_a_sigchld_action_that_reaps_it() {
    const NAME: &str = "a_bystander_starts_no_child_under_a_sigchld_action_that_reaps_it";
    if !reran_alone(NAME, BYSTANDER_ROLE) {
        return;
    }
    for (handler, flags, sentence) in REAPING {
        crate::restart::sigchld_set(handler, flags).expect("the action is set");
        let spawned = std::cell::Cell::new(false);
        let started = Bystander::of(|| {
            spawned.set(true);
            Command::new("sleep")
                .arg("600")
                .stdin(Stdio::null())
                .spawn()
        });
        assert_eq!(
            started
                .map(|bystander| bystander.0)
                .map_err(|error| error.to_string()),
            Err(sentence.to_owned()),
            "the fixture refuses under the action"
        );
        assert!(!spawned.get(), "{sentence}: the fixture ran its spawn");
    }
}

#[test]
fn the_thread_of_a_left_start_is_the_one_waiter_of_the_child_it_hands_back() {
    one_waiter(|_, _| ());
}

/// `one_waiter` calls `reused` with the id of the start's child once the case has opened the
/// gate, ahead of the last wait, and returns what `reused` gives.
fn one_waiter<T>(reused: impl FnOnce(&Starts, u32) -> T) -> T {
    let made = Made::default();
    let opened = Arc::new(AtomicBool::new(false));
    let (seen, passed) = (made.clone(), Arc::clone(&opened));
    let (release, gate) = mpsc::channel::<()>();
    let start = move || {
        let child = held_true(&seen, &gate)?;
        passed.store(true, Ordering::Release);
        Ok(child)
    };
    let (refused, starts) =
        gated(move |starts| launched(start, "own", soon(), &Interrupt::new(), &PATIENT, starts));
    let Err(reason) = refused else {
        panic!("a start behind its bound is refused");
    };
    assert!(starts.out(), "{reason}");
    let zombie = || Ok(matches!(made.held()?, Some(Held::Ended(_))).then_some(()));
    let zombie = process::polled(Duration::from_secs(60), POLL, &|| false, zombie);
    assert_eq!(
        zombie.expect("the poll runs"),
        Some(()),
        "the child of the held start ended and stays unreaped"
    );
    let mut probe = || -> io::Result<Wait> {
        panic!(
            "a wait ran where the last wait refuses a start that is out at its bound; the start \
             reads out: {}",
            starts.out()
        )
    };
    let out = reaped_to(
        soon(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &starts,
        &mut probe,
    )
    .expect_err("the start is out at the bound");
    assert!(out.starts_with(STILL_OUT), "{out}");
    assert!(
        matches!(made.held(), Ok(Some(Held::Ended(_)))),
        "the child stays unreaped while its start is held"
    );
    let _ = release.send(());
    let planted = reused(&starts, made.id().expect("the start pinned its child"));
    let mut wait = || {
        assert!(!starts.out(), "a wait ran with the start out");
        match made.held()? {
            None | Some(Held::Gone) => Ok(Wait::Childless),
            Some(Held::Running) => Ok(Wait::Running),
            Some(Held::Ended(_)) => panic!(
                "the thread of the start ended with its child unreaped, so the last wait is \
                 a second waiter of that child"
            ),
        }
    };
    let alone = reaped_to(
        later(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &starts,
        &mut wait,
    );
    assert_eq!(
        alone,
        Ok(0),
        "the last wait finds the child reaped by the thread that held it"
    );
    assert!(
        opened.load(Ordering::Acquire),
        "the start left its gate at the case's message"
    );
    assert_eq!(
        made.held().expect("the kernel answers"),
        Some(Held::Gone),
        "the thread reaped the child it held"
    );
    assert_eq!(
        starts.unstopped(),
        Vec::<String>::new(),
        "the thread's stop of the child it held leaves no reason"
    );
    planted
}

const PARENT_NS: &str = "KESTRIKE_MEASURE_RAW_CHILDREN_PARENT_NS";

fn renumbered(name: &str) -> bool {
    const UNSHARE: &str = "unshare -Urpf --kill-child --";
    let here = fs::read_link("/proc/self/ns/pid").expect("the pid namespace has a link");
    if let Some(parent) = std::env::var_os(PARENT_NS) {
        assert_ne!(
            here.as_os_str(),
            parent,
            "the case runs in a pid namespace of its own"
        );
        return true;
    }
    let mut probe = Command::new("sh");
    let written = format!("exec {UNSHARE} sh -c 'echo 1 > /proc/sys/kernel/ns_last_pid'");
    probe.args(["-c", &written]);
    let probe = crate::restart::bounded(probe, Duration::from_secs(30));
    if !probe.status.success() {
        eprintln!(
            "skipped: {name}: the host gave no user and pid namespace whose next id a case \
             sets: {}",
            String::from_utf8_lossy(&probe.stderr).trim()
        );
        return false;
    }
    let test = crate::restart::case_id(module_path!(), name);
    let mut words = UNSHARE.split(' ');
    let mut run = Command::new(words.next().expect("the program"));
    run.args(words)
        .arg(std::env::current_exe().expect("the test executable has a path"))
        .args(["--exact", &test, "--nocapture"])
        .env(PARENT_NS, &here);
    let run = crate::restart::bounded(run, Duration::from_secs(120));
    let output = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && output.contains("1 passed"),
        "{output}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    false
}

/// `decoy_at` starts `program` as a child at `id`, an id the kernel has released, in the pid
/// namespace of a process that `renumbered` started.
fn decoy_at(id: u32, program: &str, arguments: &[&str]) -> Bystander {
    let last = id.checked_sub(1).expect("a child's id is above 0");
    fs::write("/proc/sys/kernel/ns_last_pid", last.to_string())
        .expect("the namespace sets its last id");
    let spawned = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .spawn();
    let mut decoy = spawned.expect("the decoy starts");
    assert_eq!(decoy.id(), id, "the kernel gives the released id again");
    let descriptor = opened_on(&mut decoy, process::pidfd);
    Bystander(id, descriptor.expect("the decoy's descriptor opens"))
}

fn ended_decoy_at(id: u32) -> Bystander {
    let decoy = decoy_at(id, "true", &[]);
    let ended = || Ok(matches!(held_through(&decoy.1)?, Held::Ended(_)).then_some(()));
    let ended = process::polled(Duration::from_secs(60), POLL, &|| false, ended);
    assert_eq!(ended.expect("the poll runs"), Some(()), "the decoy ends");
    decoy
}

#[test]
fn one_waiter_s_wait_leaves_a_child_that_took_the_id_of_the_child_the_start_s_thread_reaped() {
    const NAME: &str =
        "one_waiter_s_wait_leaves_a_child_that_took_the_id_of_the_child_the_start_s_thread_reaped";
    if !renumbered(NAME) {
        return;
    }
    let decoy = one_waiter(|starts, id| {
        settled(starts);
        ended_decoy_at(id)
    });
    assert_eq!(
        reaped_through(&decoy.1).expect("the kernel answers"),
        Held::Ended(0),
        "the case's wait left the decoy to its holder"
    );
}

#[test]
fn a_reap_behind_the_read_of_a_child_s_end_leaves_a_child_that_took_the_id() {
    const NAME: &str = "a_reap_behind_the_read_of_a_child_s_end_leaves_a_child_that_took_the_id";
    if !renumbered(NAME) {
        return;
    }
    let (reaped, decoy) = pinned(|id| {
        self::reaped(id);
        ended_decoy_at(id)
    });
    assert_eq!(
        reaped_through(&decoy.1).expect("the kernel answers"),
        Held::Ended(0),
        "the holder's reap left the decoy to its holder"
    );
    assert_eq!(
        reaped,
        Held::Gone,
        "a second wait reaped the pinned child behind the read of its end"
    );
}

#[test]
fn a_reap_through_a_descriptor_leaves_a_child_that_took_the_id_its_wait_freed() {
    const NAME: &str = "a_reap_through_a_descriptor_leaves_a_child_that_took_the_id_its_wait_freed";
    if !renumbered(NAME) {
        return;
    }
    let spawned = || Command::new("true").stdin(Stdio::null()).spawn();
    let child = Bystander::of(spawned).expect("the child starts");
    let mut decoy = None;
    // When `wait` consumes the child's end, the decoy takes the child's id before `wait`
    // returns. A later wait by that id reaps the decoy.
    let wait = |descriptor: &OwnedFd| {
        let reaped = consumed(descriptor)?;
        if matches!(reaped, Some(Held::Ended(_))) {
            decoy = Some(ended_decoy_at(child.0));
        }
        Ok(reaped)
    };
    let reaped = reaped_by(&child.1, wait).expect("the kernel answers");
    assert_eq!(reaped, Held::Ended(0), "the reap gives the end it consumed");
    let decoy = decoy.expect("the reap's wait found the child's end");
    assert_eq!(
        reaped_through(&decoy.1).expect("the kernel answers"),
        Held::Ended(0),
        "the reap left the decoy to its holder"
    );
}

#[test]
fn a_gate_error_leaves_a_child_that_took_the_id_of_the_start_s_reaped_child() {
    const NAME: &str = "a_gate_error_leaves_a_child_that_took_the_id_of_the_start_s_reaped_child";
    if !renumbered(NAME) {
        return;
    }
    let made = Made::default();
    let mut decoy = None;
    let gate = || {
        let id = made.id().expect("the start pinned its child");
        reaped(id);
        decoy = Some(decoy_at(id, "sleep", &["600"]));
        Err(io::Error::from(io::ErrorKind::ConnectionAborted))
    };
    let refused = held_true_at(&made, exiting, gate).expect_err("the gate errs");
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionAborted);
    let decoy = decoy.expect("the gate ran");
    assert_eq!(
        held_through(&decoy.1).expect("the kernel answers"),
        Held::Running,
        "the gate error left the decoy running"
    );
    assert_eq!(made.held().expect("the kernel answers"), Some(Held::Gone));
}

#[test]
fn a_bystander_s_drop_leaves_a_child_that_took_its_reaped_id() {
    const NAME: &str = "a_bystander_s_drop_leaves_a_child_that_took_its_reaped_id";
    if !renumbered(NAME) {
        return;
    }
    let bystander = Bystander::sleeping();
    let id = bystander.0;
    process::killed_through(&bystander.1).expect("a stop ends the bystander");
    reaped(id);
    assert_eq!(
        held_through(&bystander.1).expect("the kernel answers"),
        Held::Gone
    );
    let decoy = decoy_at(id, "sleep", &["600"]);
    drop(bystander);
    assert_eq!(
        held_through(&decoy.1).expect("the kernel answers"),
        Held::Running,
        "the drop left the decoy running"
    );
}

#[test]
fn the_last_wait_gives_a_left_start_s_thread_a_stop_s_patience_ahead_of_a_signal_s_grace() {
    let scratch = Scratch::new("measure-raw-children-late");
    let set = scratch.0.join("a set");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let starts = Starts::default();
    let patience = Patience {
        term: Duration::from_millis(400),
        ..PATIENT
    };
    let made = Arc::new(AtomicU32::new(0));
    let (mark, seen) = (set.clone(), Arc::clone(&made));
    let (release, gate) = mpsc::channel::<()>();
    let start = move || {
        let script = format!("trap '' TERM; : > \"$1\"; {LOOP}");
        let child = shell(&script, &[&mark], Stdio::null());
        ready(&mark);
        seen.store(child.id(), Ordering::Release);
        // The limit is below the launch's bound: a launch that waits on this start fails the case.
        let _ = gate.recv_timeout(Duration::from_secs(45));
        Ok(child)
    };
    let asked = Instant::now();
    let Err(reason) = launched(start, "own", later(), &interrupt, &patience, &starts) else {
        panic!("a start behind a recorded signal is refused");
    };
    assert!(asked.elapsed() < Duration::from_secs(30), "{reason}");
    let mut wait = || Ok(Wait::Childless);
    let (grace, stop) = (Duration::from_millis(50), Duration::from_secs(30));
    let begun = Instant::now();
    drop(release);
    let alone = reaped_to(later(), &interrupt, (grace, stop), &starts, &mut wait);
    assert_eq!(alone, Ok(0), "{reason}");
    assert!(begun.elapsed() >= grace, "{:?}", begun.elapsed());
    let id = made.load(Ordering::Acquire);
    assert_eq!(
        process::held(id).expect("the kernel answers"),
        Held::Gone,
        "the thread's SIGKILL ended the supervisor that ignored its SIGTERM"
    );
    assert_eq!(
        starts.unstopped(),
        [
            "the supervisor that the left start of own handed back: its supervisor ended \
             behind the command's SIGKILL, so the supervisor's own stop of the step may be \
             unfinished and the step may still run"
        ],
        "a late stop that ends behind SIGKILL is the command's to say"
    );
}

#[test]
fn the_last_wait_reads_its_bound_and_the_recorded_signals_behind_each_reap() {
    let calls = std::cell::Cell::new(0_u32);
    let mut stream = || {
        calls.set(calls.get() + 1);
        assert!(calls.get() < 1_000, "the wait passed its bound");
        Ok(Wait::Reaped)
    };
    let past = Instant::now();
    let none = Starts::default();
    let reason = reaped_to(
        past,
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &none,
        &mut stream,
    )
    .expect_err("a child still ends at the bound");
    assert!(
        reason.starts_with(
            "a process of the run outlived the bound: the command reaped 2 of the processes"
        ),
        "{reason}"
    );
    assert_eq!(calls.get(), 2, "one reap, and one more wait at the bound");

    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let begun = Instant::now();
    let grace = Duration::from_millis(100);
    calls.set(0);
    let mut stream = || {
        calls.set(calls.get() + 1);
        assert!(
            begun.elapsed() < Duration::from_secs(30),
            "the wait passed the signal's grace"
        );
        Ok(Wait::Reaped)
    };
    let reason = reaped_to(
        later(),
        &interrupt,
        (grace, Duration::ZERO),
        &none,
        &mut stream,
    )
    .expect_err("the grace ends the wait");
    assert!(
        reason.contains(" still run 0 s behind signal 15; "),
        "{reason}"
    );
    assert!(begun.elapsed() >= grace, "{:?}", begun.elapsed());

    let mut ended = [Wait::Reaped, Wait::Childless].into_iter();
    let mut last = || Ok(ended.next().expect("no wait behind the childless answer"));
    let alone = reaped_to(
        past,
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &none,
        &mut last,
    );
    assert_eq!(alone, Ok(1), "the last child ended at the bound");

    let mut waits = [Wait::Running, Wait::Reaped, Wait::Running, Wait::Childless].into_iter();
    let mut quiet = || Ok(waits.next().expect("no wait behind the childless answer"));
    let alone = reaped_to(
        later(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &none,
        &mut quiet,
    );
    assert_eq!(alone, Ok(1));

    let mut failed = || Err(io::Error::from_raw_os_error(libc::EINVAL));
    let reason = reaped_to(
        later(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &none,
        &mut failed,
    )
    .expect_err("a failed wait is refused");
    assert!(
        reason.starts_with("the wait for the run's processes failed: "),
        "{reason}"
    );
}
