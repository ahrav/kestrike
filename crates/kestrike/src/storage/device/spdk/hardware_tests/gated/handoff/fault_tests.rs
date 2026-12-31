//! A handoff whose transfer write the store refuses, and one whose write commits with no answer, over two simulated rigs of
//! one medium. The store lane runs on its own thread, where the fault is armed.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use serde_json::Value;

use super::super::super::cell::exercise::{Ended, end_record, ended, record_name};
use super::super::super::cell::ledger::{LEDGER, Line};
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::ops::Op;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::rules::Arm;
use super::super::super::cell::state;
use super::super::crash::filled;
use super::super::crash_tests::{Cycle, Hosting, tagged, tenure_as, untouched};
use super::super::instants::{Given, line as line_of, recorded};
use super::super::owner_tests::{Doubled, rig, shape, shard_record};
use super::super::successor;
use super::acts_tests::{STANDBY, limits};
use super::check::remote;
use super::faults::{Instant, TAKEN, Taken};
use super::pair_tests::{self, carried, checked, handed_over, succeeded};
use super::resolve::{RESOLVED, judged, lost, resolved, waits};
use super::tenure::arming;
use crate::storage::owner_fixture::TestPlatform;

/// A boot id that no mark of the case names.
const BOOT: &str = "11111111-1111-4111-8111-111111111111";

/// P-PH-3 and P-PH-4, for each of the two faults. The fault meets the transfer's store write and no other: the four acts
/// and the drain's Publish committed ahead of it, the former ends with the fault's own cause, and the shard record holds
/// what that one write left. `resolve` on the second host then names the owner by that record. That host's start serves
/// exactly the boundary's membership, and a row behind that boundary fails the first host's check. The other host's start is
/// refused with the code of its wait and issues no reservation command; it exits 0, as its `stop` does, and either would
/// fail had that host served.
#[test]
fn behind_each_fault_of_the_transfer_the_host_that_resolve_names_serves_and_the_other_waits() {
    for fault in Instant::ALL {
        let mut doubled = Doubled::new();
        let former = handed_over(&mut doubled, true, Some(fault));
        let (cycle, rows) = (&former.cycle, &former.rows.lines);
        let (exit, out) = &former.ran;
        assert_eq!(*exit, 0, "{fault:?}: {out} {:?}", former.tenured);
        let line: Value = tagged(out, "HANDOFF").expect("the command's line");
        assert_eq!(line["outcome"], fault.word());
        let (cause, _) = ended(cycle.dir(), 1, cycle.base()).unwrap().unwrap();
        assert_eq!(cause.as_deref(), Some(fault.cause()));
        assert_eq!(former.tenured.stopped, Stopped::Clean);
        let taken = recorded::<Taken>(cycle.dir(), TAKEN, 1, cycle.base()).unwrap();
        assert_eq!(taken.map(|taken| taken.transfer), Some(fault));

        let second_owns = fault == Instant::Unknown;
        let (record, session) = (shard_record(&cycle.setup), rows[0].session);
        let of = (record.owner == successor::host(), record.attempts);
        assert_eq!(of, (second_owns, 1 + u32::from(second_owns)), "{record:?}");
        assert_eq!(record.standby, (!second_owns).then(successor::host));
        assert_eq!(record.checkpoint.unwrap().session, session);

        let named = Cell::new(None);
        let ahead = |second: &Cycle| {
            let read = resolved(second.base(), &second.setup.lock).unwrap();
            named.set(Some((read.owner, read.instance)));
        };
        let peer = carried(&former, "peer", |_, _, _| ());
        let commands = |doubled: &Doubled| doubled.registry().borrow().log.len();
        let before = commands(&doubled);
        let of = (cycle, &former.media, true);
        let (second, on_b, checked_b) = succeeded(of, &mut doubled, ahead, |exercise| {
            checked(exercise, Some(&peer))
        });
        let by_b = commands(&doubled) - before;
        let local = crate::failover::fresh::tests::local_record();
        let owner = match second_owns {
            true => (successor::host().get(), STANDBY.to_owned()),
            false => (1, local.binding().instance.clone()),
        };
        assert_eq!(named.take(), Some(owner));

        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        rig.media = Rc::clone(&former.media);
        let hosting = Hosting {
            threaded: true,
            ..Hosting::OWN
        };
        let _armed = arming(cycle.base(), 2, limits(cycle));
        let (rigs, start) = ((&mut rig, &mut doubled), (2, &Given::default()));
        // Its words name the event arm and no peer: this host is judged by its own ledger.
        let exercise = &cycle.exercise;
        assert_eq!(exercise.arm, Arm::Event);
        let ledger = cycle.dir().join(LEDGER);
        let asks = |_: &AtomicBool| {
            let whole = pair_tests::judged(exercise, &remote);
            let late = Line {
                seq: rows.len() as u64,
                op: Op::Invalidate,
                key: 0,
                version: 9,
                session,
            };
            let mut grown = std::fs::read_to_string(&ledger).unwrap();
            grown.push_str(&line_of(&late));
            std::fs::write(&ledger, grown).unwrap();
            (whole, pair_tests::judged(exercise, &remote))
        };
        let (on_a, (checked_a, grown), _) =
            tenure_as(cycle, rigs, start, untouched(), &hosting, asks);
        let by_a = commands(&doubled) - before - by_b;
        if !second_owns {
            let result = grown.1.expect("the check beside a later row")["result"].take();
            assert_eq!(result["reason_code"], "check:late-row", "{result}");
        }

        let a = (cycle.base(), 2, on_a, checked_a, by_a);
        let b = (second.base(), 1, on_b, checked_b, by_b);
        let (owns, other) = if second_owns { (b, a) } else { (a, b) };
        let (base, ordinal, tenured, (exit, report), _) = owns;
        let of = (tenured.open, tenured.ended.as_deref());
        assert_eq!(of, (Opened::Warm, None), "{fault:?}: {tenured:?}");
        assert_eq!(waits(base, ordinal), Ok(None));
        assert_eq!(judged(0, base, ordinal - 1), 0);
        assert!(lost(base, Some(BOOT)).is_err(), "it had to serve");
        if second_owns {
            // Had `resolve` named the first host, this start would have served against it.
            let named = base.state.join(record_name(RESOLVED, ordinal));
            let kept = std::fs::read_to_string(&named).unwrap();
            std::fs::write(&named, kept.replace("\"owner\":2", "\"owner\":1")).unwrap();
            assert_eq!(judged(0, base, ordinal - 1), 1);
            assert!(lost(base, Some(BOOT)).unwrap_err().contains("opened warm"));
            std::fs::write(&named, kept).unwrap();
        }
        let report = report.expect("the owner's check");
        assert_eq!((exit, &report["result"]["ok"]), (0, &true.into()));
        let held = filled(&former.rows).len();
        assert_eq!(report["membership"]["held"], held, "{report}");
        assert_eq!(report["inside"], rows.len(), "{report}");

        let (base, ordinal, tenured, (_, report), issued) = other;
        let code = waits(base, ordinal).unwrap().expect("a start that waits");
        let of = (tenured.open, tenured.code.as_str(), issued);
        assert_eq!(of, (Opened::Refused, code, 0), "{fault:?}: {tenured:?}");
        assert_eq!(judged(1, base, ordinal - 1), 0);
        if !second_owns {
            // Where no `resolve` named the first host, the same refusal is a start that failed: the copy was taken between
            // the designation and a transfer that this host never saw land.
            let named = base.state.join(record_name(RESOLVED, ordinal));
            let kept = std::fs::read(&named).unwrap();
            std::fs::remove_file(&named).unwrap();
            assert_eq!(judged(1, base, ordinal - 1), 1);
            std::fs::write(&named, kept).unwrap();
        }
        let standing = lost(base, Some(BOOT)).unwrap_err();
        assert!(standing.contains("no end record"), "{standing}");
        let end = end_record(base, ordinal, Ended::Failed);
        state::publish(&base.state, &record_name("end", ordinal), end.as_bytes()).unwrap();
        let standing = lost(base, Some(BOOT)).unwrap_err();
        assert_eq!(standing, "a mappings record stands", "no stop returned it");
        std::fs::remove_file(base.state.join("mappings")).unwrap();
        assert_eq!(lost(base, Some(BOOT)), Ok(()));
        // A start whose bind was refused leaves no record of its own, and the next one keeps the host's part.
        assert_eq!(waits(base, ordinal + 1), Ok(Some(code)));
        let report = report.expect("the other host's check");
        assert_eq!(report["result"]["reason_code"], "check:open", "{report}");
    }
}
