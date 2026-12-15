//! The reply readers on the rows of `rows.json`, and the tries, sleeps and limits of `experiment`.

use std::time::Duration;

use kestrike_tools::fis_controller::{
    Deadlines, Failure, Operator, TERMINAL, acknowledged, check_operator, experiment, faulting,
    listed, observed, paged, partial, readable, terminal,
};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{Object, Text, Value};
use kestrike_tools::python::equal;

use crate::fis_support::calls::Reply;
use crate::fis_support::clock::Clock;
use crate::fis_support::plane::Plane;
use crate::fis_support::rows::{GROUPS, RAISES, all, rows, text};
use crate::fis_support::{delivered, operator, value};

fn args(row: &Object) -> &[Value] {
    match row.get("args") {
        Some(Value::Array(args)) => args,
        _ => &[],
    }
}

fn flag(read: Option<bool>) -> Value {
    read.map_or(Value::String(RAISES.into()), Value::Bool)
}

fn read(function: &str, row: &Object) -> Value {
    let args = args(row);
    let or_null = |found: Option<Value>| found.unwrap_or(Value::Null);
    match function {
        "paged" => Value::Bool(paged(&args[0])),
        "acknowledged" => or_null(
            acknowledged(&args[0], text(&args[1]))
                .cloned()
                .map(Value::String),
        ),
        "readable" => Value::Bool(readable(&args[0])),
        "observed" => or_null(observed(&args[0]).cloned()),
        "listed" => {
            let objects: Vec<&str> = args[2..].iter().map(text).collect();
            or_null(
                listed(&args[0], text(&args[1]), &objects)
                    .map(|entries| Value::Array(entries.to_vec())),
            )
        }
        "faulting" => flag(faulting(&args[0])),
        "partial" => flag(partial(&args[0])),
        "terminal" => Value::Array(
            TERMINAL
                .iter()
                .map(|state| Value::String((*state).into()))
                .collect(),
        ),
        other => panic!("no reader {other}"),
    }
}

fn hold(function: &str, case: &str) -> usize {
    let found = rows(function, case);
    for (at, row) in &found {
        let (got, want) = (
            read(function, row),
            row.get("want").expect("the row's value"),
        );
        assert!(equal(&got, want), "row {at}: {got:?} is not {want:?}");
    }
    found.len()
}

#[test]
fn a_listing_with_a_non_null_continuation_token_is_one_page_of_several() {
    assert_eq!(hold("paged", "paged"), 13);
    assert!(!paged(&value(
        r#"{"experimentTemplates": [], "nextToken": null}"#
    )));
    assert!(paged(&value(
        r#"{"experimentTemplates": [], "NextToken": ""}"#
    )));
    assert!(paged(&value(
        r#"{"experimentTemplates": [], "nextToken": null, "NextToken": "t"}"#
    )));
    assert!(paged(&value(
        r#"{"experimentTemplates": [], "nextToken": "t", "NextToken": null}"#
    )));
}

#[test]
fn an_experiment_sample_is_read_only_in_the_documented_shape() {
    assert_eq!(hold("observed", "sample"), 16);
    let running = value(r#"{"experiment": {"id": "EXP1", "state": {"status": "running"}}}"#);
    assert!(observed(&running).is_some());
    let null_actions = r#"{"experiment": {"state": {"status": "running"}, "actions": null}}"#;
    assert_eq!(observed(&value(null_actions)), None);
}

#[test]
fn a_describe_reply_is_readable_only_in_the_documented_shape() {
    assert_eq!(hold("readable", "readable"), 37);
    let eligible = r#"{"Volumes": [{"VolumeId": "vol-1", "VolumeType": "io2"}]}"#;
    assert!(readable(&value(eligible)));
    let flag =
        r#"{"Volumes": [{"VolumeId": "vol-1", "VolumeType": "io2", "MultiAttachEnabled": 1}]}"#;
    assert!(!readable(&value(flag)));
}

#[test]
fn each_reader_gives_its_row_s_value() {
    for function in [
        "paged",
        "acknowledged",
        "observed",
        "listed",
        "faulting",
        "partial",
        "terminal",
    ] {
        assert!(hold(function, "readers") > 0);
    }
    for state in TERMINAL {
        assert!(terminal(&Text::from(state)));
    }
    for state in ["running", "stopping", "", "Completed"] {
        assert!(!terminal(&Text::from(state)));
    }
}

fn contract() -> Operator {
    let Value::Object(mut contract) = operator("2") else {
        panic!("the contract is an object");
    };
    contract.insert("region", Value::String(Text::from("r-1")));
    check_operator(&Value::Object(contract)).expect("the contract is admitted")
}

#[test]
fn an_experiment_is_asked_for_three_times_with_a_poll_after_each_unread_reply() {
    let running = value(r#"{"experiment": {"id": "EXP1", "state": {"status": "running"}}}"#);
    let unread = value(r#"{"experiment": {"state": "running"}}"#);
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    for (replies, found, calls, sleeps) in [
        (vec![Some(running.clone())], true, 1, 0),
        (vec![None, Some(running.clone())], true, 2, 1),
        (
            vec![Some(unread.clone()), None, Some(running.clone())],
            true,
            3,
            2,
        ),
        (
            vec![None, Some(unread.clone()), None, Some(running.clone())],
            false,
            3,
            3,
        ),
    ] {
        let clock = Clock::at(100.0);
        let scripted = replies
            .iter()
            .map(|reply| Reply::to(&get, reply.clone(), Duration::ZERO))
            .collect();
        let mut plane = Plane::new(clock.clone(), scripted);
        let deadlines = Deadlines::new(0.5, 10.0).expect("the seconds are admitted");
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let got = experiment(
            &mut plane,
            &deadlines,
            &mut record,
            &contract(),
            &Text::from("EXP1"),
            Some(160.0),
        )
        .expect("the calls end");
        let want = found.then(|| observed(&running).expect("the sample reads").clone());
        assert_eq!(got, want, "{replies:?}");
        assert_eq!(plane.calls.log.len(), calls, "{replies:?}");
        assert_eq!(
            clock.sleeps(),
            vec![Duration::from_millis(500); sleeps],
            "{replies:?}"
        );
        assert_eq!(plane.calls.left(), replies.len() - calls, "{replies:?}");
    }
    for (deadline, run, limits, sleeps) in [
        (Some(100.2), None, vec![200], vec![200, 0, 0]),
        (Some(99.0), None, vec![], vec![0; 3]),
        (None, Some(100.2), vec![200], vec![200, 0, 0]),
        (None, None, vec![10_000; 3], vec![500; 3]),
    ] {
        let clock = Clock::at(100.0);
        let scripted = (0..3)
            .map(|_| Reply::to(&get, None, Duration::ZERO))
            .collect();
        let mut plane = Plane::new(clock.clone(), scripted);
        let mut deadlines = Deadlines::new(0.5, 10.0).expect("the seconds are admitted");
        deadlines.set_run(run);
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let got = experiment(
            &mut plane,
            &deadlines,
            &mut record,
            &contract(),
            &Text::from("EXP1"),
            deadline,
        );
        assert_eq!(got, Ok(None), "{deadline:?} {run:?}");
        let logged: Vec<u128> = plane
            .calls
            .log
            .iter()
            .map(|call| call.limit.as_millis())
            .collect();
        assert_eq!(logged, limits, "{deadline:?} {run:?}: each call's limit");
        let slept: Vec<u128> = clock.sleeps().iter().map(Duration::as_millis).collect();
        assert_eq!(slept, sleeps, "{deadline:?} {run:?}: each poll's length");
    }
}

#[test]
fn an_experiment_id_no_argument_can_carry_is_polled_three_times_with_no_call() {
    let running = value(r#"{"experiment": {"id": "EXP1", "state": {"status": "running"}}}"#);
    for deadline in [None, Some(160.0)] {
        for (point, calls, sleeps) in [(0xd800, 0, 3), (0, 0, 3), (u32::from(b'1'), 1, 0)] {
            let mut id = Text::from("EXP");
            id.push_code_point(point).expect("a code point");
            let clock = Clock::at(100.0);
            let get = ["fis", "get-experiment", "--id", "EXP1"];
            let scripted = vec![Reply::to(&get, Some(running.clone()), Duration::ZERO)];
            let mut plane = Plane::new(clock.clone(), scripted);
            let deadlines = Deadlines::new(0.5, 10.0).expect("the seconds are admitted");
            let delivered = Delivered::new();
            let mut record = Record::new(&delivered);
            let got = experiment(
                &mut plane,
                &deadlines,
                &mut record,
                &contract(),
                &id,
                deadline,
            )
            .expect("the tries end");
            let case = format!("{point:#x} {deadline:?}");
            assert_eq!(got.is_some(), calls == 1, "{case}");
            assert_eq!(plane.calls.log.len(), calls, "{case}");
            assert_eq!(
                clock.sleeps(),
                vec![Duration::from_millis(500); sleeps],
                "{case}"
            );
            let readings = if deadline.is_some() {
                sleeps + calls
            } else {
                0
            };
            assert_eq!(
                clock.readings(),
                readings,
                "{case}: one reading for each poll and each call's limit under a deadline"
            );
        }
    }
}

/// Under calls of 3,000,000 s, past the range of a call's timeout, an ID that holds a lone surrogate
/// or U+0000 reads as no reply at each of the three tries with no seam call, and a plain ID is refused
/// at its first limit.
#[test]
fn an_experiment_id_no_argument_can_carry_is_no_reply_where_a_plain_id_s_limit_is_refused() {
    let wide = Deadlines::new(0.5, 3_000_000.0).expect("the seconds are admitted");
    for (point, refused) in [(0, false), (0xd800, false), (u32::from(b'1'), true)] {
        let mut id = Text::from("EXP");
        id.push_code_point(point).expect("a code point");
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(clock.clone(), Vec::new());
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        let got = experiment(&mut plane, &wide, &mut record, &contract(), &id, None);
        if refused {
            assert!(
                matches!(got, Err(Failure::Overflow(_))),
                "{point:#x}: {got:?}"
            );
            assert!(clock.sleeps().is_empty(), "{point:#x}");
        } else {
            assert_eq!(got, Ok(None), "{point:#x}");
            assert_eq!(
                clock.sleeps(),
                vec![Duration::from_millis(500); 3],
                "{point:#x}"
            );
        }
        assert!(
            plane.calls.log.is_empty(),
            "{point:#x}: the seam is not called"
        );
    }
}

fn poll(
    plane: &mut Plane,
    deadlines: &Deadlines,
    record: &mut Record<'_>,
    id: &str,
) -> Result<Option<Value>, Failure> {
    experiment(
        plane,
        deadlines,
        record,
        &contract(),
        &Text::from(id),
        Some(160.0),
    )
}

#[test]
fn an_experiment_poll_ends_on_a_signal_a_clock_error_or_a_limit_refusal() {
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    let running = value(r#"{"experiment": {"id": "EXP1", "state": {"status": "running"}}}"#);
    let deadlines = Deadlines::new(0.5, 10.0).expect("the seconds are admitted");
    for armed in [true, false] {
        let store = delivered();
        store.deliver(Signal::Terminate);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let clock = Clock::at(100.0);
        let scripted = vec![Reply::to(&get, Some(running.clone()), Duration::ZERO)];
        let mut plane = Plane::new(clock.clone(), scripted);
        let got = poll(&mut plane, &deadlines, &mut record, "EXP1");
        if armed {
            assert_eq!(
                got,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate)))
            );
            assert!(plane.calls.log.is_empty(), "a stored signal makes no call");
        } else {
            assert!(matches!(got, Ok(Some(_))), "{got:?}");
            assert_eq!(plane.calls.log.len(), 1);
        }
    }

    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let clock = Clock::at(100.0);
    clock.signal_at(100.5, Signal::Interrupt, store);
    let scripted = vec![Reply::to(
        &get,
        Some(running.clone()),
        Duration::from_secs(1),
    )];
    let mut plane = Plane::new(clock.clone(), scripted);
    let got = poll(&mut plane, &deadlines, &mut record, "EXP1");
    assert_eq!(
        got,
        Err(Failure::Interrupted(Interrupted(Signal::Interrupt)))
    );
    assert_eq!(plane.calls.log.len(), 1, "the signal arrived in the call");
    assert!(clock.sleeps().is_empty(), "no poll followed the call");

    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let clock = Clock::at(100.0);
    clock.signal_at(100.2, Signal::Hangup, store);
    let scripted = vec![Reply::to(&get, None, Duration::ZERO)];
    let mut plane = Plane::new(clock.clone(), scripted);
    let got = poll(&mut plane, &deadlines, &mut record, "EXP1");
    assert_eq!(got, Err(Failure::Interrupted(Interrupted(Signal::Hangup))));
    assert_eq!(
        plane.calls.log.len(),
        1,
        "the signal arrived in the first poll"
    );
    assert_eq!(clock.sleeps().len(), 1);

    for armed in [true, false] {
        let store = delivered();
        store.deliver(Signal::Terminate);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let clock = Clock::at(100.0);
        let mut plane = Plane::new(clock.clone(), Vec::new());
        clock.fail();
        let mut unencodable = Text::from("EXP1");
        unencodable.push_code_point(0xd800).expect("a code point");
        let got = experiment(
            &mut plane,
            &deadlines,
            &mut record,
            &contract(),
            &unencodable,
            Some(160.0),
        );
        if armed {
            assert_eq!(
                got,
                Err(Failure::Interrupted(Interrupted(Signal::Terminate))),
                "a stored signal wins ahead of the failing clock"
            );
        } else {
            assert!(matches!(got, Err(Failure::System(_))), "{got:?}");
        }
        assert_eq!(
            clock.readings(),
            usize::from(!armed),
            "armed {armed}: the poll's one reading"
        );
        assert!(
            plane.calls.log.is_empty(),
            "an ID no argument can carry makes no call"
        );
    }

    let store = delivered();
    let mut record = Record::new(store);
    let clock = Clock::at(100.0);
    let mut plane = Plane::new(clock.clone(), Vec::new());
    clock.fail();
    let got = poll(&mut plane, &deadlines, &mut record, "EXP1");
    assert!(matches!(got, Err(Failure::System(_))), "{got:?}");
    assert!(plane.calls.log.is_empty());

    let wide = Deadlines::new(0.5, 3_000_000.0).expect("the seconds are admitted");
    let store = delivered();
    let mut record = Record::new(store);
    let clock = Clock::at(100.0);
    let mut plane = Plane::new(clock.clone(), Vec::new());
    let got = experiment(
        &mut plane,
        &wide,
        &mut record,
        &contract(),
        &Text::from("EXP1"),
        None,
    );
    assert!(matches!(got, Err(Failure::Overflow(_))), "{got:?}");
    assert!(plane.calls.log.is_empty() && clock.sleeps().is_empty());
}

/// The poll returns the sample of a reply that names another experiment than the one it asked for.
#[test]
fn an_experiment_poll_reads_a_sample_that_names_another_experiment() {
    let get = ["fis", "get-experiment", "--id", "EXP1"];
    let other = value(r#"{"experiment": {"id": "EXP2", "state": {"status": "running"}}}"#);
    let clock = Clock::at(100.0);
    let scripted = vec![Reply::to(&get, Some(other), Duration::ZERO)];
    let mut plane = Plane::new(clock.clone(), scripted);
    let deadlines = Deadlines::new(0.5, 10.0).expect("the seconds are admitted");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let got = poll(&mut plane, &deadlines, &mut record, "EXP1");
    assert_eq!(
        got,
        Ok(Some(value(
            r#"{"id": "EXP2", "state": {"status": "running"}}"#
        )))
    );
    assert_eq!(plane.calls.log.len(), 1);
}

#[test]
fn the_groups_hold_every_row_of_the_file_once() {
    let all = all();
    let total: usize = GROUPS
        .iter()
        .map(|(function, case)| rows(function, case).len())
        .sum();
    assert_eq!(total, all.len(), "the groups hold every row once");
}
