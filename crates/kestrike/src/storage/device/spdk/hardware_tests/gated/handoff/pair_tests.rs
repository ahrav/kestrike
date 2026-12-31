//! A handoff that lands, over two simulated rigs of one medium: the first host's tenure under the command `handoff`, and
//! behind its end the second host's start over a copy of the store.
//!
//! The simulated device belongs to one thread, so the two tenures run on it one behind the other, as they do on the pair.

use std::path::Path;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{
    Ended, Exercise, caused_end_record, end_record, ending, opening, record_name,
};
use super::super::super::cell::ledger::{Book, Ledger};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::Opened;
use super::super::super::cell::state;
use super::super::super::cell::units::{Live, Stopped as Ceased, Units, unit_name};
use super::super::commands::ended_clean;
use super::super::commands_tests::remote;
use super::super::crash_tests::{Cycle, Hosting, fill, tagged, tenure_as, untouched};
use super::super::instants::Given;
use super::super::owner::Tenured;
use super::super::owner_tests::{Doubled, rig, shape, shard_record};
use super::super::successor;
use super::super::successor_tests::{copied, laid};
use super::acts_tests::{STANDBY, stored, waits};
use super::commands::transfer;
use super::membership::Membership;
use super::records::{ASK, Row};
use super::standby;
use super::tenure::arming;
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

/// What the first host's part left. `beside` is what a `fill` that ran while the ask stood returned.
struct Former {
    cycle: Cycle,
    tenured: Tenured,
    ran: (i32, String),
    beside: i32,
    rows: Ledger,
    gone: bool,
    media: crate::storage::device::sim::Media,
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
        let rows = ledger(exercise);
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
            (rows, ran, beside, ended)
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
    let (tenured, (rows, ran, beside, gone), _) =
        tenure_as(&cycle, rigs, (1, &given), untouched(), &hosting, commands);
    let media = Rc::clone(&rig.media);
    drop(rig);
    Former {
        cycle,
        tenured,
        ran,
        beside,
        rows,
        gone,
        media,
    }
}

/// The second host starts over a copy of the former's store and medium, and its first read of each key is judged against
/// `inside`.
fn succeeded(
    former: &Former,
    doubled: &mut Doubled,
    inside: &Ledger,
) -> (Cycle, Tenured, Result<Membership, String>) {
    let mut second = Cycle::new();
    let record = laid(&mut second.setup, successor::pair());
    copied(former.cycle.dir(), second.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    rig.media = Rc::clone(&former.media);
    let taking = standby::taking();
    let hosting = Hosting {
        taking: Some((&taking, &record)),
        ..Hosting::OWN
    };
    let (dir, acts) = (second.dir(), &second.acts);
    let reads = |_: &AtomicBool| {
        let mut remote = remote(dir)?;
        Membership::read(acts, &inside.lines, &mut remote)
    };
    let rigs = (&mut rig, doubled);
    let start = (1, &Given::default());
    let (tenured, read, _) = tenure_as(&second, rigs, start, untouched(), &hosting, reads);
    (second, tenured, read)
}

/// P-PH-1 and P-PH-2, with the store's requests on the owner's thread and on a lane of its own. The former drains,
/// withdraws and ends clean by its own transfer. `handoff` returns behind that end with the unit gone, and its boundary is
/// the last row that the ledger held ahead of the ask: a `fill` that ran meanwhile was refused the ledger and left no row.
/// The second host then starts warm at the attempt above the transfer's and serves every filled key with its exact bytes
/// and no other key.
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

        let line: Value = tagged(out, "HANDOFF").expect("the command's line");
        let last = Row::from(former.rows.lines.last().unwrap());
        assert_eq!(line["boundary"], serde_json::to_value(&last).unwrap());
        assert_ne!(former.beside, 0, "a fill beside the ask takes the ledger");
        assert_eq!(ledger(&former.cycle.exercise), former.rows);

        let (open, _) = opening(former.cycle.dir(), 1, former.cycle.base())
            .unwrap()
            .unwrap();
        let session = open.session.unwrap();
        let handed = shard_record(&former.cycle.setup);
        assert_eq!(
            (handed.owner, handed.standby, handed.attempts),
            (successor::host(), None, 2),
            "the former's one bump and its transfer"
        );
        assert_eq!(handed.checkpoint.unwrap().session, session);

        let (second, tenured, read) = succeeded(&former, &mut doubled, &former.rows);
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
        let read = read.unwrap();
        assert!(read.exact(), "{read:?}");
        let keys = former.cycle.exercise.keys;
        let filled = super::super::crash::filled(&former.rows).len() as u64;
        assert_eq!((read.held, read.gone), (filled, keys - filled));
        assert!(filled > 0 && filled < keys, "the pattern holds both kinds");
    }
}
