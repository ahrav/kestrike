//! Cases of the ledger's reading that the answers of one stream share.

use serde_json::{Value, json};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::ledger::LEDGER;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::owner_tests::shape;
use super::checks_tests::{lands, taken};
use super::desk::Armed;
use super::disk::{Kept, Recorder};
use super::disk_tests::{CONFLICT, Handle, arms, asks, passed, served, turned};
use super::form::Form;
use super::records::{Act, Pending};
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
        for rewritten in [false, true] {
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
            let (first, more) = ("header\nrow 0\n", "header\nrow 0\nrow 1\n");
            std::fs::write(&ledger, first).unwrap();
            for ask in [1, 2] {
                asks(&setup.state, ask, Act::Pending);
                turned(&mut disk, 8);
                states(&read(first), false, "an answer");
            }
            std::fs::write(&ledger, more).unwrap();
            let stands = if rewritten {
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
    assert_ne!(firsts[0], firsts[1], "two streams");
    drop(disk.returned());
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
