//! The tests use the `held` hook of `supervised` to pin each child before checking its state after
//! supervision. They run host commands from `/usr/bin` and `/bin` with `out` and `err` in each case's
//! scratch directory.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

use super::run::made;
use super::supervise::{Supervised, supervised};
use super::{REJECTED, Stop};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::process_support::{Pinned, marker};
use crate::text::Text;

const TOKEN: &str = "TEST_RUN_SUPERVISE_TOKEN";
const LIMIT: Duration = Duration::from_secs(60);

fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn environ(scratch: &Scratch) -> Environ {
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        (TOKEN.into(), scratch.0.clone().into_os_string()),
    ]
}

fn supervise_in(
    scratch: &Scratch,
    interrupt: &Interrupt,
    argv: &[OsString],
    held: &mut dyn FnMut(&Child),
) -> Result<Supervised, Stop> {
    supervised(
        interrupt,
        argv,
        &scratch.0.join("out"),
        &scratch.0.join("err"),
        Some(&scratch.0),
        &environ(scratch),
        held,
    )
}

fn exited(outcome: Result<Supervised, Stop>) -> i32 {
    match outcome {
        Ok(Supervised::Exited(status)) => status,
        other => panic!("the child exits, not {other:?}"),
    }
}

/// `ends` polls `pinned` until it has ended or [`LIMIT`] passes, since the group's SIGKILL returns
/// before its target exits.
fn ends(pinned: &Pinned) -> bool {
    let begun = Instant::now();
    while !pinned.ended() {
        if begun.elapsed() >= LIMIT {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

fn published(path: &Path) -> libc::pid_t {
    let begun = Instant::now();
    loop {
        if let Ok(bytes) = marker(path) {
            return String::from_utf8(bytes)
                .expect("an id is UTF-8")
                .trim()
                .parse()
                .expect("an id is a number");
        }
        assert!(begun.elapsed() < LIMIT, "{} is published", path.display());
        thread::sleep(Duration::from_millis(10));
    }
}

/// The leader publishes the grandchild's PID so the hook can pin the running grandchild before writing
/// `go` to release the leader. After the leader exits, `supervised` stops the grandchild and reaps the
/// leader before returning.
#[test]
fn supervise_sweeps_the_group_while_the_child_is_still_registered() {
    let scratch = Scratch::new("test-run-sweep");
    let script = "/usr/bin/sleep 600 </dev/null >/dev/null 2>&1 & echo $! > grandchild.staged && \
                  /usr/bin/mv grandchild.staged grandchild.pid; n=0; while [ ! -e go ] && [ $n -lt 6000 ]; \
                  do /usr/bin/sleep 0.01; n=$((n + 1)); done";
    let mut pinned = None;
    let outcome = supervise_in(
        &scratch,
        &Interrupt::new(),
        &words(&["/bin/sh", "-c", script]),
        &mut |child| {
            let leader = Pinned::child(child);
            let pid = published(&scratch.0.join("grandchild.pid"));
            let grandchild = Pinned::carrying(pid, TOKEN, scratch.0.as_os_str())
                .expect("the grandchild is pinned");
            assert!(!grandchild.ended(), "the grandchild runs before the stop");
            fs::write(scratch.0.join("go"), "").expect("the leader is let go");
            pinned = Some((leader, grandchild));
        },
    );
    assert_eq!(exited(outcome), 0);
    let (leader, grandchild) = pinned.expect("the hook ran");
    assert!(ends(&grandchild), "the stop ended the grandchild");
    assert!(leader.reaped(), "supervise reaped the leader");
}

#[test]
fn an_interruption_during_the_spawn_still_stops_the_command() {
    let scratch = Scratch::new("test-run-spawn");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let mut pinned = None;
    let outcome = supervise_in(
        &scratch,
        &interrupt,
        &words(&["/usr/bin/sleep", "600"]),
        &mut |child| {
            let held = Pinned::child(child);
            assert!(!held.ended(), "the child runs once it is held");
            pinned = Some(held);
        },
    );
    assert_eq!(
        outcome.map(drop).map_err(|stop| stop.to_string()),
        Err("interrupted by signal 15".to_owned())
    );
    let held = pinned.expect("the hook ran");
    assert!(held.reaped(), "the stop ended and reaped the child");
}

#[test]
fn a_leader_that_another_waiter_reaped_is_a_fault() {
    for reaped in [false, true] {
        let scratch = Scratch::new("test-run-reaped");
        let outcome = supervise_in(
            &scratch,
            &Interrupt::new(),
            &words(&["/bin/true"]),
            &mut |child| {
                if reaped {
                    let pid = libc::pid_t::try_from(child.id()).expect("an id fits pid_t");
                    let mut status = 0;
                    // SAFETY: `waitpid` writes the one `c_int` that `status` names, which outlives
                    // the call.
                    assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
                }
            },
        );
        if reaped {
            assert_eq!(
                outcome.map(drop),
                Err(Stop::Fault(Text::from(
                    "supervise: the group of /bin/true cannot be stopped: another waiter reaped its \
                     leader"
                )))
            );
        } else {
            assert_eq!(exited(outcome), 0);
        }
    }
}

#[test]
fn a_file_that_cannot_be_opened_refuses_the_step_and_starts_nothing() {
    let scratch = Scratch::new("test-run-refused");
    fs::write(scratch.0.join("out"), "old").expect("the old output is written");
    for (stdout, stderr, refused) in [
        ("missing/out", "err", Some("missing/out")),
        ("out", "missing/err", Some("missing/err")),
        ("out", "err", None),
    ] {
        let mut started = false;
        let outcome = supervised(
            &Interrupt::new(),
            &words(&["/bin/true"]),
            &scratch.0.join(stdout),
            &scratch.0.join(stderr),
            None,
            &environ(&scratch),
            &mut |_| started = true,
        );
        match refused {
            Some(path) => {
                let reason = format!(
                    "the artifact directory refused {}: No such file or directory (os error 2)",
                    scratch.0.join(path).display()
                );
                assert_eq!(
                    outcome.map(drop),
                    Err(Stop::Refused {
                        code: REJECTED,
                        reason: Text::from(reason)
                    })
                );
                assert!(!started, "a refused step starts no child");
            }
            None => {
                assert_eq!(exited(outcome), 0);
                assert!(started, "the step starts its child");
            }
        }
    }
    assert_eq!(fs::read(scratch.0.join("out")).expect("out is read"), b"");
}

#[test]
fn the_child_gets_exactly_the_environment_the_directory_and_the_input_it_is_given() {
    let scratch = Scratch::new("test-run-given");
    let run = |argv: &[&str], given: &Environ| {
        let outcome = supervised(
            &Interrupt::new(),
            &words(argv),
            &scratch.0.join("out"),
            &scratch.0.join("err"),
            Some(&scratch.0),
            given,
            &mut |_| (),
        );
        assert_eq!(exited(outcome), 0);
        String::from_utf8(fs::read(scratch.0.join("out")).expect("out is read")).expect("UTF-8")
    };
    let given: Environ = vec![("ONE".into(), "1".into()), ("TWO".into(), "2".into())];
    let mut listed: Vec<String> = run(&["/usr/bin/env"], &given)
        .lines()
        .map(str::to_owned)
        .collect();
    listed.sort();
    assert_eq!(listed, ["ONE=1", "TWO=2"]);
    assert_eq!(
        run(&["/bin/pwd", "-P"], &given).trim_end(),
        scratch.0.to_str().expect("UTF-8")
    );
    let input = fs::read_link("/proc/self/fd/0").expect("the case's input is named");
    assert_eq!(
        run(&["/usr/bin/readlink", "/proc/self/fd/0"], &given).trim_end(),
        input.to_str().expect("UTF-8")
    );
}

#[test]
fn an_artifacts_directory_under_a_link_to_nothing_is_a_fault() {
    let scratch = Scratch::new("test-run-dangling");
    let linked = scratch.0.join("linked");
    std::os::unix::fs::symlink(scratch.0.join("missing"), &linked).expect("the link is made");
    assert_eq!(
        made(&linked, &Text::from("ci-7-1-lane")),
        Err(Stop::Fault(Text::from(format!(
            "open: the run directory {} cannot be made: File exists (os error 17)",
            linked.display()
        ))))
    );
    assert!(fs::symlink_metadata(scratch.0.join("missing")).is_err());
    fs::create_dir(scratch.0.join("missing")).expect("the link's target is made");
    assert_eq!(
        made(&linked, &Text::from("ci-7-1-lane")),
        Ok(linked.join("ci-7-1-lane"))
    );
}
