use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    Cleared, End, Grace, Kernel, Mark, REAP, Request, TIMED_OUT, UNREAD, clear, cleared, flagged,
    pinned, piped, probed, reporting, run, settled, stated, stopped, supervised, within,
};
use crate::paths::tests::Scratch;
use crate::process::{self, Environment, Held, Interrupt};

const HANG: Duration = Duration::from_secs(60);

type Reading<'a> = &'a dyn Fn(u32) -> io::Result<Held>;

fn leader(program: &str, arguments: &[&str]) -> Child {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    process::session(&mut command);
    process::exec_last(&mut command, Environment::Inherited)
        .and_then(|()| command.spawn())
        .expect("the leader starts")
}

fn ended(pid: u32) -> Held {
    let began = Instant::now();
    loop {
        let read = process::held(pid).expect("the child's state reads");
        if read != Held::Running {
            return read;
        }
        assert!(began.elapsed() < HANG, "the child {pid} runs on");
        thread::sleep(Duration::from_millis(5));
    }
}

/// `left` reads the state of the child at `id`. An `id` of 0 stands for a run in which the tool
/// signalled no group and reads as `None`: `waitid` answers `EINVAL` for the process ID 0.
fn left(id: u32) -> Option<Held> {
    (id != 0).then(|| process::held(id).expect("the child's state reads"))
}

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn requested<'a>(limit: Duration, shown: &str, command: &'a [OsString]) -> Request<'a> {
    Request {
        drain: false,
        end: None,
        stated: super::STATED,
        launch: super::LAUNCH,
        limit,
        shown: shown.to_owned(),
        program: &command[0],
        arguments: &command[1..],
    }
}

/// `behind_the_probe` treats the first PID as the probe and uses `process::held` for every read of
/// that PID. `script` receives each non-probe PID and the total number of prior calls to `script`.
fn behind_the_probe<'a>(
    script: impl Fn(u32, usize) -> io::Result<Held> + 'a,
) -> impl Fn(u32) -> io::Result<Held> + 'a {
    let (probe, given) = (Cell::new(None), Cell::new(0));
    move |pid| {
        if probe.get().unwrap_or(pid) == pid {
            probe.set(Some(pid));
            return process::held(pid);
        }
        script(pid, given.replace(given.get() + 1))
    }
}

/// With `Duration::ZERO`, the wait's single command read returns the scripted `Held::Running`. The
/// script records SIGTERM inside the last read. SIGTERM takes precedence over the last read's
/// result for both commands.
#[test]
fn a_signal_recorded_during_the_last_reading_stops_the_group_with_the_signal_s_code() {
    let rows: [&[&str]; 2] = [&["sh", "-c", "exit 5"], &["sleep", "600"]];
    let ends = rows.map(|command| {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let held = behind_the_probe(|pid, given| match (given, command[0]) {
            (0, _) => Ok(Held::Running),
            (1, "sh") => {
                interrupt.record(libc::SIGTERM);
                Ok(ended(pid))
            }
            (1, _) => {
                interrupt.record(libc::SIGTERM);
                process::held(pid)
            }
            _ => process::held(pid),
        });
        let signal = |group: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            (Kernel::REAL.signal)(group, signal)
        };
        let kernel = Kernel {
            held: &held,
            signal: &signal,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = requested(Duration::ZERO, "0", &command);
        let code = supervised(&request, &kernel, &interrupt);
        (code, sends.into_inner(), lines.into_inner())
    });
    let stopped = (
        143,
        vec![libc::SIGTERM, libc::SIGKILL],
        Vec::<String>::new(),
    );
    assert_eq!(ends, [stopped.clone(), stopped]);
}

#[test]
fn a_signal_recorded_as_the_wait_reads_the_leader_s_end_stops_the_group() {
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let held = behind_the_probe(|pid, given| {
        if given > 0 {
            return process::held(pid);
        }
        interrupt.record(libc::SIGTERM);
        Ok(ended(pid))
    });
    let signal = |group: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(group, signal)
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sh", "-c", "exit 5"]);
    let request = requested(Duration::from_secs(30), "30", &command);
    assert_eq!(supervised(&request, &kernel, &interrupt), 143);
    assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL]);
    assert_eq!(*lines.borrow(), [] as [String; 0]);
}

/// `stopped_in_the_grace` runs a drain whose grace meets the stop `stop` and asserts what the
/// supervisor does with it. The leader ignores TERM ahead of its fork, so its member ignores the
/// drain's TERM and the grace holds a running member. The pass over the group numbered `pass`
/// behind the TERM records `stop`, and each pass and pause ahead of it is a real one. The grace's
/// wait makes its first pass ahead of its first reading of the stop, whatever its clock reads, so
/// a stop at pass 1 stands at that reading and a stop at pass 2 arrives behind it, inside the
/// grace: a drain that holds no grace makes one pass and records no stop there, and a grace that
/// reads the stop once and keeps the answer goes on behind it. The second pass comes only where
/// the grace's bound has not passed at the wait's first reading of its clock, so a run at pass 2
/// requires the recorded stop where the KILL came less than `GRACE` behind the TERM. Each later
/// pass and each pause ahead of the KILL counts as a further step of the grace and returns at
/// once, the pass with the answer that no member runs: a supervisor that goes on with the grace
/// behind the stop, in one pause or in many or in passes with no pause, reaches its KILL and
/// fails the count with no wait for the grace's end. The count holds the supervisor's calls of
/// the kernel's `live` and `pause` and no wait made past them, and the probe, the launch and the
/// command's wait ahead of the drain keep their own clocks. The first pass behind the KILL
/// answers that a member runs, whatever the group holds, where less than `REAP` has passed since
/// the KILL, and the case requires a real pass that finds the group empty with the leader
/// unreaped: a supervisor that reaps its leader behind a stopped drain with no pass behind the
/// KILL, or with one whose answer it drops, fails there. Once `REAP` has passed, the wait behind
/// the KILL makes one last pass, and that pass stays a real one. The shell's job control is off,
/// so that a shell which would give a background start a group of its own keeps the member in
/// the leader's group. The member is a read of a pipe whose write end the case holds to its end,
/// with its output and error stream on the null device: nothing is written to the pipe, and a
/// member that a failed run leaves ends as the case ends. Under an exported `TMOUT` the `read` of
/// a Bash ends by itself after that many seconds, so the member runs until the KILL only where
/// the run is not held that long. The shell copies the pipe to descriptor 3 ahead of the
/// background start, which with job control off takes its input from the null device.
///
/// When `pass` is 0, the TERM's `signal` call records `stop`. `cleared` then reads the stop
/// before entering its wait, ending the grace.
fn stopped_in_the_grace(stop: libc::c_int, pass: u32) {
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, further, at_kill) = (Cell::new(0), Cell::new(0), Cell::new(None));
    let (passes, behind, emptied) = (Cell::new(0), Cell::new(0), Cell::new(None));
    let (termed, killed) = (Cell::new(None::<Instant>), Cell::new(None::<Instant>));
    let in_grace = || *sends.borrow() == [libc::SIGTERM];
    let pause = |time: Duration| {
        if in_grace() && interrupt.recorded().is_some() {
            further.set(further.get() + 1);
            return Ok(());
        }
        (Kernel::REAL.pause)(time)
    };
    let live = |leader: u32| {
        if in_grace() {
            if interrupt.recorded().is_some() {
                further.set(further.get() + 1);
                return Ok(false);
            }
            passes.set(passes.get() + 1);
            if passes.get() == pass {
                interrupt.record(stop);
            }
        }
        let scripted = killed.get().is_some_and(|at| at.elapsed() < REAP);
        if scripted && behind.replace(behind.get() + 1) == 0 {
            return Ok(true);
        }
        let runs = (Kernel::REAL.live)(leader)?;
        if killed.get().is_some() && !runs {
            emptied.set(process::held(leader).ok());
        }
        Ok(runs)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        if signal == libc::SIGTERM {
            termed.set(Some(Instant::now()));
            if pass == 0 {
                interrupt.record(stop);
            }
        }
        if signal == libc::SIGKILL {
            let leader = to.unsigned_abs();
            let member = (Kernel::REAL.live)(leader).ok();
            at_kill.set(Some((process::held(leader).ok(), member)));
            killed.set(Some(Instant::now()));
        }
        group.set(to);
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let (input, _held) = io::pipe().expect("the member's pipe is made");
    let prepare = |command: &mut Command| {
        command.stdin(input.try_clone().expect("the pipe's read end is copied"));
    };
    let kernel = Kernel {
        signal: &signal,
        live: &live,
        pause: &pause,
        prepare: &prepare,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&[
        "sh",
        "-c",
        "set +m; trap '' TERM; exec 3<&0; read -r end <&3 > /dev/null 2>&1 & exit 6",
    ]);
    let request = Request {
        drain: true,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let code = supervised(&request, &kernel, &interrupt);
    let leader = group.get().unsigned_abs();
    let run = format!("the stop {stop} recorded at pass {pass} of the grace");
    assert_eq!(
        (code, lines.into_inner()),
        (6, Vec::<String>::new()),
        "{run}"
    );
    assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL], "{run}");
    let inside = termed
        .get()
        .zip(killed.get())
        .is_some_and(|(termed, killed)| killed.duration_since(termed) < super::GRACE);
    if pass <= 1 || inside {
        assert_eq!(
            interrupt.recorded(),
            Some(stop),
            "{run}: no pass of the grace recorded it"
        );
    }
    assert_eq!(
        further.get(),
        0,
        "{run}: passes and pauses of the grace between the recorded stop and the KILL"
    );
    assert_eq!(
        at_kill.get(),
        Some((Some(Held::Ended(6)), Some(true))),
        "{run}: the leader is unreaped and the member runs at the KILL"
    );
    assert_eq!(
        emptied.get(),
        Some(Held::Ended(6)),
        "{run}: no pass behind the KILL found the group empty with the leader unreaped"
    );
    assert_eq!(
        (left(leader), (Kernel::REAL.live)(leader).ok()),
        (Some(Held::Gone), Some(false)),
        "{run}: the leader is reaped and no member of its group runs behind the return"
    );
}

/// A drain's grace ends at each signal that the tool records. The row at pass 0 records the stop
/// in the TERM's `signal` call, before `cleared` first reads it. The rows at passes 1 and 2
/// record `stop` during the corresponding wait pass. The case records the signal itself through
/// `Interrupt::record`.
#[test]
fn a_stop_recorded_inside_a_drain_s_grace_kills_the_group_with_no_further_pause() {
    stopped_in_the_grace(libc::SIGTERM, 0);
    for stop in process::SIGNALS {
        stopped_in_the_grace(stop, 1);
    }
    stopped_in_the_grace(libc::SIGTERM, 2);
}

/// The drain and deadline cases inject `EPERM` when `supervised` sends `SIGKILL`. The SIGTERM case
/// injects `EPERM` into each state reading after `SIGKILL`. Each case returns `UNREAD`.
#[test]
fn a_clearing_or_a_reap_that_fails_gives_the_code_of_an_unread_exit() {
    let rows: [(&[&str], bool, u64, bool); 3] = [
        (&["sh", "-c", "exit 5"], true, 30, false),
        (&["sleep", "600"], false, 0, false),
        (&["sleep", "600"], false, 30, true),
    ];
    let refusal = || io::Error::from_raw_os_error(libc::EPERM);
    let ends = rows.map(|(command, drain, limit, unread)| {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let group = Cell::new(0);
        let held = behind_the_probe(|pid, given| match (given, unread) {
            (0, true) => {
                interrupt.record(libc::SIGTERM);
                Ok(Held::Running)
            }
            (0, false) if limit == 0 => Ok(Held::Running),
            (_, true) if sends.borrow().contains(&libc::SIGKILL) => Err(refusal()),
            _ => process::held(pid),
        });
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            group.set(to);
            sends.borrow_mut().push(signal);
            if signal == libc::SIGKILL && !unread {
                return Err(refusal());
            }
            (Kernel::REAL.signal)(to, signal)
        };
        let kernel = Kernel {
            held: &held,
            signal: &signal,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            drain,
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &interrupt);
        // The row knows the command by the group the tool signalled, so it reaps one only behind
        // a signal.
        if unread && group.get() != 0 {
            assert!(matches!(ended(group.get().unsigned_abs()), Held::Ended(_)));
            // SAFETY: a null status pointer makes `waitpid` store nothing, and `group` holds the
            // ID of the command, which the row leaves unreaped.
            unsafe { libc::waitpid(group.get(), std::ptr::null_mut(), libc::WNOHANG) };
        }
        let named = format!("({})", group.get());
        let lines = lines.into_inner();
        let lines: Vec<String> = lines
            .iter()
            .map(|line| line.replace(&named, "(ID)"))
            .collect();
        (code, lines)
    });
    let refused = "Operation not permitted (os error 1)";
    let said = [
        vec![format!(
            "deadline: the group of sh (ID) was not cleared: {refused}"
        )],
        vec![
            "deadline: sleep passed 0; stopping it".to_owned(),
            format!("deadline: the group of sleep (ID) was not cleared: {refused}"),
        ],
        vec![format!(
            "deadline: the state of sleep (ID) cannot be read: {refused}"
        )],
    ];
    assert_eq!(ends, said.map(|lines| (UNREAD, lines)));
}

type Pass = fn() -> io::Result<bool>;

const KILL_HOLD: Duration = Duration::from_secs(2);

/// Where a run stands among the events that [`ordered`] counts between. Each event is one of
/// the group that the run's first `signal` call named, or of the process that leads that group:
/// a signal to another group, a pass over another group and a state reading of another process
/// move no phase.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Ahead of the run's first `signal` call, where no call counts.
    Unsignalled,
    /// Behind the first `signal` call, with no end of the grace shown.
    Grace,
    /// Behind the end of the grace: a TERM to the group that the kernel refused, or the first
    /// pass over the group that answered that no member runs. A later pass leaves the phase, so
    /// the count behind the end runs from the first such pass.
    GraceEnded,
    /// Behind the first KILL attempt to the group and ahead of a state reading of the process
    /// that leads it.
    Killed,
    /// Behind the first state reading of that process.
    Read,
}

/// What [`ordered`] keeps of a run's calls from its first `signal` call on: the group that call
/// named, the phase the run stands in, whether an end of the grace stood ahead of the first KILL
/// attempt, and the two counts. It keeps no call, so a run whose waits turn with no pause
/// between them adds nothing to it.
struct Order {
    group: Cell<libc::pid_t>,
    phase: Cell<Phase>,
    grace_ended_ahead_of_the_kill: Cell<bool>,
    pauses_behind_the_end_of_the_grace: Cell<usize>,
    pauses_between_the_kill_and_the_reading_behind_it: Cell<usize>,
}

impl Order {
    fn new() -> Self {
        Self {
            group: Cell::new(0),
            phase: Cell::new(Phase::Unsignalled),
            grace_ended_ahead_of_the_kill: Cell::new(false),
            pauses_behind_the_end_of_the_grace: Cell::new(0),
            pauses_between_the_kill_and_the_reading_behind_it: Cell::new(0),
        }
    }

    /// Whether `pid` is the process that leads the run's group.
    fn leads(&self, pid: u32) -> bool {
        u32::try_from(self.group.get()) == Ok(pid)
    }

    /// The run enters a `signal` call for `group`. The first such call names the run's group.
    fn signalling(&self, group: libc::pid_t) {
        if self.phase.get() == Phase::Unsignalled {
            self.group.set(group);
            self.phase.set(Phase::Grace);
        }
    }

    /// A `signal` call for `group` returned, and `taken` says whether the kernel took the
    /// signal. The first KILL attempt to the run's group ends the grace's phases, and a TERM to
    /// it ends the grace by its refusal alone.
    fn signalled(&self, group: libc::pid_t, signal: libc::c_int, taken: bool) {
        if group != self.group.get() {
            return;
        }
        match (self.phase.get(), signal) {
            (phase @ (Phase::Grace | Phase::GraceEnded), libc::SIGKILL) => {
                self.grace_ended_ahead_of_the_kill
                    .set(phase == Phase::GraceEnded);
                self.phase.set(Phase::Killed);
            }
            (Phase::Grace, libc::SIGTERM) if !taken => self.phase.set(Phase::GraceEnded),
            _ => {}
        }
    }

    /// A pass over the members of the group that `leader` leads returned, and `none_runs` says
    /// whether it answered so.
    fn passed(&self, leader: u32, none_runs: bool) {
        if none_runs && self.phase.get() == Phase::Grace && self.leads(leader) {
            self.phase.set(Phase::GraceEnded);
        }
    }

    /// The run enters a `pause` call.
    fn pausing(&self) {
        let count = match self.phase.get() {
            Phase::GraceEnded => &self.pauses_behind_the_end_of_the_grace,
            Phase::Killed => &self.pauses_between_the_kill_and_the_reading_behind_it,
            _ => return,
        };
        count.set(count.get() + 1);
    }

    /// The run enters a `held` call for `pid`.
    fn reading(&self, pid: u32) {
        if self.phase.get() == Phase::Killed && self.leads(pid) {
            self.phase.set(Phase::Read);
        }
    }

    /// The pauses ahead of the KILL that stand behind the end of the grace: behind a TERM that
    /// the kernel refused, or behind the first pass that answered that no member runs. A stop
    /// that waits on behind either makes such a pause, however long the host takes for a call.
    /// `None` says that the run attempted no KILL of its group, or that neither stood ahead of
    /// its first KILL attempt, so the calls show no end of the grace to count from: a grace
    /// that pauses to its bound and makes no such pass reads so, and so does one whose passes
    /// went over another group.
    fn pauses_behind_the_end_of_the_grace(&self) -> Option<usize> {
        let killed = matches!(self.phase.get(), Phase::Killed | Phase::Read);
        let ended = killed && self.grace_ended_ahead_of_the_kill.get();
        ended.then(|| self.pauses_behind_the_end_of_the_grace.get())
    }

    /// The pauses between the first KILL attempt to the run's group and the first state
    /// reading, behind it, of the process that leads the group. A stop reads the state of its
    /// command behind the KILL ahead of each pause of the wait that follows, so a stop that
    /// waits first makes such a pause, however long the host takes for a call. `None` says that
    /// the run attempted no KILL of its group or read no state of that process behind one.
    fn pauses_between_the_kill_and_the_reading_behind_it(&self) -> Option<usize> {
        let read = self.phase.get() == Phase::Read;
        read.then(|| self.pauses_between_the_kill_and_the_reading_behind_it.get())
    }
}

/// `ordered` runs `run` under `kernel` and has an [`Order`] follow each `held`, `live`, `pause`
/// and `signal` call of the run.
fn ordered<T>(kernel: &Kernel<'_>, run: impl FnOnce(&Kernel<'_>) -> T) -> (T, Order) {
    let order = Order::new();
    let held = |pid: u32| {
        order.reading(pid);
        (kernel.held)(pid)
    };
    let live = |leader: u32| {
        let pass = (kernel.live)(leader);
        order.passed(leader, matches!(pass, Ok(false)));
        pass
    };
    let pause = |time: Duration| {
        order.pausing();
        (kernel.pause)(time)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        order.signalling(to);
        let sent = (kernel.signal)(to, signal);
        order.signalled(to, signal, sent.is_ok());
        sent
    };
    let recording = Kernel {
        held: &held,
        signal: &signal,
        live: &live,
        pause: &pause,
        ..*kernel
    };
    let ran = run(&recording);
    (ran, order)
}

/// What a run of [`outlasted`] left.
struct Outlasted {
    code: u8,
    /// The attempted signals in order.
    sends: Vec<libc::c_int>,
    /// The lines, with the command's ID replaced.
    lines: Vec<String>,
    /// The pauses between the first line that ends in `; stopping it` and the first `SIGTERM`
    /// attempt, and `None` for a run that lacks either or that first said such a line behind a
    /// signal attempt.
    pauses_between_the_line_and_the_term: Option<usize>,
    /// The time from the first line that ends in `; stopping it` to the first `SIGTERM` attempt,
    /// and `None` for a run that lacks either.
    from_the_line_to_the_term: Option<Duration>,
    /// The time from the first `SIGTERM` attempt to the return of the last `SIGKILL` attempt. A
    /// missing attempt takes the clock reading ahead of the run in its place.
    from_the_term_to_the_kill: Duration,
    /// [`Order::pauses_behind_the_end_of_the_grace`] of the run.
    pauses_behind_the_end_of_the_grace: Option<usize>,
    /// [`Order::pauses_between_the_kill_and_the_reading_behind_it`] of the run.
    pauses_between_the_kill_and_the_reading_behind_it: Option<usize>,
    /// The passes over the command's group that began `REAP` or more behind the first state
    /// reading of the command that follows the `SIGKILL` attempt, and each pass over that group
    /// behind the attempt where no such reading followed. The tool reads the clock for its wait
    /// ahead of that reading, so its bound stands no later. A reading of another process sets
    /// no such origin, and a pass over another group is not counted.
    passes_behind_the_bound: usize,
    /// The time from the return of the last `SIGKILL` attempt, which the run holds for
    /// `KILL_HOLD`, to a clock reading taken after `supervised` returns. A missing attempt takes
    /// the clock reading ahead of the run in its place.
    from_the_kill_to_the_return: Duration,
    /// Whether `left` read the command as `Held::Gone` behind the return of `supervised`, beside
    /// the clock reading of `from_the_kill_to_the_return` and ahead of each reading of the
    /// run's [`Order`].
    reaped: bool,
}

/// Before the first `SIGKILL`, `live` reports `Ok(false)` so the grace period ends when the
/// command exits. `pass` controls the post-`SIGKILL` liveness check.
///
/// `outlasted` counts the pauses of the run that follow a line that ends in `; stopping it` while
/// the run has attempted no signal. Such a line counts only where the run said it ahead of its
/// first signal attempt, so a run that first says it behind its TERM gives `None` for that count,
/// as a run with no such line does. The pauses behind the end of the grace are those of the
/// run's [`Order`], whose `None` says that the calls show no KILL or no end of the grace ahead
/// of it, and so are the pauses between the KILL and the first state reading of the command
/// behind it, whose `None` says that the calls show no KILL or no such reading.
///
/// Beside the counts `outlasted` reads the clock at the first line that ends in `; stopping it`,
/// said ahead of a signal or behind one, at the first `SIGTERM` attempt and behind the last
/// `SIGKILL` attempt, and returns the two times between them.
fn outlasted(command: &[&str], drain: bool, refused: bool, pass: Pass) -> Outlasted {
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, killed, read) = (Cell::new(0), Cell::new(None), Cell::new(None));
    let (stopping, ahead) = (Cell::new(false), Cell::new(0));
    let (passes, late_passes) = (Cell::new(0_usize), Cell::new(0_usize));
    let (first_line, first_term) = (Cell::new(None), Cell::new(None));
    // Whether `id` is the command: the process that leads the group the run signalled.
    let leads = |id: u32| libc::pid_t::try_from(id) == Ok(group.get());
    let held = |pid: u32| {
        if killed.get().is_some() && read.get().is_none() && leads(pid) {
            read.set(Some(Instant::now()));
        }
        (Kernel::REAL.held)(pid)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sends.borrow_mut().push(signal);
        if signal == libc::SIGTERM {
            first_term.set(first_term.get().or_else(|| Some(Instant::now())));
        }
        if refused && signal == libc::SIGTERM {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        let sent = (Kernel::REAL.signal)(to, signal);
        if signal == libc::SIGKILL {
            let left = ended(to.unsigned_abs());
            assert!(matches!(left, Held::Ended(_)), "premise: {left:?}");
            thread::sleep(KILL_HOLD);
            killed.set(Some(Instant::now()));
        }
        sent
    };
    let live = |leader: u32| {
        if sends.borrow().contains(&libc::SIGKILL) {
            if leads(leader) {
                passes.set(passes.get() + 1);
                let bound = read.get().map(|read: Instant| read + REAP);
                if bound.is_some_and(|bound| Instant::now() >= bound) {
                    late_passes.set(late_passes.get() + 1);
                }
            }
            pass()
        } else {
            Ok(false)
        }
    };
    let pause = |time: Duration| {
        if stopping.get() && sends.borrow().is_empty() {
            ahead.set(ahead.get() + 1);
        }
        (Kernel::REAL.pause)(time)
    };
    let say = |line: String| {
        if line.ends_with("; stopping it") {
            first_line.set(first_line.get().or_else(|| Some(Instant::now())));
        }
        let stops = line.ends_with("; stopping it") && sends.borrow().is_empty();
        stopping.set(stopping.get() || stops);
        lines.borrow_mut().push(line);
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        live: &live,
        pause: &pause,
        say: &say,
        ..Kernel::REAL
    };
    let command = words(command);
    let limit = Duration::from_secs(if drain { 30 } else { 0 });
    let request = Request {
        drain,
        ..requested(limit, "0", &command)
    };
    let began = Instant::now();
    let (code, order) = ordered(&kernel, |kernel| {
        supervised(&request, kernel, &Interrupt::new())
    });
    let killed = killed.get().unwrap_or(began);
    let stop = first_line.get().zip(first_term.get());
    let stop = stop.map(|(said, termed)| termed.duration_since(said));
    let between = killed.duration_since(first_term.get().unwrap_or(began));
    let behind = killed.elapsed();
    let reaped = left(group.get().unsigned_abs()) == Some(Held::Gone);
    let termed = sends.borrow().contains(&libc::SIGTERM);
    let passes_behind_the_bound = match read.get() {
        Some(_) => late_passes.get(),
        None => passes.get(),
    };
    let named = format!("({})", group.get());
    let lines = lines.into_inner();
    Outlasted {
        code,
        lines: lines
            .iter()
            .map(|line| line.replace(&named, "(ID)"))
            .collect(),
        pauses_between_the_line_and_the_term: (stopping.get() && termed).then(|| ahead.get()),
        from_the_line_to_the_term: stop,
        from_the_term_to_the_kill: between,
        pauses_behind_the_end_of_the_grace: order.pauses_behind_the_end_of_the_grace(),
        pauses_between_the_kill_and_the_reading_behind_it: order
            .pauses_between_the_kill_and_the_reading_behind_it(),
        passes_behind_the_bound,
        from_the_kill_to_the_return: behind,
        reaped,
        sends: sends.into_inner(),
    }
}

/// A stop and a drain return `UNREAD` where each pass behind the SIGKILL, up to `REAP`, reads a
/// running member or fails. The stop returns `TIMED_OUT` when the pass behind the SIGKILL returns
/// `Ok(false)`.
///
/// What each row waited is read from the calls it made. A stop at the limit says its line ahead
/// of its first signal and sends its SIGTERM with no pause behind that line. The count of those
/// pauses reads `None` for a row that said no such line ahead of its first signal: the case
/// requires that of the drain's row, whose stop says no such line, and refuses it in each other
/// row. The grace ends with no pause behind a refused SIGTERM or behind the first pass that
/// finds no member. The count of those pauses reads `None` for a row whose calls show no KILL,
/// or neither of the two ahead of it, as a grace that pauses to its bound with no such pass
/// does, and every row requires `Some(0)`. The stop reads the state of its command behind the
/// KILL with no pause ahead of that reading. The count of those pauses reads `None` for a row
/// whose calls show no KILL or no state reading of its command behind it, and every row
/// requires `Some(0)`: this count alone holds a stop that pauses there first, whatever its pass
/// behind the KILL finds. The wait behind the SIGKILL lasts `REAP` where it runs to its bound
/// and takes at most two passes that began at or behind that bound.
///
/// Beside the counts each row holds the clock. A stop at the limit sends its SIGTERM less than
/// `REAP` behind its line, and the drain's row has no such line. The KILL returns less than
/// `REAP` behind the SIGTERM. The run returns `REAP` or more behind the KILL only where the row
/// wants `UNREAD`, and less than twice `REAP` behind it in every row.
#[test]
fn a_member_that_a_pass_reads_behind_the_kill_gives_the_code_of_an_unread_exit() {
    let rows: [(&[&str], bool, bool, Pass); 4] = [
        (&["sleep", "600"], false, false, || Ok(true)),
        (&["sleep", "600"], false, true, || {
            Err(io::Error::from_raw_os_error(libc::EACCES))
        }),
        (&["sh", "-c", "exit 5"], true, false, || Ok(true)),
        (&["sleep", "600"], false, false, || Ok(false)),
    ];
    let ends = thread::scope(|scope| {
        let runs = rows.map(|(command, drain, refused, pass)| {
            scope.spawn(move || outlasted(command, drain, refused, pass))
        });
        runs.map(|run| run.join().expect("the row returns"))
    });
    let limit = "deadline: sleep passed 0; stopping it".to_owned();
    let behind = format!("{} seconds behind its KILL", REAP.as_secs());
    let said = [
        (
            UNREAD,
            vec![
                limit.clone(),
                format!("deadline: a member of the group of sleep (ID) runs {behind}"),
            ],
        ),
        (
            UNREAD,
            vec![
                limit.clone(),
                "deadline: the TERM to the group of sleep (ID) was refused: Operation not \
                 permitted (os error 1); the group got its KILL"
                    .to_owned(),
                format!(
                    "deadline: the members of the group of sleep (ID) stay unread {behind}: \
                     Permission denied (os error 13)"
                ),
            ],
        ),
        (
            UNREAD,
            vec![format!(
                "deadline: a member of the group of sh (ID) runs {behind}"
            )],
        ),
        (TIMED_OUT, vec![limit]),
    ];
    let read: Vec<_> = ends
        .iter()
        .map(|left| (left.code, left.lines.clone()))
        .collect();
    assert_eq!(read, said);
    let rows = ends.into_iter().zip(said).zip(rows);
    for ((left, (wanted, said)), (_, drain, ..)) in rows {
        assert_eq!(left.sends, [libc::SIGTERM, libc::SIGKILL], "{said:?}");
        let (stop, between) = (
            left.from_the_line_to_the_term,
            left.from_the_term_to_the_kill,
        );
        let prompt = stop.map(|stop| stop < REAP);
        let late = "from the line of the stop to the first SIGTERM";
        assert_eq!(
            prompt,
            (!drain).then_some(true),
            "{late}, {stop:?}: {said:?}"
        );
        assert!(between < REAP, "{between:?}: {said:?}");
        assert_eq!(
            left.pauses_between_the_line_and_the_term,
            (!drain).then_some(0),
            "pauses from the line of the stop to the first SIGTERM: {said:?}"
        );
        assert_eq!(
            left.pauses_behind_the_end_of_the_grace,
            Some(0),
            "pauses ahead of the KILL, behind a refused TERM or the first pass that found no \
             member: {said:?}"
        );
        assert_eq!(
            left.pauses_between_the_kill_and_the_reading_behind_it,
            Some(0),
            "pauses between the KILL and the first state reading behind it: {said:?}"
        );
        let late = left.passes_behind_the_bound;
        assert!(
            late <= 2,
            "{late} passes began {REAP:?} behind the first state reading that follows the KILL; \
             {TWO_PASSES}: {said:?}"
        );
        let behind = left.from_the_kill_to_the_return;
        assert_eq!(behind >= REAP, wanted == UNREAD, "{behind:?}: {said:?}");
        assert!(behind < REAP + REAP, "{behind:?}: {said:?}");
        assert!(left.reaped, "the command stays unreaped: {said:?}");
    }
}

fn late<T: PartialOrd>(at: &[T], bound: T) -> usize {
    at.iter().filter(|at| **at >= bound).count()
}

struct HeldLine {
    code: u8,
    lines: Vec<String>,
    passes_behind_the_bound: usize,
    from_the_kill_to_the_last_line: Duration,
}

fn held_behind_the_kill(drain: bool) -> HeldLine {
    let (lines, passes) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, killed) = (Cell::new(0), Cell::new(None));
    let (held, last) = (Cell::new(None), Cell::new(None));
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        if signal == libc::SIGTERM {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        let sent = (Kernel::REAL.signal)(to, signal);
        let left = ended(to.unsigned_abs());
        assert!(matches!(left, Held::Ended(_)), "premise: {left:?}");
        killed.set(Some(Instant::now()));
        sent
    };
    let live = |_| {
        passes.borrow_mut().push(Instant::now());
        Ok(true)
    };
    let say = |line: String| {
        last.set(Some(Instant::now()));
        let refused = line.contains("was refused");
        lines.borrow_mut().push(line);
        if refused {
            held.set(last.get());
            thread::sleep(LINE_HOLD);
        }
    };
    let kernel = Kernel {
        signal: &signal,
        live: &live,
        say: &say,
        ..Kernel::REAL
    };
    let command: &[&str] = if drain {
        &["sh", "-c", "exit 5"]
    } else {
        &["sleep", "600"]
    };
    let command = words(command);
    let limit = Duration::from_secs(if drain { 30 } else { 0 });
    let request = Request {
        drain,
        ..requested(limit, "0", &command)
    };
    let code = supervised(&request, &kernel, &Interrupt::new());
    let held: Instant = held.get().expect("the tool said that the TERM was refused");
    let killed: Instant = killed.get().expect("the tool sent the KILL");
    let last: Instant = last.get().expect("the tool said a line");
    let named = format!("({})", group.get());
    let lines = lines.into_inner();
    HeldLine {
        code,
        lines: lines
            .iter()
            .map(|line| line.replace(&named, "(ID)"))
            .collect(),
        passes_behind_the_bound: late(&passes.into_inner(), held + REAP),
        from_the_kill_to_the_last_line: last.duration_since(killed),
    }
}

/// The [`REAP`] interval starts at SIGKILL and includes time spent reporting the SIGTERM refusal.
#[test]
fn a_line_held_behind_the_kill_counts_inside_the_wait_behind_the_kill() {
    let ends = thread::scope(|scope| {
        let runs = [false, true].map(|drain| scope.spawn(move || held_behind_the_kill(drain)));
        runs.map(|run| run.join().expect("the row returns"))
    });
    let refused = |name: &str| {
        format!(
            "deadline: the TERM to the group of {name} (ID) was refused: Operation not \
             permitted (os error 1); the group got its KILL"
        )
    };
    let member = |name: &str| {
        let behind = format!("{} seconds behind its KILL", REAP.as_secs());
        format!("deadline: a member of the group of {name} (ID) runs {behind}")
    };
    let said = [
        vec![
            "deadline: sleep passed 0; stopping it".to_owned(),
            refused("sleep"),
            member("sleep"),
        ],
        vec![refused("sh"), member("sh")],
    ];
    for (left, said) in ends.into_iter().zip(said) {
        assert_eq!((left.code, &left.lines), (UNREAD, &said));
        let late = left.passes_behind_the_bound;
        assert!(
            late <= 2,
            "{late} passes began {REAP:?} or more behind the held line's start, where a wait \
             that ends at that bound takes two, one reading ahead of the deadline and the \
             last: {said:?}"
        );
        let behind = left.from_the_kill_to_the_last_line;
        assert!(behind >= REAP, "{behind:?}: {said:?}");
    }
}

#[test]
fn a_signal_comes_ahead_of_an_ended_child_and_a_last_reading_decides_an_expired_clock() {
    let never = || -> io::Result<Held> { panic!("the last reading is taken") };
    let shown = |end: End| format!("{end:?}");
    let (none, term) = (|| None, || Some(15));
    assert_eq!(
        shown(settled(&none, Ok(Some(Held::Ended(7))), never)),
        "Exited"
    );
    assert_eq!(shown(settled(&none, Ok(Some(Held::Gone)), never)), "Gone");
    assert_eq!(
        shown(settled(&term, Ok(Some(Held::Ended(0))), never)),
        "Signal(15)"
    );
    assert_eq!(shown(settled(&term, Ok(None), never)), "Signal(15)");
    assert_eq!(shown(settled(&term, Ok(Some(Held::Gone)), never)), "Gone");
    assert_eq!(
        shown(settled(&none, Ok(None), || Ok(Held::Ended(7)))),
        "Exited"
    );
    assert_eq!(
        shown(settled(&none, Ok(None), || Ok(Held::Running))),
        "Limit"
    );
    assert_eq!(shown(settled(&none, Ok(None), || Ok(Held::Gone))), "Gone");
    for read in [Held::Ended(5), Held::Running] {
        let record = Cell::new(None);
        let last = || {
            record.set(Some(15));
            Ok(read)
        };
        assert_eq!(
            shown(settled(&|| record.get(), Ok(None), last)),
            "Signal(15)",
            "{read:?}"
        );
    }
    let refused = || io::Error::from_raw_os_error(libc::EPERM);
    assert!(matches!(
        settled(&none, Ok(None), || Err(refused())),
        End::Unread(_)
    ));
    assert!(matches!(
        settled(&term, Err(refused()), never),
        End::Unread(_)
    ));
}

#[test]
fn a_command_that_ends_between_the_last_reading_and_the_expired_clock_returns_its_own_status() {
    let rows: [(&[&str], u8, &[&str]); 2] = [
        (&["sh", "-c", "exit 7"], 7, &[]),
        (
            &["sleep", "600"],
            TIMED_OUT,
            &["deadline: sleep passed 0; stopping it"],
        ),
    ];
    for (command, code, said) in rows {
        let (taken, lines) = (Cell::new(0), RefCell::new(Vec::new()));
        let held = behind_the_probe(|pid, given| {
            taken.set(given + 1);
            match (given, code) {
                (0, _) => Ok(Held::Running),
                (1, 7) => Ok(ended(pid)),
                _ => process::held(pid),
            }
        });
        let kernel = Kernel {
            held: &held,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = requested(Duration::ZERO, "0", &command);
        assert_eq!(supervised(&request, &kernel, &Interrupt::new()), code);
        assert_eq!(*lines.borrow(), said, "{command:?}");
        assert!(taken.get() >= 2, "{command:?}: the last reading was taken");
    }
}

#[test]
fn a_probe_whose_child_reads_as_running_is_refused_at_its_patience() {
    let kernel = Kernel {
        held: &|_| Ok(Held::Running),
        ..Kernel::REAL
    };
    let began = Instant::now();
    let refused = probed(&kernel, Duration::from_secs(1));
    assert_eq!(
        refused,
        Err("the state reading shows a child that exited as running 1s on".to_owned())
    );
    let took = began.elapsed();
    assert!(
        took >= Duration::from_secs(1) && took < HANG,
        "the probe refused {took:?} behind its start"
    );
}

#[test]
fn a_refused_state_reading_starts_no_command() {
    let scratch = Scratch::new("lane-supervise");
    let mark = scratch.0.join("ran");
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let absent = scratch.0.join("absent");
    let unstarted = words(&[absent.to_str().expect("UTF-8")]);
    let rows: [(Reading<'_>, &str); 2] = [
        (
            &|_| Err(io::Error::from_raw_os_error(libc::EPERM)),
            "the kernel refused the state reading of a child: Operation not permitted (os error 1)",
        ),
        (
            &|_| Ok(Held::Gone),
            "the state reading answered that an unreaped child of this process is gone",
        ),
    ];
    for (held, reason) in rows {
        let lines = RefCell::new(Vec::new());
        let kernel = Kernel {
            held,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let request = requested(Duration::from_secs(30), "30", &unstarted);
        assert_eq!(supervised(&request, &kernel, &Interrupt::new()), UNREAD);
        let said = format!("deadline: {reason}; {} is not started", absent.display());
        assert_eq!(*lines.borrow(), [said]);
    }
    let request = requested(Duration::from_secs(30), "30", &command);
    assert_eq!(supervised(&request, &Kernel::REAL, &Interrupt::new()), 0);
    assert!(mark.exists(), "the command of the control ran");
}

/// A TERM that the kernel refuses holds no grace: the stop makes no pause between the refused
/// TERM and its KILL, which it still sends, and reaps the leader. The count of those pauses
/// reads `None` where the stop attempted no KILL, and where neither a refused TERM nor a pass
/// that found no member stands ahead of it. The stop also returns inside the grace on the
/// clock.
#[test]
fn a_refused_term_still_sends_the_kill_and_the_leader_is_reaped() {
    for refusal in [libc::EPERM, libc::ECHILD, libc::ESRCH] {
        let mut child = leader("sleep", &["600"]);
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let signal = |group: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            if signal == libc::SIGTERM {
                return Err(io::Error::from_raw_os_error(refusal));
            }
            (Kernel::REAL.signal)(group, signal)
        };
        let kernel = Kernel {
            signal: &signal,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let began = Instant::now();
        let (reaped, order) = ordered(&kernel, |kernel| stopped(kernel, None, &mut child, "sleep"));
        let took = began.elapsed();
        assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL], "{refusal}");
        assert!(took < super::GRACE, "a refused TERM holds no grace");
        assert_eq!(
            order.pauses_behind_the_end_of_the_grace(),
            Some(0),
            "a refused TERM holds no grace: {refusal}"
        );
        let said = format!(
            "deadline: the TERM to the group of sleep ({}) was refused: {}; the group got its KILL",
            child.id(),
            io::Error::from_raw_os_error(refusal)
        );
        assert_eq!(*lines.borrow(), [said]);
        assert!(
            reaped,
            "the stop reports the group signalled and the leader reaped"
        );
        let left = process::held(child.id()).expect("the leader's state reads");
        assert_eq!(
            left,
            Held::Gone,
            "the stop left the leader to the case's wait"
        );
        let status = child.try_wait().expect("the leader's status reads");
        assert_eq!(
            status.and_then(|status| status.signal()),
            Some(libc::SIGKILL)
        );
    }
}

/// `cleared` requires a successful state reading before each signal, even when the leader remains
/// unreaped.
#[test]
fn a_state_reading_that_fails_at_both_signals_sends_neither_and_names_the_failed_reading() {
    let mut child = leader("sleep", &["600"]);
    let sends = RefCell::new(Vec::new());
    let signal = |group: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(group, signal)
    };
    let kernel = Kernel {
        held: &|_| Err(io::Error::from_raw_os_error(libc::EIO)),
        signal: &signal,
        ..Kernel::REAL
    };
    let unsent = cleared(&kernel, child.id(), Grace::Behind(super::GRACE), &|| false)
        .map_err(|error| error.to_string());
    child.kill().expect("the leader takes its KILL");
    child.wait().expect("the leader is reaped");
    let failed = "Input/output error (os error 5)";
    assert_eq!(
        unsent.map(|cleared| format!("{cleared:?}")),
        Err(format!(
            "the state reading ahead of the TERM failed: {failed}; the KILL was not sent: {failed}"
        ))
    );
    assert_eq!(*sends.borrow(), [] as [libc::c_int; 0]);
}

#[test]
fn a_command_that_runs_on_behind_a_clearing_that_sent_no_kill_gets_a_line_that_names_no_kill() {
    let mut child = leader("sleep", &["600"]);
    let lines = RefCell::new(Vec::new());
    let kernel = Kernel {
        signal: &|_, _| Err(io::Error::from_raw_os_error(libc::EPERM)),
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let began = Instant::now();
    let complete = stopped(&kernel, None, &mut child, "sleep");
    let took = began.elapsed();
    child.kill().expect("the leader takes its KILL");
    child.wait().expect("the leader is reaped");
    let (id, refused) = (child.id(), "Operation not permitted (os error 1)");
    let said = [
        format!(
            "deadline: the group of sleep ({id}) was not cleared: the TERM was refused: \
             {refused}; the KILL was not sent: {refused}"
        ),
        format!(
            "deadline: sleep ({id}) stays unreaped 10 seconds behind the clearing that sent no KILL"
        ),
    ];
    assert_eq!(*lines.borrow(), said);
    assert!(
        !complete,
        "a clearing that sent no signal reads as complete"
    );
    assert!(took >= REAP, "{took:?}");
}

#[test]
fn a_state_reading_that_fails_inside_the_grace_keeps_the_kill_and_the_pass_behind_it() {
    let mut child = leader("sleep", &["600"]);
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (failed, passes) = (Cell::new(false), Cell::new(0));
    let held = |pid: u32| {
        if *sends.borrow() == [libc::SIGTERM] && !failed.replace(true) {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        process::held(pid)
    };
    let signal = |group: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(group, signal)
    };
    let live = |leader: u32| {
        if sends.borrow().contains(&libc::SIGKILL) {
            passes.set(passes.get() + 1);
        }
        (Kernel::REAL.live)(leader)
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        live: &live,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let complete = stopped(&kernel, None, &mut child, "sleep");
    assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL]);
    let said = format!(
        "deadline: the state of sleep ({}) was not read inside the grace behind its TERM: \
         Input/output error (os error 5); the group got its KILL",
        child.id()
    );
    assert_eq!(*lines.borrow(), [said]);
    assert!(passes.get() > 0, "no pass over the group followed the KILL");
    assert!(
        !complete,
        "a stop with a failed state reading reads as complete"
    );
    let left = process::held(child.id()).expect("the leader's state reads");
    assert_eq!(left, Held::Gone, "the stop left the leader unreaped");
}

#[test]
fn a_stop_recorded_behind_a_grace_that_ran_to_its_bound_keeps_the_report_of_unread_members() {
    let killed = Cell::new(false);
    let (read, _) = graced(|kernel, child| {
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            killed.set(killed.get() || signal == libc::SIGKILL);
            (kernel.signal)(to, signal)
        };
        let kernel = Kernel {
            signal: &signal,
            ..*kernel
        };
        let grace = Grace::Behind(Duration::from_secs(1));
        cleared(&kernel, child.id(), grace, &|| killed.get())
    });
    assert!(matches!(read, Ok(Cleared::Unread(..))), "{read:?}");
}

/// The leader remains unreaped through both signal attempts, so `cleared` counts `ESRCH` for its
/// group as a refusal: after `SIGTERM` returns `ESRCH`, `cleared` attempts `SIGKILL`; if `SIGKILL`
/// returns `ESRCH`, `cleared` propagates the error.
#[test]
fn an_esrch_for_a_held_leader_s_group_is_a_signal_not_sent_and_a_reaped_leader_gets_none() {
    let rows = [
        (
            libc::SIGTERM,
            "the KILL behind a refused TERM",
            libc::SIGKILL,
        ),
        (libc::SIGKILL, "a KILL that was not sent", libc::SIGTERM),
    ];
    for (answered, outcome, ending) in rows {
        let mut child = leader("sleep", &["600"]);
        let pid = child.id();
        let sends = RefCell::new(Vec::new());
        let signal = |group: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            if signal == answered {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            (Kernel::REAL.signal)(group, signal)
        };
        let kernel = Kernel {
            signal: &signal,
            ..Kernel::REAL
        };
        let read = match cleared(&kernel, pid, Grace::Behind(super::GRACE), &|| false) {
            Ok(Cleared::TermRefused(error)) => {
                ("the KILL behind a refused TERM", error.raw_os_error())
            }
            Err(error) => ("a KILL that was not sent", error.raw_os_error()),
            other => panic!("signal {answered} answered with ESRCH: {other:?}"),
        };
        assert_eq!(read, (outcome, Some(libc::ESRCH)), "signal {answered}");
        assert_eq!(
            *sends.borrow(),
            [libc::SIGTERM, libc::SIGKILL],
            "signal {answered}"
        );
        assert_eq!(ended(pid), Held::Ended(-ending), "signal {answered}");
        let status = child.try_wait().expect("the leader's status reads");
        assert_eq!(status.and_then(|status| status.signal()), Some(ending));

        sends.borrow_mut().clear();
        let gone = cleared(&kernel, pid, Grace::Behind(super::GRACE), &|| false);
        assert!(matches!(gone, Ok(Cleared::Gone)), "{gone:?}");
        assert_eq!(*sends.borrow(), [], "a reading of Gone ends the signals");
    }
}

const INTERRUPTED: &str = "KESTRIKE_LANE_SUPERVISE_INTERRUPTED";

/// The thread's filter answers `waitid` with `EINTR`, so the case runs in a process of its own.
/// The request names a program that no file holds, so a start that is tried prints its own line.
#[test]
fn a_state_reading_interrupted_at_every_call_starts_no_command() {
    const NAME: &str = "a_state_reading_interrupted_at_every_call_starts_no_command";
    if crate::restart::started_again(INTERRUPTED).is_none() {
        let executable = Command::new(std::env::current_exe().expect("the test executable"));
        crate::restart::rerun(executable, module_path!(), NAME, INTERRUPTED);
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let absent = scratch.0.join("absent");
    let command = words(&[absent.to_str().expect("UTF-8")]);
    crate::process_support::call_answered(libc::SYS_waitid, libc::EINTR);
    let lines = RefCell::new(Vec::new());
    let kernel = Kernel {
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let request = requested(Duration::from_secs(30), "30", &command);
    assert_eq!(supervised(&request, &kernel, &Interrupt::new()), UNREAD);
    let said = format!(
        "deadline: the kernel refused the state reading of a child: waitid was interrupted 32 \
         times in a row; {} is not started",
        absent.display()
    );
    assert_eq!(*lines.borrow(), [said]);
}

const UNIGNORED: &str = "KESTRIKE_LANE_SUPERVISE_UNIGNORED";

/// The thread's filter answers `rt_sigaction` with `EPERM`, so the case runs in a process of its
/// own. Standard error is a file at its soft size limit of 4096 bytes, with SIGXFSZ at its default
/// action.
#[test]
fn a_refused_ignore_of_sigxfsz_is_reported_without_a_signal_from_the_full_standard_error() {
    const NAME: &str =
        "a_refused_ignore_of_sigxfsz_is_reported_without_a_signal_from_the_full_standard_error";
    if crate::restart::started_again(UNIGNORED).is_none() {
        let executable = Command::new(std::env::current_exe().expect("the test executable"));
        crate::restart::rerun(executable, module_path!(), NAME, UNIGNORED);
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let log = scratch.0.join("stderr");
    std::fs::write(&log, vec![b'x'; 4096]).expect("the file is written");
    let full = std::fs::OpenOptions::new().append(true).open(&log);
    let full = full.expect("the file opens");
    process::file_size_signal_default().expect("SIGXFSZ takes its default action");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes `limit`, `setrlimit` reads it, and `dup2` takes two open
    // descriptors of this process, whose standard error the rerun's harness reads no further.
    let placed = unsafe {
        let read = libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit);
        limit.rlim_cur = 4096;
        let set = libc::setrlimit(libc::RLIMIT_FSIZE, &limit);
        (read, set, libc::dup2(full.as_raw_fd(), 2))
    };
    assert_eq!(placed, (0, 0, 2), "{}", io::Error::last_os_error());
    crate::process_support::call_answered(libc::SYS_rt_sigaction, libc::EPERM);
    let code = run(Path::new("."), &words(&["30", "sh", "-c", "exit 0"]));
    assert_eq!(code, UNREAD);
    let held = std::fs::metadata(&log).expect("the file stands").len();
    assert_eq!(held, 4096, "the file took a byte past its limit");
}

/// Each `Guard` variant identifies a path to the same failing read before `SIGTERM`.
#[derive(Clone, Copy)]
enum Guard {
    /// With a zero limit, the wait reads the state once and the timeout path reads it again before
    /// the third read reaches the guard.
    Limit,
    /// The first reading records SIGTERM, and the guard follows it.
    Signal,
    /// The guard follows the first reading that finds the command ended.
    Drain,
}

/// The state reading ahead of the TERM fails with `EIO`, and every other reading is the kernel's
/// own.
#[test]
fn a_failed_reading_ahead_of_the_term_sends_the_kill_alone_and_gives_the_code_of_an_unread_exit() {
    let rows: [(&[&str], Guard); 3] = [
        (&["sleep", "600"], Guard::Limit),
        (&["sleep", "600"], Guard::Signal),
        (&["sh", "-c", "exit 5"], Guard::Drain),
    ];
    let ends = rows.map(|(command, guard)| {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let (group, armed, ended) = (Cell::new(0), Cell::new(false), Cell::new(false));
        let passed_behind_the_kill = Cell::new(false);
        let held = behind_the_probe(|pid, given| {
            let fails = match guard {
                Guard::Limit => given == 2,
                Guard::Signal => given == 1,
                Guard::Drain => armed.replace(false),
            };
            if fails {
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            if matches!(guard, Guard::Signal) && given == 0 {
                interrupt.record(libc::SIGTERM);
            }
            let read = process::held(pid)?;
            if matches!(guard, Guard::Drain) && read != Held::Running && !ended.replace(true) {
                armed.set(true);
            }
            Ok(read)
        });
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            group.set(to);
            sends.borrow_mut().push(signal);
            (Kernel::REAL.signal)(to, signal)
        };
        let live = |leader: u32| {
            if sends.borrow().contains(&libc::SIGKILL) {
                passed_behind_the_kill.set(true);
            }
            (Kernel::REAL.live)(leader)
        };
        let kernel = Kernel {
            held: &held,
            signal: &signal,
            live: &live,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let (drain, limit) = match guard {
            Guard::Limit => (false, 0),
            Guard::Signal => (false, 30),
            Guard::Drain => (true, 30),
        };
        let request = Request {
            drain,
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &interrupt);
        let reaped = left(group.get().unsigned_abs()) == Some(Held::Gone);
        let named = format!("({})", group.get());
        let lines: Vec<String> = lines
            .into_inner()
            .iter()
            .map(|line| line.replace(&named, "(ID)"))
            .collect();
        let passed = passed_behind_the_kill.get();
        (code, sends.into_inner(), lines, passed, reaped)
    });
    let unread = |name: &str| {
        format!(
            "deadline: the state of {name} (ID) was not read ahead of its TERM: Input/output \
             error (os error 5); the group got its KILL and no TERM"
        )
    };
    let limit = "deadline: sleep passed 0; stopping it".to_owned();
    let said = [
        vec![limit, unread("sleep")],
        vec![unread("sleep")],
        vec![unread("sh")],
    ];
    assert_eq!(
        ends,
        said.map(|lines| (UNREAD, vec![libc::SIGKILL], lines, true, true))
    );
}

/// The probe's pauses are the tool's own. The first reading of the command answers that it runs,
/// so the wait pauses, and each pause from then on fails with `EPERM`. The tool says so, stops the
/// group with both signals, reaps the command and returns `UNREAD`. The grace of that stop ends
/// at the first pass that finds no member, with no further pause ahead of the KILL. The count of
/// those pauses reads `None` for a run whose calls show no KILL, or no such pass and no refused
/// TERM ahead of it, as a grace that makes no pass gives, and the case requires `Some(0)`. The
/// run also returns inside the grace on the clock.
#[test]
fn a_failed_pause_of_the_wait_stops_the_command_and_gives_the_code_of_an_unread_exit() {
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, owned) = (Cell::new(0), Cell::new(false));
    let held = behind_the_probe(|pid, given| {
        owned.set(true);
        match given {
            0 => Ok(Held::Running),
            _ => process::held(pid),
        }
    });
    let pause = |time: Duration| {
        if owned.get() {
            return Err(io::Error::from_raw_os_error(libc::EPERM));
        }
        (Kernel::REAL.pause)(time)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        pause: &pause,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sleep", "600"]);
    let request = requested(Duration::from_secs(600), "600", &command);
    let began = Instant::now();
    let (code, order) = ordered(&kernel, |kernel| {
        supervised(&request, kernel, &Interrupt::new())
    });
    let took = began.elapsed();
    let left = left(group.get().unsigned_abs());
    let named = format!("({})", group.get());
    let lines: Vec<String> = lines
        .into_inner()
        .iter()
        .map(|line| line.replace(&named, "(ID)"))
        .collect();
    let said = "deadline: the state of sleep (ID) cannot be read: the pause between two readings \
                failed: Operation not permitted (os error 1); stopping it";
    assert_eq!((code, lines), (UNREAD, vec![said.to_owned()]));
    assert_eq!(*sends.borrow(), [libc::SIGTERM, libc::SIGKILL]);
    assert_eq!(left, Some(Held::Gone), "the command stays unreaped");
    assert!(took < super::GRACE, "{took:?}");
    assert_eq!(
        order.pauses_behind_the_end_of_the_grace(),
        Some(0),
        "pauses ahead of the KILL, behind the first pass that found no member"
    );
}

/// The first reading of the probe's child answers that it runs, so the probe pauses, and the
/// pause fails with `EPERM`. The probe refuses the start and still reaps its child.
#[test]
fn a_failed_pause_of_the_probe_refuses_the_start_and_reaps_the_probe_s_child() {
    let (child, given) = (Cell::new(0), Cell::new(0));
    let held = |pid: u32| {
        child.set(pid);
        if given.replace(given.get() + 1) == 0 {
            return Ok(Held::Running);
        }
        process::held(pid)
    };
    let kernel = Kernel {
        held: &held,
        pause: &|_| Err(io::Error::from_raw_os_error(libc::EPERM)),
        ..Kernel::REAL
    };
    let refused = probed(&kernel, HANG).expect_err("the probe refuses");
    assert_eq!(
        refused,
        "the kernel refused the state reading of a child: the pause between two readings failed: \
         Operation not permitted (os error 1)"
    );
    assert_eq!(given.get(), 1, "one reading ahead of the failed pause");
    assert_eq!(
        process::held(child.get()).expect("the state reads"),
        Held::Gone
    );
}

/// The thread's filter answers each `clock_nanosleep` with `EINTR`, for the tool and for the
/// command it starts. The probe admits the start, the wait ends at its limit of one second and the
/// stop completes with `TIMED_OUT`: its grace ends at the first pass that finds no member, with
/// no further pause ahead of the KILL. The count of those pauses reads `None` for a run whose
/// calls show no KILL, or no such pass and no refused TERM ahead of it, as a grace that makes no
/// pass gives, and the case requires `Some(0)`. The run also returns inside the grace on the
/// clock.
#[test]
fn a_pause_interrupted_at_every_call_holds_neither_the_probe_nor_the_limit() {
    let filtered = thread::spawn(|| {
        crate::process_support::call_answered(libc::SYS_clock_nanosleep, libc::EINTR);
        let lines = RefCell::new(Vec::new());
        let kernel = Kernel {
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(&["sleep", "600"]);
        let request = requested(Duration::from_secs(1), "1", &command);
        let began = Instant::now();
        let (code, order) = ordered(&kernel, |kernel| {
            supervised(&request, kernel, &Interrupt::new())
        });
        let took = began.elapsed();
        let pauses = order.pauses_behind_the_end_of_the_grace();
        (code, lines.into_inner(), took, pauses)
    });
    let (code, lines, took, pauses) = filtered.join().expect("the filtered thread returns");
    assert_eq!(
        (code, lines),
        (
            TIMED_OUT,
            vec!["deadline: sleep passed 1; stopping it".to_owned()]
        )
    );
    assert!(took >= Duration::from_secs(1), "{took:?}");
    assert!(took < super::GRACE, "{took:?}");
    assert_eq!(
        pauses,
        Some(0),
        "pauses ahead of the KILL, behind the first pass that found no member"
    );
}

/// `stalled` adds a hook that never returns, so the child stays ahead of its `execve` until a
/// signal ends it and the start of the command does not return. Ahead of its loop the hook asks
/// for SIGALRM at its default action and unblocked and arms an alarm of [`MEMBER_ENDS`]
/// seconds, which ends a child that the process that forked it left behind, whatever action and
/// mask of that signal the forking thread held. A child reports its ID from a hook ahead of
/// this one, so a report stands ahead of the alarm.
fn stalled(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child and calls `sigemptyset`, `sigaddset`, `signal`,
    // `sigprocmask`, `alarm` and `pause` alone, which are async-signal-safe, on storage of its
    // own. It reads no call's result and returns on no path.
    unsafe {
        command.pre_exec(|| {
            let mut alarm: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut alarm);
            libc::sigaddset(&mut alarm, libc::SIGALRM);
            libc::signal(libc::SIGALRM, libc::SIG_DFL);
            libc::sigprocmask(libc::SIG_UNBLOCK, &alarm, std::ptr::null_mut());
            libc::alarm(MEMBER_ENDS);
            loop {
                libc::pause();
            }
        });
    }
}

/// `reported` reads the process ID that a child wrote from the hook of [`reporting`], and `None`
/// where the pipe holds none.
fn reported(mut report: &File) -> Option<u32> {
    let mut id = [0; size_of::<libc::pid_t>()];
    let whole = report.read(&mut id).ok()? == id.len();
    whole.then(|| libc::pid_t::from_ne_bytes(id).unsigned_abs())
}

/// The member arms an alarm of this many seconds after forking, and the child of [`stalled`]
/// ahead of its loop.
const MEMBER_ENDS: libc::c_uint = 240;

/// `membered` adds a hook in which the child forks a member of its process group. The member
/// ignores SIGTERM. If `dup2` or `close_range` fails, the member writes zero to the pipe and
/// exits. Otherwise, the member writes its PID through the returned pipe and waits for a signal.
fn membered(command: &mut Command) -> io::Result<File> {
    use std::os::unix::process::CommandExt;
    let (read, write) = piped()?;
    let (plain, unset): (libc::c_long, libc::c_long) = (libc::SIGCHLD.into(), 0);
    let (first, last): (libc::c_long, libc::c_long) = (1, libc::c_int::MAX.into());
    // SAFETY: the hook runs in the forked child and makes system calls alone: `clone` with the
    // flags of a fork, and in the member `signal`, `alarm`, `dup2`, `close_range`, `getpid`,
    // `write`, `_exit`, `close` and `pause`.
    unsafe {
        command.pre_exec(move || {
            match libc::syscall(libc::SYS_clone, plain, unset, unset, unset, unset, unset) {
                0 => {}
                -1 => return Err(io::Error::last_os_error()),
                _ => return Ok(()),
            }
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
            libc::alarm(MEMBER_ENDS);
            let placed = libc::dup2(write.as_raw_fd(), 0) == 0;
            let report = if placed { 0 } else { write.as_raw_fd() };
            let range = libc::SYS_close_range;
            let released =
                placed && libc::syscall(range, first, last, unset, unset, unset, unset) == 0;
            let id = if released { libc::getpid() } else { 0 };
            let id = id.to_ne_bytes();
            libc::write(report, id.as_ptr().cast(), id.len());
            if !released {
                libc::_exit(1);
            }
            libc::close(0);
            loop {
                libc::pause();
            }
        });
    }
    Ok(read)
}

/// Where [`cut`] records its SIGTERM. `cut` makes the record inside a call of the tool, so the
/// record's place in the tool's run follows the run's own events.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// Inside each state reading, the first of which is the reading of the probe's child. The
    /// record stands when the tool reads it ahead of the command's start.
    AheadOfTheStart,
    /// Inside the first pause of the tool that finds the ID the child reported to the case. The
    /// child reports from the hook ahead of the one that stalls, so from then on it stays ahead
    /// of its `execve` and the tool waits for the start's return.
    AtTheStall,
    AtThePreparationAheadOfTheFork,
}

struct Cutting {
    launch: Duration,
    stop: Option<Stop>,
    failing_mark_reads: usize,
    member: bool,
}

const CUT: Cutting = Cutting {
    launch: HANG,
    stop: None,
    failing_mark_reads: 0,
    member: false,
};

struct Seen {
    mark_reads: usize,
    pauses_between_the_term_and_the_kill: usize,
    state_readings_between_the_term_and_the_kill: usize,
    passes_between_the_term_and_the_kill: usize,
    member_ran_at_the_kill: Option<bool>,
    member_runs: Option<bool>,
    /// [`Order::pauses_between_the_kill_and_the_reading_behind_it`] of the run.
    pauses_between_the_kill_and_the_reading_behind_it: Option<usize>,
    /// The time from the run's cut to the first signal attempt to the child's group. A KILL that
    /// the tool sends through the child's process descriptor passes no `signal` call and is no
    /// such attempt. The cut is the earlier of the pause that records SIGTERM, at
    /// [`Stop::AtTheStall`] or at [`Stop::AtThePreparationAheadOfTheFork`], and the tool's first
    /// line, and the start of the `supervised` call for a run with neither. A run that sends
    /// the group no signal takes the clock reading behind the return of `supervised` in that
    /// attempt's place.
    from_the_cut_to_the_first_signal: Duration,
    /// The time from the first signal attempt to the child's group to a clock reading taken
    /// after `supervised` returns, and zero for a run with no such attempt.
    from_the_first_signal_to_the_return: Duration,
}

impl Seen {
    /// `expect_no_grace` holds that the group's KILL followed its TERM with no pause, with no
    /// pass over the members and with one state reading, the one ahead of the KILL.
    ///
    /// # Panics
    ///
    /// `expect_no_grace` panics at the first of the three counts that reads otherwise.
    fn expect_no_grace(&self) {
        let pauses = self.pauses_between_the_term_and_the_kill;
        assert_eq!(pauses, 0, "pauses between the group's TERM and its KILL");
        let readings = self.state_readings_between_the_term_and_the_kill;
        assert_eq!(readings, 1, "state readings between the TERM and the KILL");
        let passes = self.passes_between_the_term_and_the_kill;
        assert_eq!(passes, 0, "passes between the TERM and the KILL");
    }

    /// `expect_no_pause_behind_the_kill` holds that the tool read the child's state behind the
    /// group's KILL with no pause ahead of that reading.
    ///
    /// # Panics
    ///
    /// `expect_no_pause_behind_the_kill` panics where the count of those pauses is above 0, and
    /// where it reads `None`: the run attempted no KILL or read no state of the child behind
    /// one.
    fn expect_no_pause_behind_the_kill(&self) {
        let pauses = self.pauses_between_the_kill_and_the_reading_behind_it;
        let counted = "pauses between the group's KILL and the first state reading behind it";
        assert_eq!(pauses, Some(0), "{counted}");
    }
}

/// What a run of [`cut`] left: the tool's code, the signals the tool sent, the lines with the
/// child's ID replaced, the duration of the `supervised` call, whether the child is reaped, with
/// `None` for a run that showed no child, whether the command's program ran, and the end file's
/// UTF-8 text.
type Cut = (
    u8,
    Vec<libc::c_int>,
    Vec<String>,
    Duration,
    Option<bool>,
    bool,
    String,
);

/// `cut` runs a command under a launch bound of `launch` and records SIGTERM at `stop` where one
/// is given. A child of the command reports its ID to the case and then stalls ahead of its
/// `execve`. The child of a run is the one that reported, or the leader of the group the tool
/// signalled where no report arrived, and a run with neither showed no child.
///
/// Beside its counts `cut` reads the clock at the run's cut, at the first signal attempt to the
/// child's group and after `supervised` returns, and [`Seen`] holds the two times between them.
///
/// # Panics
///
/// `cut` panics ahead of the fork if the tool prepares the command while the environment holds
/// no [`ALONE`], the variable that [`alone`] sets in the process it starts for one case. The
/// stalled child keeps every descriptor of the process that forked it.
fn cut(placed: Cutting) -> (Cut, Seen) {
    use crate::process_support::Pinned;
    let Cutting { launch, stop, .. } = placed;
    let scratch = Scratch::new("lane-supervise");
    let (mark, end) = (scratch.0.join("ran"), scratch.0.join("end"));
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (group, report, child) = (Cell::new(0), OnceCell::new(), Cell::new(None));
    let (at, sent) = (Cell::new(None), Cell::new(None));
    let (membership, member) = (OnceCell::new(), OnceCell::<Pinned>::new());
    let reporter = || {
        if child.get().is_none() {
            child.set(report.get().and_then(reported));
        }
        child.get()
    };
    let (reads, between, ran_at_the_kill) = (Cell::new(0), Cell::new(0), Cell::new(None));
    let (readings, passes) = (Cell::new(0), Cell::new(0));
    let held = |pid: u32| {
        if stop == Some(Stop::AheadOfTheStart) {
            interrupt.record(libc::SIGTERM);
        }
        if *sends.borrow() == [libc::SIGTERM] {
            readings.set(readings.get() + 1);
        }
        (Kernel::REAL.held)(pid)
    };
    let live = |leader: u32| {
        if *sends.borrow() == [libc::SIGTERM] {
            passes.set(passes.get() + 1);
        }
        (Kernel::REAL.live)(leader)
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        group.set(to);
        sent.set(sent.get().or_else(|| Some(Instant::now())));
        sends.borrow_mut().push(signal);
        if signal == libc::SIGKILL {
            ran_at_the_kill.set(member.get().map(|member| !member.ended()));
        }
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        reporter();
        if member.get().is_none()
            && let Some(id) = membership.get().and_then(reported)
        {
            let id = libc::pid_t::try_from(id).expect("a process id fits pid_t");
            let token = std::env::var_os(ALONE).expect("premise: the case runs alone");
            let pinned = Pinned::carrying(id, ALONE, &token);
            let pinned = pinned.expect("premise: the reported ID names this case's member");
            assert!(member.set(pinned).is_ok(), "premise: one member");
        }
        let due = match stop {
            Some(Stop::AtTheStall) => {
                child.get().is_some() && (!placed.member || member.get().is_some())
            }
            Some(Stop::AtThePreparationAheadOfTheFork) => report.get().is_some(),
            _ => false,
        };
        if interrupt.recorded().is_some() {
            if stop == Some(Stop::AtThePreparationAheadOfTheFork) {
                RELEASED.store(true, Ordering::SeqCst);
            }
        } else if due {
            interrupt.record(libc::SIGTERM);
            at.set(at.get().or_else(|| Some(Instant::now())));
        }
        if *sends.borrow() == [libc::SIGTERM] {
            between.set(between.get() + 1);
        }
        (Kernel::REAL.pause)(time)
    };
    let prepare = |command: &mut Command| {
        // The child that `stalled` holds ahead of its `execve` keeps every descriptor of this
        // process, the exec-status ends of other threads' starts among them, so a start that
        // another thread has under way at that fork returns only once the child ends.
        assert!(
            std::env::var_os(ALONE).is_some(),
            "premise: a case whose child stalls ahead of its `execve` runs alone"
        );
        let read = reporting(command).expect("the pipe of the child's report opens");
        report.set(read).expect("the tool prepares one command");
        if placed.member {
            let read = membered(command).expect("the pipe of the member's report opens");
            membership.set(read).expect("the tool prepares one command");
        }
        stalled(command);
    };
    let read = |pipe: &File| {
        let made = reads.replace(reads.get() + 1);
        if made < placed.failing_mark_reads {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        (Kernel::REAL.mark)(pipe)
    };
    let said = |line: String| {
        at.set(at.get().or_else(|| Some(Instant::now())));
        lines.borrow_mut().push(line);
    };
    let start = if stop == Some(Stop::AtThePreparationAheadOfTheFork) {
        late_start
    } else {
        Kernel::REAL.start
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        live: &live,
        pause: &pause,
        prepare: &prepare,
        start,
        mark: &read,
        say: &said,
        ..Kernel::REAL
    };
    let request = Request {
        end: Some(&end),
        launch,
        ..requested(Duration::from_secs(600), "600", &command)
    };
    let began = Instant::now();
    let (code, order) = ordered(&kernel, |kernel| supervised(&request, kernel, &interrupt));
    let returned = Instant::now();
    let took = returned.duration_since(began);
    let signalled = sent.get().unwrap_or(returned);
    let from_the_cut = signalled.duration_since(at.get().unwrap_or(began));
    let to_the_return = returned.duration_since(signalled);
    // A report that arrived behind the tool's last pause is read here.
    let arrived = reporter();
    let signalled_group = group.get().unsigned_abs();
    if let Some(id) = arrived.filter(|_| signalled_group != 0) {
        assert_eq!(signalled_group, id, "the group the tool signalled");
    }
    let child = arrived.unwrap_or(signalled_group);
    let reaped = left(child).map(|left| left == Held::Gone);
    let named = format!("({child})");
    let lines = lines
        .into_inner()
        .iter()
        .map(|line| line.replace(&named, "(ID)"))
        .collect();
    let ran = mark.exists();
    let stated = end_text(&end);
    let run = (code, sends.into_inner(), lines, took, reaped, ran, stated);
    let behind = Instant::now();
    let runs = |member: &Pinned| {
        while !member.ended() && behind.elapsed() < DIES {
            thread::sleep(Duration::from_millis(5));
        }
        !member.ended()
    };
    let seen = Seen {
        mark_reads: reads.get(),
        pauses_between_the_term_and_the_kill: between.get(),
        state_readings_between_the_term_and_the_kill: readings.get(),
        passes_between_the_term_and_the_kill: passes.get(),
        member_ran_at_the_kill: ran_at_the_kill.get(),
        member_runs: member.get().map(runs),
        pauses_between_the_kill_and_the_reading_behind_it: order
            .pauses_between_the_kill_and_the_reading_behind_it(),
        from_the_cut_to_the_first_signal: from_the_cut,
        from_the_first_signal_to_the_return: to_the_return,
    };
    (run, seen)
}

/// The first pause that finds the child's report records SIGTERM while the child stalls ahead of
/// its `execve`. The tool ends the child by `SIGKILL` ahead of its `execve`, gives its group no
/// grace between the TERM and the KILL, reads the child's state behind the KILL with no pause
/// ahead of that reading and returns 143. The count of those pauses reads `None` for a run with
/// no KILL or no state reading of the child behind it, and the case requires `Some(0)`. The end
/// file reads `signal 9` while the code 143 is that of the recorded SIGTERM. The case also holds
/// the clock: the child's group gets its first signal attempt less than `REAP` after that
/// record, and the tool returns less than `REAP` after that attempt and less than `GRACE` after
/// its start.
#[test]
fn a_stop_while_the_exec_stalls_ends_the_child_and_gives_the_signal_s_code() {
    if !alone("a_stop_while_the_exec_stalls_ends_the_child_and_gives_the_signal_s_code") {
        return;
    }
    let ((code, sends, lines, took, reaped, ran, stated), seen) = cut(Cutting {
        stop: Some(Stop::AtTheStall),
        ..CUT
    });
    let behind = seen.from_the_cut_to_the_first_signal;
    let after = seen.from_the_first_signal_to_the_return;
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    assert!(behind < REAP && took < super::GRACE, "{behind:?} {took:?}");
    assert!(
        after < REAP,
        "{after:?} from the first signal to the return"
    );
    seen.expect_no_grace();
    seen.expect_no_pause_behind_the_kill();
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

/// A SIGTERM recorded inside the probe's state reading stands when the tool reads the record
/// ahead of the start. The tool returns 143 with no line and prepares no command: no child
/// reports to the case, and no group gets a signal.
#[test]
fn a_stop_recorded_ahead_of_the_start_starts_no_command_and_sends_no_signal() {
    let ((code, sends, lines, _, reaped, ran, stated), _) = cut(Cutting {
        stop: Some(Stop::AheadOfTheStart),
        ..CUT
    });
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [] as [libc::c_int; 0]);
    assert_eq!(reaped, None, "the tool forked a child for the command");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "");
}

/// The child stalls ahead of its `execve` under a launch bound of 300 milliseconds. At the bound
/// the tool says so, the child gets its KILL, the tool gives its group no grace between the TERM
/// and the KILL, reads the child's state behind the KILL with no pause ahead of that reading,
/// reaps it and returns `UNREAD`, and the command's program never ran. The count of those pauses
/// reads `None` for a run with no KILL or no state reading of the child behind it, and the case
/// requires `Some(0)`. The case also holds the clock: the run returns inside the grace, the
/// child's group gets its first signal attempt less than `REAP` after the tool's line, and the
/// tool returns less than `REAP` after that attempt.
#[test]
fn a_start_that_outlasts_its_launch_bound_ends_the_child_and_gives_the_code_of_an_unread_exit() {
    if !alone(
        "a_start_that_outlasts_its_launch_bound_ends_the_child_and_gives_the_code_of_an_unread_exit",
    ) {
        return;
    }
    let launch = Duration::from_millis(300);
    let ((code, sends, lines, took, reaped, ran, stated), seen) = cut(Cutting { launch, ..CUT });
    let behind = seen.from_the_cut_to_the_first_signal;
    let after = seen.from_the_first_signal_to_the_return;
    let said = "deadline: the start of sh passed its 300ms; stopping it".to_owned();
    assert_eq!((code, lines), (UNREAD, vec![said]));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    assert!(took >= launch && took < super::GRACE, "{took:?}");
    assert!(behind < REAP, "{behind:?}");
    assert!(
        after < REAP,
        "{after:?} from the first signal to the return"
    );
    seen.expect_no_grace();
    seen.expect_no_pause_behind_the_kill();
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

/// Releases [`held_start`] and [`late_start`].
static RELEASED: AtomicBool = AtomicBool::new(false);

/// [`held_start`] sets this once its spawn attempt has returned.
static RETURNED: AtomicBool = AtomicBool::new(false);

fn released() {
    let began = Instant::now();
    while !RELEASED.load(Ordering::SeqCst) && began.elapsed() < HANG {
        thread::sleep(Duration::from_millis(1));
    }
}

/// `held_start` waits for [`RELEASED`] or [`HANG`] after the spawn attempt, even if `spawn`
/// fails.
fn held_start(command: &mut Command) -> io::Result<Child> {
    let started = command.spawn();
    RETURNED.store(true, Ordering::SeqCst);
    released();
    started
}

/// `late_start` waits for [`RELEASED`] or [`HANG`] before the spawn attempt.
fn late_start(command: &mut Command) -> io::Result<Child> {
    released();
    command.spawn()
}

fn lost_start(_: &mut Command) -> io::Result<Child> {
    released();
    panic!("the case ends the starter thread ahead of its answer");
}

static STARTED_BY_THE_LOST_THREAD: AtomicU32 = AtomicU32::new(0);

static LOST_THREAD: AtomicU32 = AtomicU32::new(0);

static WAITID_REFUSED: AtomicBool = AtomicBool::new(false);

fn lost_behind_its_fork(command: &mut Command) -> io::Result<Child> {
    // SAFETY: `gettid` takes no operand and reads no memory of the caller.
    let thread = unsafe { libc::gettid() };
    LOST_THREAD.store(thread.unsigned_abs(), Ordering::SeqCst);
    let child = crate::restart::exempt(|| command.spawn())?;
    STARTED_BY_THE_LOST_THREAD.store(child.id(), Ordering::SeqCst);
    released();
    panic!("the case ends the starter thread behind its fork and ahead of its answer");
}

const ALONE: &str = "KESTRIKE_LANE_SUPERVISE_ALONE";

/// `alone` returns true in a process that `rerun` started for the case `name` alone. In any
/// other process it reruns the case and returns false.
fn alone(name: &str) -> bool {
    let test = crate::restart::case_id(module_path!(), name);
    if crate::restart::started_alone(ALONE, &test).is_some() {
        return true;
    }
    let executable = Command::new(std::env::current_exe().expect("the test executable"));
    crate::restart::rerun(executable, module_path!(), name, ALONE);
    false
}

/// The variable under which the second row of
/// [`a_spawn_in_another_thread_returns_while_a_child_stalls_ahead_of_its_exec`] starts the test
/// executable again. The process that claims that start forks the row's stalled child.
const APART: &str = "KESTRIKE_LANE_SUPERVISE_APART";

/// The variable that names the second row's scratch directory to the process started under
/// [`APART`]. The child that process forks carries it, and the row pins the child by it.
const STALLED: &str = "KESTRIKE_LANE_SUPERVISE_STALLED";

/// The bound of a premise of
/// [`a_spawn_in_another_thread_returns_while_a_child_stalls_ahead_of_its_exec`]: the wait for
/// the second row's other process to start and to reach its case.
const STARTS: Duration = Duration::from_secs(30);

/// The bound of a premise of that case: the wait for a stalled child's report of its ID behind
/// the start of the thread that forks it.
const REPORTS: Duration = Duration::from_secs(60);

/// The bound of that case's answer: the wait for the return of the spawn that the second row
/// makes on another thread while the child stalls.
const RETURNS: Duration = Duration::from_secs(30);

/// The outer end of a row of that case, and of the part of the second row that its other
/// process runs: every wait of the row ends this long behind the row's start at the latest, and
/// the other process holds the row's child no longer.
const ROW_ENDS: Duration = Duration::from_secs(140);

// The second row waits inside its outer end for the other process's start, for the child's
// report and for the spawn's return. The other process starts its own outer end behind the
// row's, so it holds the child past the answer's bound, and a spawn that stays out fails that
// bound while the child lives. A row ends ahead of the alarm of `stalled`.
const _: () = assert!(
    STARTS.as_secs() + REPORTS.as_secs() + RETURNS.as_secs() < ROW_ENDS.as_secs()
        && ROW_ENDS.as_secs() < MEMBER_ENDS as u64
);

/// Whether the line `name` of the status record of the process `id` holds the bit of `signal`.
fn status_holds(id: u32, name: &str, signal: libc::c_int) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{id}/status"));
    let status = status.expect("premise: the child's status record reads");
    let mask = status.lines().find_map(|line| line.strip_prefix(name));
    let mask = mask.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
    mask.expect("premise: the record holds the line's mask") & (1 << (signal - 1)) != 0
}

/// A child that stalls ahead of its `execve` keeps its copy of each descriptor that the process
/// which forked it held at the fork, the close-on-exec ones among them. Each row opens a
/// close-on-exec pipe, gets a child of [`stalled`], waits for the child's report of its ID,
/// drops the pipe's write end and reads the pipe once. The pipe is the case's control: it stands
/// where the exec-status descriptor of a spawn stands, which that spawn holds until its child's
/// `execve` closes the other end, and its read shows whether the stalled child holds a copy. The
/// case's answer is the second row's spawn on another thread, which returns: the thread ends as
/// the spawn returns, and the row waits for the spawned program's exit apart from it.
///
/// In the first row the case's own process forks the child, and the read finds a writer, the
/// child's copy: a spawn that another thread had under way at that fork would stay out until the
/// child ends. The row's thread blocks SIGALRM and its process ignores it ahead of that fork.
/// The child reports its ID from the hook ahead of the one of [`stalled`], so the row reads the
/// child's status record until it shows, inside [`REPORTS`], the signal unblocked and at its
/// default action, as the hook of [`stalled`] leaves it for its alarm. In the second row the
/// child's parent is a process that the case starts through an `execve`, as [`alone`] starts
/// each case whose child stalls, and that process passes the child's report on in a file. It
/// holds no copy of the pipe, so the read meets the pipe's end, and a spawn of another thread
/// returns. The row pins the child by its reported ID and the token in its environment ahead of
/// both and reads behind both that the child has not ended.
///
/// No row waits a time out: each look follows the child's report. The waits for the other
/// process's start and for a report are premises and end at [`STARTS`] and [`REPORTS`], the
/// wait for the spawn's return is the answer and ends at [`RETURNS`], and every wait of a row
/// also ends at [`ROW_ENDS`] behind the row's start; the second row's other process starts an
/// outer end of its own and runs under the bound of `rerun` beside it. Each row ends its child
/// by SIGKILL ahead of its assertions: the process that forked the child sends the KILL through
/// its pin, requires that a process took it and that the start then returns, and reads
/// `SIGKILL` in the child's status. The wait for a status has an end, and a child whose status
/// it does not bring stays unreaped. Where a row panics, the drop of a pin that stands sends
/// the KILL, and the alarm of [`stalled`] ends a child that no pin holds.
///
/// The child registers the hook of [`reporting`] with no hook that calls `setsid` ahead of it.
/// The sentence of that function's documentation on the group a reported ID leads holds for a
/// caller that registers the session's hook first, as the tool's launch does, and not for this
/// child, which stays in the group of the process that forked it and takes its signal through
/// its pin alone.
#[test]
fn a_spawn_in_another_thread_returns_while_a_child_stalls_ahead_of_its_exec() {
    use crate::process_support::Pinned;
    const NAME: &str = "a_spawn_in_another_thread_returns_while_a_child_stalls_ahead_of_its_exec";
    // A wait of the row that began at `began` ends at its own bound and at the row's outer end.
    let within = |began: Instant, bound: Duration, holds: &dyn Fn() -> bool| {
        let waited = Instant::now();
        while !holds() && waited.elapsed() < bound && began.elapsed() < ROW_ENDS {
            thread::sleep(Duration::from_millis(1));
        }
        holds()
    };
    // The status of `child`, or `None` where the row's outer end passes ahead of its end.
    let status_of = |began: Instant, child: Child| {
        let (child, status) = (RefCell::new(child), Cell::new(None));
        within(began, ROW_ENDS, &|| {
            let waited = child.borrow_mut().try_wait();
            status.set(waited.expect("the child's status reads"));
            status.get().is_some()
        });
        status.get()
    };
    // The start of a stalled child stays out while the child lives, so a thread of its own
    // makes it. The hook of `stalled` is the one hook behind the report and never returns, so
    // the start reaps the child on no path, and the reported ID names the child until `end`
    // reaps it.
    let stall = |began: Instant| {
        let mut command = Command::new("sh");
        let report = reporting(&mut command).expect("the pipe of the child's report opens");
        stalled(&mut command);
        let start = thread::spawn(move || command.spawn());
        let id = Cell::new(None);
        within(began, REPORTS, &|| {
            id.set(id.get().or_else(|| reported(&report)));
            id.get().is_some()
        });
        let id = id.get().expect("premise: the stalled child reports its ID");
        (id, Pinned::unreaped(id), start)
    };
    let end = |began: Instant, pin: Pinned, start: thread::JoinHandle<io::Result<Child>>| {
        let killed = pin.signal(libc::SIGKILL);
        let taken = matches!(killed, Ok(true));
        assert!(taken, "the stalled child takes its KILL: {killed:?}");
        let returned = within(began, ROW_ENDS, &|| start.is_finished());
        assert!(returned, "the start returns behind the child's KILL");
        let started = start.join().expect("the starting thread returns");
        let child = started.expect("the start returns once the child has ended");
        let ended = status_of(began, child).and_then(|status| status.signal());
        assert_eq!(
            ended,
            Some(libc::SIGKILL),
            "the signal that ended the child"
        );
    };
    let test = crate::restart::case_id(module_path!(), NAME);
    if crate::restart::started_alone(APART, &test).is_some() {
        let began = Instant::now();
        let row = std::env::var_os(STALLED).expect("premise: the row names its directory");
        let row = Path::new(&row);
        let (id, pin, start) = stall(began);
        std::fs::write(row.join("reporting"), id.to_string()).expect("the ID is written");
        std::fs::rename(row.join("reporting"), row.join("reported")).expect("the ID is passed on");
        let done = within(began, ROW_ENDS, &|| row.join("done").exists());
        end(began, pin, start);
        assert!(done, "the row did not let the child go");
        return;
    }
    if !alone(NAME) {
        return;
    }
    let read = |mark: &File| Mark::of(&(Kernel::REAL.mark)(mark));

    // SAFETY: `sigemptyset` and `sigaddset` write the set `alarm`, a live local, `signal` takes
    // two words, and the case runs alone in its process, whose action for SIGALRM it sets.
    let ignored = unsafe {
        let mut alarm: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut alarm);
        libc::sigaddset(&mut alarm, libc::SIGALRM);
        let blocked = process::mask(libc::SIG_BLOCK, &alarm);
        blocked.map(|()| libc::signal(libc::SIGALRM, libc::SIG_IGN))
    };
    let ignored = ignored.expect("premise: the row's thread blocks SIGALRM");
    assert_ne!(
        ignored,
        libc::SIG_ERR,
        "premise: the process ignores SIGALRM"
    );
    let began = Instant::now();
    let (mark, kept) = piped().expect("premise: a pipe");
    let (id, pin, start) = stall(began);
    drop(kept);
    // The child reports from the hook ahead of the one of `stalled`, so the row reads the
    // record until it shows what that later hook leaves, inside the report's bound.
    let held = Cell::new([true; 3]);
    within(began, REPORTS, &|| {
        let names = ["SigBlk:", "SigIgn:", "SigCgt:"];
        held.set(names.map(|name| status_holds(id, name, libc::SIGALRM)));
        held.get() == [false; 3]
    });
    let looked = (read(&mark), pin.ended(), held.get());
    end(began, pin, start);
    assert_eq!(
        looked,
        (Mark::Held, false, [false; 3]),
        "the pipe's read, whether the child had ended and whether the child blocks, ignores or \
         catches SIGALRM, for a child of the case's own process"
    );

    let began = Instant::now();
    let scratch = Scratch::new("lane-supervise");
    let (mark, kept) = piped().expect("premise: a pipe");
    let mut apart = Command::new(std::env::current_exe().expect("the test executable"));
    apart.env(STALLED, &scratch.0);
    let apart = thread::spawn(move || crate::restart::rerun(apart, module_path!(), NAME, APART));
    let told = scratch.0.join("reported");
    within(began, STARTS + REPORTS, &|| {
        told.exists() || apart.is_finished()
    });
    let id = std::fs::read_to_string(&told).ok();
    let id = id.and_then(|id| id.parse::<libc::pid_t>().ok());
    let id = id.expect("premise: the stalled child reports its ID");
    let pin = Pinned::carrying(id, STALLED, scratch.0.as_os_str());
    let pin = pin.expect("premise: the reported ID names this row's child");
    drop(kept);
    let read = read(&mark);
    let spawn = thread::spawn(|| Command::new("sh").args(["-c", "exit 0"]).spawn());
    let returned = within(began, RETURNS, &|| spawn.is_finished());
    let ended = pin.ended();
    drop(pin);
    File::create_new(scratch.0.join("done")).expect("the row lets the child go");
    let passed = within(began, ROW_ENDS, &|| apart.is_finished()) && apart.join().is_ok();
    assert_eq!(
        (read, returned, ended),
        (Mark::Ended, true, false),
        "the pipe's read, whether the spawn returned and whether the child had ended, for a \
         child of a process started through an `execve`"
    );
    let spawned = spawn.join().expect("the spawning thread returns");
    let spawned = spawned.expect("the spawn starts its program");
    let exited = status_of(began, spawned).and_then(|status| status.code());
    assert_eq!(exited, Some(0), "the spawned program's exit code");
    assert!(passed, "the process that forked the child failed its case");
}

/// How a run of [`overtaken`] cuts the launch.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// The first pause that finds the mark file records SIGTERM.
    Signal,
    /// The first pause that finds the mark file records SIGTERM and fails with `EPERM`.
    Pause,
    /// The launch bound [`SHORT`] passes with no signal recorded.
    Bound,
}

/// The launch bound of a [`Cause::Bound`] run.
const SHORT: Duration = Duration::from_secs(2);

/// [`overtaken`] waits up to `DIES` after `supervised` returns for the child's state to leave
/// [`Held::Running`] and for the group's other members to end.
const DIES: Duration = Duration::from_secs(5);

const LINE_HOLD: Duration = Duration::from_secs(3);

const MEMBER: &str = "KESTRIKE_LANE_SUPERVISE_MEMBER";

struct Overtaken {
    code: u8,
    /// Each signal passed to `Kernel::signal`, with its time since the cut.
    sends: Vec<(libc::c_int, Duration)>,
    lines: Vec<String>,
    /// When the start stays held, `before` records the child's state at the last pause of the
    /// wait for the start's return.
    before: Option<Held>,
    from_the_pause_ahead_of_the_cut_to_the_last_line: Option<Duration>,
    pauses_of_the_cut: Vec<Duration>,
    mark_reads: usize,
    /// The child's state after the run, read while the start is still held.
    state: Held,
    member_runs: bool,
    trapped: bool,
    stated: String,
    /// The signal recorded in the run's `Interrupt`.
    recorded: Option<i32>,
}

#[derive(Clone, Copy)]
struct Placed {
    trap: &'static str,
    cause: Cause,
    /// A pause sets [`RELEASED`] once `release` has passed since the cut. `None` holds the start
    /// until `overtaken` has read the child's state after the tool returns.
    release: Option<Duration>,
    mark: &'static dyn Fn(&File) -> io::Result<usize>,
    /// `say` sleeps for `line` after it records the line of a [`Cause::Bound`] cut.
    line: Duration,
    /// `signal` sleeps for `term` before it sends the group's SIGTERM.
    term: Duration,
}

const PLAIN: Placed = Placed {
    trap: EXITS,
    cause: Cause::Signal,
    release: Some(Duration::ZERO),
    mark: Kernel::REAL.mark,
    line: Duration::ZERO,
    term: Duration::ZERO,
};

/// `overtaken` tests a launch that is cut after the child runs `trap <trap> TERM` but before
/// `held_start` returns. The cut is the pause that records SIGTERM; for [`Cause::Bound`] it is
/// the `say` call with the bound's line. The shell creates its mark file once a member of its
/// group, which becomes `sleep 600`, has written its own stat record.
fn overtaken(placed: Placed) -> Overtaken {
    use crate::process_support::{Pinned, records};
    let scratch = Scratch::new("lane-supervise");
    let path = |name: &str| scratch.0.join(name);
    let (mark, trapped, end) = (path("ran"), path("trapped"), path("end"));
    let record = path("member");
    let trap = placed.trap;
    let member = "read -r s < /proc/$$/stat; printf \"%s\\n\" \"$s\" > \"$0.tmp\" && \
                  mv \"$0.tmp\" \"$0\"; exec sleep 600";
    let script = format!(
        "trap {trap} TERM; {MEMBER}=\"$4\" sh -c '{member}' \"$3\" </dev/null >/dev/null 2>&1 & \
         until [ -e \"$3\" ]; do sleep 0.01; done; : > \"$1\"; while :; do sleep 0.05; done"
    );
    let command = words(&[
        "sh",
        "-c",
        &script,
        "sh",
        mark.to_str().expect("UTF-8"),
        trapped.to_str().expect("UTF-8"),
        record.to_str().expect("UTF-8"),
        scratch.0.to_str().expect("UTF-8"),
    ]);
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::<String>::new()));
    let (report, child) = (OnceCell::new(), Cell::new(None));
    let (cut, before) = (Cell::new(None::<Instant>), Cell::new(None));
    let (ahead, read) = (Cell::new(Instant::now()), Cell::new(None::<Instant>));
    let last_line = Cell::new(None::<Instant>);
    let (pauses, member) = (RefCell::new(Vec::new()), OnceCell::new());
    let mark_reads = Cell::new(0);
    let release = || {
        if let (Some(held), Some(began)) = (placed.release, cut.get())
            && began.elapsed() >= held
        {
            RELEASED.store(true, Ordering::SeqCst);
        }
    };
    let read_mark = |pipe: &File| {
        mark_reads.set(mark_reads.get() + 1);
        release();
        (placed.mark)(pipe)
    };
    // The tool says `said` lines at the cut, before it waits for the start's return.
    let said = usize::from(placed.cause != Cause::Signal);
    let marked = || {
        let began = Instant::now();
        while !mark.exists() && began.elapsed() < HANG {
            thread::sleep(Duration::from_millis(1));
        }
    };
    let begin = || {
        assert!(mark.exists(), "premise: the program made its mark");
        let released = RELEASED.load(Ordering::SeqCst);
        assert!(!released, "premise: the start is held at the cut");
        let named = records(&record).expect("premise: the member's record reads");
        let [named] = named.as_slice() else {
            panic!("premise: the member's record names one process: {named:?}");
        };
        let pinned = Pinned::carrying(named.pid, MEMBER, scratch.0.as_os_str());
        let pinned = pinned.expect("premise: the record names this run's member");
        let own = pinned
            .wrote(named)
            .expect("premise: the member's record reads again");
        let grouped = own && named.group == named.parent;
        assert!(grouped, "premise: the member runs in its parent's group");
        assert!(member.set(pinned).is_ok(), "premise: one cut");
        cut.set(Some(Instant::now()));
    };
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        let behind = cut.get().map_or(Duration::ZERO, |cut| cut.elapsed());
        sends.borrow_mut().push((signal, behind));
        if signal == libc::SIGTERM {
            thread::sleep(placed.term);
        }
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        let entered = Instant::now();
        if child.get().is_none() {
            child.set(report.get().and_then(reported));
        }
        if cut.get().is_none() {
            if placed.cause == Cause::Bound {
                if report.get().is_some() {
                    marked();
                }
            } else if mark.exists() {
                begin();
                interrupt.record(libc::SIGTERM);
                if placed.cause == Cause::Pause {
                    ahead.set(Instant::now());
                    return Err(io::Error::from_raw_os_error(libc::EPERM));
                }
            }
            let paused = (Kernel::REAL.pause)(time);
            ahead.set(Instant::now());
            return paused;
        }
        let follows = read.get().unwrap_or(entered);
        read.set(Some(follows));
        let killed = sends.borrow().iter().any(|send| send.0 == libc::SIGKILL);
        if lines.borrow().len() == said && !killed {
            pauses.borrow_mut().push(entered.duration_since(follows));
        }
        release();
        // The tool blocks in this pause, so the read precedes the tool's next signal.
        if let (None, Some(child)) = (placed.release, child.get())
            && lines.borrow().len() == said
        {
            before.set(Some(process::held(child).expect("the child's state reads")));
        }
        (Kernel::REAL.pause)(time)
    };
    let say = |line: String| {
        last_line.set(Some(Instant::now()));
        let cuts = placed.cause == Cause::Bound && cut.get().is_none();
        if cuts {
            marked();
            begin();
            read.set(cut.get());
        }
        lines.borrow_mut().push(line);
        if cuts {
            thread::sleep(placed.line);
        }
    };
    let prepare = |command: &mut Command| {
        let read = reporting(command).expect("the pipe of the child's report opens");
        report.set(read).expect("the tool prepares one command");
    };
    let kernel = Kernel {
        signal: &signal,
        pause: &pause,
        prepare: &prepare,
        start: held_start,
        mark: &read_mark,
        say: &say,
        ..Kernel::REAL
    };
    let launch = if placed.cause == Cause::Bound {
        SHORT
    } else {
        super::LAUNCH
    };
    let request = Request {
        end: Some(&end),
        launch,
        ..requested(Duration::from_secs(600), "600", &command)
    };
    let code = supervised(&request, &kernel, &interrupt);
    let out = last_line.get().map(|last| last.duration_since(ahead.get()));
    assert!(cut.get().is_some(), "the launch was cut");
    let child = child.get().or_else(|| report.get().and_then(reported));
    let child: u32 = child.expect("the child reported");
    let pinned = member.get().expect("the member was pinned at the cut");
    // The test executable's fork handler requests SIGKILL as the child's parent-death signal.
    // Holding the start keeps the forking thread alive while `overtaken` polls the child's state.
    let behind = Instant::now();
    let (state, member_runs) = loop {
        let state = process::held(child).expect("the child's state reads");
        let member_runs = !pinned.ended();
        if (state != Held::Running && !member_runs) || behind.elapsed() >= DIES {
            break (state, member_runs);
        }
        thread::sleep(Duration::from_millis(5));
    };
    if state == Held::Running {
        let ended = process::pidfd(child).and_then(|child| process::killed_through(&child));
        ended.expect("the running child gets its KILL");
    }
    RELEASED.store(true, Ordering::SeqCst);
    Overtaken {
        code,
        sends: sends.into_inner(),
        lines: lines.into_inner(),
        before: before.get(),
        from_the_pause_ahead_of_the_cut_to_the_last_line: out,
        pauses_of_the_cut: pauses.into_inner(),
        mark_reads: mark_reads.get(),
        state,
        member_runs,
        trapped: trapped.try_exists().expect("the trap file's entry reads"),
        stated: end_text(&end),
        recorded: interrupt.recorded(),
    }
}

/// In [`overtaken`], the TERM trap creates the trap file and exits with status 7.
const EXITS: &str = "': > \"$2\"; exit 7'";

fn kernel_takes_the_group_flag() -> bool {
    let mut child = leader("sleep", &["600"]);
    let descriptor = process::pidfd(child.id()).expect("premise: the probe's descriptor opens");
    let number = libc::c_long::from(descriptor.as_raw_fd());
    let group = libc::PIDFD_SIGNAL_PROCESS_GROUP as libc::c_long;
    // SAFETY: The null `info` argument tells `pidfd_send_signal` to use kernel-generated signal
    // information.
    let sent = unsafe {
        let words = [number, libc::SIGKILL.into(), 0, group, 0, 0];
        crate::process_support::raw(libc::SYS_pidfd_send_signal, words)
    };
    let refused = io::Error::last_os_error();
    child.kill().expect("the probe's child gets its KILL");
    child.wait().expect("the probe's child is reaped");
    match (sent, refused.raw_os_error()) {
        (0, _) => true,
        (_, Some(libc::EINVAL)) => false,
        _ => panic!("premise: the kernel takes the flagged call or answers EINVAL: {refused}"),
    }
}

fn signals(left: &Overtaken) -> Vec<libc::c_int> {
    left.sends.iter().map(|send| send.0).collect()
}

/// An empty `pauses_of_the_cut` makes `before == None` consistent with the child running until
/// `SIGKILL`.
fn ran_to_the_kill(left: &Overtaken) -> bool {
    let unpaused = left.before.is_none() && left.pauses_of_the_cut.is_empty();
    unpaused || left.before == Some(Held::Running)
}

const ONE_PAUSE: &str = "a wait that ends at its bound makes one such pause, behind a clock \
                         reading ahead of the deadline";

#[test]
fn a_stop_recorded_while_the_program_runs_ahead_of_the_start_s_return_gives_the_group_its_term() {
    if !alone(
        "a_stop_recorded_while_the_program_runs_ahead_of_the_start_s_return_gives_the_group_its_term",
    ) {
        return;
    }
    let left = overtaken(PLAIN);
    assert_eq!((left.code, &left.lines), (143, &Vec::new()));
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
    assert!(!left.member_runs, "a member of the group runs on");
}

#[test]
fn a_mark_whose_read_fails_sends_no_kill_ahead_of_the_start_s_return() {
    if !alone("a_mark_whose_read_fails_sends_no_kill_ahead_of_the_start_s_return") {
        return;
    }
    let left = overtaken(Placed {
        mark: &|_| Err(io::Error::from_raw_os_error(libc::EIO)),
        ..PLAIN
    });
    assert_eq!((left.code, &left.lines), (143, &Vec::new()));
    assert!(left.mark_reads > 0, "the tool made no read of the mark");
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
}

#[test]
fn a_start_that_stays_out_behind_such_a_stop_ends_the_running_program_and_its_group_by_kill() {
    if !alone(
        "a_start_that_stays_out_behind_such_a_stop_ends_the_running_program_and_its_group_by_kill",
    ) {
        return;
    }
    let left = overtaken(Placed {
        release: None,
        ..PLAIN
    });
    let said = "deadline: the start of sh did not return 10 seconds behind its stop; sh may run";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(left.sends, []);
    let early = "the child ended ahead of the reap's bound";
    assert!(ran_to_the_kill(&left), "{early}: {:?}", left.before);
    let out = left.from_the_pause_ahead_of_the_cut_to_the_last_line;
    assert!(out >= Some(REAP), "{out:?}");
    let late = late(&left.pauses_of_the_cut, REAP);
    assert!(
        late <= 1,
        "{late} pauses began {REAP:?} behind the cut; {ONE_PAUSE}"
    );
    assert_eq!(left.state, Held::Ended(-libc::SIGKILL));
    assert!(!left.trapped, "the program's TERM trap ran");
    assert_eq!(left.stated, "");
    if kernel_takes_the_group_flag() {
        assert!(!left.member_runs, "a member of the group runs on");
    }
}

const HOLD: Duration = Duration::from_secs(6);

/// The cut starts [`super::GRACE`], so the [`HOLD`] before the start returns consumes part of the
/// grace period.
#[test]
fn the_grace_of_a_child_handed_back_behind_a_cut_counts_from_the_cut() {
    if !alone("the_grace_of_a_child_handed_back_behind_a_cut_counts_from_the_cut") {
        return;
    }
    let left = overtaken(Placed {
        trap: "''",
        release: Some(HOLD),
        term: HOLD,
        ..PLAIN
    });
    assert_eq!((left.code, &left.lines), (143, &Vec::new()));
    let [(libc::SIGTERM, term), (libc::SIGKILL, kill)] = left.sends[..] else {
        panic!("the group gets one TERM and one KILL: {:?}", left.sends);
    };
    assert!(term >= HOLD, "{term:?}");
    assert!(kill >= super::GRACE, "{kill:?}");
    let late = late(&left.pauses_of_the_cut, super::GRACE);
    let grace = super::GRACE;
    assert!(
        late <= 1,
        "{late} pauses began {grace:?} behind the cut; {ONE_PAUSE}"
    );
    assert_eq!(left.stated, "signal 9\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
    assert!(!left.member_runs, "a member of the group runs on");
}

#[test]
fn the_grace_of_a_child_handed_back_behind_a_cut_at_the_bound_counts_from_ahead_of_its_line() {
    if !alone(
        "the_grace_of_a_child_handed_back_behind_a_cut_at_the_bound_counts_from_ahead_of_its_line",
    ) {
        return;
    }
    let left = overtaken(Placed {
        trap: "''",
        cause: Cause::Bound,
        line: LINE_HOLD,
        ..PLAIN
    });
    let said = "deadline: the start of sh passed its 2s; stopping it";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    let late = late(&left.pauses_of_the_cut, super::GRACE);
    let grace = super::GRACE;
    assert!(
        late <= 1,
        "{late} pauses began {grace:?} behind the cut; {ONE_PAUSE}"
    );
    assert_eq!(left.stated, "signal 9\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
    assert!(!left.member_runs, "a member of the group runs on");
}

#[test]
fn a_launch_cut_by_a_failed_pause_stops_a_running_program_by_term_and_gives_an_unread_exit() {
    if !alone(
        "a_launch_cut_by_a_failed_pause_stops_a_running_program_by_term_and_gives_an_unread_exit",
    ) {
        return;
    }
    let left = overtaken(Placed {
        cause: Cause::Pause,
        ..PLAIN
    });
    let said = "deadline: the start of sh cannot be awaited: the pause between two readings \
                failed: Operation not permitted (os error 1); stopping it";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(left.recorded, Some(libc::SIGTERM));
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
}

#[test]
fn a_launch_cut_at_its_bound_stops_a_running_program_by_term_and_gives_an_unread_exit() {
    if !alone("a_launch_cut_at_its_bound_stops_a_running_program_by_term_and_gives_an_unread_exit")
    {
        return;
    }
    let left = overtaken(Placed {
        cause: Cause::Bound,
        ..PLAIN
    });
    let said = "deadline: the start of sh passed its 2s; stopping it";
    assert_eq!((left.code, &left.lines), (UNREAD, &vec![said.to_owned()]));
    assert_eq!(left.recorded, None);
    assert_eq!(signals(&left), [libc::SIGTERM, libc::SIGKILL]);
    assert!(left.trapped, "the program's TERM trap did not run");
    assert_eq!(left.stated, "exit 7\n");
    assert_eq!(left.state, Held::Gone, "the child stays unreaped");
}

/// The cut starts the [`REAP`] wait for the start to return, so the [`LINE_HOLD`] delay in `say`
/// consumes part of that wait.
#[test]
fn a_cut_whose_line_is_held_ends_its_wait_for_the_start_at_the_reap_s_bound_behind_the_cut() {
    if !alone(
        "a_cut_whose_line_is_held_ends_its_wait_for_the_start_at_the_reap_s_bound_behind_the_cut",
    ) {
        return;
    }
    let left = overtaken(Placed {
        cause: Cause::Bound,
        release: None,
        line: LINE_HOLD,
        ..PLAIN
    });
    let said = [
        "deadline: the start of sh passed its 2s; stopping it",
        "deadline: the start of sh did not return 10 seconds behind its stop; sh may run",
    ];
    assert_eq!(
        (left.code, &left.lines),
        (UNREAD, &said.map(str::to_owned).to_vec())
    );
    let early = "the child ended ahead of the reap's bound";
    assert!(ran_to_the_kill(&left), "{early}: {:?}", left.before);
    let out = left.from_the_pause_ahead_of_the_cut_to_the_last_line;
    assert!(out >= Some(REAP), "{out:?}");
    let late = late(&left.pauses_of_the_cut, REAP);
    assert!(
        late <= 1,
        "{late} pauses began {REAP:?} behind the cut; {ONE_PAUSE}"
    );
    assert_eq!(left.state, Held::Ended(-libc::SIGKILL));
}

#[test]
fn a_launch_cut_by_a_signal_gives_the_signal_s_code_where_the_start_then_fails() {
    if !alone("a_launch_cut_by_a_signal_gives_the_signal_s_code_where_the_start_then_fails") {
        return;
    }
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        if interrupt.recorded().is_some() {
            RELEASED.store(true, Ordering::SeqCst);
        } else if RETURNED.load(Ordering::SeqCst) {
            interrupt.record(libc::SIGTERM);
        }
        (Kernel::REAL.pause)(time)
    };
    let kernel = Kernel {
        signal: &signal,
        pause: &pause,
        start: held_start,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&[ABSENT]);
    let request = requested(Duration::from_secs(600), "600", &command);
    let code = supervised(&request, &kernel, &interrupt);
    assert_eq!((code, lines.into_inner()), (143, Vec::new()));
    assert_eq!(sends.into_inner(), []);
}

#[test]
fn a_signal_recorded_behind_the_spent_launch_bound_leaves_the_cut_a_cut_at_the_bound() {
    if !alone("a_signal_recorded_behind_the_spent_launch_bound_leaves_the_cut_a_cut_at_the_bound") {
        return;
    }
    let interrupt = Interrupt::new();
    let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let recorded_at_the_line = Cell::new(None);
    let launch = Duration::from_millis(300);
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push(signal);
        (Kernel::REAL.signal)(to, signal)
    };
    let pause = |time: Duration| {
        if interrupt.recorded().is_some() {
            RELEASED.store(true, Ordering::SeqCst);
        } else if RETURNED.load(Ordering::SeqCst) {
            thread::sleep(launch);
            interrupt.record(libc::SIGTERM);
            return Ok(());
        }
        (Kernel::REAL.pause)(time)
    };
    let say = |line: String| {
        recorded_at_the_line.set(interrupt.recorded());
        lines.borrow_mut().push(line);
    };
    let kernel = Kernel {
        signal: &signal,
        pause: &pause,
        start: held_start,
        say: &say,
        ..Kernel::REAL
    };
    let command = words(&["sh", "-c", "exit 0"]);
    let request = Request {
        launch,
        ..requested(Duration::from_secs(600), "600", &command)
    };
    let code = supervised(&request, &kernel, &interrupt);
    let said = "deadline: the start of sh passed its 300ms; stopping it";
    assert_eq!((code, lines.into_inner()), (UNREAD, vec![said.to_owned()]));
    assert_eq!(
        recorded_at_the_line.get(),
        Some(libc::SIGTERM),
        "the case recorded no SIGTERM ahead of the bound's line"
    );
    assert_eq!(sends.into_inner(), [libc::SIGTERM, libc::SIGKILL]);
}

#[test]
fn a_starter_thread_that_ends_with_no_answer_gives_the_code_of_an_unread_exit() {
    if !alone("a_starter_thread_that_ends_with_no_answer_gives_the_code_of_an_unread_exit") {
        return;
    }
    for cut in [true, false] {
        let interrupt = Interrupt::new();
        let (sends, lines) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let prepared = Cell::new(false);
        let signal = |to: libc::pid_t, signal: libc::c_int| {
            sends.borrow_mut().push(signal);
            (Kernel::REAL.signal)(to, signal)
        };
        let pause = |time: Duration| {
            if interrupt.recorded().is_some() {
                RELEASED.store(true, Ordering::SeqCst);
            } else if cut && prepared.get() {
                interrupt.record(libc::SIGTERM);
            }
            (Kernel::REAL.pause)(time)
        };
        let kernel = Kernel {
            signal: &signal,
            pause: &pause,
            prepare: &|_| prepared.set(true),
            start: lost_start,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        RELEASED.store(!cut, Ordering::SeqCst);
        let command = words(&["sh", "-c", "exit 0"]);
        let request = requested(Duration::from_secs(600), "600", &command);
        let code = supervised(&request, &kernel, &interrupt);
        let said = "deadline: the thread that starts sh ended with no answer; sh may run";
        assert_eq!(
            (code, lines.into_inner()),
            (UNREAD, vec![said.to_owned()]),
            "cut by a recorded SIGTERM ahead of the thread's end: {cut}"
        );
        assert_eq!(interrupt.recorded().is_some(), cut);
        assert_eq!(sends.into_inner(), [], "cut: {cut}");
    }
}

struct Lost {
    code: u8,
    lines: Vec<String>,
    state: Held,
    member_runs: bool,
}

fn lost(cut: bool) -> Lost {
    use crate::process_support::{Pinned, answering, continued, failure};
    RELEASED.store(false, Ordering::SeqCst);
    STARTED_BY_THE_LOST_THREAD.store(0, Ordering::SeqCst);
    LOST_THREAD.store(0, Ordering::SeqCst);
    let interrupt = Interrupt::new();
    let lines = RefCell::new(Vec::new());
    let (membership, member) = (OnceCell::new(), OnceCell::<Pinned>::new());
    let marked = Cell::new(false);
    let _answers = cut.then(|| {
        answering(libc::SYS_waitid, |_| {
            if WAITID_REFUSED.load(Ordering::SeqCst) {
                failure(libc::EBADF)
            } else {
                continued()
            }
        })
    });
    let prepare = |command: &mut Command| {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let read = membered(command).expect("the pipe of the member's report opens");
        membership.set(read).expect("the tool prepares one command");
        WAITID_REFUSED.store(cut, Ordering::SeqCst);
    };
    let pause = |time: Duration| {
        if member.get().is_none()
            && let Some(id) = membership.get().and_then(reported)
        {
            let id = libc::pid_t::try_from(id).expect("a process id fits pid_t");
            let token = std::env::var_os(ALONE).expect("premise: the case runs alone");
            let pinned = Pinned::carrying(id, ALONE, &token);
            let pinned = pinned.expect("premise: the reported ID names this case's member");
            assert!(member.set(pinned).is_ok(), "premise: one member");
            if cut {
                interrupt.record(libc::SIGTERM);
            } else {
                RELEASED.store(true, Ordering::SeqCst);
            }
        }
        (Kernel::REAL.pause)(time)
    };
    let mark = |pipe: &File| {
        if cut && !marked.replace(true) {
            WAITID_REFUSED.store(false, Ordering::SeqCst);
            RELEASED.store(true, Ordering::SeqCst);
            let thread = LOST_THREAD.load(Ordering::SeqCst);
            assert_ne!(thread, 0, "premise: the starter stored its thread ID");
            let task = format!("/proc/self/task/{thread}");
            let began = Instant::now();
            while Path::new(&task).exists() && began.elapsed() < HANG {
                thread::sleep(Duration::from_millis(1));
            }
            let gone = !Path::new(&task).exists();
            assert!(gone, "premise: the starter's thread ended");
        }
        (Kernel::REAL.mark)(pipe)
    };
    let kernel = Kernel {
        pause: &pause,
        prepare: &prepare,
        start: lost_behind_its_fork,
        mark: &mark,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sleep", "600"]);
    let request = requested(Duration::from_secs(600), "600", &command);
    let code = supervised(&request, &kernel, &interrupt);
    let child = STARTED_BY_THE_LOST_THREAD.load(Ordering::SeqCst);
    assert_ne!(child, 0, "premise: the starter forked the command");
    let pinned = Pinned::unreaped(child);
    let member = member.get().expect("premise: a pause pinned the member");
    let began = Instant::now();
    while !(pinned.ended() && member.ended()) && began.elapsed() < DIES {
        thread::sleep(Duration::from_millis(5));
    }
    let state = process::held(child).expect("the command's state reads");
    let id = libc::pid_t::try_from(child).expect("a process id fits pid_t");
    // SAFETY: a null status pointer makes `waitpid` store nothing, and `id` names the command,
    // which the lost starter left unreaped.
    unsafe { libc::waitpid(id, std::ptr::null_mut(), libc::WNOHANG) };
    Lost {
        code,
        lines: lines.into_inner(),
        state,
        member_runs: !member.ended(),
    }
}

#[test]
fn a_starter_thread_that_ends_behind_its_fork_leaves_the_command_to_the_tool_s_kill() {
    if !alone("a_starter_thread_that_ends_behind_its_fork_leaves_the_command_to_the_tool_s_kill") {
        return;
    }
    let grouped = kernel_takes_the_group_flag();
    for cut in [false, true] {
        let left = lost(cut);
        let said = "deadline: the thread that starts sleep ended with no answer; sleep may run";
        assert_eq!(
            (left.code, left.lines),
            (UNREAD, vec![said.to_owned()]),
            "cut: {cut}"
        );
        let ended = Held::Ended(-libc::SIGKILL);
        assert_eq!(left.state, ended, "the forked command, cut: {cut}");
        if grouped {
            assert!(!left.member_runs, "a member runs on, cut: {cut}");
        }
    }
}

/// The stop is recorded once the tool has prepared the command, and the start forks the child
/// behind the cut. The child stalls ahead of its `execve`: the tool reads a writer at the mark
/// and ends the child by `SIGKILL`, the child's group gets no grace between its TERM and its
/// KILL, and the tool reads the child's state behind that KILL with no pause ahead of the
/// reading. The count of those pauses reads `None` for a run with no KILL or no state reading
/// of the child behind it, and the case requires `Some(0)`. The code 143 with no line shows
/// that a reading of the wait behind the cut found the start's answer. That wait reads once
/// more at or behind its bound of `REAP`, so the answer may have come at that last reading; a
/// start whose answer no reading of the wait finds gives `UNREAD` and a line. The case also
/// holds the clock: the run returns less than `REAP` behind the cut.
#[test]
fn a_child_forked_behind_the_cut_and_stalled_ahead_of_its_exec_gets_its_kill_inside_the_reap() {
    if !alone(
        "a_child_forked_behind_the_cut_and_stalled_ahead_of_its_exec_gets_its_kill_inside_the_reap",
    ) {
        return;
    }
    let ((code, sends, lines, _, reaped, ran, stated), seen) = cut(Cutting {
        stop: Some(Stop::AtThePreparationAheadOfTheFork),
        ..CUT
    });
    let behind = seen.from_the_cut_to_the_first_signal;
    let after = seen.from_the_first_signal_to_the_return;
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    let took = behind + after;
    assert!(took < REAP, "{took:?} from the cut to the return");
    seen.expect_no_grace();
    seen.expect_no_pause_behind_the_kill();
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

#[test]
fn a_mark_whose_reads_fail_and_then_show_a_writer_ends_the_stalled_child_by_kill() {
    if !alone("a_mark_whose_reads_fail_and_then_show_a_writer_ends_the_stalled_child_by_kill") {
        return;
    }
    let failing = 3;
    let ((code, sends, lines, _, reaped, ran, stated), seen) = cut(Cutting {
        stop: Some(Stop::AtTheStall),
        failing_mark_reads: failing,
        ..CUT
    });
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    let reads = seen.mark_reads;
    assert!(reads > failing, "{reads} reads of the mark");
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

#[test]
fn a_member_that_outlives_a_child_killed_ahead_of_its_exec_gets_the_group_s_kill_at_once() {
    if !alone(
        "a_member_that_outlives_a_child_killed_ahead_of_its_exec_gets_the_group_s_kill_at_once",
    ) {
        return;
    }
    let ((code, sends, lines, _, reaped, ran, stated), seen) = cut(Cutting {
        stop: Some(Stop::AtTheStall),
        member: true,
        ..CUT
    });
    assert_eq!((code, lines), (143, Vec::new()));
    assert_eq!(sends, [libc::SIGTERM, libc::SIGKILL]);
    let ran_at_the_kill = seen.member_ran_at_the_kill;
    assert_eq!(
        ran_at_the_kill,
        Some(true),
        "the member at the group's KILL"
    );
    seen.expect_no_grace();
    assert_eq!(seen.member_runs, Some(false), "the member runs on");
    assert_eq!(reaped, Some(true), "the child stays unreaped");
    assert!(!ran, "the command's program ran");
    assert_eq!(stated, "signal 9\n");
}

#[test]
fn a_mark_reads_as_ended_only_at_the_end_of_a_pipe_with_no_writer() {
    if !alone("a_mark_reads_as_ended_only_at_the_end_of_a_pipe_with_no_writer") {
        return;
    }
    let read = |mark: &File| Mark::of(&(Kernel::REAL.mark)(mark));
    let (mark, kept) = piped().expect("premise: a pipe");
    assert_eq!(read(&mark), Mark::Held);
    let unreadable = File::from(kept.try_clone().expect("premise: a second writer"));
    assert_eq!(read(&unreadable), Mark::Unread);
    drop(kept);
    assert_eq!(read(&mark), Mark::Held, "one of two writers is left");
    drop(unreadable);
    assert_eq!(read(&mark), Mark::Ended);
    assert_eq!(Mark::of(&Ok(1)), Mark::Unread);
}

#[test]
fn a_pipe2_that_returns_0_and_writes_no_descriptor_is_refused_and_owns_nothing() {
    if !alone("a_pipe2_that_returns_0_and_writes_no_descriptor_is_refused_and_owns_nothing") {
        return;
    }
    crate::process_support::call_answered(libc::SYS_pipe2, 0);
    let refused = piped().expect_err("a pipe with no descriptor");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert!(open(0), "descriptor 0 is closed");
}

/// The C library issues `fcntl64` for `fcntl` on 32-bit ARM and x86.
#[cfg(any(target_arch = "arm", target_arch = "x86"))]
const FLAG_CALLS: &[libc::c_long] = &[libc::SYS_fcntl, libc::SYS_fcntl64];
#[cfg(not(any(target_arch = "arm", target_arch = "x86")))]
const FLAG_CALLS: &[libc::c_long] = &[libc::SYS_fcntl];

#[test]
fn a_pipe_with_an_end_that_lacks_a_flag_is_refused_and_both_its_ends_are_closed() {
    if !alone("a_pipe_with_an_end_that_lacks_a_flag_is_refused_and_both_its_ends_are_closed") {
        return;
    }
    let unset: libc::c_long = 0;
    let rows = [
        None,
        Some((0, libc::F_SETFL)),
        Some((0, libc::F_SETFD)),
        Some((1, libc::F_SETFL)),
        Some((1, libc::F_SETFD)),
    ];
    for row in rows {
        let (read, write) = piped().expect("premise: a pipe with both flags on both ends");
        let ends = [read.as_raw_fd(), write.as_raw_fd()];
        if let Some((end, set)) = row {
            // SAFETY: `F_SETFL` and `F_SETFD` read the descriptor number and the flag word.
            let cleared = unsafe { libc::fcntl(ends[end], set, unset) };
            assert_eq!(cleared, 0, "premise: {}", io::Error::last_os_error());
        }
        let checked = flagged(read, write);
        let left = ends.map(open);
        match (row, checked) {
            (None, Ok(_)) => assert_eq!(left, [true; 2], "an end of the taken pipe is closed"),
            (Some(_), Err(refused)) => {
                assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{row:?}");
                assert_eq!(left, [false; 2], "{row:?}: an end stays open");
            }
            (row, checked) => panic!("(end, cleared flag word) {row:?}: {checked:?}"),
        }
    }
    let held = descriptors();
    let filtered = thread::spawn(|| {
        for call in FLAG_CALLS {
            crate::process_support::call_answered(*call, libc::EPERM);
        }
        piped().map(drop)
    });
    let unread = filtered.join().expect("the filtered thread returns");
    let unread = unread.expect_err("a pipe whose flags cannot be read");
    assert_eq!(unread.raw_os_error(), Some(libc::EPERM), "{unread}");
    assert_eq!(
        descriptors(),
        held,
        "the descriptors behind the unread pipe"
    );
    for failing in 0..4_usize {
        let filtered = thread::spawn(move || {
            let armed = Arc::new(AtomicBool::new(false));
            let (arming, mut seen) = (Arc::clone(&armed), 0);
            let _answers = crate::process_support::answering(libc::SYS_fcntl, move |_| {
                if !arming.load(Ordering::SeqCst) {
                    return crate::process_support::continued();
                }
                seen += 1;
                if seen == failing + 1 {
                    crate::process_support::failure(libc::EPERM)
                } else {
                    crate::process_support::continued()
                }
            });
            let (read, write) = piped().expect("premise: a pipe ahead of the failing query");
            let ends = [read.as_raw_fd(), write.as_raw_fd()];
            drop((read, write));
            armed.store(true, Ordering::SeqCst);
            let unread = piped().map(drop);
            armed.store(false, Ordering::SeqCst);
            (unread, ends.map(open))
        });
        let (unread, left) = filtered.join().expect("the filtered thread returns");
        let unread = unread.expect_err("a pipe with a flag query that fails");
        assert_eq!(unread.raw_os_error(), Some(libc::EPERM), "query {failing}");
        assert_eq!(left, [false; 2], "query {failing}: an end stays open");
    }
}

struct Graced {
    pid: u32,
    /// `sends` records each signal at entry to `signal`.
    sends: Vec<(libc::c_int, Instant)>,
    first_reading_behind_the_term: Instant,
    passes: Vec<Instant>,
    lines: Vec<String>,
    returned: Instant,
}

/// The leader has ended and every pass fails with `EIO`, so the wait between the two signals
/// runs to its deadline.
fn graced<T>(clear: impl FnOnce(&Kernel<'_>, &Child) -> T) -> (T, Graced) {
    let mut child = leader("sh", &["-c", "exit 0"]);
    let pid = child.id();
    assert_eq!(ended(pid), Held::Ended(0), "premise: the leader has ended");
    let (sends, passes) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let (lines, first) = (RefCell::new(Vec::new()), Cell::new(None));
    let signal = |to: libc::pid_t, signal: libc::c_int| {
        sends.borrow_mut().push((signal, Instant::now()));
        (Kernel::REAL.signal)(to, signal)
    };
    let held = |pid: u32| {
        if first.get().is_none() && !sends.borrow().is_empty() {
            first.set(Some(Instant::now()));
        }
        (Kernel::REAL.held)(pid)
    };
    let live = |_| {
        passes.borrow_mut().push(Instant::now());
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let kernel = Kernel {
        held: &held,
        signal: &signal,
        live: &live,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let cleared = clear(&kernel, &child);
    let returned = Instant::now();
    child.wait().expect("the leader is reaped");
    let left = Graced {
        pid,
        sends: sends.into_inner(),
        first_reading_behind_the_term: first.get().expect("a reading behind the TERM"),
        passes: passes.into_inner(),
        lines: lines.into_inner(),
        returned,
    };
    (cleared, left)
}

const TWO_PASSES: &str = "a wait that ends at its bound takes two such passes, one behind a \
                          clock reading ahead of the deadline and the last";

#[test]
fn a_grace_shorter_than_the_tool_s_own_bounds_the_wait_and_reports_unread_members() {
    let grace = Duration::from_secs(1);
    let (read, left) =
        graced(|kernel, child| cleared(kernel, child.id(), Grace::Behind(grace), &|| false));
    let Ok(Cleared::Unread(error, waited)) = &read else {
        panic!("the grace ran to its bound with its members unread: {read:?}");
    };
    assert!(error.contains("os error 5"), "{error}");
    let [(libc::SIGTERM, termed), (libc::SIGKILL, killed)] = left.sends[..] else {
        panic!("the group gets one TERM and one KILL: {:?}", left.sends);
    };
    let between = killed.duration_since(termed);
    assert!(between >= grace, "{between:?} from the TERM to the KILL");
    let first = left.first_reading_behind_the_term;
    let late = late(&left.passes, first + grace);
    assert!(
        late <= 2,
        "{late} passes began {grace:?} behind the TERM; {TWO_PASSES}"
    );
    let (least, most) = (
        killed.duration_since(first),
        left.returned.duration_since(termed),
    );
    assert!(
        least <= *waited && *waited <= most,
        "{waited:?} where the case measured {least:?} to {most:?}"
    );
}

/// The deadline falls 2.5 seconds after `anchor`; at least one second of that grace elapses
/// before SIGTERM.
#[test]
fn a_grace_anchored_ahead_of_the_term_ends_at_its_anchor_s_bound_and_states_its_own_length() {
    let length = Duration::from_millis(2500);
    let anchor = Instant::now();
    let bound = anchor + length;
    thread::sleep(Duration::from_secs(1));
    let (_, left) =
        graced(|kernel, child| clear(kernel, child, "sh", Grace::Until(Some(bound)), &|| false));
    let [(libc::SIGTERM, termed), (libc::SIGKILL, killed)] = left.sends[..] else {
        panic!("the group gets one TERM and one KILL: {:?}", left.sends);
    };
    assert!(killed >= bound, "the KILL came ahead of the bound");
    let late = late(&left.passes, bound);
    assert!(
        late <= 2,
        "{late} passes began at or behind the bound; {TWO_PASSES}"
    );
    let least = killed.duration_since(left.first_reading_behind_the_term);
    let most = left.returned.duration_since(termed);
    let said: Vec<String> = (least.as_secs()..=most.as_secs())
        .map(|seconds| {
            format!(
                "deadline: the group of sh ({}) got its KILL {seconds} seconds behind its TERM \
                 with its members unread: Input/output error (os error 5)",
                left.pid
            )
        })
        .collect();
    let [line] = left.lines.as_slice() else {
        panic!("the tool says one line: {:?}", left.lines);
    };
    assert!(
        said.contains(line),
        "{line}, where the case measured {least:?} to {most:?}"
    );
}

#[test]
fn a_run_states_the_status_of_the_command_it_reaped_once() {
    let scratch = Scratch::new("lane-supervise");
    let rows = [
        (&["sh", "-c", "exit 5"][..], 30, 5, "exit 5\n"),
        (&["sh", "-c", "kill -KILL $$"][..], 30, 137, "signal 9\n"),
        (&["sleep", "600"][..], 0, TIMED_OUT, "signal 15\n"),
    ];
    for (index, (command, limit, code, line)) in rows.into_iter().enumerate() {
        let end = scratch.0.join(format!("end-{index}"));
        let kernel = Kernel {
            say: &|_| {},
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            end: Some(&end),
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        assert_eq!(
            supervised(&request, &kernel, &Interrupt::new()),
            code,
            "{command:?}"
        );
        let stated = end_text(&end);
        assert_eq!(stated, line, "{command:?}");
    }
}

#[test]
fn a_status_that_was_not_stated_gives_the_code_of_an_unread_exit() {
    let scratch = Scratch::new("lane-supervise");
    let rows: [(&[&str], u64, usize); 2] =
        [(&["sh", "-c", "exit 5"], 30, 1), (&["sleep", "600"], 0, 2)];
    for (index, (command, limit, said)) in rows.into_iter().enumerate() {
        let end = scratch.0.join(format!("end-{index}"));
        let lines = RefCell::new(Vec::new());
        let kernel = Kernel {
            ended: |_, _| Err(io::Error::from_raw_os_error(libc::ENOSPC)),
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            end: Some(&end),
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &Interrupt::new());
        let lines = lines.into_inner();
        assert_eq!((code, lines.len()), (UNREAD, said), "{lines:?}");
        let last = lines.last().expect("the run says a line");
        let name = command[0].to_string_lossy();
        assert!(
            last.starts_with(&format!("deadline: the end of {name} ("))
                && last.ends_with(
                    ") was not written to its end file: No space left on device (os error 28)"
                ),
            "{lines:?}"
        );
    }
}

/// `BOUND` gives end-file workers time to start under load in tests that exercise deadline expiry.
const BOUND: Duration = Duration::from_secs(5);

/// The longest wait of a scripted call of the end file: the sleep of a scripted write or close,
/// and the wait of the scripted create for its case's file `go`.
const STALL: Duration = Duration::from_secs(90);

/// A run that waits the full `GRACE` takes at least `PROMPT`.
const PROMPT: Duration = Duration::from_secs(30);

const _: () =
    assert!(PROMPT.as_nanos() <= super::GRACE.as_nanos() && PROMPT.as_nanos() < STALL.as_nanos());

struct Spans {
    began: Instant,
    read: Cell<Instant>,
}

impl Spans {
    fn new() -> Self {
        let began = Instant::now();
        Self {
            began,
            read: Cell::new(began),
        }
    }

    fn held(&self, pid: u32) -> io::Result<Held> {
        self.read.set(Instant::now());
        (Kernel::REAL.held)(pid)
    }

    /// The final `held` call precedes the end-file write and close. `returned` is the caller's
    /// clock reading behind the tool's return.
    fn split(&self, returned: Instant) -> (Duration, Duration) {
        let read = self.read.get();
        (
            read.duration_since(self.began),
            returned.duration_since(read),
        )
    }
}

/// The record of one scripted create, write or close of the end file: the instant of its first
/// entry, the count of its entries and the instant of its end. Each such call of a case has a
/// record of its own.
struct Scripted {
    entered: OnceLock<Instant>,
    entries: AtomicU32,
    ended: OnceLock<Instant>,
}

impl Scripted {
    const fn new() -> Self {
        Self {
            entered: OnceLock::new(),
            entries: AtomicU32::new(0),
            ended: OnceLock::new(),
        }
    }

    /// `through` records an entry of the call, runs `call` and records the call's end.
    fn through<T>(&self, call: impl FnOnce() -> T) -> T {
        let _ = self.entered.set(Instant::now());
        self.entries.fetch_add(1, Ordering::SeqCst);
        let answer = call();
        let _ = self.ended.set(Instant::now());
        answer
    }

    /// `expect_open_at` holds that the worker had entered the call at `returned`, the clock
    /// reading behind the tool's return, that the call was entered once, and that it had not
    /// ended at `returned`. The entry at that reading is a premise of the case: a worker that
    /// the host holds past the tool's bound enters later, under a tool that is right.
    ///
    /// # Panics
    ///
    /// `expect_open_at` panics where the record holds no entry at or ahead of `returned`, where
    /// it counts another number of entries than one, and where it holds an end at or ahead of
    /// `returned`.
    fn expect_open_at(&self, returned: Instant, call: &str) {
        let entered = self.entered.get().is_some_and(|at| *at <= returned);
        assert!(
            entered,
            "premise: the worker had entered {call} at the return"
        );
        let entries = self.entries.load(Ordering::SeqCst);
        assert_eq!(
            entries, 1,
            "entries of {call}, which the tool attempts once"
        );
        let ended = self.ended.get().is_some_and(|at| *at <= returned);
        assert!(!ended, "the tool returned behind the end of {call}");
    }
}

/// `at_the_bound` accepts a [`Spans::split`] pair when `ahead < PROMPT` and
/// `BOUND <= behind < PROMPT`.
fn at_the_bound((ahead, behind): (Duration, Duration)) -> bool {
    ahead < PROMPT && behind >= BOUND && behind < PROMPT
}

/// `STALL` exceeds `PROMPT`, so a run that waits for the scripted write fails the timing
/// assertion. Each row's scripted write has a record of its own of its entries and of its end,
/// and the row holds at the clock reading behind the tool's return, from which its spans count
/// too, that the worker had entered the write, that the write was entered once and that it had
/// not ended: a tool that gives the write up with no call of it fails the first, a tool that
/// attempts the write again the second, and a tool that waits for the write returns only behind
/// the write's end.
#[test]
fn a_write_of_the_end_that_outlasts_its_bound_gives_the_code_of_an_unread_exit_at_the_bound() {
    type Write = fn(&File, ExitStatus) -> io::Result<()>;
    static WRITES: [Scripted; 2] = [Scripted::new(), Scripted::new()];
    let scratch = Scratch::new("lane-supervise");
    let rows: [(&[&str], u64, usize, Write); 2] = [
        (&["sh", "-c", "exit 5"], 30, 1, |_, _| {
            WRITES[0].through(|| {
                thread::sleep(STALL);
                Ok(())
            })
        }),
        (&["sleep", "600"], 0, 2, |_, _| {
            WRITES[1].through(|| {
                thread::sleep(STALL);
                Ok(())
            })
        }),
    ];
    for (index, (command, limit, said, ended)) in rows.into_iter().enumerate() {
        let end = scratch.0.join(format!("end-{index}"));
        let (lines, spans) = (RefCell::new(Vec::new()), Spans::new());
        let kernel = Kernel {
            held: &|pid| spans.held(pid),
            ended,
            say: &|line| lines.borrow_mut().push(line),
            ..Kernel::REAL
        };
        let command = words(command);
        let request = Request {
            end: Some(&end),
            stated: BOUND,
            ..requested(Duration::from_secs(limit), "0", &command)
        };
        let code = supervised(&request, &kernel, &Interrupt::new());
        let returned = Instant::now();
        let spans = spans.split(returned);
        WRITES[index].expect_open_at(returned, &format!("the scripted write of {command:?}"));
        let lines = lines.into_inner();
        assert_eq!((code, lines.len()), (UNREAD, said), "{lines:?}");
        let last = lines.last().expect("the run says a line");
        let name = command[0].to_string_lossy();
        assert!(
            last.starts_with(&format!("deadline: the end of {name} ("))
                && last.ends_with(
                    ") was not written to its end file: the call did not return within 5s"
                ),
            "{lines:?}"
        );
        assert!(at_the_bound(spans), "{command:?}: {spans:?}");
        let id = last
            .split_once('(')
            .and_then(|(_, rest)| rest.split_once(')'));
        let pid = id
            .and_then(|(id, _)| id.parse().ok())
            .expect("the line names the ID");
        let left = process::held(pid).expect("the child's state reads");
        assert_eq!(left, Held::Gone, "{command:?} stays unreaped");
        assert_eq!(end_text(&end), "", "{command:?}");
    }
}

/// [`held_text`] reads at most `MOST` bytes.
const MOST: usize = 64;

/// `O_NOFOLLOW` rejects a symbolic link in the final component of `path`, and with `O_NONBLOCK`
/// the open of a FIFO returns while the FIFO has no writer.
///
/// # Errors
///
/// `end_file` propagates open and metadata errors and returns `InvalidData` if the descriptor
/// refers to a nonregular file.
fn end_file(path: &Path) -> io::Result<File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let mut options = std::fs::OpenOptions::new();
    let file = options.read(true).custom_flags(flags).open(path)?;
    if file.metadata()?.is_file() {
        return Ok(file);
    }
    let text = "the end file is no regular file";
    Err(io::Error::new(io::ErrorKind::InvalidData, text))
}

/// `held_text` reads up to [`MOST`] bytes from offset zero on each call.
fn held_text(end: &File) -> String {
    let (mut bytes, mut held) = (vec![0; MOST], 0);
    while held < MOST {
        let at = u64::try_from(held).expect("an offset fits 64 bits");
        match end.read_at(&mut bytes[held..], at) {
            Ok(0) => break,
            Ok(read) => held += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => panic!("the end file reads: {error}"),
        }
    }
    bytes.truncate(held);
    String::from_utf8(bytes).expect("the end file holds UTF-8")
}

fn end_text(path: &Path) -> String {
    held_text(&end_file(path).expect("the end file opens"))
}

#[test]
fn a_read_of_an_end_file_keeps_to_the_opened_file_and_its_first_bytes_and_refuses_another_entry() {
    let scratch = Scratch::new("lane-supervise");
    let (end, other) = (scratch.0.join("end"), scratch.0.join("other"));
    std::fs::write(&end, "exit 5\n").expect("the end file is written");
    let held = end_file(&end).expect("the end file opens");
    let mut copy = held
        .try_clone()
        .expect("a second descriptor of the end file");
    copy.seek(SeekFrom::Start(1))
        .expect("the copy's cursor moves");
    assert_eq!(held_text(&held), "exit 5\n");
    let cursor = copy.stream_position().expect("the copy's cursor reads");
    assert_eq!(cursor, 1, "the read moved the descriptors' cursor");
    std::fs::write(&other, "exit 7\n").expect("the other file is written");
    std::fs::rename(&other, &end).expect("the other file takes the name");
    assert_eq!(
        held_text(&held),
        "exit 5\n",
        "the read left the opened file"
    );
    assert_eq!(end_text(&end), "exit 7\n");
    let long = "x".repeat(MOST + 100);
    std::fs::write(&end, &long).expect("the long file is written");
    assert_eq!(end_text(&end), long[..MOST]);
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&end, &link).expect("the link is made");
    let refused = end_file(&link).expect_err("a symbolic link opens");
    assert_eq!(refused.raw_os_error(), Some(libc::ELOOP), "{refused}");
    let refused = end_file(&scratch.0).expect_err("a directory opens");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    let fifo = scratch.0.join("fifo");
    let kind = rustix::fs::FileType::Fifo;
    let made = rustix::fs::mknodat(rustix::fs::CWD, &fifo, kind, 0o600.into(), 0);
    assert!(made.is_ok(), "premise: a FIFO: {made:?}");
    let refused = end_file(&fifo).expect_err("a FIFO with no writer opens");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
}

/// What a run of [`closed`] left: the tool's code, its lines, the clock reading that `closed`
/// took behind the return of `supervised` with the pair of [`Spans::split`] at that reading, and
/// the end file's text.
type Closed = (u8, Vec<String>, (Instant, (Duration, Duration)), String);

/// `closed` runs `command` with an end file under `bound` and the scripted `close`, and reads
/// the end file's text until it equals `line` or for `PROMPT`.
fn closed(
    command: &[&str],
    bound: Duration,
    close: fn(File) -> io::Result<()>,
    line: &str,
) -> Closed {
    let scratch = Scratch::new("lane-supervise");
    let end = scratch.0.join("end");
    let (lines, spans) = (RefCell::new(Vec::new()), Spans::new());
    let kernel = Kernel {
        held: &|pid| spans.held(pid),
        close,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(command);
    let request = Request {
        end: Some(&end),
        stated: bound,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let code = supervised(&request, &kernel, &Interrupt::new());
    let returned = Instant::now();
    let spans = spans.split(returned);
    let began = Instant::now();
    let held = end_file(&end).expect("the end file opens");
    let stated = read_until(line, || began.elapsed() >= PROMPT, || held_text(&held));
    (code, lines.into_inner(), (returned, spans), stated)
}

fn read_until(
    line: &str,
    mut late: impl FnMut() -> bool,
    mut read: impl FnMut() -> String,
) -> String {
    loop {
        let stated = read();
        if stated == line || late() {
            return stated;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_bounded_read_returns_the_line_of_a_later_read_and_its_last_text_at_the_bound() {
    let reads = Cell::new(0);
    let late = read_until(
        "exit 5\n",
        || false,
        || {
            let line = if reads.get() == 0 { "" } else { "exit 5\n" };
            reads.set(reads.get() + 1);
            line.to_owned()
        },
    );
    assert_eq!((late.as_str(), reads.get()), ("exit 5\n", 2));
    let reads = Cell::new(0);
    let last = read_until(
        "exit 5\n",
        || reads.get() == 3,
        || {
            reads.set(reads.get() + 1);
            format!("exit {}\n", reads.get() + 5)
        },
    );
    assert_eq!((last.as_str(), reads.get()), ("exit 8\n", 3));
}

/// The write returns, so the end file holds its line, and the scripted close then sleeps `STALL`.
/// The timing assertion detects a wait for `close` if `STALL >= PROMPT`. The scripted close
/// records its entries and its end, and the case holds at the clock reading behind the tool's
/// return, which `closed` takes ahead of its read of the end file, that the worker had entered
/// the close, that the close was entered once and that it had not ended: a tool that gives the
/// close up with no call of it fails the first, and a tool that waits for the close returns
/// only behind the close's end.
#[test]
fn a_close_of_the_end_file_that_outlasts_the_write_s_bound_gives_the_code_of_an_unread_exit() {
    static CLOSE: Scripted = Scripted::new();
    let (code, lines, (returned, spans), stated) = closed(
        &["sh", "-c", "exit 5"],
        BOUND,
        |file| {
            CLOSE.through(|| {
                thread::sleep(STALL);
                drop(file);
                Ok(())
            })
        },
        "exit 5\n",
    );
    CLOSE.expect_open_at(returned, "the scripted close");
    assert_eq!((code, lines.len()), (UNREAD, 1), "{lines:?}");
    assert!(
        lines[0].starts_with("deadline: the end of sh (")
            && lines[0]
                .ends_with(") was not written to its end file: the call did not return within 5s"),
        "{lines:?}"
    );
    assert!(at_the_bound(spans), "{spans:?}");
    assert_eq!(stated, "exit 5\n");
}

#[test]
fn a_close_of_the_end_file_that_fails_gives_the_code_of_an_unread_exit() {
    let (code, lines, _, stated) = closed(
        &["sh", "-c", "exit 5"],
        super::STATED,
        |_| Err(io::Error::from_raw_os_error(libc::EIO)),
        "exit 5\n",
    );
    assert_eq!((code, lines.len()), (UNREAD, 1), "{lines:?}");
    assert!(
        lines[0].starts_with("deadline: the end of sh (")
            && lines[0]
                .ends_with(") was not written to its end file: Input/output error (os error 5)"),
        "{lines:?}"
    );
    assert_eq!(stated, "exit 5\n");
}

const ABSENT: &str = "/kestrike-absent/program";

const PART: Duration = Duration::from_secs(3);

const BOTH: Duration = Duration::from_secs(2 * PART.as_secs());

const _: () = assert!(PART.as_nanos() < BOUND.as_nanos() && BOUND.as_nanos() < BOTH.as_nanos());

/// The scripted clock of the combined case reads `PACE` microseconds past its origin.
static PACE: AtomicU64 = AtomicU64::new(0);

/// `STAGE` tracks the writer: 0 before the write signals, 1 during the write's delay, 2 from the
/// entry of the close, and 3 after the file drops.
static STAGE: AtomicU8 = AtomicU8::new(0);

/// `paced` sets `STOOD` when it gives up at `HANG` on the real clock.
static STOOD: AtomicBool = AtomicBool::new(false);

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).expect("a scripted time fits 64 bits")
}

/// `paced` succeeds when the scripted clock reads at least `time` past its origin.
///
/// # Errors
///
/// `paced` returns an error when `HANG` passes on the real clock first.
fn paced(time: Duration) -> io::Result<()> {
    let began = Instant::now();
    while PACE.load(Ordering::SeqCst) < micros(time) {
        if began.elapsed() >= HANG {
            STOOD.store(true, Ordering::SeqCst);
            return Err(io::Error::other("the scripted clock stood"));
        }
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

/// The write targets `PART` and the close targets `BOTH` on the scripted clock, so `BOUND` falls
/// between the two. `pause` advances that clock when it observes a nonzero `STAGE` or `HANG` has
/// elapsed since `origin`, and holds it at the target of stage 1 or 2 until `STAGE` changes. The
/// wait for the two calls ends at `BOUND` on the scripted clock with `STAGE` at 2: the write and
/// close share one deadline.
#[test]
fn a_write_and_a_close_that_together_outlast_the_bound_give_the_code_of_an_unread_exit() {
    if !alone("a_write_and_a_close_that_together_outlast_the_bound_give_the_code_of_an_unread_exit")
    {
        return;
    }
    let scratch = Scratch::new("lane-supervise");
    let end = scratch.0.join("end");
    let (lines, origin) = (RefCell::new(Vec::new()), Instant::now());
    let now = || origin + Duration::from_micros(PACE.load(Ordering::SeqCst));
    let pause = |time: Duration| {
        let stage = STAGE.load(Ordering::SeqCst);
        if stage == 0 {
            (Kernel::REAL.pause)(time)?;
            if origin.elapsed() < HANG {
                return Ok(());
            }
        }
        let target = match stage {
            1 => micros(PART),
            2 => micros(BOTH),
            _ => u64::MAX,
        };
        let stands = PACE.load(Ordering::SeqCst);
        let read = stands.saturating_add(micros(time));
        PACE.store(read.min(target).max(stands), Ordering::SeqCst);
        if read >= target {
            thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    };
    let kernel = Kernel {
        pause: &pause,
        ended: |file, status| {
            let wrote = stated(file, status);
            STAGE.store(1, Ordering::SeqCst);
            paced(PART)?;
            wrote
        },
        close: |file| {
            STAGE.store(2, Ordering::SeqCst);
            paced(BOTH)?;
            drop(file);
            STAGE.store(3, Ordering::SeqCst);
            Ok(())
        },
        now: &now,
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sh", "-c", "exit 5"]);
    let request = Request {
        end: Some(&end),
        stated: BOUND,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let code = supervised(&request, &kernel, &Interrupt::new());
    let ended = (PACE.load(Ordering::SeqCst), STAGE.load(Ordering::SeqCst));
    PACE.store(micros(BOTH), Ordering::SeqCst);
    let released = Instant::now();
    let reachable = || !STOOD.load(Ordering::SeqCst) && released.elapsed() < HANG;
    while STAGE.load(Ordering::SeqCst) != 3 && reachable() {
        thread::sleep(Duration::from_millis(1));
    }
    let closed = STAGE.load(Ordering::SeqCst) == 3;
    let lines = lines.into_inner();
    assert_eq!((code, lines.len()), (UNREAD, 1), "{lines:?}");
    assert!(
        lines[0].starts_with("deadline: the end of sh (")
            && lines[0]
                .ends_with(") was not written to its end file: the call did not return within 5s"),
        "{lines:?}"
    );
    let read = "the scripted clock and the writer's stage at the end of the wait";
    assert_eq!(ended, (micros(BOUND), 2), "{read}");
    let stood = STOOD.load(Ordering::SeqCst);
    assert!(closed && !stood, "closed {closed}, stood {stood}");
    let stated = end_text(&end);
    assert_eq!(stated, "exit 5\n");
}

/// The first clock reading waits `START` for the worker's start, and each later reading waits
/// until that start shows. The clock reads `BOUND` past its origin once the worker has started,
/// as it does where the calling thread stands off its processor for that time.
const START: Duration = Duration::from_millis(200);

#[test]
fn a_first_poll_behind_the_cutoff_ends_the_wait_while_its_worker_is_pending() {
    let started = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let (origin, reads) = (Instant::now(), Cell::new(0_u32));
    let now = || {
        let patience = if reads.replace(reads.get() + 1) == 0 {
            START
        } else {
            HANG
        };
        let waited = Instant::now();
        while !started.load(Ordering::SeqCst) && waited.elapsed() < patience {
            thread::sleep(Duration::from_millis(1));
        }
        match started.load(Ordering::SeqCst) {
            true => origin + BOUND,
            false => origin,
        }
    };
    let pause = |_: Duration| {
        released.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(1));
        Ok(())
    };
    let kernel = Kernel {
        now: &now,
        pause: &pause,
        ..Kernel::REAL
    };
    let (entered, left) = (Arc::clone(&started), Arc::clone(&released));
    let answer = within(&kernel, BOUND, move || {
        entered.store(true, Ordering::SeqCst);
        let held = Instant::now();
        while !left.load(Ordering::SeqCst) && held.elapsed() < HANG {
            thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    });
    released.store(true, Ordering::SeqCst);
    assert_eq!(
        answer.map_err(|error| error.kind()),
        Err(io::ErrorKind::TimedOut),
        "the wait went on behind a first poll at its cutoff"
    );
}

fn unclosed(lines: &[String], error: &str) -> bool {
    lines.len() == 2
        && lines[0].starts_with(&format!("deadline: {ABSENT} is not started: "))
        && lines[1].starts_with("deadline: the end file ")
        && lines[1].ends_with(&format!(" of {ABSENT} was not closed: {error}"))
}

/// Because `ABSENT` fails to start, `ran` leaves the empty end file for `supervised` to close.
/// The timing assertion detects a wait for `close` if `STALL >= PROMPT`. The scripted close
/// records its entries and its end, and the case holds at the clock reading behind the tool's
/// return, which `closed` takes ahead of its read of the end file, that the worker had entered
/// the close, that the close was entered once and that it had not ended: a tool that gives the
/// close up with no call of it fails the first, and a tool that waits for the close returns
/// only behind the close's end.
#[test]
fn a_close_of_an_end_file_with_no_line_that_outlasts_its_bound_gives_the_code_of_an_unread_exit() {
    static CLOSE: Scripted = Scripted::new();
    let (code, lines, (returned, spans), stated) = closed(
        &[ABSENT],
        BOUND,
        |file| {
            CLOSE.through(|| {
                thread::sleep(STALL);
                drop(file);
                Ok(())
            })
        },
        "",
    );
    CLOSE.expect_open_at(returned, "the scripted close");
    assert_eq!(code, UNREAD, "{lines:?}");
    assert!(
        unclosed(&lines, "the call did not return within 5s"),
        "{lines:?}"
    );
    assert!(at_the_bound(spans), "{spans:?}");
    assert_eq!(stated, "");
}

#[test]
fn a_close_of_an_end_file_with_no_line_keeps_the_run_s_code_and_its_failure_gives_an_unread_exit() {
    let (code, lines, _, stated) = closed(&[ABSENT], super::STATED, Kernel::REAL.close, "");
    assert_eq!((code, lines.len()), (127, 1), "{lines:?}");
    assert_eq!(stated, "");
    let (code, lines, _, stated) = closed(
        &[ABSENT],
        super::STATED,
        |_| Err(io::Error::from_raw_os_error(libc::EIO)),
        "",
    );
    assert_eq!(code, UNREAD, "{lines:?}");
    assert!(
        unclosed(&lines, "Input/output error (os error 5)"),
        "{lines:?}"
    );
    assert_eq!(stated, "");
}

/// The scripted create stands until the file `go` is made, which the case makes behind the tool's
/// return, so the tool gives the create up at its bound and starts no command. A tool that waits
/// for the create returns only behind the create's end, at the create's own bound of `STALL`, and
/// the case then finds an end file at that return. `STALL` exceeds `PROMPT`, so such a run also
/// fails the timing assertion. The scripted create records its entries and its end, and the
/// case holds at the clock reading behind the tool's return that the worker had entered the
/// create, that the create was entered once and that it had not ended: a tool that gives the
/// create up with no call of it fails the first.
#[test]
fn a_create_of_the_end_file_that_outlasts_its_bound_starts_no_command() {
    static CREATE: Scripted = Scripted::new();
    let scratch = Scratch::new("lane-supervise");
    let (end, mark) = (scratch.0.join("end"), scratch.0.join("ran"));
    let (lines, prepared) = (RefCell::new(Vec::new()), Cell::new(false));
    let kernel = Kernel {
        prepare: &|_| prepared.set(true),
        create: |path| {
            CREATE.through(|| {
                let (go, began) = (path.with_extension("go"), Instant::now());
                while !go.exists() && began.elapsed() < STALL {
                    thread::sleep(Duration::from_millis(1));
                }
                let file = File::create_new(path)?;
                file.lock()?;
                File::create_new(path.with_extension("held"))?;
                Ok(file)
            })
        },
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&[
        "sh",
        "-c",
        ": > \"$1\"",
        "sh",
        mark.to_str().expect("UTF-8"),
    ]);
    let request = Request {
        end: Some(&end),
        stated: BOUND,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let began = Instant::now();
    let code = supervised(&request, &kernel, &Interrupt::new());
    let took = began.elapsed();
    CREATE.expect_open_at(began + took, "the scripted create");
    assert!(!end.exists(), "the run left an end file");
    let said = format!(
        "deadline: the end file {} of sh was not created: the call did not return within 5s; sh is not started",
        end.display()
    );
    assert_eq!((code, lines.into_inner()), (UNREAD, vec![said]));
    assert!(at_the_bound((Duration::ZERO, took)), "{took:?}");
    assert!(!prepared.get(), "the run prepared a launch");
    File::create_new(end.with_extension("go")).expect("the late create goes on");
    let landing = Instant::now();
    while !end.with_extension("held").exists() {
        assert!(landing.elapsed() < PROMPT, "the late create made no file");
        thread::sleep(Duration::from_millis(1));
    }
    let made = File::open(&end).expect("the end file of the late create opens");
    while made.try_lock_shared().is_err() {
        let waited = landing.elapsed();
        assert!(waited < PROMPT, "the late create's thread holds its file");
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(end_text(&end), "", "the end file of the late create");
    assert!(!mark.exists(), "the command's program ran");
}

/// The line that the tool says names the thread's end with no answer, where a wait that ran to
/// its bound says that the call did not return. The line names how the wait ended and carries
/// no time: the assertion that the run took less than `BOUND` holds that the wait ended ahead of
/// its bound.
#[test]
fn a_create_of_the_end_file_whose_thread_ends_with_no_answer_starts_no_command() {
    let scratch = Scratch::new("lane-supervise");
    let end = scratch.0.join("end");
    let (lines, prepared) = (RefCell::new(Vec::new()), Cell::new(false));
    let kernel = Kernel {
        prepare: &|_| prepared.set(true),
        create: |_| panic!("the case ends the creating thread ahead of its answer"),
        say: &|line| lines.borrow_mut().push(line),
        ..Kernel::REAL
    };
    let command = words(&["sh", "-c", "exit 0"]);
    let request = Request {
        end: Some(&end),
        stated: BOUND,
        ..requested(Duration::from_secs(30), "30", &command)
    };
    let began = Instant::now();
    let code = supervised(&request, &kernel, &Interrupt::new());
    let took = began.elapsed();
    let said = format!(
        "deadline: the end file {} of sh was not created: the thread that makes the call ended \
         with no answer; sh is not started",
        end.display()
    );
    assert_eq!((code, lines.into_inner()), (UNREAD, vec![said]));
    assert!(took < BOUND, "{took:?}: the wait ran to its bound");
    assert!(!prepared.get(), "the run prepared a launch");
}

#[test]
fn an_end_file_holds_one_line_of_the_exit_code_or_of_the_signal() {
    let scratch = Scratch::new("lane-supervise");
    let rows = [
        (0, Some("exit 0\n")),
        (7 << 8, Some("exit 7\n")),
        (255 << 8, Some("exit 255\n")),
        (libc::SIGKILL, Some("signal 9\n")),
        (libc::SIGSEGV | 0x80, Some("signal 11\n")),
        (0x7f | (libc::SIGSTOP << 8), None),
    ];
    for (index, (raw, line)) in rows.into_iter().enumerate() {
        let path = scratch.0.join(format!("end-{index}"));
        let file = File::create_new(&path).expect("the end file is made");
        let wrote = stated(&file, ExitStatus::from_raw(raw));
        assert_eq!(wrote.is_ok(), line.is_some(), "{raw:#x}: {wrote:?}");
        assert_eq!(end_text(&path), line.unwrap_or(""), "{raw:#x}");
    }
}

/// The returned reader yields `id` as a native-endian `pid_t`, then reaches EOF.
fn report_of(id: u32) -> File {
    use std::io::Write;
    let (read, mut write) = std::io::pipe().expect("premise: a pipe");
    let id = libc::pid_t::try_from(id).expect("a process id fits pid_t");
    write
        .write_all(&id.to_ne_bytes())
        .expect("premise: the report is written");
    File::from(std::os::fd::OwnedFd::from(read))
}

fn open(descriptor: libc::c_int) -> bool {
    let unused: libc::c_long = 0;
    // SAFETY: `F_GETFD` uses only the descriptor number and ignores the variadic operand.
    if unsafe { libc::fcntl(descriptor, libc::F_GETFD, unused) } != -1 {
        return true;
    }
    let refused = io::Error::last_os_error();
    let closed = refused.raw_os_error() == Some(libc::EBADF);
    assert!(
        closed,
        "premise: descriptor {descriptor} is read: {refused}"
    );
    false
}

/// The count includes the descriptor of the listing itself.
fn descriptors() -> usize {
    let listed = std::fs::read_dir("/proc/self/fd").expect("premise: the descriptors list");
    let listed: io::Result<Vec<_>> = listed.collect();
    listed
        .expect("premise: each descriptor's entry reads")
        .len()
}

#[test]
fn a_reported_id_of_a_process_that_is_no_child_is_refused_at_the_first_open_and_each_retry() {
    if !alone(
        "a_reported_id_of_a_process_that_is_no_child_is_refused_at_the_first_open_and_each_retry",
    ) {
        return;
    }
    let parent = std::os::unix::process::parent_id();
    let report = report_of(parent);
    let mut kept = None;
    let held = descriptors();
    for call in 0..3 {
        let descriptor = pinned(&report, &mut kept);
        assert!(
            descriptor.is_none(),
            "call {call}: the parent {parent} is pinned"
        );
        assert_eq!(kept, Some(parent), "call {call}: the kept ID");
        assert_eq!(descriptors(), held, "call {call}: the open descriptors");
    }
}

#[test]
fn a_pidfd_open_result_past_the_range_of_a_descriptor_gives_no_pin() {
    if !alone("a_pidfd_open_result_past_the_range_of_a_descriptor_gives_no_pin") {
        return;
    }
    let mut child = leader("sleep", &["600"]);
    let report = report_of(child.id());
    let wide = i64::from(libc::c_int::MAX) + 1;
    let answers = crate::process_support::answering(libc::SYS_pidfd_open, move |_| {
        libc::seccomp_notif_resp {
            id: 0,
            val: wide,
            error: 0,
            flags: 0,
        }
    });
    let mut kept = None;
    for call in 0..2 {
        let descriptor = pinned(&report, &mut kept);
        let answered = answers.recv_timeout(HANG);
        assert_eq!(
            answered,
            Ok(()),
            "call {call}: premise: the listener answered"
        );
        assert!(
            descriptor.is_none(),
            "call {call}: the result {wide} is pinned"
        );
        assert_eq!(kept, Some(child.id()), "call {call}: the kept ID");
    }
    child.kill().expect("the child gets its KILL");
    child.wait().expect("the child is reaped");
}

#[test]
fn a_pidfd_open_that_returns_0_and_opens_no_descriptor_is_refused_and_closes_nothing() {
    if !alone("a_pidfd_open_that_returns_0_and_opens_no_descriptor_is_refused_and_closes_nothing") {
        return;
    }
    assert!(open(0), "premise: descriptor 0 is open");
    let mut child = leader("sleep", &["600"]);
    let report = report_of(child.id());
    let mut kept = None;
    let pin = pinned(&report, &mut kept).expect("premise: the child is pinned with no filter");
    drop(pin);
    let parent = process::pidfd(std::os::unix::process::parent_id());
    let parent = parent.expect("premise: the parent's descriptor opens");
    crate::process_support::call_answered(libc::SYS_pidfd_open, 0);
    for call in 0..2 {
        let descriptor = pinned(&report, &mut kept);
        assert!(descriptor.is_none(), "call {call}: descriptor 0 is pinned");
        assert!(open(0), "call {call}: descriptor 0 is closed");
    }
    // SAFETY: `dup2` reads only its two descriptor numbers.
    let placed = unsafe { libc::dup2(parent.as_raw_fd(), 0) };
    assert_eq!(placed, 0, "premise: {}", io::Error::last_os_error());
    for call in 0..2 {
        let descriptor = pinned(&report, &mut kept);
        let through = "with the parent's process descriptor at 0, where waitid answers ECHILD";
        assert!(descriptor.is_none(), "call {call}, {through}: a pin");
        assert!(open(0), "call {call}, {through}: descriptor 0 is closed");
    }
    child.kill().expect("the child gets its KILL");
    child.wait().expect("the child is reaped");
}

#[test]
fn a_pidfd_open_result_of_0_is_left_open_and_gives_no_pin() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    if !alone("a_pidfd_open_result_of_0_is_left_open_and_gives_no_pin") {
        return;
    }
    let mut child = leader("sleep", &["600"]);
    let report = report_of(child.id());
    let spare = report.try_clone().expect("premise: a second descriptor");
    let closes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&closes);
    let _answers = crate::process_support::answering(libc::SYS_close, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        crate::process_support::continued()
    });
    // SAFETY: `close` reads its descriptor number alone.
    let vacate = || unsafe { libc::close(0) };
    assert_eq!(vacate(), 0, "premise: {}", io::Error::last_os_error());
    let mut kept = None;
    let own = "the kernel's own descriptor at 0";
    assert!(pinned(&report, &mut kept).is_none(), "{own} is pinned");
    assert!(open(0), "{own} is closed");
    let pin = pinned(&report, &mut kept).expect("the retry pins the child");
    assert_ne!(pin.as_raw_fd(), 0, "the retry's descriptor");
    drop(pin);
    assert_eq!(vacate(), 0, "premise: {}", io::Error::last_os_error());
    crate::process_support::call_answered(libc::SYS_pidfd_open, 0);
    let before = closes.load(Ordering::SeqCst);
    let pin = pinned(&report, &mut kept);
    assert!(
        pin.is_none(),
        "a filter's 0 beside a closed descriptor 0 is pinned"
    );
    drop(spare);
    let made = closes.load(Ordering::SeqCst) - before;
    assert_eq!(
        made, 1,
        "close calls behind a filter's 0, the case's own among them"
    );
    child.kill().expect("the child gets its KILL");
    child.wait().expect("the child is reaped");
}

/// The `waitid` filter returns `EBADF` after `pinned` opens the child's process descriptor,
/// exercising the cleanup path on every retry.
#[test]
fn a_process_descriptor_whose_state_reading_fails_is_closed_at_each_retry() {
    if !alone("a_process_descriptor_whose_state_reading_fails_is_closed_at_each_retry") {
        return;
    }
    let mut child = leader("sleep", &["600"]);
    let report = report_of(child.id());
    let mut kept = None;
    let pin = pinned(&report, &mut kept).expect("premise: the child is pinned with no filter");
    drop(pin);
    let held = descriptors();
    crate::process_support::call_answered(libc::SYS_waitid, libc::EBADF);
    for call in 0..3 {
        let descriptor = pinned(&report, &mut kept);
        assert!(descriptor.is_none(), "call {call}: the child is pinned");
        assert_eq!(descriptors(), held, "call {call}: the open descriptors");
    }
    child.kill().expect("the child gets its KILL");
    child.wait().expect("the child is reaped");
}
