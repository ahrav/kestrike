use std::cell::Cell;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::super::super::cell::commands::{own_euid, refusal};
use super::super::super::cell::exercise::{open_record, record_name, start_record, tenure_record};
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::state;
use super::super::commands::demanded;
use super::super::commands_tests::FIRST_BOOT;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, fill, tagged, tenure_over, untouched};
use super::super::instants::{Flight, Given, Journal, Record, line, recorded};
use super::super::owner_tests::{Doubled, shape};
use super::commands::{issuing, pending};
use super::disk_tests::{OWN, roomy};
use super::form::{Form, lodged};
use super::records::{ASK, Ask, Ended, Pending};
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::storage::owner_fixture::TestPlatform;

/// The state directory of a cycle whose first tenure filled the pattern and stopped clean, with the last answer its
/// owner gave.
fn filled() -> (Cycle, Record) {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let commands = |_: &AtomicBool| fill(&cycle.exercise, &OWN);
    let rigs = (&mut rig, &mut doubled);
    let (tenured, filled, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(filled, (0, String::new()), "{tenured:?}");
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let answer = Record::read(cycle.dir(), cycle.base(), 1).unwrap();
    let answer = answer.expect("the answer to the fill's last ask");
    (cycle, answer)
}

/// `answering` runs `pending` over the state directory of `cycle` with this case in the owner's place. In each pause
/// it answers a standing ask for the owner's record with the next of `answers`, and one for the stream with the record
/// that `streams` makes of the one a running stream states, where it makes one. It returns the exit, the output and
/// how many answers stood when the ask for the stream first did. The clock runs by the pauses alone.
fn answering(
    cycle: &Cycle,
    answers: &[Record],
    streams: impl Fn(Pending) -> Option<Pending>,
) -> (i32, String, Option<usize>) {
    let (dir, base) = (cycle.dir(), cycle.base());
    let (now, given, stream) = (Cell::new(1), Cell::new(0), Cell::new(None));
    let stood = recorded::<Ask>(dir, ASK, 1, base)
        .unwrap()
        .map(|ask| ask.of.ask);
    let last = answers[0].ask;
    let mut pause = |pause: Duration| {
        now.set(now.get() + pause.as_micros() as u64);
        let asked = state::read(dir, &record_name("ask", 1)).unwrap().unwrap();
        let asked: serde_json::Value = serde_json::from_str(&asked).unwrap();
        let number = asked["ask"].as_u64();
        let answered = Record::read(dir, base, 1)
            .unwrap()
            .and_then(|record| record.ask);
        if number > answered.or(last)
            && let Some(answer) = answers.get(given.get())
        {
            let mut answer = answer.clone();
            answer.ask = number;
            state::publish(dir, &record_name("instant", 1), line(&answer).as_bytes()).unwrap();
            given.set(given.get() + 1);
        }
        let ask = recorded::<Ask>(dir, ASK, 1, base).unwrap();
        let fresh = ask.filter(|ask| stream.get().is_none() && Some(ask.of.ask) != stood);
        if let Some(ask) = fresh {
            stream.set(Some(given.get()));
            let running = Pending {
                of: ask.of,
                extents: RANGES.to_vec(),
                first: 1,
                together: true,
                ended: None,
                store_files: None,
                ledger: None,
            };
            if let Some(record) = streams(running) {
                let name = record_name("pending", 1);
                state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            }
        }
    };
    let mut exercise = cycle.exercise.clone();
    exercise.base.limit_s = 1;
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut || Some(now.get()), &mut pause);
    let exit = pending(
        &exercise,
        (own_euid(), Form::Own),
        shape().bytes,
        timing,
        &mut out,
    );
    (exit, String::from_utf8(out).unwrap(), stream.get())
}

/// The four named extents below the fixture's 64 MiB, by hand.
const RANGES: [[u64; 2]; 4] = [
    [67_092_480, 67_096_576],
    [67_096_576, 67_100_672],
    [67_100_672, 67_104_768],
    [67_104_768, 67_108_864],
];

/// The cycle of [`filled`] with the owner's answer that shows its journal idle.
fn idle() -> (Cycle, Record) {
    let (cycle, mut idle) = filled();
    let head = idle.journal.head;
    idle.journal = Journal {
        certified: head,
        persisted: head,
        head,
        end: Some(head),
    };
    assert!(idle.acked > 0 && idle.owed == idle.acked && idle.in_flight.is_none());
    (cycle, idle)
}

/// The journal is idle where its certified end, its persisted prefix and its end are one. A `quiet` that compared the
/// head in the end's place would pass the first answer, whose open block holds a record, and one that took a record
/// with no end for idle would pass the second, which is of the shape from before the member. One that held the
/// certified end alone to the journal's end would pass the fifth, whose last record is not persisted.
#[test]
fn pending_asks_for_the_stream_only_behind_an_answer_that_shows_the_journal_idle() {
    let (cycle, idle) = idle();
    let mut busy = vec![idle.clone(); 7];
    busy[0].journal.end = Some(idle.journal.head + 1);
    busy[1].journal.end = None;
    (busy[2].journal.head, busy[2].journal.end) =
        (idle.journal.head + 1, Some(idle.journal.head + 1));
    busy[3].journal.certified -= 1;
    busy[4].journal.persisted -= 1;
    busy[5].owed -= 1;
    busy[6].in_flight = Some(Flight {
        op: "fill".to_owned(),
        key: 0,
        version: 9,
    });
    let answers = [&busy[..], std::slice::from_ref(&idle)].concat();
    let (exit, out, stream) = answering(&cycle, &answers, Some);
    assert_eq!((exit, stream), (0, Some(8)), "{out}");
    let line = tagged(&out, "PENDING").expect("the line");
    let record = recorded::<Pending>(cycle.dir(), "pending", 1, cycle.base());
    assert_eq!(serde_json::from_value(line).ok(), record.unwrap());
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut || Some(1), &mut |_| panic!("no wait"));
    let another = (own_euid(), Form::Foreign);
    assert_eq!(
        pending(&cycle.exercise, another, shape().bytes, timing, &mut out),
        2,
        "another form's word"
    );
    // Each state missing at the limit is exit 1 with no line, and the first of them asks the disk for nothing.
    let (cycle, _) = filled();
    let never = vec![busy[3].clone(); 100];
    assert_eq!(answering(&cycle, &never, Some), (1, String::new(), None));
    let (exit, out, stream) = answering(&cycle, &[idle], |_| None);
    assert_eq!((exit, out.as_str(), stream), (1, "", Some(1)));
}

/// The command prints the record of a stream that runs for its own ask over the named extents, and ends with 1 and no
/// line at once behind another record of that ask: one that has ended, one of another session, one of other extents,
/// one with no first sequence number, one of another start record, one that states no four writes out together and one
/// that lists a store beside a word that takes no made mark. The number of an ask is above the last ask's and
/// the last answer's, so an answer that stands from before answers nothing, also where the ask it answered is lost, and
/// the last number is used once. A record that stands from before and is of another session, of another start record or
/// of other extents ends the command ahead of both asks and stays, since the next answer would take its name.
#[test]
fn pending_takes_the_answer_of_a_running_stream_to_its_own_ask_and_no_other() {
    let (cycle, idle) = idle();
    let (dir, base) = (cycle.dir(), cycle.base());
    let ended = Ended {
        submitted: 4,
        terminals: Vec::new(),
        outstanding: 4,
    };
    let others: [&dyn Fn(&mut Pending); 8] = [
        &|record| record.ended = Some(ended.clone()),
        &|record| record.of.session += 1,
        &|record| record.extents = vec![[0, 4096]],
        &|record| record.extents.truncate(3),
        &|record| record.first = 0,
        &|record| record.of.started = "0".repeat(64),
        &|record| record.together = false,
        &|record| record.store_files = Some(None),
    ];
    let mut answer = idle;
    let mut run = |streams: &dyn Fn(Pending) -> Option<Pending>| {
        let given = answering(&cycle, &[answer.clone()], streams);
        answer.ask = Record::read(dir, base, 1).unwrap().unwrap().ask;
        given
    };
    for (at, change) in others.into_iter().enumerate() {
        let changed = |mut record: Pending| {
            change(&mut record);
            Some(record)
        };
        let (exit, out, _) = run(&changed);
        assert_eq!((exit, out.as_str()), (1, ""), "record {at}");
        let stood = state::read(dir, "cell-pending.1").unwrap();
        if matches!(at, 1..=5) {
            let asks = || {
                ["cell-takeover-ask.1", "cell-ask.1"].map(|name| state::read(dir, name).unwrap())
            };
            let before = asks();
            let (exit, out, _) = run(&Some);
            assert_eq!((exit, out.as_str()), (1, ""), "behind record {at}");
            assert_eq!(asks(), before, "behind record {at}");
            assert_eq!(state::read(dir, "cell-pending.1").unwrap(), stood);
            std::fs::remove_file(dir.join("cell-pending.1")).unwrap();
        }
    }
    let number = || {
        recorded::<Ask>(dir, ASK, 1, base)
            .unwrap()
            .map(|ask| ask.of.ask)
    };
    assert_eq!((run(&Some).0, number()), (0, Some(9)));
    std::fs::remove_file(dir.join(record_name(ASK, 1))).unwrap();
    let (exit, out, _) = run(&|_| None);
    assert_eq!(
        (exit, out.as_str()),
        (1, ""),
        "the answer to the ask 9 stands"
    );
    assert_eq!(number(), Some(10));
    let mut standing = recorded::<Pending>(dir, "pending", 1, base)
        .unwrap()
        .unwrap();
    standing.of.ask = u64::MAX - 1;
    state::publish(dir, "cell-pending.1", line(&standing).as_bytes()).unwrap();
    assert_eq!((run(&Some).0, number()), (0, Some(u64::MAX)));
    // The refused command publishes no ask at all: the entry that stands is the file of the one before it.
    let before = std::fs::File::open(dir.join(record_name(ASK, 1))).unwrap();
    let (exit, out, _) = run(&Some);
    assert_eq!((exit, out.as_str(), number()), (1, "", Some(u64::MAX)));
    let after = std::fs::metadata(dir.join(record_name(ASK, 1))).unwrap();
    assert_eq!(after.ino(), before.metadata().unwrap().ino());
}

/// A command takes the form of the last start alone, also behind an earlier start of its own word whose open was
/// refused: it exits 2 ahead of both asks. A command that took the form of the cycle's first start would ask the last
/// one's disk under a word that its tenure was not given.
#[test]
fn pending_takes_the_word_of_the_accepted_start_behind_a_refused_one_of_another_form() {
    let cycle = Cycle::new();
    let (dir, base) = (cycle.dir(), cycle.base());
    let lays = |kind: &str, text: &str| {
        state::publish(dir, &record_name(kind, 1), text.as_bytes()).unwrap();
    };
    lays(
        "start",
        &start_record(base, 1, FIRST_BOOT, (1_000_000, None, None), true),
    );
    lodged(base, 1, Some(Form::Own)).unwrap();
    lays("tenure", &tenure_record(base, 1));
    lays("open", &open_record(base, 1, &refusal("arena")));
    let foreign = Given {
        takeover: Some(Form::Foreign),
        ..OWN
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let commands = |_: &AtomicBool| fill(&cycle.exercise, &foreign);
    let rigs = (&mut rig, &mut doubled);
    let (tenured, filled, _) = tenure_over(&cycle, rigs, (2, &foreign), untouched(), commands);
    assert_eq!(filled, (0, String::new()), "{tenured:?}");
    let stood = || ["ask", ASK].map(|kind| state::read(dir, &record_name(kind, 2)).unwrap());
    let before = stood();
    let run = |form| {
        let (now, mut out) = (Cell::new(1), Vec::new());
        let mut pause = |pause: Duration| now.set(now.get() + pause.as_micros() as u64);
        let timing: Timing<'_> = (&mut || Some(now.get()), &mut pause);
        let by = (own_euid(), form);
        let exit = pending(&cycle.exercise, by, shape().bytes, timing, &mut out);
        (exit, out.len())
    };
    assert_eq!(run(Form::Own), (2, 0));
    assert_eq!(stood(), before);
    // The accepted start's own word passes the form's check and asks, with no owner here to answer.
    assert_eq!(run(Form::Foreign), (1, 0));
    assert_ne!(stood(), before);
}

/// The record of a running stream can be visible behind a rename that no sync made durable. The command syncs the state
/// directory behind its read of the record: it prints the line where that sync is done, and ends with 1 and no line
/// where it fails. A command that took the visible record for the answer would print the line in the second run.
#[test]
fn pending_prints_no_line_ahead_of_its_own_sync_of_the_state_directory() {
    let (cycle, idle) = idle();
    let mut answer = idle;
    let mut run = |outcomes: &[(RecordStep, Scripted)]| {
        let given = [answer.clone()];
        let ran = || answering(&cycle, &given, Some);
        let ((exit, out, _), reached) = scripted_run(outcomes, |_| {}, ran);
        let last = Record::read(cycle.dir(), cycle.base(), 1).unwrap();
        answer.ask = last.unwrap().ask;
        let syncs = |(step, _): &&(RecordStep, _)| *step == RecordStep::DirectorySync;
        (exit, out, reached.iter().filter(syncs).count())
    };
    let (exit, out, syncs) = run(&[]);
    assert_eq!(exit, 0, "{out}");
    // The two asks, the two records that answer them, and the command's own.
    assert_eq!(syncs, 5);
    let mut outcomes = vec![(RecordStep::DirectorySync, Scripted::Pass); 4];
    outcomes.push((RecordStep::DirectorySync, Scripted::Errno(libc::EIO)));
    assert_eq!(run(&outcomes), (1, String::new(), 5));
}

/// A workload in the state directory is refused with 2 ahead of each ask, whatever its bytes: the disk's record takes
/// the name `cell-pending.<start>`, where this one stands, and would replace the file.
#[test]
fn pending_refuses_a_workload_that_lies_in_the_state_directory_ahead_of_its_asks() {
    let (cycle, idle) = idle();
    let mut inside = cycle.exercise.clone();
    inside.workload = cycle.dir().join("cell-pending.1");
    std::fs::copy(&cycle.exercise.workload, &inside.workload).unwrap();
    let stood = |kind: &str| state::read(cycle.dir(), &record_name(kind, 1)).unwrap();
    let before = ["ask", ASK, "pending"].map(stood);
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut || Some(1), &mut |_| panic!("no wait"));
    let exit = pending(
        &inside,
        (own_euid(), Form::Own),
        shape().bytes,
        timing,
        &mut out,
    );
    assert_eq!((exit, out.len()), (2, 0));
    assert_eq!(["ask", ASK, "pending"].map(stood), before);
    std::fs::remove_file(&inside.workload).unwrap();
    assert_eq!(
        answering(&cycle, &[idle], Some).0,
        0,
        "the same bytes outside"
    );
}

/// `late` judges the former by the first host's pair, and `successor` the fence by the pair of the host that the form's
/// successor runs on, with a held instant refused beside a made mark. Held as text: each needs a root caller on a cell.
#[test]
fn the_cell_s_commands_judge_by_the_pair_of_the_host_they_run_on() {
    let first = demanded();
    assert_eq!(issuing(Form::Own), first);
    for form in [Form::Foreign, Form::Refused] {
        assert_eq!(issuing(form), super::super::successor::pair());
    }
    assert_ne!(first, super::super::successor::pair());
    let source = include_str!("commands.rs");
    let body = |name: &str| {
        let opens = format!("\npub(crate) fn {name}(");
        let (_, body) = source.split_once(&opens).unwrap();
        body.split_once("\n}\n").unwrap().0
    };
    let held = [
        ("successor_command", "overtaking::unjoined(var, by.1)?;"),
        (
            "successor_command",
            "successor(exercise, by, issuing(by.1), timing, out)",
        ),
        (
            "late_command",
            "let of = (demanded(), exercise.base.bytes);",
        ),
        ("late_command", "late(exercise, by, of, timing, out)"),
    ];
    for (name, line) in held {
        assert_eq!(body(name).matches(line).count(), 1, "{name}: {line}");
    }
}
