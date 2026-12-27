use std::cell::Cell;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::record_name;
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::state;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, fill, tagged, tenure_over, untouched};
use super::super::instants::{Flight, Journal, Record, line, recorded};
use super::super::owner_tests::{Doubled, shape};
use super::commands::pending;
use super::disk_tests::{OWN, roomy};
use super::form::Form;
use super::records::{ASK, Ask, Pending};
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
/// it answers a standing ask for the owner's record with the next of `answers`, and one for the stream with a
/// record of the disk's where `streams`. It returns the exit, the output and how many answers stood when the ask for
/// the stream first did. The clock runs by the pauses alone.
fn answering(cycle: &Cycle, answers: &[Record], streams: bool) -> (i32, String, Option<usize>) {
    let (dir, base) = (cycle.dir(), cycle.base());
    let (now, given, stream) = (Cell::new(1), Cell::new(0), Cell::new(None));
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
        if let Some(ask) = ask.filter(|_| stream.get().is_none()) {
            stream.set(Some(given.get()));
            let record = Pending {
                of: ask.of,
                extents: vec![[0, 4096]],
                first: 1,
                ended: None,
            };
            if streams {
                let name = record_name("pending", 1);
                state::publish(dir, &name, line(&record).as_bytes()).unwrap();
            }
        }
    };
    let mut exercise = cycle.exercise.clone();
    exercise.base.limit_s = 1;
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut || Some(now.get()), &mut pause);
    let exit = pending(&exercise, (own_euid(), Form::Own), timing, &mut out);
    (exit, String::from_utf8(out).unwrap(), stream.get())
}

#[test]
fn pending_asks_for_the_stream_only_behind_an_answer_that_shows_the_journal_idle() {
    let (cycle, mut idle) = filled();
    let head = idle.journal.head;
    idle.journal = Journal {
        certified: head,
        persisted: head,
        head,
    };
    assert!(idle.acked > 0 && idle.owed == idle.acked && idle.in_flight.is_none());
    let mut busy = [idle.clone(), idle.clone(), idle.clone(), idle.clone()];
    busy[0].journal.head += 1;
    busy[1].journal.certified -= 1;
    busy[2].owed -= 1;
    busy[3].in_flight = Some(Flight {
        op: "fill".to_owned(),
        key: 0,
        version: 9,
    });
    let answers = [&busy[..], &[idle.clone()]].concat();
    let (exit, out, stream) = answering(&cycle, &answers, true);
    assert_eq!((exit, stream), (0, Some(5)), "{out}");
    let line = tagged(&out, "PENDING").expect("the line");
    let record = recorded::<Pending>(cycle.dir(), "pending", 1, cycle.base());
    assert_eq!(serde_json::from_value(line).ok(), record.unwrap());
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut || Some(1), &mut |_| panic!("no wait"));
    let another = (own_euid(), Form::Foreign);
    assert_eq!(
        pending(&cycle.exercise, another, timing, &mut out),
        2,
        "another form's word"
    );
    // Each state missing at the limit is exit 1 with no line, and the first of them asks the disk for nothing.
    let (cycle, _) = filled();
    let never = vec![busy[1].clone(); 100];
    assert_eq!(answering(&cycle, &never, true), (1, String::new(), None));
    let (exit, out, stream) = answering(&cycle, &[idle], false);
    assert_eq!((exit, out.as_str(), stream), (1, "", Some(1)));
}
