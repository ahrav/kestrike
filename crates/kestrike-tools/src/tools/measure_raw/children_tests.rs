use std::fs;
use std::path::Path;
use std::process::Command;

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
        "own passed the bound the command holds it to; its supervisor ended behind SIGKILL, so \
         the step got no signal from it and may still run"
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
            "so the command stopped it by its id: its supervisor ended behind SIGKILL, so the \
             step got no signal from it and may still run"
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
