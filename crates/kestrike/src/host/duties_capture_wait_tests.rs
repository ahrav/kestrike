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
/// The turns of the pass's first unit write over which [`Keeps::Mutex`] holds the capture mutex.
const HELD: u64 = 3;

/// What keeps the unit command of a tenure's pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keeps {
    /// Nothing: the tenure's INVALIDATEs run ahead of the pass, which starts once every record is durable.
    Nothing,
    /// The suffix, with one INVALIDATE a turn from the turn the pass holds its first unit write to stage.
    Write,
    /// The suffix, with one INVALIDATE a turn from the turn the pass's first unit write is outstanding, so its
    /// read-back waits.
    ReadBack,
    /// The capture mutex, which the case holds over [`HELD`] turns on which the pass holds its first unit write to
    /// stage. The INVALIDATEs run ahead of the pass.
    Mutex,
}

/// What a tenure's pass left of its wait for the journal cell.
#[derive(Debug, PartialEq, Eq)]
struct Waits {
    /// The duty's count of refused turns at the tenure's end.
    busy: u64,
    /// The turns the pass entered and left with the same unit write to stage, and with the same read-back, read
    /// from the pass alone.
    kept: (u64, u64),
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
/// `keeps` says, and ends once the pass has ended and every INVALIDATE has run. The storage's clock reads each
/// poll's own time, so a record a turn appended is one round old at the next poll, past the suffix's flush interval
/// of one nanosecond, and that poll seals its block. A suffix step every second round keeps the log's reserved end
/// ahead of a block a turn. The duties step at the period alone (`period_only`): the case holds the period's
/// schedule, and under the deployed schedule an early suffix step can hold the set on a turn the pass keeps its
/// command, which the count leaves out by its own text. The count rises by at most one a turn, and only on a turn
/// that kept a command to stage.
fn pass_with(keeps: Keeps) -> Waits {
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = Some(policy_every(NEVER));
        let mut duties = step_duties_on(&stage, stage.store.clone(), policy, 2 * ROUND_US);
        duties.period_only = true;
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed, mut holds) = (0u8, 0u8, 0u64);
        let (mut asked, mut arriving) = (false, false);
        let (mut kept, mut behind) = ((0u64, 0u64), true);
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
                let held = keeps == Keeps::Mutex && at == Some(Unit::Write(0)) && holds < HELD;
                let exit = if held {
                    holds += 1;
                    let turn = storage.with_suffix(|_| duties.turn(owner, now));
                    turn.expect("the case holds the capture mutex")
                } else {
                    duties.turn(owner, now)
                };
                let idle = storage.with_suffix(|log| log.idle());
                let capture = duties.capture.as_mut().unwrap();
                let unit = staging(&capture.pass);
                let rose = capture.busy - before;
                match at.filter(|at| unit == Some(*at)) {
                    Some(Unit::Write(_)) => kept.0 += 1,
                    Some(Unit::Read(_)) => kept.1 += 1,
                    _ => assert_eq!(rose, 0, "a turn that kept no command to stage counts none"),
                }
                assert!(rose <= 1, "a turn counts once");
                behind &= rose == 0 || idle == Ok(false);
                arriving |= match keeps {
                    Keeps::Nothing | Keeps::Mutex => filled == OBJECTS,
                    Keeps::Write => unit == Some(Unit::Write(0)),
                    Keeps::ReadBack => unit == Some(Unit::Written(0)),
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
                } else if !asked && idle == Ok(true) {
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
        assert_eq!(holds, HELD * u64::from(keeps == Keeps::Mutex));
        Waits {
            busy: capture.busy,
            kept,
            behind,
            published: published(&duties),
        }
    })
}

/// Records that arrive in every block window keep a sealed block of the suffix ahead of the pass's unit command,
/// which the journal cell then refuses `Busy`. Six records from the turn the pass holds its first write keep that
/// write six turns, one a record, and the duty's count reads six, each rise behind a suffix record that is not yet
/// durable. The same records from the turn that write is outstanding keep its read-back, and the count reads the
/// turns the pass kept that read-back, at that site alone. Either pass publishes once the records stop. The same
/// records ahead of the pass leave it the cell at once: it publishes with the count at zero. A write the pass keeps
/// because the capture mutex is held, with the cell free, counts none.
#[test]
fn a_pass_behind_the_suffix_s_blocks_counts_its_waiting_turns_and_one_that_gets_its_turn_counts_none()
 {
    let records = u64::from(OBJECTS);
    assert_eq!(
        pass_with(Keeps::Write),
        Waits {
            busy: records,
            kept: (records, 0),
            behind: true,
            published: 1,
        },
        "each record's window keeps the write one turn"
    );
    let read_back = pass_with(Keeps::ReadBack);
    assert!(
        read_back.kept.0 == 0 && read_back.kept.1 >= 2 && read_back.busy == read_back.kept.1,
        "the count reads the turns the read-back was kept: {read_back:?}"
    );
    assert!(
        read_back.behind && read_back.published == 1,
        "{read_back:?}"
    );
    assert_eq!(
        pass_with(Keeps::Nothing),
        Waits {
            busy: 0,
            kept: (0, 0),
            behind: true,
            published: 1,
        },
        "a pass that gets its turn at once counts none"
    );
    assert_eq!(
        pass_with(Keeps::Mutex),
        Waits {
            busy: 0,
            kept: (HELD, 0),
            behind: true,
            published: 1,
        },
        "a write kept for the capture mutex is no refusal of the cell"
    );
}
