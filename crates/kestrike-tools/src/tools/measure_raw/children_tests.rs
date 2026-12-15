use std::fs;
use std::process::Command;

use super::*;
use crate::paths::tests::Scratch;

const PATIENT: Patience = Patience {
    term: Duration::from_secs(30),
    kill: Duration::from_secs(30),
    drain: Duration::from_secs(30),
};
const QUICK: Patience = Patience {
    drain: Duration::from_millis(300),
    ..PATIENT
};

fn shell(script: &str, output: Stdio) -> Child {
    Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(output)
        .spawn()
        .expect("the shell starts")
}

fn soon() -> Instant {
    Instant::now() + Duration::from_millis(100)
}

fn ready(mark: &std::path::Path) {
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
    let mark = scratch.0.join("term");
    let mut bystander = Command::new("sleep")
        .arg("600")
        .stdin(Stdio::null())
        .spawn()
        .expect("the bystander starts");
    let set = scratch.0.join("set");
    let script = format!(
        "trap 'echo term > {}; exit 0' TERM; : > {}; while :; do sleep 0.05; done",
        mark.display(),
        set.display()
    );
    let own = Started::of(shell(&script, Stdio::null()), "own");
    assert!(own.handle.is_ok(), "the child holds a process descriptor");
    ready(&set);
    let reason = ended(own, soon(), &Interrupt::new(), &PATIENT).expect_err("the bound is passed");
    assert_eq!(
        reason,
        "own passed the bound the command holds it to; it ended behind SIGTERM"
    );
    assert_eq!(fs::read_to_string(&mark).expect("the mark reads"), "term\n");
    let running = bystander.try_wait().expect("the bystander's state reads");
    assert_eq!(running, None, "the bystander got no signal");
    bystander.kill().expect("the case ends its bystander");
    bystander.wait().expect("the bystander is reaped");
}

#[test]
fn a_child_that_ignores_sigterm_gets_sigkill_through_the_same_descriptor() {
    let scratch = Scratch::new("measure-raw-children-ignored");
    let set = scratch.0.join("set");
    let patience = Patience {
        term: Duration::from_millis(300),
        ..PATIENT
    };
    let script = format!(
        "trap '' TERM; : > {}; while :; do sleep 0.05; done",
        set.display()
    );
    let own = Started::of(shell(&script, Stdio::null()), "own");
    ready(&set);
    let begun = Instant::now();
    let reason = ended(own, soon(), &Interrupt::new(), &patience).expect_err("the bound");
    assert_eq!(
        reason,
        "own passed the bound the command holds it to; its supervisor ended behind SIGKILL, so \
         the step got no signal from it and may still run"
    );
    assert!(begun.elapsed() >= Duration::from_millis(300), "{reason}");
}

#[test]
fn a_recorded_signal_stops_the_child_ahead_of_its_bound() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let own = Started::of(shell("exec sleep 600", Stdio::null()), "own");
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
    let own = Started::of(shell("echo line; exit 7", Stdio::piped()), "own");
    let ended = ended(own, later(), &Interrupt::new(), &PATIENT);
    assert_eq!(ended, Ok((7, b"line\n".to_vec())));
    let own = Started::of(shell("exit 3", Stdio::null()), "own");
    assert_eq!(
        super::ended(own, later(), &Interrupt::new(), &PATIENT),
        Ok((3, Vec::new()))
    );
}

#[test]
fn a_standard_output_held_open_behind_the_child_s_exit_is_refused_inside_the_drain_wait() {
    let own = Started::of(shell("sleep 4 & echo line", Stdio::piped()), "own");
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
    let own = Started::of(shell(script, Stdio::piped()), "own");
    let reason = ended(own, later(), &Interrupt::new(), &PATIENT).expect_err("the output is long");
    assert_eq!(reason, "own wrote more than 65536 bytes to standard output");
}
