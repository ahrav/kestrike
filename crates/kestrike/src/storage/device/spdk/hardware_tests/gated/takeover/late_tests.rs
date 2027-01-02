//! Cases of the late record: when a displaced disk tries the named extents once more, what it states of that, and when the
//! command `late` takes the record as a result.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{SCAN_ENTRIES, record_name};
use super::super::super::cell::owner::FORM;
use super::super::super::cell::sim::{CYCLE, RUN};
use super::super::super::cell::state;
use super::super::crash_tests::{Cycle, fill, tenure_over, untouched};
use super::super::instants::{Given, line};
use super::super::owner_tests::{Doubled, shape};
use super::super::successor;
use super::block::{Block, Tag};
use super::commands::late;
use super::desk::Armed;
use super::disk::{Kept, Recorder};
use super::disk_tests::{
    Bare, CONFLICT, FIRST, Handle, LANDED, OWN, SESSION, STEPPED_US, arms, asks, digest, passed,
    roomy, served, started_as, stepped, turned,
};
use super::fence_tests::{Run, listed, listing};
use super::form::{EXTENTS, Form};
use super::late::Late;
use super::records::Act;
use super::worker::{AHEAD, Piece};
use crate::bind::authority_tests::owner_setup;
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests::own as issued;
use crate::failover::identity::Exhid;
use crate::storage::gate_fixture::{encode_report, foreign, own};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{DeviceStatus, Disk, QuiesceStatus};

/// How long the disk of these cases waits for the terminals of its writes, and again for those of its reads.
const LIMIT_US: u64 = 200_000;

/// The first bytes of the four named extents, by hand.
const STARTS: [u64; EXTENTS] = [FIRST, FIRST + 4096, FIRST + 8192, FIRST + 12_288];

type Answers = Vec<Option<DeviceStatus>>;

/// What a hand-back left: the commands that the driver took behind it, the bytes at the named extents where one of them
/// wrote, the late record, the count of the buffers that stay with the device, and whether a pick unwound.
struct Left {
    taken: Vec<(&'static str, u64)>,
    medium: BTreeMap<u64, Vec<u8>>,
    record: Option<Value>,
    kept: usize,
    unwound: bool,
}

/// `handed_back` runs a former's disk of the form `form` whose stream ends by `stream`, a status for each of its four
/// writes or none for one that stays out, has it answer a second ask, for its fence, hands it the Reports `reports` behind
/// that, each a period of the clock behind what came ahead of it, has `ends` lay the end over the disk, its driver and the
/// state directory, and takes the driver back. The driver answers each command from there on by `answers`, in their
/// order.
fn handed_back(
    form: Form,
    given: (Answers, &[Vec<u8>], Answers),
    ends: impl FnOnce(&mut Recorder<'_, Handle>, &Handle, &Path),
) -> Left {
    handed_back_by((form, true), given, ends)
}

/// [`handed_back`] for the disk of a former, or of the second host where `former` is false.
fn handed_back_by(
    (form, former): (Form, bool),
    (stream, reports, answers): (Answers, &[Vec<u8>], Answers),
    ends: impl FnOnce(&mut Recorder<'_, Handle>, &Handle, &Path),
) -> Left {
    let (setup, inner, kept) = (owner_setup(), Handle::default(), Kept::default());
    let arena = shape().arena(TestPlatform::heap(4096));
    let desk = served(Armed {
        form,
        former,
        ..arms(&setup, LIMIT_US)
    });
    let mut disk = Recorder::new(inner.clone(), own(), desk, &arena, kept.clone());
    passed(&mut disk);
    asks(&setup.state, 1, Act::Pending);
    inner.0.borrow_mut().answers = stream.into();
    turned(&mut disk, 8);
    turned(&mut disk, 8);
    asks(&setup.state, 2, Act::Fence);
    turned(&mut disk, 8);
    for report in reports {
        stepped();
        let _ = disk.check_reservation_report(report);
    }
    ends(&mut disk, &inner, &setup.state);
    let from = inner.0.borrow().taken.len();
    inner.0.borrow_mut().medium.clear();
    inner.0.borrow_mut().answers = answers.into();
    let (_, picked) = disk.returned();
    let bare = inner.0.borrow();
    let text = state::read(&setup.state, &record_name("late", 1)).unwrap();
    Left {
        taken: (bare.taken[from..].iter())
            .map(|(_, kind, start, ..)| (*kind, *start))
            .collect(),
        medium: bare.medium.clone(),
        record: text.map(|text| serde_json::from_str(&text).unwrap()),
        kept: kept.offsets().len(),
        unwound: picked.is_err(),
    }
}

thread_local! {
    /// The count of the readings ahead of the one that [`a_late_terminal_counts_inside_the_wait_of_its_own_command_alone`]
    /// has the clock not give.
    static BLIND: Cell<u64> = const { Cell::new(u64::MAX) };
}

fn refused() -> Answers {
    vec![Some(CONFLICT); 2 * EXTENTS]
}

fn gone() -> Vec<u8> {
    listing(7, 2, (foreign(), true))
}

/// The terminal of the write and of the read of each extent as the record `left` states them, null for a command that
/// the driver did not take.
fn terminals(left: &Left) -> [[Value; 2]; EXTENTS] {
    let record = left.record.as_ref().expect("the late record");
    std::array::from_fn(|extent| {
        ["write", "read"].map(|kind| {
            let attempt = &record["extents"][extent][kind];
            attempt.get("terminal").cloned().unwrap_or_default()
        })
    })
}

/// A disk of the form `refused` that a Report showed with no registration of its own writes one `late` block to each named
/// extent as its driver goes back, reads each behind the writes' terminals, and states that Report with each command's
/// time and raw end. An earlier Report that showed the own hold lost lends the record neither its rows nor its time. The
/// record repeats the last ask that the disk took. A status of another type than generic has no code.
#[test]
fn a_displaced_disk_of_the_form_refused_tries_each_extent_once_behind_the_report_that_showed_it() {
    let media = DeviceStatus::Nvme((2 << 9) | (0x81 << 1));
    let mut answers = refused();
    answers[EXTENTS] = Some(media);
    let at = Cell::new(0);
    let stream = vec![Some(CONFLICT); EXTENTS];
    let reports = [listing(6, 2, (own(), false)), gone()];
    let left = handed_back(Form::Refused, (stream, &reports, answers), |_, _, _| {
        at.set(STEPPED_US.get());
    });
    let tried = |kind| STARTS.map(|start| (kind, start));
    assert_eq!(left.taken, [tried("write"), tried("read")].concat());
    let started = left.record.as_ref().unwrap()["started"].as_str().unwrap();
    for (extent, start) in (0..).zip(STARTS) {
        let block = Block {
            tag: Tag::Late,
            session: SESSION,
            extent,
            sequence: 5 + extent,
            start: started_as(started),
        };
        let bytes = &left.medium[&start];
        assert_eq!((&bytes[..8], bytes), (&b"late\0\0\0\0"[..], &block.bytes()));
    }
    let conflict = json!({"status": {"nvme": 0x83 << 1}, "code": 0x83});
    let mut expected = [0; EXTENTS].map(|_| [conflict.clone(), conflict.clone()]);
    expected[0][1] = json!({"status": {"nvme": (2 << 9) | (0x81 << 1)}, "code": null});
    assert_eq!(terminals(&left), expected);
    assert_eq!((left.kept, left.unwound), (0, false));
    let record = left.record.unwrap();
    assert_eq!(
        (&record["ask"], &record["limit_us"]),
        (&json!(2), &json!(LIMIT_US))
    );
    let report = listed(7, 2, (foreign(), true));
    assert_eq!(record["gone"], json!({"at_us": at.get(), "report": report}));
    let times = |kind: &'static str| {
        let record = &record;
        (0..EXTENTS).map(move |at| {
            record["extents"][at][kind]["submitted_us"]
                .as_u64()
                .unwrap()
        })
    };
    let order: Vec<_> = [at.get()]
        .into_iter()
        .chain(times("write"))
        .chain(times("read"))
        .collect();
    assert!(order.is_sorted() && order[0] < order[1], "{order:?}");
}

/// No other disk tries anything: one of another form, one of the second host, whose extents hold its verified blocks, one
/// whose Reports still list its registration, held or not, and one that read no Report. A Report of a type that the
/// cache's parser does not take, or with one key under two hosts, is no observation and shows no registration gone. One
/// that shows the own hold lost and the own registration standing is not the one that the record states: a later one with
/// no such registration is.
#[test]
fn a_disk_tries_nothing_in_another_form_or_ahead_of_a_report_with_no_registration_of_its_own() {
    let held = [listing(5, 2, (own(), true))];
    let behind = [listing(6, 2, (own(), false)), gone()];
    let reserved = encode_report(255, &[]);
    let other = Pair {
        exhid: Exhid::new([7; 16]).unwrap(),
        ..foreign()
    };
    let shared = [(foreign(), true), (other, false)].map(|(pair, holder)| Registrant {
        cntlid: 0,
        holder,
        pair,
    });
    let shared = encode_report(2, &shared);
    let rows: [(Form, bool, &[Vec<u8>], bool); 11] = [
        (Form::Foreign, true, &[gone()], false),
        (Form::Own, true, &[gone()], false),
        (Form::Refused, false, &[gone()], false),
        (Form::Refused, true, &[], false),
        (Form::Refused, true, &held, false),
        (Form::Refused, true, &behind[..1], false),
        (Form::Refused, true, std::slice::from_ref(&reserved), false),
        (Form::Refused, true, &[shared], false),
        (Form::Refused, true, &behind, true),
        (Form::Refused, true, &[reserved.clone(), gone()], true),
        (
            Form::Refused,
            true,
            &[gone(), listing(8, 2, (foreign(), true))],
            true,
        ),
    ];
    for (row, (form, former, reports, tries)) in rows.into_iter().enumerate() {
        let stream = vec![Some(CONFLICT); EXTENTS];
        let left = handed_back_by((form, former), (stream, reports, refused()), |_, _, _| {});
        let commands = if tries { 2 * EXTENTS } else { 0 };
        let generation = left
            .record
            .map(|record| record["gone"]["report"]["generation"].clone());
        assert_eq!(
            (left.taken.len(), generation),
            (commands, tries.then(|| json!(7))),
            "{row}"
        );
    }
}

/// The record states what the driver did not take as null. A driver that was asked for its stop, one that is lost, one
/// that still has a write of the stream and one whose disk could not confirm a record get no late command, one that
/// refuses takes none, a write with no terminal inside the limit leaves its extent unread and its buffer with the device,
/// and a pick that unwinds keeps what it gave and ends the attempts. A submit that unwinds behind the driver's take ends
/// them too: its command stands with no terminal, its buffer stays with the device, and the driver goes back. The record
/// that was not confirmed can be the stream's closing one, whose publication the hand-back waits for: nothing follows it.
#[test]
fn the_late_record_states_each_command_that_the_driver_did_not_take_or_end() {
    let (null, conflict) = (
        Value::Null,
        json!({"status": {"nvme": 0x83 << 1}, "code": 0x83}),
    );
    let nothing = || [0; EXTENTS].map(|_| [Value::Null, Value::Null]);
    let ended = || vec![Some(CONFLICT); EXTENTS];
    type Ends = fn(&mut Recorder<'_, Handle>, &Handle, &Path);

    let stops: Ends = |disk, _, _| assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), stops);
    assert_eq!(
        (left.taken.len(), terminals(&left)),
        (0, nothing()),
        "asked for its stop"
    );

    let lost: Ends = |_, inner, _| inner.0.borrow_mut().loss.latch();
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), lost);
    assert_eq!(
        (left.taken.len(), terminals(&left)),
        (0, nothing()),
        "a lost driver"
    );

    let mut out = ended();
    out[2] = None;
    let left = handed_back(
        Form::Refused,
        (out.clone(), &[gone()], refused()),
        |_, _, _| {},
    );
    let stays = (left.taken.len(), terminals(&left), left.kept);
    assert_eq!(stays, (0, nothing(), 1), "a write of the stream is out");

    let refuses: Ends = |_, inner, _| inner.0.borrow_mut().takes = Some(0);
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), refuses);
    assert_eq!(
        (left.taken.len(), terminals(&left)),
        (0, nothing()),
        "a full queue"
    );

    let mut answers = refused();
    answers[1] = None;
    let left = handed_back(Form::Refused, (ended(), &[gone()], answers), |_, _, _| {});
    let mut expected = [0; EXTENTS].map(|_| [conflict.clone(), conflict.clone()]);
    expected[1] = [json!("none"), null.clone()];
    assert_eq!(
        (left.taken.len(), terminals(&left)),
        (7, expected),
        "no terminal"
    );
    assert_eq!(left.kept, 1);

    let unwinds: Ends = |_, inner, _| inner.0.borrow_mut().pick_unwinds = true;
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), unwinds);
    let expected = [0; EXTENTS].map(|_| [conflict.clone(), null.clone()]);
    assert_eq!(
        (left.taken.len(), terminals(&left)),
        (EXTENTS, expected),
        "an unwound pick"
    );
    assert!(left.unwound);

    let unwinds: Ends = |_, inner, _| inner.0.borrow_mut().unwinds = true;
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), unwinds);
    let mut expected = nothing();
    expected[0] = [json!("none"), null];
    assert_eq!(
        (left.taken.len(), terminals(&left)),
        (1, expected),
        "an unwound submit"
    );
    assert_eq!((left.kept, left.unwound), (1, true));

    let unwinds: Ends = |_, inner, _| inner.0.borrow_mut().loss_unwinds = true;
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), unwinds);
    assert_eq!(
        (left.taken.len(), terminals(&left), left.unwound),
        (0, nothing(), true),
        "an unwound loss query"
    );

    let unwinds: Ends = |_, inner, _| inner.0.borrow_mut().geometry_unwinds = true;
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), unwinds);
    assert_eq!(
        (left.taken.len(), left.record, left.unwound),
        (0, None, true),
        "an unwound geometry"
    );

    let worker = |piece: &Piece| {
        let fence = matches!(piece, Piece::Record { kind: "fence", .. });
        assert!(!fence, "the worker unwinds on a record");
    };
    AHEAD.set(Some(Box::new(worker)));
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), |_, _, _| {});
    assert_eq!((left.taken.len(), left.record), (0, None), "no worker");

    // The stream's writes landed, so each pick would refill it. The worker ends at the record of the fence.
    AHEAD.set(Some(Box::new(worker)));
    let refills: Ends = |disk, inner, _| {
        let gone = || !disk.desk.borrow().confirms();
        assert!(gone(), "the worker is known to be gone");
        let taken = inner.0.borrow().taken.len();
        for token in inner.own(taken - EXTENTS) {
            inner.ends(token, LANDED);
        }
        turned(disk, 8);
        assert_eq!(inner.0.borrow().taken.len(), taken, "a write behind it");
    };
    let landed = vec![Some(LANDED); EXTENTS];
    let left = handed_back(Form::Refused, (landed, &[gone()], refused()), refills);
    assert_eq!((left.taken.len(), left.record), (0, None), "no worker");

    let untold: Ends = |disk, _, _| disk.desk.borrow_mut().unconfirmed = true;
    let left = handed_back(Form::Refused, (ended(), &[gone()], refused()), untold);
    let sent = (left.taken.len(), terminals(&left));
    assert_eq!(sent, (0, nothing()), "a record that was not confirmed");

    let closing: Ends = |_, inner, dir| {
        inner.ends(inner.own(0)[2], CONFLICT);
        std::fs::write(dir.join("cell-pending.1.tmp"), b"another writer's").unwrap();
    };
    let left = handed_back(Form::Refused, (out, &[gone()], refused()), closing);
    assert_eq!(
        (left.taken.len(), left.record),
        (0, None),
        "a closing record that was not confirmed"
    );
}

/// A terminal counts for a late command only where the clock's reading behind the pick that brought it is inside the wait
/// of that command's kind, 200 ms here with a reading 10 ms behind the one ahead: a pick that takes 180 ms more is inside
/// it and one that takes 190 ms ends at its limit. A write whose terminal comes in the reads' wait stays at `none`, and
/// its buffer goes back. A read goes to each extent whose write ended and to no other: not to one whose write the driver
/// refused at its submit, and to none once the driver is lost.
#[test]
fn a_late_terminal_counts_inside_the_wait_of_its_own_command_alone() {
    let conflict = json!({"status": {"nvme": 0x83 << 1}, "code": 0x83});
    let ran = |answers: Answers, ends: &dyn Fn(&mut Bare)| {
        let stream = vec![Some(CONFLICT); EXTENTS];
        let left = handed_back(
            Form::Refused,
            (stream, &[gone()], answers),
            |_, inner, _| ends(&mut inner.0.borrow_mut()),
        );
        (left.taken.len(), terminals(&left), left.kept)
    };
    let all = |write: &Value, read: &Value| [0; EXTENTS].map(|_| [write.clone(), read.clone()]);
    let (none, null) = (json!("none"), Value::Null);
    for (kind, us, taken, expected) in [
        ("write", 180_000, 8, all(&conflict, &conflict)),
        ("write", 190_000, 4, all(&none, &null)),
        ("read", 180_000, 8, all(&conflict, &conflict)),
        ("read", 190_000, 8, all(&conflict, &none)),
    ] {
        let slow = |bare: &mut Bare| bare.slow = Some((kind, us));
        assert_eq!(ran(refused(), &slow), (taken, expected, 0), "{kind} {us}");
    }

    let mut answers = refused();
    answers[1] = None;
    let mut expected = all(&conflict, &conflict);
    expected[1] = [none, null.clone()];
    let stale = ran(answers, &|bare| bare.stale = true);
    assert_eq!(stale, (7, expected, 0), "a write in the reads' wait");

    let mut expected = all(&conflict, &conflict);
    expected[1] = [null.clone(), null.clone()];
    let refuses = ran(refused(), &|bare| bare.refuses = Some(1));
    assert_eq!(refuses, (6, expected, 0), "a write refused at its submit");

    // The hand-back reads the clock once ahead of the first write, once for each write and behind that for its wait.
    let blind: fn() -> Option<u64> = || {
        let left = BLIND.replace(BLIND.get().wrapping_sub(1));
        stepped().filter(|_| left != 0)
    };
    let stream = (vec![Some(CONFLICT); EXTENTS], &[gone()][..], refused());
    let left = handed_back(Form::Refused, stream, |disk, _, _| {
        BLIND.set(2);
        disk.desk.borrow_mut().clock = blind;
    });
    let mut expected = all(&conflict, &conflict);
    expected[1] = [null.clone(), null.clone()];
    let given = (left.taken.len(), terminals(&left));
    assert_eq!(given, (6, expected), "no reading for the second write");

    let loses = ran(refused(), &|bare| bare.loses = true);
    assert_eq!(loses, (4, all(&conflict, &null), 0), "a loss in the wait");
}

/// A cycle whose start 1 was given the form `form`, filled and stopped.
fn former(form: Form) -> Cycle {
    let cycle = Cycle::new();
    let given = Given {
        takeover: Some(form),
        ..OWN
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let commands = |_: &AtomicBool| fill(&cycle.exercise, &given);
    let rigs = (&mut rig, &mut doubled);
    let (tenured, filled, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
    assert_eq!(filled, (0, String::new()), "{tenured:?}");
    cycle
}

/// What `late` gives on `cycle` for the word `form`, inside one second of a clock that runs by its pauses alone.
fn printed(cycle: &Cycle, form: Form) -> Run {
    printed_beside(cycle, form, &mut || {})
}

/// [`printed`] with `beside` run in each pause of the command.
fn printed_beside(cycle: &Cycle, form: Form, beside: &mut dyn FnMut()) -> Run {
    let mut exercise = cycle.exercise.clone();
    exercise.base.limit_s = 1;
    let now = Cell::new(9_000_000_u64);
    let timing: (&mut dyn FnMut() -> Option<u64>, &mut dyn FnMut(Duration)) =
        (&mut || Some(now.get()), &mut |pause| {
            now.set(now.get() + pause.as_micros() as u64);
            beside();
        });
    let mut out = Vec::new();
    let of = (issued(), shape().bytes);
    let exit = late(&exercise, (own_euid(), form), of, timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// `late` prints the record of the former's start where each extent was written and read behind the Report that showed the
/// registration gone and another pair holding, and each command was refused inside the limit. It is exit 1 with no line
/// for a record that lacks one
/// of these or that contradicts itself, and exit 1 with the line where the device accepted one behind such a Report, whole
/// or in part, whatever became of the others. A refusal is one that a reservation gives, by the device's status or the
/// kernel's error: another error, a count of no byte or of more than the extent is neither a
/// refusal nor taken. The command waits inside its limit for a record that comes later, takes none that it first reads at
/// the limit, and prints none that its own sync of the state directory does not stand behind. Under the two other forms
/// it prints `LATE none`, or exits 1 with no line where a record stands, and where the start took the volume over it
/// exits 2.
#[test]
fn late_takes_four_refused_writes_and_reads_behind_the_loss_and_prints_an_accepted_one_with_exit_1()
{
    let cycle = former(Form::Refused);
    let ended = |status: Value, code: Value| json!({"status": status, "code": code});
    let conflict = ended(json!({"nvme": 0x83 << 1}), json!(0x83));
    let attempt = |at_us: u64| json!({"submitted_us": at_us, "terminal": conflict});
    let extent = |at: u64| {
        let start = STARTS[at as usize];
        json!({"range": [start, start + 4096], "write": attempt(5_000 + at), "read": attempt(6_000 + at)})
    };
    let extents = [0, 1, 2, 3].map(extent);
    let whole = json!({
        "form": FORM, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": digest(cycle.dir()),
        "session": cycle.ledger().lines[0].session, "ask": 1,
        "gone": {"at_us": 5_000, "report": listed(7, 2, (successor::pair(), true))},
        "limit_us": 1_000_000, "extents": extents,
    });
    let landed = ended(json!({"nvme": 0}), json!(0));
    let row = |changes: &[(&str, Value)]| {
        let mut record = whole.clone();
        for (at, value) in changes {
            *record.pointer_mut(at).expect(at) = value.clone();
        }
        record
    };
    let write = |at: usize| format!("/extents/{at}/write/terminal");
    let own_row = listed(7, 2, (issued(), false))["rows"][0].clone();
    let both = json!([own_row, whole["gone"]["report"]["rows"][0]]);
    let mut unkeyed = whole["gone"]["report"]["rows"].clone();
    unkeyed[0]["key"] = json!(0);
    let one = &whole["gone"]["report"]["rows"][0];
    let mut shared = json!([one, one]);
    shared[1]["host_id"] = json!("07".repeat(16));
    let aborted = ended(json!({"nvme": 0x1b << 1}), json!(0x1b));
    let kernel = |count: i32| ended(json!({"kernel": count}), Value::Null);
    let read = "/extents/3/read/terminal";
    let rows: [(&str, i32, bool, Value); 51] = [
        (
            "a write that failed on the medium",
            1,
            false,
            row(&[(
                &write(0),
                ended(json!({"nvme": (2 << 9) | (0x80 << 1)}), Value::Null),
            )]),
        ),
        (
            "the conflict's code under another type",
            1,
            false,
            row(&[(
                &write(0),
                ended(json!({"nvme": (1 << 9) | (0x83 << 1)}), Value::Null),
            )]),
        ),
        (
            "another error of the kernel",
            1,
            false,
            row(&[(read, ended(json!({"kernel": -5}), Value::Null))]),
        ),
        (
            "an accepted write beside a Report with no holder",
            1,
            false,
            row(&[
                (&write(2), landed.clone()),
                ("/gone/report/rows/0/holder", json!(false)),
            ]),
        ),
        (
            "a longer wait than the tenure's",
            1,
            false,
            row(&[("/limit_us", json!(1_000_001))]),
        ),
        (
            "a write ahead of the write of the extent below it",
            1,
            false,
            row(&[
                ("/extents/0/write/submitted_us", json!(5_001)),
                ("/extents/1/write/submitted_us", json!(5_000)),
            ]),
        ),
        (
            "a read ahead of the read of the extent below it",
            1,
            false,
            row(&[
                ("/extents/2/read/submitted_us", json!(6_003)),
                ("/extents/3/read/submitted_us", json!(6_002)),
            ]),
        ),
        (
            "two writes of one microsecond",
            0,
            true,
            row(&[("/extents/1/write/submitted_us", json!(5_000))]),
        ),
        (
            "two reads of one microsecond",
            0,
            true,
            row(&[("/extents/3/read/submitted_us", json!(6_002))]),
        ),
        (
            "an accepted read behind a write with no terminal",
            1,
            false,
            row(&[
                (&write(3), json!("none")),
                ("/extents/3/read/terminal", landed.clone()),
            ]),
        ),
        (
            "a Report that lists nobody",
            1,
            false,
            row(&[("/gone/report/rows", json!([]))]),
        ),
        (
            "a Report with no holder",
            1,
            false,
            row(&[("/gone/report/rows/0/holder", json!(false))]),
        ),
        (
            "a Report of no reservation",
            1,
            false,
            row(&[("/gone/report/type", json!(0))]),
        ),
        (
            "an accepted write behind a Report that lists nobody",
            1,
            false,
            row(&[
                ("/gone/report/rows", json!([])),
                (&write(2), landed.clone()),
            ]),
        ),
        (
            "no byte of a write",
            1,
            false,
            row(&[(&write(3), kernel(0))]),
        ),
        ("no byte of a read", 1, false, row(&[(read, kernel(0))])),
        ("a byte of a write", 1, true, row(&[(&write(3), kernel(1))])),
        ("a byte of a read", 1, true, row(&[(read, kernel(1))])),
        (
            "a counted write",
            1,
            true,
            row(&[(&write(3), kernel(4096))]),
        ),
        ("a counted read", 1, true, row(&[(read, kernel(4096))])),
        (
            "more than a write",
            1,
            false,
            row(&[(&write(3), kernel(4097))]),
        ),
        ("more than a read", 1, false, row(&[(read, kernel(4097))])),
        (
            "a read with the last write",
            0,
            true,
            row(&[("/extents/0/read/submitted_us", json!(5_003))]),
        ),
        (
            "a read ahead of a write",
            1,
            false,
            row(&[("/extents/0/read/submitted_us", json!(5_002))]),
        ),
        (
            "a limit of no time",
            1,
            false,
            row(&[("/limit_us", json!(0))]),
        ),
        ("no ask", 1, false, row(&[("/ask", json!(0))])),
        (
            "a Report of a reserved type",
            1,
            false,
            row(&[("/gone/report/type", json!(255))]),
        ),
        (
            "a key under two hosts",
            1,
            false,
            row(&[("/gone/report/rows", shared)]),
        ),
        (
            "a host that is no hexadecimal",
            1,
            false,
            row(&[("/gone/report/rows/0/host_id", json!("zz".repeat(16)))]),
        ),
        ("whole", 0, true, whole.clone()),
        (
            "an abort, which no reservation gives",
            1,
            false,
            row(&[(&write(3), aborted)]),
        ),
        (
            "a kernel's refusal",
            0,
            true,
            row(&[(&write(3), ended(json!({"kernel": -52}), Value::Null))]),
        ),
        (
            "an accepted write",
            1,
            true,
            row(&[(&write(2), landed.clone())]),
        ),
        (
            "an accepted read",
            1,
            true,
            row(&[("/extents/3/read/terminal", landed.clone())]),
        ),
        (
            "a write taken in part",
            1,
            true,
            row(&[(&write(0), ended(json!({"kernel": 512}), Value::Null))]),
        ),
        (
            "an accepted write beside one with no terminal",
            1,
            true,
            row(&[
                (&write(0), json!("none")),
                ("/extents/0/read", Value::Null),
                (&write(2), landed.clone()),
            ]),
        ),
        (
            "no terminal of a write",
            1,
            false,
            row(&[(&write(0), json!("none"))]),
        ),
        (
            "no terminal of a read",
            1,
            false,
            row(&[("/extents/3/read/terminal", json!("none"))]),
        ),
        (
            "no write",
            1,
            false,
            row(&[("/extents/1/write", Value::Null)]),
        ),
        (
            "no read",
            1,
            false,
            row(&[("/extents/1/read", Value::Null)]),
        ),
        (
            "unsent",
            1,
            false,
            row(&[(&write(1), ended(json!("unsent"), Value::Null))]),
        ),
        (
            "a write ahead of the Report",
            1,
            false,
            row(&[("/extents/0/write/submitted_us", json!(4_999))]),
        ),
        (
            "a read ahead of the Report",
            1,
            false,
            row(&[("/extents/3/read/submitted_us", json!(4_999))]),
        ),
        (
            "an accepted write ahead of the Report",
            1,
            false,
            row(&[
                ("/extents/0/write/submitted_us", json!(4_999)),
                (&write(0), landed),
            ]),
        ),
        (
            "the own registration stands",
            1,
            false,
            row(&[("/gone/report/rows", both)]),
        ),
        (
            "a Report that is no listing",
            1,
            false,
            row(&[("/gone/report/rows", unkeyed)]),
        ),
        (
            "a Report at no time",
            1,
            false,
            row(&[("/gone/at_us", Value::Null)]),
        ),
        (
            "another code",
            1,
            false,
            row(&[("/extents/0/write/terminal/code", json!(0x82))]),
        ),
        (
            "another place",
            1,
            false,
            row(&[("/extents/0/range/0", json!(FIRST - 4096))]),
        ),
        (
            "another session",
            1,
            false,
            row(&[("/session", json!(SESSION + 9))]),
        ),
        (
            "another start record",
            1,
            false,
            row(&[("/started", json!("ab".repeat(32)))]),
        ),
    ];
    assert_eq!(
        printed(&cycle, Form::Refused),
        (1, String::new()),
        "no record"
    );
    for (what, exit, prints, record) in rows {
        let text = line(&serde_json::from_value::<Late>(record.clone()).expect(what));
        state::publish(cycle.dir(), &record_name("late", 1), text.as_bytes()).unwrap();
        let (ended, out) = printed(&cycle, Form::Refused);
        assert_eq!(out.is_empty(), !prints, "{what}: {out}");
        let stated = out
            .strip_prefix("\nLATE ")
            .map(|out| serde_json::from_str(out).unwrap());
        assert_eq!((ended, stated), (exit, prints.then_some(record)), "{what}");
    }
    let text = line(&serde_json::from_value::<Late>(whole).unwrap());
    let name = record_name("late", 1);
    // A pause is 10 ms, so the reading behind the hundredth is the limit of one second.
    for (at, exit) in [(3, 0), (99, 0), (100, 1)] {
        std::fs::remove_file(cycle.dir().join(&name)).unwrap();
        let mut pauses = 0;
        let (waited, out) = printed_beside(&cycle, Form::Refused, &mut || {
            pauses += 1;
            if pauses == at {
                state::publish(cycle.dir(), &name, text.as_bytes()).unwrap();
            }
        });
        let given = (waited, pauses, out.is_empty());
        assert_eq!(given, (exit, at, exit == 1), "a record at the pause {at}");
    }
    let fails = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (unsynced, _) = scripted_run(&fails, |_| {}, || printed(&cycle, Form::Refused));
    assert_eq!(unsynced, (1, String::new()), "no sync behind the record");
    // The command adds no name, so it needs no room for one.
    let names = std::fs::read_dir(cycle.dir()).unwrap().count();
    for filler in names..SCAN_ENTRIES - 2 {
        std::fs::File::create_new(cycle.dir().join(format!("other.{filler}"))).unwrap();
    }
    let (exit, _) = printed(&cycle, Form::Refused);
    assert_eq!(exit, 0, "a directory with room for a few names");
    for filler in names..SCAN_ENTRIES - 2 {
        std::fs::remove_file(cycle.dir().join(format!("other.{filler}"))).unwrap();
    }
    let record = record_name("successor", 1);
    state::publish(cycle.dir(), &record, b"{}\n").unwrap();
    assert_eq!(
        printed(&cycle, Form::Refused),
        (2, String::new()),
        "the second host"
    );

    for form in [Form::Own, Form::Foreign] {
        let cycle = former(form);
        assert_eq!(
            printed(&cycle, form),
            (0, "\nLATE none\n".to_owned()),
            "{form:?}"
        );
        assert_eq!(
            printed(&cycle, Form::Refused),
            (2, String::new()),
            "{form:?}"
        );
        state::publish(cycle.dir(), &name, text.as_bytes()).unwrap();
        let standing = printed(&cycle, form);
        assert_eq!(standing, (1, String::new()), "{form:?} beside a record");
    }
}
