//! Cases of the disk's two checks, `overwrite` and `readback`, and of the commands that ask for them.

use std::cell::Cell;
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Exercise, record_name};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::sim::{CYCLE, RUN};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::commands_tests::rebooted;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, Device, fill, tagged, tenure_over, untouched};
use super::super::instants::{line, recorded};
use super::super::owner_tests::{Doubled, shape};
use super::block::{Block, Tag};
use super::commands::{overwrite, pending, readback, waited};
use super::disk::{Kept, Recorder};
use super::disk_tests::{
    FIRST, Handle, LANDED, OWN, SESSION, STEPPED_US, armed, asks, own, passed, picked, roomy,
    turned, unit,
};
use super::form::Form;
use super::form::{EXTENTS, UNIT};
use super::records::{ASK, Act, Ask, Of, Overwrite, Pending, Readback, Reread, Written};
use crate::bind::authority_tests::owner_setup;
use crate::storage::gate_fixture;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{DeviceStatus, Disk, QuiesceStatus};

fn blocks(tag: Tag, session: u64, first: u64) -> [Vec<u8>; EXTENTS] {
    std::array::from_fn(|extent| {
        let extent = extent as u64;
        let sequence = first + extent;
        Block {
            tag,
            session,
            extent,
            sequence,
        }
        .bytes()
    })
}

fn ranges() -> [Value; EXTENTS] {
    [0, 1, 2, 3].map(|at| json!([FIRST + at * 4096, FIRST + (at + 1) * 4096]))
}

/// The verified writes begin only once the stream has no write with the driver, each extent is read only behind its
/// own write, and each way an extent can miss its block reads unequal: a failed write, a failed read, another byte
/// and a stream's block over it. The readback holds the medium to the overwrite's blocks and not to its reads.
#[test]
fn a_check_waits_for_the_stream_s_end_and_holds_each_extent_to_its_verified_block() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let mut disk = Recorder::new(
        inner.clone(),
        gate_fixture::own(),
        armed(&setup, 0),
        &arena,
        Kept::default(),
    );
    let record = |kind: &str| -> Option<Value> {
        let text = state::read(dir, &record_name(kind, 1)).unwrap();
        text.map(|text| serde_json::from_str(&text).unwrap())
    };
    let kinds = |from: usize| -> Vec<(&'static str, u64)> {
        let bare = inner.0.borrow();
        let taken = bare.taken[from..].iter();
        taken.map(|(_, kind, start, ..)| (*kind, *start)).collect()
    };
    passed(&mut disk);
    asks(dir, 1, Act::Readback);
    turned(&mut disk, 8);
    assert_eq!(
        (kinds(0), record("readback")),
        (vec![], None),
        "no overwrite yet"
    );
    asks(dir, 2, Act::Pending);
    turned(&mut disk, 8);
    let tokens = inner.own(0);
    asks(dir, 3, Act::Overwrite);
    for token in &tokens[1..] {
        inner.ends(*token, LANDED);
    }
    turned(&mut disk, 8);
    turned(&mut disk, 8);
    let begun = EXTENTS;
    assert_eq!(kinds(begun), [], "a write of the stream is still out");
    let ended = record("pending").unwrap()["ended"].clone();
    assert_eq!(
        (&ended["submitted"], &ended["outstanding"]),
        (&json!(begun), &json!(1)),
        "the ask for the check ended the stream"
    );
    inner.ends(tokens[0], LANDED);
    turned(&mut disk, 8);
    let starts = [FIRST, FIRST + 4096, FIRST + 8192, FIRST + 12_288];
    assert_eq!(kinds(begun), starts.map(|start| ("write", start)));
    let first = begun as u64 + 1;
    let verified = blocks(Tag::Verified, SESSION, first);
    let stands = |at: usize| inner.0.borrow().medium[&starts[at]].clone();
    assert_eq!([0, 1, 2, 3].map(stands), verified);
    let ended = record("pending").unwrap()["ended"].clone();
    assert_eq!(
        (&ended["submitted"], &ended["outstanding"]),
        (&json!(begun), &json!(0))
    );
    // Extent 0 loses its last byte, extent 1's write fails, extent 2's read fails and extent 3 stands whole.
    inner.0.borrow_mut().medium.get_mut(&starts[0]).unwrap()[UNIT - 1] ^= 1;
    let written = begun + EXTENTS;
    inner.ends(tokens[1], DeviceStatus::Nvme(0x280 << 1));
    for at in [0, 2, 3] {
        inner.ends(tokens[at], DeviceStatus::Kernel(4096));
    }
    turned(&mut disk, 8);
    let read = [starts[0], starts[2], starts[3]].map(|start| ("read", start));
    assert_eq!(kinds(written), read);
    assert_eq!(record("overwrite"), None);
    for (at, status) in [(0, LANDED), (2, DeviceStatus::Kernel(-5)), (3, LANDED)] {
        inner.ends(tokens[at], status);
    }
    picked(&mut disk, 8);
    assert_eq!(record("overwrite"), None, "a pick publishes no record");
    disk.desk.borrow_mut().turned();
    let sequence = |at: usize| first + at as u64;
    let of = |ask: u64| json!({"form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "session": SESSION, "ask": ask});
    let differs = |offset: u64, tag: Option<&str>, sequence: Option<u64>| json!({"offset": offset, "tag": tag, "session": tag.map(|_| SESSION), "sequence": sequence});
    let landed = json!({"nvme": 0});
    let whole = json!({"kernel": 4096});
    let row = |at: usize, (write, read): (&Value, Value), equal: bool, differs: Value| {
        json!({
            "range": ranges()[at], "sequence": sequence(at), "sha256": sha256_of(&verified[at]),
            "write": write, "read": read, "equal": equal, "differs": differs,
        })
    };
    let mut overwrote = record("overwrite").unwrap();
    let at_us = overwrote.as_object_mut().unwrap().remove("at_us").unwrap();
    let mut expected = of(3);
    // The last byte is the high byte of the block's sequence number.
    let torn = sequence(0) | 1 << 56;
    expected["extents"] = json!([
        row(
            0,
            (&whole, landed.clone()),
            false,
            differs(4095, Some("verified"), Some(torn))
        ),
        row(
            1,
            (&json!({"nvme": 0x280 << 1}), Value::Null),
            false,
            Value::Null
        ),
        row(2, (&whole, json!({"kernel": -5})), false, Value::Null),
        row(3, (&whole, landed.clone()), true, Value::Null),
    ]);
    assert_eq!(overwrote, expected);
    let late = blocks(Tag::Pending, SESSION, 1);
    inner
        .0
        .borrow_mut()
        .medium
        .insert(starts[3], late[3].clone());
    let from = kinds(0).len();
    asks(dir, 4, Act::Readback);
    turned(&mut disk, 8);
    // The clock moved once more behind the pick, at the owner's turn.
    let submitted_us = STEPPED_US.get() - 10_000;
    assert_eq!(kinds(from), starts.map(|start| ("read", start)));
    for token in inner.own(from) {
        inner.ends(token, LANDED);
    }
    turned(&mut disk, 8);
    let reread = |at: usize, equal: bool, differs: Value| json!({"range": ranges()[at], "read": landed, "equal": equal, "differs": differs});
    let mut expected = of(4);
    expected["waited_us"] = json!(submitted_us - at_us.as_u64().unwrap());
    expected["extents"] = json!([
        reread(0, false, differs(4095, Some("verified"), Some(torn))),
        reread(1, true, Value::Null),
        reread(2, true, Value::Null),
        reread(3, false, differs(0, Some("pending"), Some(4))),
    ]);
    assert_eq!(record("readback"), Some(expected.clone()));
    // A stream begun behind the overwrite writes over its blocks, so the disk answers no readback of them.
    asks(dir, 5, Act::Pending);
    turned(&mut disk, 8);
    let from = kinds(0).len();
    asks(dir, 6, Act::Readback);
    turned(&mut disk, 8);
    assert_eq!((kinds(from), record("readback")), (vec![], Some(expected)));
    drop(disk.returned());
}

/// A request for the driver's stop and a pick of the driver that unwinds end a check as they end a stream: no read
/// follows a write that lands, no record is stated, and no further ask is taken. A disk that went on would submit
/// behind the request, or under the token of a write whose buffer it gave up.
#[test]
fn a_check_goes_no_further_behind_a_request_for_the_driver_s_stop_or_an_unwound_pick() {
    for unwinds in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (inner, dir) = (Handle::default(), setup.state.as_path());
        let mut disk = Recorder::new(
            inner.clone(),
            gate_fixture::own(),
            armed(&setup, 0),
            &arena,
            Kept::default(),
        );
        passed(&mut disk);
        asks(dir, 1, Act::Overwrite);
        turned(&mut disk, 8);
        let written = inner.own(0);
        assert_eq!(written.len(), EXTENTS);
        if unwinds {
            inner.0.borrow_mut().pick_unwinds = true;
            let pick = std::panic::AssertUnwindSafe(|| picked(&mut disk, 8));
            assert!(std::panic::catch_unwind(pick).is_err());
        } else {
            assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        }
        for token in written {
            inner.ends(token, LANDED);
        }
        asks(dir, 2, Act::Overwrite);
        for _ in 0..2 {
            turned(&mut disk, 8);
        }
        drop(disk.returned());
        assert_eq!(inner.own(EXTENTS), [], "{unwinds}");
        let record = state::read(dir, &record_name("overwrite", 1)).unwrap();
        assert_eq!(record, None, "{unwinds}");
    }
}

type Run = (i32, String);

fn ran(command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32) -> Run {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = command(timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

fn overwrote(exercise: &Exercise) -> Run {
    ran(|timing, out| overwrite(exercise, (own_euid(), Form::Own), timing, out))
}

fn read_back(exercise: &Exercise, wait_us: u64) -> Run {
    ran(|timing, out| readback(exercise, (own_euid(), Form::Own), wait_us, timing, out))
}

/// A tenure's own stream ends ahead of the verified writes, both lines are the records that stand, and the medium
/// holds the blocks that the overwrite's record names.
#[test]
fn overwrite_and_readback_print_the_records_of_a_tenure_that_ended_its_own_stream() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let exercise = &cycle.exercise;
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        let streamed = ran(|timing, out| {
            pending(
                exercise,
                (own_euid(), Form::Own),
                shape().bytes,
                timing,
                out,
            )
        });
        [streamed, overwrote(exercise), read_back(exercise, 50_000)]
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, lines, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
        (Opened::Cold, &Stopped::Clean, None),
        "{tenured:?}"
    );
    assert_eq!([0, 1, 2].map(|at: usize| lines[at].0), [0; 3], "{lines:?}");
    let printed = |at: usize, tag: &str, kind: &str| {
        let text = state::read(cycle.dir(), &record_name(kind, 1)).unwrap();
        let record: Value = serde_json::from_str(&text.unwrap()).unwrap();
        assert_eq!(tagged(&lines[at].1, tag), Some(record.clone()));
        record
    };
    let written = printed(1, "OVERWRITE", "overwrite");
    let reread = printed(2, "READBACK", "readback");
    let session = cycle.ledger().lines[0].session;
    let first = written["extents"][0]["sequence"].as_u64().unwrap();
    let verified = blocks(Tag::Verified, session, first);
    assert_eq!([0, 1, 2, 3].map(|extent| unit(&rig, extent)), verified);
    for (record, ask) in [(&written, 2), (&reread, 3)] {
        assert_eq!(
            (&record["session"], &record["ask"]),
            (&json!(session), &json!(ask))
        );
        let extents = record["extents"].as_array().unwrap();
        let exact = extents
            .iter()
            .map(|extent| (&extent["range"], &extent["equal"]));
        let exact: Vec<_> = exact.collect();
        assert_eq!(
            exact,
            ranges().each_ref().map(|range| (range, &json!(true)))
        );
    }
    assert!(reread["waited_us"].as_u64() >= Some(50_000), "{reread}");
}

/// The former's four writes have no terminal at the end of its tenure, and the successor's overwrite reads exact.
/// The simulated device drops a held command at the driver's stop, so this case lands the block of one of those
/// writes itself. The readback then fails, and its line names the write by its tag, its session and its sequence.
/// Where none lands the readback passes.
#[test]
fn a_former_s_held_write_that_lands_behind_the_overwrite_fails_the_readback_and_none_passes() {
    for lands in [Some(2), None] {
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let holding: Device = Box::new(|control| {
            for held in control.held().iter().filter(|held| own(held.token)) {
                control.hold(held.token);
            }
        });
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &OWN), (0, String::new()));
            ran(|timing, out| {
                pending(
                    exercise,
                    (own_euid(), Form::Own),
                    shape().bytes,
                    timing,
                    out,
                )
            })
            .0
        };
        let rigs = (&mut rig, &mut doubled);
        let (former, streamed, _) = tenure_over(&cycle, rigs, (1, &OWN), holding, commands);
        assert_eq!(
            (streamed, &former.stopped),
            (0, &Stopped::Clean),
            "{former:?}"
        );
        cycle.ended(1);
        let record = recorded::<Pending>(cycle.dir(), "pending", 1, cycle.base()).unwrap();
        let ended = record.and_then(|record| record.ended).unwrap();
        assert_eq!((ended.submitted, ended.outstanding), (4, 4), "{ended:?}");
        for extent in 0..EXTENTS {
            assert_eq!(
                unit(&rig, extent),
                vec![0; UNIT],
                "no write of the former landed"
            );
        }
        // What each held write of the former carries: the stream's first four sequence numbers.
        let former_session = cycle.ledger().lines[0].session;
        let held = blocks(Tag::Pending, former_session, 1);
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        rig.grant = Some(12);
        let release: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let landing: Device = Box::new(move |control| {
            if let Some(extent) = lands.filter(|_| release.swap(false, Ordering::AcqRel)) {
                let start = FIRST as usize + extent * UNIT;
                let media = control.shared_media();
                media.borrow_mut()[start..start + UNIT].copy_from_slice(&held[extent]);
            }
        });
        let commands = |_: &AtomicBool| {
            let overwrote = overwrote(exercise);
            release.store(true, Ordering::Release);
            let read = read_back(exercise, 50_000);
            (overwrote, read, !release.load(Ordering::Acquire))
        };
        let rigs = (&mut rig, &mut doubled);
        let (second, lines, _) = tenure_over(&cycle, rigs, (2, &OWN), landing, commands);
        let ((overwrote, _), (exit, line), released) = lines;
        assert_eq!((second.open, overwrote), (Opened::Warm, 0), "{second:?}");
        assert_eq!(released, lands.is_some());
        assert_eq!(exit, i32::from(lands.is_some()), "{line}");
        let record = tagged(&line, "READBACK").expect("the line");
        for extent in 0..EXTENTS {
            let late = json!({"offset": 0, "tag": "pending", "session": former_session, "sequence": extent + 1});
            let expected = match lands == Some(extent) {
                true => (json!(false), late),
                false => (json!(true), Value::Null),
            };
            let read = &record["extents"][extent];
            let read = (read["equal"].clone(), read["differs"].clone());
            assert_eq!(read, expected, "extent {extent} of {record}");
        }
    }
}

/// `answering` runs a command over the state directory of `cycle` with this case in the disk's place: at each pause
/// it answers a standing ask above the last by `answer`. The clock starts at `from` and runs by the pauses alone.
/// It returns the exit, the output and the clock's reading when the last ask was seen.
fn answering(
    from: u64,
    exercise: &Exercise,
    answer: impl Fn(Ask),
    command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32,
) -> (Run, Option<u64>) {
    let base = &exercise.base;
    let (now, seen) = (Cell::new(from), Cell::new(None));
    let last = recorded::<Ask>(&base.state, ASK, 1, base).unwrap();
    let last = Cell::new(last.map_or(0, |ask| ask.of.ask));
    let mut pause = |pause: Duration| {
        let ask = recorded::<Ask>(&base.state, ASK, 1, base).unwrap();
        if let Some(ask) = ask.filter(|ask| ask.of.ask > last.get()) {
            last.set(ask.of.ask);
            seen.set(Some(now.get()));
            answer(ask);
        }
        now.set(now.get() + pause.as_micros() as u64);
    };
    let mut out = Vec::new();
    let exit = command((&mut || Some(now.get()), &mut pause), &mut out);
    ((exit, String::from_utf8(out).unwrap()), seen.get())
}

/// Each command exits 1 with its line where one extent reads unequal and 0 where none does. The readback asks only
/// once its wait has passed behind the overwrite of the tenure that serves, and with no such overwrite it asks
/// for nothing and prints no line. Behind a record of an unequal extent both commands ask for nothing and print no
/// line, so no later answer takes that record's place.
#[test]
fn each_check_s_exit_follows_its_reads_and_the_readback_waits_behind_the_tenure_s_overwrite() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let exercise = &cycle.exercise;
    let commands = |_: &AtomicBool| fill(exercise, &OWN);
    let rigs = (&mut rig, &mut doubled);
    let (tenured, filled, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(filled, (0, String::new()), "{tenured:?}");
    let mut exercise = exercise.clone();
    exercise.base.limit_s = 1;
    let reads = |unequal: Option<u64>| {
        let read = move |extent: u64| Reread {
            range: [FIRST + extent * 4096, FIRST + (extent + 1) * 4096],
            read: None,
            equal: unequal != Some(extent),
            differs: None,
        };
        (0..4).map(read)
    };
    let publish = |kind: &str, text: String| {
        state::publish(cycle.dir(), &record_name(kind, 1), text.as_bytes()).unwrap();
    };
    let overwrite_of = |of: Of, unequal: Option<u64>| {
        let written = |read: Reread| Written {
            sequence: 5,
            sha256: String::new(),
            write: None,
            read,
        };
        let extents = reads(unequal).map(written).collect();
        line(&Overwrite {
            of,
            at_us: 7_000_000,
            extents,
        })
    };
    let back = |wait_us: u64, unequal: Option<u64>| {
        let answer = |Ask { of, .. }: Ask| {
            let extents = reads(unequal).collect();
            publish(
                "readback",
                line(&Readback {
                    of,
                    waited_us: 0,
                    extents,
                }),
            );
        };
        answering(6_000_000, &exercise, answer, |timing, out| {
            readback(&exercise, (own_euid(), Form::Own), wait_us, timing, out)
        })
    };
    assert_eq!(
        back(0, None),
        ((1, String::new()), None),
        "no overwrite stands"
    );
    let over = |unequal: Option<u64>| {
        let answer = |Ask { of, .. }: Ask| publish("overwrite", overwrite_of(of, unequal));
        answering(6_000_000, &exercise, answer, |timing, out| {
            overwrite(&exercise, (own_euid(), Form::Own), timing, out)
        })
    };
    let refused = || ((1, String::new()), None);
    let gone = |kind: &str| std::fs::remove_file(cycle.dir().join(record_name(kind, 1))).unwrap();
    for unequal in [Some(3), None] {
        let ((exit, out), _) = over(unequal);
        assert_eq!(exit, i32::from(unequal.is_some()), "{out}");
        assert!(tagged(&out, "OVERWRITE").is_some(), "{out}");
        if unequal.is_some() {
            assert_eq!([over(None), back(0, None)], [refused(), refused()]);
            gone("overwrite");
        }
    }
    for (unequal, wait_us) in [(Some(0), 0), (None, 250_000)] {
        let ((exit, out), seen) = back(wait_us, unequal);
        assert_eq!(exit, i32::from(unequal.is_some()), "{out}");
        assert!(tagged(&out, "READBACK").is_some(), "{out}");
        assert_eq!(seen, Some(7_000_000 + wait_us), "the ask behind the wait");
        if unequal.is_some() {
            assert_eq!([over(None), back(0, None)], [refused(), refused()]);
            gone("readback");
        }
    }
    let ask = recorded::<Ask>(cycle.dir(), ASK, 1, cycle.base()).unwrap();
    let mut of = ask.expect("the last ask").of;
    of.session += 1;
    publish("overwrite", overwrite_of(of, None));
    assert_eq!(
        back(0, None),
        ((1, String::new()), None),
        "another tenure's overwrite"
    );
}

/// The wait is 2,000 ms where the variable is unset or empty, and a whole number of milliseconds below the
/// command's limit elsewhere.
#[test]
fn the_readback_s_wait_is_two_seconds_or_the_named_one_below_the_limit() {
    let read = |word: Option<&'static str>| {
        let var = move |name: &str| {
            let set = word.filter(|_| name == "KESTRIKE_CELL_READBACK_MS");
            set.map(OsString::from)
        };
        waited(&var, 30)
    };
    let words = [None, Some(""), Some("0"), Some("500"), Some("29999")];
    let waits = [2_000_000, 2_000_000, 0, 500_000, 29_999_000];
    assert_eq!(words.map(read), waits.map(Ok));
    for word in ["30000", "18446744073709551615", "-1", "2s"] {
        let refused = read(Some(word)).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_READBACK_MS"),
            "{refused}"
        );
    }
}
