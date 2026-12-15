use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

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

struct Bystander(Child);

impl Drop for Bystander {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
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

#[test]
fn a_child_at_its_bound_gets_sigterm_through_its_descriptor_and_a_bystander_keeps_running() {
    let scratch = Scratch::new("measure-raw-children-bound");
    let (set, mark) = (scratch.0.join("a set"), scratch.0.join("a term"));
    let sleeper = Command::new("sleep")
        .arg("600")
        .stdin(Stdio::null())
        .spawn()
        .expect("the bystander starts");
    let mut bystander = Bystander(sleeper);
    let script = format!("trap 'echo term > \"$2\"; exit 0' TERM; : > \"$1\"; {LOOP}");
    let own = own(shell(&script, &[&set, &mark], Stdio::null()));
    ready(&set);
    let reason = ended(own, soon(), &Interrupt::new(), &PATIENT).expect_err("the bound is passed");
    assert_eq!(
        reason,
        "own passed the bound the command holds it to; it ended behind SIGTERM"
    );
    assert_eq!(fs::read_to_string(&mark).expect("the mark reads"), "term\n");
    let running = bystander.0.try_wait().expect("the bystander's state reads");
    assert_eq!(running, None, "the bystander got no signal");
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

#[test]
fn a_start_that_passes_its_bound_is_left_on_its_thread_which_stops_the_child_it_hands_back() {
    let made = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&made);
    let start = move || {
        std::thread::sleep(Duration::from_millis(600));
        let child = Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .spawn()?;
        seen.store(child.id(), Ordering::Release);
        Ok(child)
    };
    let begun = Instant::now();
    let starts = Starts::default();
    let Err(reason) = launched(start, "own", soon(), &Interrupt::new(), &PATIENT, &starts) else {
        panic!("a start behind its bound is refused");
    };
    let took = begun.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert_eq!(
        reason,
        "the start of the supervisor of own did not return by the bound the command holds own \
         to; the command left the start on its thread, which stops a supervisor that the start \
         still hands back"
    );
    let reaped = || {
        let id = made.load(Ordering::Acquire);
        let gone = id != 0 && process::held(id).expect("the kernel answers") == Held::Gone;
        Ok(gone.then_some(()))
    };
    let stopped = process::polled(Duration::from_secs(60), POLL, &|| false, reaped);
    assert_eq!(
        stopped.expect("the poll runs"),
        Some(()),
        "the child the late start handed back is stopped and reaped"
    );
}

#[test]
fn a_start_is_cut_by_a_recorded_signal_and_one_inside_its_bound_hands_its_child_over() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let slow = || {
        std::thread::sleep(Duration::from_millis(300));
        Err(io::Error::from_raw_os_error(libc::ENOENT))
    };
    let begun = Instant::now();
    let starts = Starts::default();
    let Err(reason) = launched(slow, "own", later(), &interrupt, &PATIENT, &starts) else {
        panic!("a start behind a recorded signal is refused");
    };
    assert!(begun.elapsed() < Duration::from_millis(250), "{reason}");
    assert!(
        reason.starts_with("the start of the supervisor of own did not return ahead of signal 15"),
        "{reason}"
    );
    assert!(starts.out(), "the thread of the cut start still runs");
    let ended = || Ok((!starts.out()).then_some(()));
    let ended = process::polled(Duration::from_secs(60), POLL, &|| false, ended);
    assert_eq!(
        ended.expect("the poll runs"),
        Some(()),
        "the thread of a cut start ends once the start has failed"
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
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let starts = Starts::default();
    let (release, gate) = mpsc::channel::<()>();
    let held = move || {
        let _ = gate.recv();
        Err(io::Error::from_raw_os_error(libc::ENOENT))
    };
    let Err(_) = launched(held, "own", later(), &interrupt, &PATIENT, &starts) else {
        panic!("a start behind a recorded signal is refused");
    };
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

    drop(release);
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
}

#[test]
fn the_last_wait_runs_no_wait_until_a_left_start_s_thread_has_stopped_the_child_it_hands_back() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let starts = Starts::default();
    let made = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&made);
    let start = move || {
        std::thread::sleep(Duration::from_millis(300));
        let child = Command::new("sleep")
            .arg("600")
            .stdin(Stdio::null())
            .spawn()?;
        seen.store(child.id(), Ordering::Release);
        Ok(child)
    };
    let begun = Instant::now();
    let Err(reason) = launched(start, "own", later(), &interrupt, &PATIENT, &starts) else {
        panic!("a start behind a recorded signal is refused");
    };
    assert!(begun.elapsed() < Duration::from_millis(250), "{reason}");
    let mut wait = || {
        let id = made.load(Ordering::Acquire);
        assert_ne!(
            id, 0,
            "a wait for any child ran ahead of the start's return"
        );
        let held = process::held(id)?;
        assert_eq!(
            held,
            Held::Gone,
            "a wait ran while the thread held its child"
        );
        Ok(Wait::Childless)
    };
    let alone = reaped_to(
        later(),
        &Interrupt::new(),
        (Duration::ZERO, Duration::ZERO),
        &starts,
        &mut wait,
    );
    assert_eq!(alone, Ok(0));
}

#[test]
fn the_thread_of_a_left_start_is_the_one_waiter_of_the_child_it_hands_back() {
    let starts = Starts::default();
    let made = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&made);
    let start = move || {
        let child = Command::new("true").stdin(Stdio::null()).spawn()?;
        seen.store(child.id(), Ordering::Release);
        let ended = || Ok(matches!(process::held(child.id())?, Held::Ended(_)).then_some(()));
        process::polled(Duration::from_secs(30), POLL, &|| false, ended)?;
        std::thread::sleep(Duration::from_millis(200));
        Ok(child)
    };
    let Err(reason) = launched(start, "own", soon(), &Interrupt::new(), &PATIENT, &starts) else {
        panic!("a start behind its bound is refused");
    };
    assert!(starts.out(), "{reason}");
    let mut wait = || {
        let id = libc::pid_t::try_from(made.load(Ordering::Acquire)).expect("an id");
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live `c_int` that `waitpid` writes for the child it reaps.
        match unsafe { libc::waitpid(id.max(1), &mut status, libc::WNOHANG) } {
            0 => Ok(Wait::Running),
            -1 => Ok(Wait::Childless),
            _ => Ok(Wait::Reaped),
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
        "the last wait reaped the child the thread held"
    );
    let id = made.load(Ordering::Acquire);
    assert_eq!(process::held(id).expect("the kernel answers"), Held::Gone);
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
    let start = move || {
        let script = format!("trap '' TERM; : > \"$1\"; {LOOP}");
        let child = shell(&script, &[&mark], Stdio::null());
        ready(&mark);
        seen.store(child.id(), Ordering::Release);
        Ok(child)
    };
    let Err(reason) = launched(start, "own", later(), &interrupt, &patience, &starts) else {
        panic!("a start behind a recorded signal is refused");
    };
    let mut wait = || Ok(Wait::Childless);
    let (grace, stop) = (Duration::from_millis(50), Duration::from_secs(30));
    let begun = Instant::now();
    let alone = reaped_to(later(), &interrupt, (grace, stop), &starts, &mut wait);
    assert_eq!(alone, Ok(0), "{reason}");
    assert!(begun.elapsed() >= grace, "{:?}", begun.elapsed());
    let id = made.load(Ordering::Acquire);
    assert_eq!(
        process::held(id).expect("the kernel answers"),
        Held::Gone,
        "the thread's SIGKILL ended the supervisor that ignored its SIGTERM"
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
