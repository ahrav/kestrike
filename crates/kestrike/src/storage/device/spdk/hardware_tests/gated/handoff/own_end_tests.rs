//! Two launches of a cycle can run under one start number, one behind the other, where the second one is asked again. The
//! end record of the first then stands at the name, and a clean one states no launch.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Ended, caused_end_record, end_record, record_name};
use super::super::super::cell::measure::clock_us;
use super::super::super::cell::state;
use super::super::super::cell::units::unit_name;
use super::super::crash_tests::Cycle;
use super::super::instants::{line, recorded};
use super::super::owner_tests::{Doubled, shard_record};
use super::acts_tests::STANDBY;
use super::commands::{Cut, asked};
use super::faults::Instant;
use super::pair_tests::{Unit, handed_over};
use super::records::{ASK, HANDOFF, Handoff};

/// Where the end record comes: ahead of the ask alone, behind it alone, or ahead of it and once more behind it, while the
/// unit lives up to then.
enum At {
    Ahead,
    Behind,
    Replaced,
}

/// `handoff` asked once more over the records of `cycle`, which passed it before. The end that stands ahead of the ask has
/// an older time than each other file, so a second one never shares its time.
fn asks(cycle: &Cycle, fault: Option<Instant>, (end, at): (&str, At)) -> Result<String, Cut> {
    let dir = cycle.dir();
    std::fs::remove_file(dir.join(record_name(ASK, 1))).unwrap();
    let own = recorded::<Handoff>(dir, HANDOFF, 1, cycle.base()).unwrap();
    let own = line(&Handoff {
        left: None,
        ..own.unwrap()
    });
    state::publish(dir, &record_name(HANDOFF, 1), own.as_bytes()).unwrap();
    let name = record_name("end", 1);
    let ends = || state::publish(dir, &name, end.as_bytes()).unwrap();
    std::fs::remove_file(dir.join(&name)).unwrap();
    if !matches!(at, At::Behind) {
        ends();
        let stood = std::fs::File::open(dir.join(&name)).unwrap();
        stood.set_modified(std::time::UNIX_EPOCH).unwrap();
    }
    let (gone, looks) = (AtomicBool::new(!matches!(at, At::Replaced)), Cell::new(0));
    let look = |_: bool| {
        looks.set(looks.get() + 1);
        let due = match at {
            At::Ahead => 0,
            At::Behind => 1,
            At::Replaced => 2,
        };
        if looks.get() == due {
            ends();
            gone.store(true, Ordering::Release);
        }
    };
    let record = shard_record(&cycle.setup);
    let store = |_: &Path| Ok::<_, String>((record, Box::new(()) as Box<dyn std::any::Any>));
    let mut unit = Unit(unit_name(cycle.base(), 1), &gone);
    let by = (own_euid(), STANDBY, fault);
    let mut pause = |_| assert!(matches!(at, At::Replaced), "a wait behind a gone unit");
    asked(
        &cycle.exercise,
        by,
        (&mut unit, &store, &look),
        (&mut clock_us, &mut pause),
    )
}

/// The end that stood ahead of the ask exits 1, and the message names it. The same bytes behind the ask pass, also where the
/// older end stood there first and the command had to wait for the owner's own. The open names a launch or none: the end
/// names none in each row.
#[test]
fn a_handoff_takes_no_end_that_stood_ahead_of_its_ask() {
    for fault in [None, Some(Instant::Refused)] {
        let mut doubled = Doubled::new();
        let former = handed_over(&mut doubled, fault.is_some(), fault);
        let (cycle, base) = (&former.cycle, former.cycle.base());
        let (end, said) = match fault {
            None => (end_record(base, 1, Ended::Clean), "status 0"),
            Some(fault) => {
                let end = caused_end_record(base, 1, fault.cause());
                (end.unwrap(), fault.cause())
            }
        };
        let open = cycle.dir().join(record_name("open", 1));
        let unnamed = std::fs::read_to_string(&open).unwrap();
        let mut named: Value = serde_json::from_str(&unnamed).unwrap();
        named["launch"] = "a".repeat(32).into();
        for text in [&unnamed, &format!("{named}\n")] {
            std::fs::write(&open, text).unwrap();
            let (exit, why) = asks(cycle, fault, (&end, At::Ahead)).unwrap_err();
            let told = format!("{said}, an end that stood ahead of the ask");
            assert!(exit == 1 && why.ends_with(&told), "{fault:?}: {exit} {why}");
            for at in [At::Behind, At::Replaced] {
                let ran = asks(cycle, fault, (&end, at));
                assert!(ran.is_ok(), "{fault:?}: {ran:?}");
            }
        }
    }
}
