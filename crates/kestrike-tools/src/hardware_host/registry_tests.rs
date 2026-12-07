use std::ffi::OsString;
use std::path::Path;

use super::{REGISTRY, registry_rows};
use crate::fixtures::tests::script;
use crate::hardware_lane;
use crate::json::{Object, Value};
use crate::paths::tests::Scratch;

/// `registry_rows` counts its own limit for the one child it starts. A child that sleeps for 30
/// seconds is a system error that names the limit, after 0.9 seconds or longer under a limit of
/// 0.9 seconds. With a zero limit, `registry_rows` reports a system error naming the zero limit.
/// A child that replies at once is admitted under the 0.9-second limit.
#[test]
fn a_registry_child_past_its_limit_or_without_an_interpreter_is_a_system_error() {
    let scratch = Scratch::new("readiness-registry");
    let (sleeper, admits) = (scratch.0.join("sleeper"), scratch.0.join("admits"));
    script(&sleeper, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    script(&admits, "#!/bin/sh\ncat > /dev/null\nprintf '{}\\n'\n");
    let environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let profiles = Value::Object(Object::new());
    let (long, short) = (
        std::time::Duration::from_secs(60),
        std::time::Duration::from_millis(900),
    );
    let check = |python: &Path, limit| {
        registry_rows(python.as_os_str(), &environ, limit, &scratch.0, &profiles)
    };
    assert!(check(&admits, long).is_ok());
    let system = |result: Result<(), hardware_lane::Error>| match result {
        Err(hardware_lane::Error::System(error)) => error.to_string(),
        other => panic!("a system error, not {other:?}"),
    };
    let begun = std::time::Instant::now();
    let passed = system(check(&sleeper, short));
    let elapsed = begun.elapsed();
    assert_eq!(
        passed,
        "the registry's child passed its limit of 0.9 seconds"
    );
    assert!(elapsed >= short, "the child was stopped after {elapsed:?}");
    assert!(check(&admits, short).is_ok());
    assert_eq!(
        system(check(&sleeper, std::time::Duration::ZERO)),
        "the registry's child passed its limit of 0 seconds"
    );
    assert_eq!(
        system(check(&scratch.0.join("absent"), long)),
        "the registry's child does not start: No such file or directory (os error 2)"
    );
}

#[test]
fn a_registry_reply_of_another_form_is_a_system_error() {
    let scratch = Scratch::new("readiness-replies");
    let environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let profiles = Value::Object(Object::new());
    let limit = std::time::Duration::from_secs(60);
    let replies = [
        (r"{}\n", Ok(())),
        (r#"{"refused": "x"}\n"#, Err("x")),
        (r#"{"refused": "x", "refused": "x"}\n"#, Err("")),
        (r#"{"refused": 1}\n"#, Err("")),
        (r#"{"fault": null}\n"#, Err("")),
        (r#"{"other": "x"}\n"#, Err("")),
        (r"[]\n", Err("")),
        (r"{}\n{}\n", Err("")),
        (r"{}", Err("")),
        (r"{}\r", Err("")),
    ];
    for (at, (reply, expected)) in replies.into_iter().enumerate() {
        let replier = scratch.0.join(format!("reply-{at}"));
        script(
            &replier,
            &format!("#!/bin/sh\ncat > /dev/null\nprintf '%b' '{reply}'\n"),
        );
        let ended = registry_rows(replier.as_os_str(), &environ, limit, &scratch.0, &profiles);
        match (ended, expected) {
            (Ok(()), Ok(())) => {}
            (Err(hardware_lane::Error::Refused(said)), Err(refused)) if !refused.is_empty() => {
                assert_eq!(said, refused, "{reply}");
            }
            (Err(hardware_lane::Error::System(error)), Err("")) => {
                let said = error.to_string();
                assert!(
                    said.starts_with("the registry's child replied "),
                    "{reply}: {said}"
                );
            }
            (other, _) => panic!("{reply}: {other:?}"),
        }
    }
}

#[test]
fn the_registry_s_program_names_the_nine_builtin_classes_of_faults() {
    assert!(REGISTRY.contains(
        "FAULTS = (OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, \
         RecursionError,\n          ArithmeticError, MemoryError)\n"
    ));
    assert!(REGISTRY.contains("except lane.Stop as error:\n"));
    assert!(REGISTRY.contains("lane.registry_rows(profiles)"));
    let lane = include_str!("../../../../scripts/hardware-lane.py");
    assert!(
        lane.lines()
            .any(|line| line.starts_with("def registry_rows("))
    );
    assert!(
        lane.lines()
            .any(|line| line.starts_with("Stop = ") || line.starts_with("class Stop("))
    );
}

#[test]
fn the_writer_grace_limits_each_receive_and_a_pending_signal_precedes_its_result() {
    use crate::host_stop::{Delivered, Interrupted, Record, Signal};
    use std::cell::Cell;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    let origin = Instant::now();
    let elapsed = Cell::new(Duration::ZERO);
    let store = Delivered::new();
    let mut record = Record::new(&store);
    record.arm();
    let mut waits = Vec::new();
    let ended = super::wait_written(
        &mut record,
        || origin + elapsed.get(),
        |wait| {
            waits.push(wait);
            assert!(waits.len() <= 2);
            elapsed.set(if waits.len() == 1 {
                Duration::from_millis(1980)
            } else {
                elapsed.get() + wait
            });
            Err(RecvTimeoutError::Timeout)
        },
    );
    assert_eq!(
        waits,
        [Duration::from_millis(50), Duration::from_millis(20)]
    );
    assert_eq!(elapsed.get(), Duration::from_secs(2));
    assert_eq!(ended, Ok(Some("did not end".into())));

    for pending in [true, false] {
        let mut calls = 0;
        record.arm();
        if pending {
            store.deliver(Signal::Terminate);
        }
        let ended = super::wait_written(
            &mut record,
            || origin,
            |_| {
                calls += 1;
                if !pending && calls == 1 {
                    store.deliver(Signal::Terminate);
                    Err(RecvTimeoutError::Timeout)
                } else {
                    Ok(Ok(()))
                }
            },
        );
        assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
        assert_eq!(calls, usize::from(!pending));
    }

    for (armed, left_ms) in [(false, 0), (true, 0), (false, 20), (true, 20)] {
        let left = Duration::from_millis(left_ms);
        let elapsed = Duration::from_millis(if left_ms == 0 { 3000 } else { 1980 });
        for (write, expected) in [
            (Some(Ok(())), None),
            (
                Some(Err(std::io::Error::other("short write"))),
                Some("ended with: short write"),
            ),
            (None, Some("did not end")),
        ] {
            let (sender, receiver) = std::sync::mpsc::channel();
            if let Some(write) = write {
                sender.send(write).unwrap();
            }
            let first = Cell::new(true);
            let mut waits = Vec::new();
            let store = Delivered::new();
            let mut record = Record::new(&store);
            if armed {
                record.arm();
            }
            let ended = super::wait_written(
                &mut record,
                || {
                    if first.replace(false) {
                        origin
                    } else {
                        origin + elapsed
                    }
                },
                |wait| {
                    assert!(waits.is_empty(), "a terminal receive ran twice");
                    waits.push(wait);
                    store.deliver(Signal::Terminate);
                    receiver.recv_timeout(wait)
                },
            );
            assert_eq!(waits, [left]);
            if armed {
                assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
            } else {
                assert_eq!(ended.unwrap().as_deref(), expected);
            }
        }
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    drop(sender);
    let mut calls = 0;
    for armed in [false, true] {
        let store = Delivered::new();
        let mut record = Record::new(&store);
        if armed {
            record.arm();
        }
        let ended = super::wait_written(
            &mut record,
            || origin,
            |wait| {
                assert_eq!(calls, usize::from(armed));
                calls += 1;
                assert_eq!(wait, Duration::from_millis(50));
                store.deliver(Signal::Terminate);
                receiver.recv_timeout(wait)
            },
        );
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
        } else {
            assert_eq!(ended, Ok(Some("did not end".into())));
        }
    }
    assert_eq!(calls, 2);
}
