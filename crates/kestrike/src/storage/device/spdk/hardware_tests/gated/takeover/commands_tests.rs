use std::cell::Cell;
use std::ffi::OsString;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::super::super::cell::binding::Host;
use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::record_name;
use super::super::super::cell::inputs::Base;
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::state;
use super::super::commands::{Records, crash_alone, ebs, owner_under, start_under};
use super::super::commands_tests::Lingering;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, fill, tagged, tenure_over, untouched};
use super::super::instants::{Flight, Given, Journal, Record, line, recorded};
use super::super::owner_tests::{Doubled, rig, shape};
use super::commands::pending;
use super::form::Form;
use super::records::{ASK, Ask, Pending};
use crate::bind::authority_tests::Placement;
use crate::storage::owner_fixture::TestPlatform;

/// The state directory of a cycle whose first tenure filled the pattern and stopped clean, with the last answer its
/// owner gave.
fn filled() -> (Cycle, Record) {
    let (cycle, given) = (Cycle::new(), Given::default());
    let arena = shape().arena(TestPlatform::heap(4096));
    let ((mut rig, _), mut doubled) = (rig(&arena), Doubled::new());
    let commands = |_: &AtomicBool| fill(&cycle.exercise, &given);
    let rigs = (&mut rig, &mut doubled);
    let (tenured, filled, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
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
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut || Some(now.get()), &mut pause);
    let exit = pending(&cycle.exercise, own_euid(), timing, &mut out);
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
    // Each state missing at the limit is exit 1 with no line, and the first of them asks the disk for nothing.
    let (cycle, _) = filled();
    let never = vec![busy[1].clone(); 4_000];
    assert_eq!(answering(&cycle, &never, true), (1, String::new(), None));
    let (exit, out, stream) = answering(&cycle, &[idle], false);
    assert_eq!((exit, out.as_str(), stream), (1, "", Some(1)));
}

/// A start and an owner that are given a word of no form end with 2 behind their read of it, ahead of the cell's
/// entry, and the unit of a start gets the word only where it is set. A disk that one host reaches takes no form.
#[test]
fn a_start_hands_its_unit_the_form_and_another_word_ends_it_and_the_owner_with_2() {
    let worded = |word: &'static str| {
        move |name: &str| (name == "KESTRIKE_CELL_TAKEOVER").then(|| OsString::from(word))
    };
    let host = Host::system();
    let caller = (own_euid(), (0, &host));
    let records = Records {
        host: &host.0,
        metadata: &Placement,
        successor: None,
    };
    let (reads, refused) = (Cell::new(0), worded("takeover"));
    let counted = |name: &str| {
        reads.set(reads.get() + u32::from(name == "KESTRIKE_CELL_TAKEOVER"));
        refused(name)
    };
    let units = |_: &Base| -> Lingering { panic!("a refused word makes no units") };
    assert_eq!(
        start_under(&counted, caller, units, |_, _, _, _, _, _| 7),
        2
    );
    assert_eq!(owner_under(&counted, caller, &ebs, &records), 2);
    assert_eq!(reads.get(), 2, "each reads the word once");
    let taking = |word| Given::default().taking(&worded(word)).unwrap();
    let set = |word: &str| vec![("KESTRIKE_CELL_TAKEOVER".to_owned(), word.to_owned())];
    assert_eq!(taking("").passed(), []);
    for (word, form) in [
        ("self", Form::Own),
        ("foreign", Form::Foreign),
        ("refused", Form::Refused),
    ] {
        assert_eq!(taking(word).takeover, Some(form));
        assert_eq!(taking(word).passed(), set(word));
        let alone = format!(
            "KESTRIKE_CELL_TAKEOVER: {word}: a takeover runs on the network-disk kind alone"
        );
        assert_eq!(crash_alone(&worded(word)), Err(alone));
    }
    assert_eq!(crash_alone(&worded("")), Ok(()));
}
