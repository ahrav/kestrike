//! A handoff that lands, over two simulated rigs of one medium: the first host's tenure under the command `handoff`, and
//! behind its end the second host's start over a copy of the store.
//!
//! The simulated device belongs to one thread, so the two tenures run on it one behind the other, as they do on the pair.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{
    Ended, Exercise, caused_end_record, end_record, ending, opening, record_name,
};
use super::super::super::cell::ledger::{Book, LEDGER, Ledger, Line};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::ops::Op;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::rules::Event;
use super::super::super::cell::state;
use super::super::super::cell::units::{Live, Stopped as Ceased, Units, unit_name};
use super::super::commands::ended_clean;
use super::super::crash::filled;
use super::super::crash_tests::{Cycle, Hosting, fill, tagged, tenure_as, untouched};
use super::super::instants::{Given, line, recorded};
use super::super::owner::Tenured;
use super::super::owner_tests::{Doubled, rig, shape, shard_record};
use super::super::successor;
use super::super::successor_tests::{copied, laid};
use super::acts_tests::{STANDBY, stored, waits};
use super::check::check;
use super::commands::transfer;
use super::records::{ASK, HANDOFF, Handoff, Row};
use super::standby;
use super::tenure::arming;
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::TestPlatform;

/// The first host's one unit, which the service manager lists until `gone` is raised.
struct Unit<'g>(String, &'g AtomicBool);

impl Units for Unit<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let live = Live {
            unit: self.0.clone(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok((!self.1.load(Ordering::Acquire))
            .then_some(live)
            .into_iter()
            .collect())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Ceased, String> {
        panic!("the command stops {unit}")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("the command reads no unit's environment")
    }
}

/// Writes the end record of the start 1 as the owner's command writes it behind `tenured`.
fn ends(exercise: &Exercise, tenured: &Tenured) {
    let base = &exercise.base;
    let clean = ended_clean(tenured) && tenured.stopped == Stopped::Clean;
    let caused = (tenured.ended.as_deref()).and_then(|why| caused_end_record(base, 1, why));
    let line = match (clean, caused) {
        (true, _) => end_record(base, 1, Ended::Clean),
        (false, Some(caused)) => caused,
        (false, None) => end_record(base, 1, Ended::Failed),
    };
    state::publish(&base.state, &record_name("end", 1), line.as_bytes()).unwrap();
}

fn ledger(exercise: &Exercise) -> Ledger {
    let opened = Book::open(&exercise.base.state, &exercise.header()).unwrap();
    opened.expect("the cycle's ledger").0
}

/// What the first host's part left. `sibling` is what `check` answered while this host still served, and `beside` what a
/// `fill` that ran while the ask stood returned.
struct Former {
    cycle: Cycle,
    tenured: Tenured,
    sibling: (i32, Option<Value>),
    ran: (i32, String),
    beside: i32,
    rows: Ledger,
    gone: bool,
    media: Media,
}

/// The first host serves and fills, and `handoff` asks its owner for the transfer. The owner's thread stands still from
/// the ask on until a second `fill` ended. The owner's command writes its end record late, and the unit goes later still.
/// The case's own lock holds the state directory throughout, so the owner's thread reads the store for the command.
fn handed_over(doubled: &mut Doubled, threaded: bool) -> Former {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (tried, gone) = (AtomicBool::new(false), AtomicBool::new(false));
    let (exercise, lock) = (&cycle.exercise, &cycle.setup.lock);
    let dir: &Path = cycle.dir();
    let ask = dir.join(record_name(ASK, 1));
    let turn = || {
        if ask.exists() && !tried.load(Ordering::Acquire) {
            assert!(waits(|| tried.load(Ordering::Acquire)), "the second fill");
        }
    };
    let given = Given::default();
    let left = Mutex::new(Err("the tenure runs".to_owned()));
    let store = |_: &Path| left.lock().unwrap().clone();
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &given), (0, String::new()));
        let (sibling, rows) = (checked(exercise, None), ledger(exercise));
        std::thread::scope(|threads| {
            let asking = threads.spawn(|| {
                let mut out = Vec::new();
                let mut unit = Unit(unit_name(&exercise.base, 1), &gone);
                let exit = transfer(
                    exercise,
                    (own_euid(), STANDBY),
                    (&mut unit, &store),
                    (&mut clock_us, &mut |pause| std::thread::sleep(pause)),
                    &mut out,
                );
                let ended = gone.load(Ordering::Acquire);
                ((exit, String::from_utf8(out).unwrap()), ended)
            });
            let asked = waits(|| ask.exists() || asking.is_finished());
            assert!(asked, "the command asks");
            let (beside, _) = fill(exercise, &given);
            tried.store(true, Ordering::Release);
            let (ran, ended) = asking.join().unwrap();
            (sibling, rows, ran, beside, ended)
        })
    };
    let ended = |tenured: &Tenured| {
        std::thread::sleep(Duration::from_millis(100));
        *left.lock().unwrap() = stored(lock);
        ends(exercise, tenured);
        std::thread::sleep(Duration::from_millis(100));
        gone.store(true, Ordering::Release);
    };
    let hosting = Hosting {
        turn: &turn,
        ended: Some(&ended),
        threaded,
        ..Hosting::OWN
    };
    let _armed = arming(cycle.base(), 1);
    let rigs = (&mut rig, &mut *doubled);
    let (tenured, (sibling, rows, ran, beside, gone), _) =
        tenure_as(&cycle, rigs, (1, &given), untouched(), &hosting, commands);
    let media = Rc::clone(&rig.media);
    drop(rig);
    Former {
        cycle,
        tenured,
        sibling,
        ran,
        beside,
        rows,
        gone,
        media,
    }
}

/// The second host starts over a copy of the former's store and medium, and `asks` runs beside its tenure.
fn succeeded<T: Send>(
    (from, media): (&Cycle, &Media),
    doubled: &mut Doubled,
    asks: impl FnOnce(&Exercise) -> T + Send,
) -> (Cycle, Tenured, T) {
    let mut second = Cycle::new();
    let record = laid(&mut second.setup, successor::pair());
    copied(from.dir(), second.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    rig.media = Rc::clone(media);
    let taking = standby::taking();
    let hosting = Hosting {
        taking: Some((&taking, &record)),
        ..Hosting::OWN
    };
    let exercise = &second.exercise;
    let asks = |_: &AtomicBool| asks(exercise);
    let rigs = (&mut rig, doubled);
    let start = (1, &Given::default());
    let (tenured, asked, _) = tenure_as(&second, rigs, start, untouched(), &hosting, asks);
    (second, tenured, asked)
}

/// `check`'s exit and its result on the host of `exercise`, beside the peer's records in `peer` where it takes any.
fn checked(exercise: &Exercise, peer: Option<&Path>) -> (i32, Option<Value>) {
    let exercise = Exercise {
        event: peer.map_or(Event::Plain, |_| Event::Successor),
        peer: peer.map(|dir| (dir.join("cell-open.1"), dir.join(LEDGER))),
        ..exercise.clone()
    };
    let mut out = Vec::new();
    let exit = check(&exercise, own_euid(), &mut out);
    (exit, tagged(&String::from_utf8(out).unwrap(), "RESULT"))
}

/// The former's three records in a directory of their own, with `rows` in the place of the ledger's, the boundary at the
/// row `last` and `session` as the tenure of the handoff's record.
fn carried(former: &Former, name: &str, rows: &[Line], last: usize, session: u64) -> PathBuf {
    let (from, base) = (former.cycle.dir(), former.cycle.base());
    let dir = from.join(name);
    std::fs::create_dir(&dir).unwrap();
    std::fs::copy(from.join("cell-open.1"), dir.join("cell-open.1")).unwrap();
    let read = recorded::<Handoff>(from, HANDOFF, 1, base).unwrap();
    let mut handoff = read.expect("the owner's record");
    (handoff.boundary, handoff.of.session) = (Row::from(&rows[last]), session);
    std::fs::write(dir.join(record_name(HANDOFF, 1)), line(&handoff)).unwrap();
    let rows = rows.iter().map(line);
    let text: String = std::iter::once(line(&former.rows.header))
        .chain(rows)
        .collect();
    std::fs::write(dir.join(LEDGER), text).unwrap();
    dir
}

/// P-PH-1 and P-PH-2, with the store's requests on the owner's thread and on a lane of its own. The former drains,
/// withdraws and ends clean by its own transfer. `handoff` returns behind that end with the unit gone, and its boundary is
/// the last row that the ledger held ahead of the ask: a `fill` that ran meanwhile was refused the ledger and left no row.
/// The second host then starts warm at the attempt above the transfer's and passes the check: it serves every filled key
/// with its exact bytes and no other key. The same tenure fails it beside a ledger that lacks a key which it serves, that
/// holds a fill which it misses or another version than it serves, or that grew behind the boundary, and beside a record of
/// another tenure the check takes nothing. In the sibling the former that still serves passes it by its own ledger.
#[test]
fn a_landed_handoff_ends_the_former_and_the_second_host_serves_exactly_the_membership_at_its_boundary()
 {
    for threaded in [false, true] {
        let mut doubled = Doubled::new();
        let former = handed_over(&mut doubled, threaded);
        let (exit, out) = &former.ran;
        assert_eq!(*exit, 0, "{threaded}: {out} {:?}", former.tenured);
        assert!(former.gone, "the command returned ahead of the unit's end");
        let of = (former.tenured.open, &former.tenured.stopped);
        assert_eq!(of, (Opened::Cold, &Stopped::Clean), "{:?}", former.tenured);
        assert_eq!(former.tenured.ended, None);
        let end = ending(former.cycle.dir(), 1, former.cycle.base());
        assert_eq!(end, Ok(Some((0, true))));
        let (exit, result) = &former.sibling;
        assert_eq!((*exit, &result.as_ref().unwrap()["ok"]), (0, &true.into()));

        let line: Value = tagged(out, "HANDOFF").expect("the command's line");
        let rows = &former.rows.lines;
        let last = Row::from(rows.last().unwrap());
        assert_eq!(line["boundary"], serde_json::to_value(&last).unwrap());
        assert_ne!(former.beside, 0, "a fill beside the ask takes the ledger");
        assert_eq!(ledger(&former.cycle.exercise), former.rows);

        let session = rows[0].session;
        let handed = shard_record(&former.cycle.setup);
        assert_eq!(
            (handed.owner, handed.standby, handed.attempts),
            (successor::host(), None, 2),
            "the former's one bump and its transfer"
        );
        assert_eq!(handed.checkpoint.unwrap().session, session);

        let keys = former.cycle.exercise.keys;
        let filled = filled(&former.rows);
        let served = filled[0].0;
        let gone = (0..keys).find(|key| filled.iter().all(|(filled, _)| filled != key));
        let gone = gone.expect("a key with no live fill");
        let without = rows.iter().filter(|row| row.key != served);
        let without: Vec<Line> = (0..)
            .zip(without)
            .map(|(seq, row)| Line { seq, ..*row })
            .collect();
        let end = rows.len();
        let behind = |op, key| {
            let act = Line {
                seq: end as u64,
                op,
                key,
                version: 9,
                session,
            };
            [&rows[..], &[act]].concat()
        };
        let (missed, altered) = (behind(Op::Fill, gone), behind(Op::Fill, served));
        let late = behind(Op::Invalidate, gone);
        let forms = [
            ("whole", &rows[..], end - 1, None, None),
            (
                "kept",
                &without,
                without.len() - 1,
                Some("check:kept"),
                Some(served),
            ),
            (
                "missed",
                &missed,
                end,
                Some("check:missed-fill"),
                Some(gone),
            ),
            (
                "altered",
                &altered,
                end,
                Some("check:altered"),
                Some(served),
            ),
            ("late", &late, end - 1, Some("check:late-row"), None),
        ];
        let forms = forms.map(|(name, rows, last, code, key)| {
            (name, carried(&former, name, rows, last, session), code, key)
        });
        let another = carried(&former, "another", rows, end - 1, session + 2);
        let asks = |exercise: &Exercise| {
            assert_eq!(checked(exercise, Some(&another)), (2, None));
            forms.map(|(name, dir, code, key)| (name, code, key, checked(exercise, Some(&dir))))
        };
        let of = (&former.cycle, &former.media);
        let (second, tenured, results) = succeeded(of, &mut doubled, asks);
        let of = (tenured.open, &tenured.stopped, tenured.ended.as_deref());
        assert_eq!(of, (Opened::Warm, &Stopped::Clean, None), "{tenured:?}");
        let (open, _) = opening(second.dir(), 1, second.base()).unwrap().unwrap();
        let record = standby::stated(second.base(), 1, &open).unwrap();
        assert_eq!(record.session, Some(session + 4));
        let stated = record.former.unwrap();
        let instance = crate::failover::fresh::tests::local_record();
        assert_eq!(
            (stated.session, stated.instance.as_str()),
            (session, instance.binding().instance.as_str())
        );
        for (name, code, key, (exit, result)) in results {
            let result = result.unwrap_or_else(|| panic!("{name}: exit {exit}"));
            assert_eq!(
                (exit, &result["ok"]),
                (0, &code.is_none().into()),
                "{name}: {result}"
            );
            if let Some(code) = code {
                assert_eq!(result["reason_code"], code, "{name}: {result}");
            }
            let read = &result["membership"];
            for member in ["kept", "missed", "altered"] {
                let keys: Vec<u64> = key.filter(|_| member == name).into_iter().collect();
                assert_eq!(read[member], serde_json::json!(keys), "{name}: {result}");
            }
            let held = (read["held"].as_u64(), read["gone"].as_u64());
            let whole = (Some(filled.len() as u64), Some(keys - filled.len() as u64));
            assert!(code.is_some() || held == whole, "{name}: {result}");
        }
    }
}

/// The second host refuses a store that still names the first host its owner, as a copy that was taken ahead of the
/// handoff does, and issues no reservation command on the volume.
#[test]
fn the_second_host_refuses_a_store_that_names_no_landed_transfer() {
    let (cycle, mut doubled) = (Cycle::new(), Doubled::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (exercise, given) = (&cycle.exercise, Given::default());
    let fills = |_: &AtomicBool| assert_eq!(fill(exercise, &given), (0, String::new()));
    let (rigs, start) = ((&mut rig, &mut doubled), (1, &given));
    tenure_as(&cycle, rigs, start, untouched(), &Hosting::OWN, fills);
    let before = doubled.registry().borrow().log.len();
    let (second, tenured, ()) = succeeded((&cycle, &rig.media), &mut doubled, |_| ());
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, successor::CARRIED),
        "{tenured:?}"
    );
    assert_eq!(doubled.registry().borrow().log.len(), before);
    let (open, _) = opening(second.dir(), 1, second.base()).unwrap().unwrap();
    let record = standby::stated(second.base(), 1, &open).unwrap();
    assert_eq!((record.former, record.session), (None, None));
}
