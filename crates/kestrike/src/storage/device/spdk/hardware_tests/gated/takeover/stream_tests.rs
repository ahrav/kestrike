//! Cases of what the records of one stream state beside its writes: the ledger's reading that its answers share, and
//! the launch of its owner.

use serde_json::{Value, json};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::inputs::Launch;
use super::super::super::cell::ledger::LEDGER;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::owner_tests::shape;
use super::block::ranges;
use super::checks_tests::{lands, taken};
use super::desk::Armed;
use super::disk::{Kept, Recorder};
use super::disk_tests::{CONFLICT, Handle, arms, asks, passed, served, turned};
use super::form::Form;
use super::records::{Act, Answer, Pending};
use crate::bind::authority_tests::owner_setup;
use crate::storage::gate_fixture::own;
use crate::storage::owner_fixture::TestPlatform;

/// The first answer of a stream states the ledger's length and digest, and a further answer the same. The stream's end
/// repeats that reading, also behind a row that came since: the row then stands behind the boundary. An answer that finds
/// another ledger states null, and so does each record of the stream behind it, also once the first bytes stand again,
/// since no one length then lies ahead of both answers. `pending` and `mark` take no such record. A ledger that does not
/// read gives null as well, and the form `self` has no such member.
#[test]
fn the_answers_of_one_stream_share_one_reading_of_the_ledger() {
    for form in [Form::Foreign, Form::Refused, Form::Own] {
        for other in [
            None,
            Some("header\nrow 0\nrow 1\n"),
            Some("header\nrow 9\n"),
        ] {
            let setup = owner_setup();
            let store = setup.state.join(crate::soak::STORE_DIR);
            std::fs::create_dir(&store).unwrap();
            let arena = shape().arena(TestPlatform::heap(4096));
            let inner = Handle::default();
            let desk = served(Armed {
                form,
                ..arms(&setup, 0)
            });
            let mut disk = Recorder::new(inner.clone(), own(), desk, &arena, Kept::default());
            passed(&mut disk);
            let ledger = setup.state.join(LEDGER);
            let read =
                |text: &str| json!({"bytes": text.len(), "sha256": sha256_of(text.as_bytes())});
            let states = |expected: &Value, ended: bool, what: &str| {
                let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
                let record: Value = serde_json::from_str(text.as_ref().unwrap()).unwrap();
                assert_eq!(record["ended"].is_null(), !ended, "{form:?} {what}");
                let member = form.made().then_some(expected);
                assert_eq!(record.get("ledger"), member, "{form:?} {what}");
                let record: Pending = serde_json::from_value(record).unwrap();
                let whole = !form.made() || !expected.is_null();
                assert_eq!(record.listed(form).is_ok(), whole, "{form:?} {what}");
            };
            let first = "header\nrow 0\n";
            let more = other.unwrap_or("header\nrow 0\nrow 1\n");
            std::fs::write(&ledger, first).unwrap();
            for ask in [1, 2] {
                asks(&setup.state, ask, Act::Pending);
                turned(&mut disk, 8);
                states(&read(first), false, "an answer");
            }
            std::fs::write(&ledger, more).unwrap();
            let stands = if other.is_some() {
                for (ask, text) in [(3, more), (4, first)] {
                    std::fs::write(&ledger, text).unwrap();
                    asks(&setup.state, ask, Act::Pending);
                    turned(&mut disk, 8);
                    states(&Value::Null, false, "an answer over another ledger");
                }
                Value::Null
            } else {
                read(first)
            };
            for token in inner.own(0) {
                inner.ends(token, CONFLICT);
            }
            turned(&mut disk, 8);
            states(&stands, true, "the stream's end");
            drop(disk.returned());
        }
    }
}

/// A further answer that finds no ledger under its name states null, and so do the records of that stream behind it: the
/// earlier reading stands ahead of no answer that found it. A further stream of the tenure takes a reading of its own at
/// its first answer, since the second host starts behind that one: with the earlier stream's reading each row between the
/// two would count as one behind the boundary.
#[test]
fn an_answer_with_no_ledger_ends_the_stream_s_reading_and_a_further_stream_takes_its_own() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let desk = served(Armed {
        form: Form::Foreign,
        ..arms(&setup, 0)
    });
    let mut disk = Recorder::new(inner.clone(), own(), desk, &arena, Kept::default());
    passed(&mut disk);
    let (dir, ledger) = (setup.state.as_path(), setup.state.join(LEDGER));
    let stated = || {
        let text = state::read(dir, &record_name("pending", 1)).unwrap();
        let record: Value = serde_json::from_str(&text.unwrap()).unwrap();
        (record["first"].clone(), record["ledger"].clone())
    };
    let read = |text: &str| json!({"bytes": text.len(), "sha256": sha256_of(text.as_bytes())});
    let texts = ["header\nrow 0\n", "header\nrow 0\nrow 1\n"];
    let mut firsts = Vec::new();
    for (stream, text) in (0..).zip(texts) {
        std::fs::write(&ledger, text).unwrap();
        let from = taken(&inner);
        asks(dir, 3 * stream + 1, Act::Pending);
        turned(&mut disk, 8);
        let (first, reading) = stated();
        assert_eq!(reading, read(text), "the first answer of stream {stream}");
        firsts.push(first);
        std::fs::remove_file(&ledger).unwrap();
        asks(dir, 3 * stream + 2, Act::Pending);
        turned(&mut disk, 8);
        assert_eq!(stated().1, Value::Null, "an answer with no ledger");
        // The overwrite ends the stream: its writes land, then the verified writes, then their reads.
        std::fs::write(&ledger, text).unwrap();
        asks(dir, 3 * stream + 3, Act::Overwrite);
        let writes = lands(&mut disk, &inner, from);
        let reads = lands(&mut disk, &inner, writes);
        lands(&mut disk, &inner, reads);
        assert_eq!(stated().1, Value::Null, "the stream's end");
    }
    assert_eq!(firsts[0], json!(1), "the first stream");
    assert_ne!(firsts[1], json!(1), "a further stream");
    drop(disk.returned());
}

/// An end that does not add up is no evidence of a stream: a status with no write, more writes with no terminal than the
/// four extents hold, and counts whose sum is not the submissions, one past the numbers among them. A rule that read the
/// outstanding count alone would take the first row for a write that was on its way. Nor is one with more writes that a
/// status deposed or that have no terminal than the four extents hold: the stream submits nothing behind the first such
/// status, so each of those was out at it.
#[test]
fn an_end_of_a_stream_that_does_not_add_up_is_no_evidence() {
    let ranges = ranges(67_108_864).unwrap();
    let ends = |submitted: u64, terminals: Value, outstanding: u64| {
        let ended =
            json!({"submitted": submitted, "terminals": terminals, "outstanding": outstanding});
        let record = json!({
            "form": 1, "run": "a-run", "cycle": 1, "ordinal": 1, "started": "a".repeat(64), "session": 9, "ask": 1,
            "extents": ranges, "first": 1, "together": true, "ended": ended,
        });
        let record: Pending = serde_json::from_value(record).unwrap();
        record.states(&ranges)
    };
    let states = |submitted: u64, counts: &[u64], outstanding: u64| {
        let row = |(at, count): (usize, &u64)| json!({"status": {"nvme": at << 1}, "count": count});
        ends(
            submitted,
            counts.iter().enumerate().map(row).collect(),
            outstanding,
        )
    };
    for (submitted, counts, outstanding, adds) in [
        (4, vec![4], 1, false),
        (4, vec![4], 0, true),
        (9, vec![5, 1], 3, true),
        (4, vec![], 4, true),
        (5, vec![], 5, false),
        (4, vec![4, 0], 0, false),
        (9, vec![5, 1], 2, false),
        (3, vec![3], 0, false),
        (3, vec![u64::MAX, 4], 0, false),
        (0, vec![u64::MAX], 1, false),
    ] {
        let given = states(submitted, &counts, outstanding);
        assert_eq!(given, adds, "{submitted}: {counts:?}, {outstanding}");
    }
    for (conflicts, outstanding, met) in [(4, 0, true), (1, 3, true), (4, 1, false), (8, 1, false)]
    {
        let of = |raw: u16, count: u64| json!({"status": {"nvme": raw << 1}, "count": count});
        let terminals = json!([of(0, 5), of(0x83, conflicts)]);
        let given = ends(5 + conflicts + outstanding, terminals, outstanding);
        assert_eq!(given, met, "{conflicts} conflicts, {outstanding}");
    }
}

/// A stream whose first answer finds no ledger has none for good.
#[test]
fn a_stream_that_was_answered_with_no_ledger_states_none() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let desk = served(Armed {
        form: Form::Foreign,
        ..arms(&setup, 0)
    });
    let mut disk = Recorder::new(Handle::default(), own(), desk, &arena, Kept::default());
    passed(&mut disk);
    for (ask, ledger) in [(1, None), (2, Some("header\n"))] {
        if let Some(text) = ledger {
            std::fs::write(setup.state.join(LEDGER), text).unwrap();
        }
        asks(&setup.state, ask, Act::Pending);
        turned(&mut disk, 8);
        let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
        let record: Value = serde_json::from_str(&text.unwrap()).unwrap();
        assert_eq!(
            (&record["ask"], &record["ledger"]),
            (&json!(ask), &Value::Null)
        );
    }
    drop(disk.returned());
}

/// In the forms of a made mark each record of a stream states the launch that its owner was given, at an answer and at the
/// stream's end, and no such member for an owner of no launch or in the form `self`. `mark` holds the open record's launch
/// to it: a worker that stated none would leave the boundary's launch held to the open record alone.
#[test]
fn a_stream_s_record_states_its_owner_s_launch_in_the_forms_of_a_made_mark() {
    for (form, launch) in [
        (Form::Foreign, Some("a")),
        (Form::Refused, Some("b")),
        (Form::Foreign, None),
        (Form::Own, Some("a")),
    ] {
        let setup = owner_setup();
        std::fs::create_dir(setup.state.join(crate::soak::STORE_DIR)).unwrap();
        let arena = shape().arena(TestPlatform::heap(4096));
        let inner = Handle::default();
        let mut armed = Armed {
            form,
            ..arms(&setup, 0)
        };
        let id = launch.map(|id| id.repeat(32));
        if let Some(id) = &id {
            // The owner's open record names the launch that its unit was given.
            let open = setup.state.join(record_name("open", 1));
            let text = std::fs::read_to_string(&open).unwrap();
            let mut record: Value = serde_json::from_str(&text).unwrap();
            record["launch"] = id.as_str().into();
            std::fs::write(open, format!("{record}\n")).unwrap();
            armed.base.launch = Some(Launch {
                id: id.clone(),
                state: (1, 1),
            });
        }
        let mut disk = Recorder::new(inner.clone(), own(), served(armed), &arena, Kept::default());
        passed(&mut disk);
        std::fs::write(setup.state.join(LEDGER), "header\nrow 0\n").unwrap();
        let expected = id.filter(|_| form.made()).map(Value::from);
        let states = |ended: bool| {
            let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
            let record: Value = serde_json::from_str(text.as_ref().unwrap()).unwrap();
            assert_eq!(record["ended"].is_null(), !ended, "{form:?} {launch:?}");
            assert_eq!(
                record.get("launch"),
                expected.as_ref(),
                "{form:?} {launch:?}"
            );
        };
        asks(&setup.state, 1, Act::Pending);
        turned(&mut disk, 8);
        states(false);
        for token in inner.own(0) {
            inner.ends(token, CONFLICT);
        }
        turned(&mut disk, 8);
        states(true);
        drop(disk.returned());
    }
}
