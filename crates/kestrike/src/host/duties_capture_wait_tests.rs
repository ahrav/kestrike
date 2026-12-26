//! A capture pass whose unit command the journal cell refuses `Busy` counts each such turn.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::{
    Open, Pass, Unit, content, object_key, policy_every, published, staged_over,
    warm_volume_certified,
};
use crate::host::Exit;
use crate::host::duties::step_tests::{NEVER, fill, step_duties_on, tick_fills};
use crate::host::duties::tests::Filling;
use crate::host::serve::loop_tests::ROUND_US;
use crate::storage::WorkBudget;

/// The objects each tenure FILLs and then INVALIDATEs, one a turn. Their records fit the warm volume's suffix, which
/// holds 21 blocks ahead of its first Publish.
const OBJECTS: u8 = 6;
/// The first object's number, above the warm volume's own.
const FIRST: u8 = 11;

/// When a tenure's INVALIDATEs arrive, one a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrive {
    /// Ahead of the pass, which starts once every record is durable.
    Before,
    /// From the turn the pass holds its first unit write to stage.
    AtWrite,
    /// From the turn the pass's first unit write is outstanding, so its read-back waits.
    AtRead,
}

/// What a tenure's pass left of its wait for the journal cell.
#[derive(Debug, PartialEq, Eq)]
struct Waits {
    /// The duty's count of refused turns at the tenure's end.
    busy: u64,
    /// The turns on which the count rose with the pass at a write to stage, and with it at a read-back to stage.
    sites: (u64, u64),
    /// Whether the suffix held a record not yet durable on every turn the count rose.
    behind: bool,
    published: u64,
}

/// The unit command `pass` holds, while it writes.
fn staging(pass: &Pass) -> Option<Unit> {
    match pass {
        Pass::Writing { unit, .. } => Some(*unit),
        _ => None,
    }
}

/// Runs a capturing tenure over the warm volume whose one pass starts on the byte trigger, once the tenure's
/// [`OBJECTS`] FILLs are durable in its suffix. The tenure INVALIDATEs one of those objects a turn from where
/// `arrive` says, and ends once the pass has ended and every INVALIDATE has run. The storage's clock reads each
/// poll's own time, so a record a turn appended is one round old at the next poll, past the suffix's flush interval
/// of one nanosecond, and that poll seals its block. A suffix step every second round keeps the log's reserved end
/// ahead of a block a turn.
fn pass_with(arrive: Arrive) -> Waits {
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let mut duties = step_duties_on(&stage, stage.store.clone(), policy, 2 * ROUND_US);
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed) = (0u8, 0u8);
        let (mut asked, mut arriving) = (false, false);
        let (mut sites, mut behind) = ((0u64, 0u64), true);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let capture = duties.capture.as_ref().unwrap();
                let (before, at) = (capture.busy, staging(&capture.pass));
                let exit = duties.turn(owner, now);
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                let capture = duties.capture.as_mut().unwrap();
                if capture.busy > before {
                    match at {
                        Some(Unit::Write(_)) => sites.0 += 1,
                        Some(Unit::Read(_)) => sites.1 += 1,
                        other => panic!("a turn counted with the pass at {other:?}"),
                    }
                    behind &= !idle;
                }
                let unit = staging(&capture.pass);
                arriving |= match arrive {
                    Arrive::Before => filled == OBJECTS,
                    Arrive::AtWrite => unit == Some(Unit::Write(0)),
                    Arrive::AtRead => unit == Some(Unit::Written(0)),
                };
                let over = capture.published + capture.abandoned > 0;
                if duties.open != Open::Opened {
                } else if filled < OBJECTS {
                    let n = FIRST + filled;
                    let payload = content(n, n);
                    if let Some(published) = fill(owner, storage, &mut filling, (n, &payload)) {
                        published.expect("the FILL publishes");
                        filled += 1;
                    }
                } else if arriving && removed < OBJECTS {
                    let mut budget = WorkBudget::new(1 << 20);
                    let key = object_key(FIRST + removed);
                    let invalidated = owner.invalidate(&key, 4, &mut budget);
                    invalidated.expect("the INVALIDATE removes its object");
                    removed += 1;
                } else if !asked && idle {
                    capture.policy.changed_bytes(u64::MAX);
                    asked = true;
                } else if asked && over && removed == OBJECTS {
                    ended.set(matches!(capture.pass, Pass::Idle));
                }
                tick_fills(storage, now + ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(capture.abandoned, 0, "the pass was kept, not ended");
        Waits {
            busy: capture.busy,
            sites,
            behind,
            published: published(&duties),
        }
    })
}

/// Records that arrive in every block window keep a sealed block of the suffix ahead of the pass's unit command,
/// which the journal cell then refuses `Busy`. Six records from the turn the pass holds its first write keep that
/// write six turns, one a record, and the duty's count reads six, each rise behind a suffix record that is not yet
/// durable. The same records from the turn that write is outstanding keep its read-back, and the count rises turn
/// after turn at that site alone. Either pass publishes once the records stop. The same records ahead of the pass
/// leave it the cell at once: it publishes with the count at zero.
#[test]
fn a_pass_behind_the_suffix_s_blocks_counts_its_waiting_turns_and_one_that_gets_its_turn_counts_none()
 {
    let records = u64::from(OBJECTS);
    assert_eq!(
        pass_with(Arrive::AtWrite),
        Waits {
            busy: records,
            sites: (records, 0),
            behind: true,
            published: 1,
        },
        "each record's window keeps the write one turn"
    );
    let read_back = pass_with(Arrive::AtRead);
    assert!(
        read_back.sites.0 == 0 && read_back.sites.1 >= 2 && read_back.busy == read_back.sites.1,
        "the count rises at the read-back alone: {read_back:?}"
    );
    assert!(
        read_back.behind && read_back.published == 1,
        "{read_back:?}"
    );
    assert_eq!(
        pass_with(Arrive::Before),
        Waits {
            busy: 0,
            sites: (0, 0),
            behind: true,
            published: 1,
        },
        "a pass that gets its turn at once counts none"
    );
}
