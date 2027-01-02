//! A planned transfer that meets a capture pass in its walk hands over exactly the membership at its withdrawal,
//! whether the exit waits for the pass and names its checkpoint or drops the pass and names the standing one.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::Open;
use super::super::capture::{Pass, PassEnd, Unpublished};
use super::super::capture_tests::policy_every;
use super::super::roll_tests::deadline;
use super::super::step_tests::{Held, NEVER, fill, versioned, warm_objects};
use super::{
    Answer, Built, Requested, TestDuties, Turn, never, probed, record_of, requested_with,
    standby_serves_exactly, transfer_request, warm,
};
use crate::failover::records::NamedCheckpoint;
use crate::failover::report::ExitStatus;
use crate::net::DrainStage;
use crate::storage::WorkBudget;
use crate::storage::warm_sim::object_key;

/// The device ticks within which one FILL's payload write ends.
const FILL_TICKS: u32 = 64;

/// A mutation the test issues and the tenure acknowledges before the next one.
#[derive(Debug, Clone, Copy)]
enum Op {
    Fill(u8),
    Remove(u8),
}

impl Op {
    /// Runs the mutation to its acknowledgment and then enters it into `record`, which reads nothing of the owner.
    fn run(self, turn: &mut Turn<'_, '_>, record: &mut Held) {
        match self {
            Self::Fill(n) => {
                let (storage, payload) = (turn.owner.storage(), versioned(n, 1));
                let mut filling = None;
                let published = (0..FILL_TICKS).find_map(|_| {
                    let published = fill(turn.owner, storage, &mut filling, (n, &payload));
                    turn.device.tick(1);
                    turn.owner.poll(turn.now);
                    published
                });
                assert_eq!(published, Some(Ok(())), "premise: {self:?} publishes");
                record.insert(n, payload);
            }
            Self::Remove(n) => {
                let mut budget = WorkBudget::new(1 << 20);
                let removal = turn.owner.invalidate(&object_key(n), 4, &mut budget);
                let removed = removal.map(|removal| removal.removed.is_some());
                assert_eq!(removed, Ok(true), "premise: {self:?} removes");
                record.remove(&n);
            }
        }
    }
}

/// What the test recorded of the tenure and of the pass that its transfer request met.
struct Met {
    /// The membership by the test's own operations: the warm volume's objects and each acknowledged mutation.
    record: Held,
    session: u64,
    /// The tenure's own checkpoint and its cut, as the duties read them ahead of the `ahead` mutations.
    ahead: Option<(NamedCheckpoint, u64)>,
    /// The checkpoint of the tenure that the store's record named when the request was delivered, with its cut.
    standing: Option<(NamedCheckpoint, u64)>,
    /// The pass as it stood in its walk when the request was delivered.
    pass: Option<PassEnd>,
    /// Set on the first turn whose exit asked for a drop: the counter of the pass that walked at the end of that turn.
    dropped: Option<Option<u32>>,
    /// The stage that the drain entered first, and the counter of the pass that walked at the end of that turn.
    at_stop: Option<(DrainStage, Option<u32>)>,
    /// The last two passes of the tenure that ended.
    ends: Vec<PassEnd>,
}

fn walking(duties: &TestDuties<'_>) -> Option<u32> {
    match duties.capture.as_ref()?.pass {
        Pass::Walking { counter, .. } => Some(counter),
        _ => None,
    }
}

/// Runs a tenure of the warm volume whose capture pass visits one slot a turn, and delivers a transfer request over a
/// pass that has copied a member and still walks. With `ahead`, the tenure first publishes a checkpoint of its own and
/// runs `ahead` behind it, so that checkpoint stands when the pass starts. `beside` runs on the turn of the delivery,
/// behind the pass's cut.
fn transfer_over_a_walk(
    mut ahead: Option<&'static [Op]>,
    beside: &'static [Op],
) -> (Requested, Met) {
    let met = Rc::new(RefCell::new(Met {
        record: warm_objects(),
        session: 0,
        ahead: None,
        standing: None,
        pass: None,
        dropped: None,
        at_stop: None,
        ends: Vec::new(),
    }));
    let probe = Rc::clone(&met);
    let look = move |mut turn: Turn<'_, '_>| {
        if turn.duties.open() != Open::Opened {
            return;
        }
        let met = &mut *probe.borrow_mut();
        let walks = walking(turn.duties);
        met.session = turn.owner.tenure().get();
        met.ends = turn.duties.pass_ends().collect();
        if met.pass.is_some() {
            let capture = turn.duties.capture.as_ref().expect("the capture policy");
            if capture.dropped {
                met.dropped.get_or_insert(walks);
            }
            if let Some(stage) = turn.owner.draining() {
                met.at_stop.get_or_insert((stage, walks));
            }
            return;
        }
        let idle = !turn.duties.passing();
        let own = turn.duties.own_cut(turn.owner);
        if idle
            && own.is_some()
            && let Some(ops) = ahead.take()
        {
            met.ahead = own;
            ops.iter().for_each(|op| op.run(&mut turn, &mut met.record));
        }
        let passes = turn.duties.last_passes(turn.owner, turn.now);
        let copied = passes.last().filter(|pass| pass.objects > 0);
        if walks.is_some() && ahead.is_none() && copied.is_some() {
            let stored = record_of(turn.store);
            let named = (stored.checkpoint).filter(|named| named.session == met.session);
            met.standing = named.map(|named| (named, stored.cut));
            met.pass = copied.copied();
            beside
                .iter()
                .for_each(|op| op.run(&mut turn, &mut met.record));
            let read = turn.duties.read.as_ref().expect("the tenure's record");
            let request = transfer_request(read.value());
            turn.duties.deliver(&request);
            turn.duties.view_at = 0;
        } else if idle {
            let capture = turn.duties.capture.as_mut().expect("the capture policy");
            (capture.publish_due, capture.start_at) = (true, 0);
        }
    };
    let left = probed(look, || {
        requested_with(
            (warm(), transfer_request, never),
            Answer::Commit,
            Built::BOTH,
            deadline(),
            |slot| {
                let duties = slot.as_mut().expect("the duties");
                let capture = duties.capture.as_mut().expect("the capture policy");
                capture.policy = policy_every(NEVER).walking(1).expect("one slot a turn");
            },
            |_| {},
        )
    });
    let met = Rc::into_inner(met).expect("the probe ended with its run");
    (left, met.into_inner())
}

/// A successor that loaded the pass's cut with no suffix behind it would serve object 2 and the first object 3, and
/// would answer missing for object 5. A record that holds object 2 again ahead of the last line fails the case there.
#[test]
fn a_transfer_that_waits_for_a_walking_pass_hands_its_standby_exactly_the_membership_at_the_withdrawal()
 {
    let beside: &[Op] = &[
        Op::Remove(2),
        Op::Fill(5),
        Op::Fill(6),
        Op::Remove(6),
        Op::Remove(3),
        Op::Fill(3),
    ];
    let (left, met) = transfer_over_a_walk(None, beside);
    let pass = met.pass.expect("premise: the request met a pass");
    assert_eq!(met.standing, None, "premise: no checkpoint of the tenure");
    let stopped_fills = (DrainStage::Fills, Some(pass.capture));
    assert_eq!(met.at_stop, Some(stopped_fills), "in its walk");
    assert_eq!(met.dropped, None, "the exit waits for the pass");
    let ended = met.ends.last().map(|end| (end.capture, end.published));
    assert_eq!(ended, Some((pass.capture, Ok(()))));
    assert_eq!(left.status, Some(ExitStatus::Exited));
    let named = left.record.checkpoint.expect("a checkpoint");
    let handed_over = (named.session, named.capture, left.record.cut);
    let waited_for = (met.session, pass.capture, pass.cut);
    assert_eq!(handed_over, waited_for, "the pass's cut");
    assert!(met.record.keys().eq(&[1, 3, 4, 5]), "{:?}", met.record);
    standby_serves_exactly(&left, met.record).unwrap_or_else(|failure| panic!("{failure}"));
}

/// A successor that replayed from the dropped pass's cut over the standing checkpoint would serve object 2 and would
/// answer missing for object 5. A record that lacks object 5 ahead of the last line fails the case there.
#[test]
fn a_transfer_that_drops_a_walking_pass_hands_its_standby_exactly_the_membership_at_the_withdrawal()
{
    let ahead: &[Op] = &[Op::Remove(2), Op::Fill(5), Op::Fill(6)];
    let beside: &[Op] = &[Op::Remove(6), Op::Remove(3), Op::Fill(3), Op::Fill(7)];
    let (left, met) = transfer_over_a_walk(Some(ahead), beside);
    let pass = met.pass.expect("premise: the request met a pass");
    let (named, cut) = met.ahead.expect("premise: a checkpoint stood");
    assert_eq!(met.standing, met.ahead, "premise: it stood at the delivery");
    assert!(named.capture < pass.capture && cut < pass.cut, "{pass:?}");
    assert_eq!(met.dropped, Some(Some(pass.capture)), "dropped in its walk");
    let stopped_fills = (DrainStage::Fills, None);
    assert_eq!(met.at_stop, Some(stopped_fills), "behind the drop");
    let ended = met.ends.last().map(|end| (end.capture, end.published));
    assert_eq!(ended, Some((pass.capture, Err(Unpublished::Dropped))));
    assert_eq!(left.status, Some(ExitStatus::Exited));
    let handed_over = (left.record.checkpoint, left.record.cut);
    assert_eq!(handed_over, (Some(named), cut), "the standing cut");
    assert!(met.record.keys().eq(&[1, 3, 4, 5, 7]), "{:?}", met.record);
    standby_serves_exactly(&left, met.record).unwrap_or_else(|failure| panic!("{failure}"));
}
