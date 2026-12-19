//! When a named spare's volume record has `shard = None`, the rejection, the abandon and the flip each raise
//! `Reason::Step(ReconcileError::ForeignVolume)` with no store write, and a restarted loop does not flip to it.

use crate::failover::loss::Phase;
use crate::failover::reconcile::ReconcileError;
use crate::failover::records::{Host, VolumeId, VolumeState};
use crate::failover::report::alarm_tests::controls::slot;
use crate::failover::report::status::{STEP_ERRORS, StepError};
use crate::failover::zone_loop::actuate::{Reason, Verdict, records};
use crate::failover::zone_loop::evidence::loss_run;
use crate::failover::zone_loop::plan::complete_loss;
use crate::failover::zone_loop::replace::Replaced;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_record, shard};
use super::deploy::surveyed_as;
use super::observe::{error, in_use};
use super::rejection::{lost_on_this_tick, spent_writes, step_of};
use super::replace::{
    fail_next_write_to, flipped, lost_zone, named, peer, queue_handoff, receipt, record_of,
};
use super::spend::foreign_instance;
use super::turns::replace_of;

const REFUSED: (Verdict, Option<Replaced>) = (
    Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume)),
    None,
);

/// A lost zone whose shard 1 names its receipt's created volume spare, with `shard` set to `None` on that
/// volume's record.
fn unnamed_spare() -> (Cell, VolumeId, Option<(VolumeId, Host)>) {
    let (mut cell, _) = lost_zone();
    let spare = named(&mut cell);
    plant_record(&cell, spare, |held| held.shard = None);
    let slot = cell.shard(1).spare;
    assert_eq!(slot.map(|(volume, _)| volume), Some(spare));
    (cell, spare, slot)
}

/// Shard 1's `Replace` step must report `REFUSED` regardless of whether the tick has already spent its write.
fn refuses_with_no_write(cell: &mut Cell, lost: Option<VolumeId>) {
    let mut rows = Vec::new();
    for writes in [0, 1] {
        spent_writes(cell, writes);
        let from = cell.fixture.world.events().len();
        let (verdict, replaced) = step_of(cell, 1);
        if let Some(volume) = lost {
            assert!(lost_on_this_tick(cell, volume), "writes {writes}");
        }
        let marks = cell.zone.tried.len();
        rows.push((verdict, replaced, cell.writes_since(from), marks));
    }
    assert_eq!(rows, [(REFUSED.0, REFUSED.1, 0, 0); 2]);
}

/// The count the loop's telemetry holds under the step error label `foreign-volume`.
fn foreign_volume_errors(cell: &Cell) -> u32 {
    cell.zone.telemetry.events.errors[slot(STEP_ERRORS, StepError::ForeignVolume)]
}

fn records_stand(cell: &Cell, spare: VolumeId, slot: Option<(VolumeId, Host)>) {
    let held = record_of(cell, spare);
    assert_eq!((held.state, held.shard), (VolumeState::Fresh, None));
    assert_eq!(cell.shard(1).spare, slot);
    let kept = receipt(cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(spare))));
}

#[test]
fn a_rejected_named_spare_whose_record_names_no_shard_alarms_and_spends_no_write() {
    let (mut cell, spare, slot) = unnamed_spare();
    cell.fixture.world.attach(spare, foreign_instance());
    assert_eq!(step_of(&mut cell, 1), REFUSED, "the foreign row's tick");
    cell.fixture.world.detach(spare, foreign_instance());
    refuses_with_no_write(&mut cell, None);
    assert!(cell.zone.rejected.contains_key(&spare));
    records_stand(&cell, spare, slot);
}

#[test]
fn a_refused_named_spare_s_step_counts_as_a_designation() {
    let (mut cell, spare, slot) = unnamed_spare();
    cell.fixture.world.attach(spare, foreign_instance());
    assert_eq!(step_of(&mut cell, 1), REFUSED);
    queue_handoff(&mut cell);
    let survey = surveyed_as(&mut cell, |_| {});
    assert!(cell.zone.designates(&survey));
    records_stand(&cell, spare, slot);
}

#[test]
fn a_lost_named_spare_whose_record_names_no_shard_alarms_and_keeps_its_receipt() {
    let (mut cell, spare, slot) = unnamed_spare();
    cell.fixture.world.volume(spare, error());
    let refused = (0..40).any(|_| {
        let (_, outcomes) = cell.tick();
        replace_of(&outcomes, 1).is_some_and(|step| (step.verdict, step.replaced) == REFUSED)
    });
    assert!(refused, "the lost spare's abandon returns ForeignVolume");
    refuses_with_no_write(&mut cell, Some(spare));
    records_stand(&cell, spare, slot);
}

#[test]
fn a_refused_named_spare_s_receipt_keeps_the_zone_s_one_replacement_unit() {
    let (mut cell, spare, slot) = unnamed_spare();
    assert_eq!(cell.bounds.config().replacements_inflight_max, 1);
    cell.fixture.world.attach(spare, foreign_instance());
    assert_eq!(step_of(&mut cell, 1), REFUSED);
    let (first, second) = (cell.shard(1).active, cell.shard(2).active);
    cell.fixture.world.volume(first, in_use());
    cell.fixture.world.volume(second, error());
    let needed = loss_run(cell.bounds.config().loss_ticks);
    let mut admitted = 0;
    for tick in 0..40 {
        let (survey, outcomes) = cell.tick();
        assert_eq!(
            replace_of(&outcomes, 2),
            None,
            "tick {tick}: shard 2's step"
        );
        let view = survey.observation().zone.as_ref().unwrap();
        let lost =
            records(view, shard(2)).is_some_and(|held| complete_loss(&held.judgement, needed));
        admitted += usize::from(lost);
    }
    assert!(admitted > 1, "the surveys admit shard 2's loss");
    assert_eq!(receipt(&cell, 2), None);
    records_stand(&cell, spare, slot);
}

/// A loop keeps a rejection in its memory alone, and the rejected spare's record, which names no shard, takes no
/// retired state. A restarted loop therefore holds no rejection of it, and once the foreign attachment is gone its
/// `Replace` step reaches the flip, which refuses the spare on its record (NAME-UNDER-NAMED-SHARD). No tick flips
/// the shard: the step raises `Step(ForeignVolume)` with no store write and no write mark, and waits `Budget` on a
/// tick with no write left. The status counts each refusal under the step error label `foreign-volume`, and the
/// step queues no retirement of the active volume. The shard record, the spare's record and the receipt stand.
#[test]
fn a_restarted_loop_does_not_flip_to_a_rejected_spare_whose_record_names_no_shard() {
    let (mut cell, spare, slot) = unnamed_spare();
    let shard_before = cell.shard(1);
    cell.fixture.world.attach(spare, foreign_instance());
    assert_eq!(step_of(&mut cell, 1), REFUSED, "the foreign row's tick");
    assert!(cell.zone.rejected.contains_key(&spare));
    cell.fixture.world.detach(spare, foreign_instance());
    cell.restart();
    assert!(
        cell.zone.rejected.is_empty(),
        "a restarted loop holds no rejection"
    );
    let counted = foreign_volume_errors(&cell);
    let mut refused = 0;
    for tick in 0..40 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let Some(step) = replace_of(&outcomes, 1) else {
            continue;
        };
        assert_ne!(
            step.replaced,
            Some(Replaced::Flipped),
            "tick {tick}: the restarted loop flips to the spare"
        );
        if (step.verdict, step.replaced) == REFUSED {
            refused += 1;
            assert_eq!(cell.writes_since(from), 0, "tick {tick}: the store writes");
        }
    }
    assert!(refused > 1, "the restarted loop's flip refuses the spare");
    assert_eq!(
        foreign_volume_errors(&cell) - counted,
        refused,
        "the step error label foreign-volume counts each refused flip"
    );
    assert!(
        cell.zone.rejected.is_empty(),
        "the clean listing rejects nothing"
    );
    assert!(
        !(cell.zone.displaced).contains_key(&(shard(1), shard_before.active)),
        "a refused flip queues no retirement of the active volume it left in place"
    );
    let mut rows = Vec::new();
    for writes in [0, 1] {
        spent_writes(&mut cell, writes);
        let from = cell.fixture.world.events().len();
        let (verdict, replaced) = step_of(&mut cell, 1);
        let marks = cell.zone.tried.len();
        rows.push((verdict, replaced, cell.writes_since(from), marks));
    }
    assert_eq!(
        rows,
        [
            (Verdict::Wait(Reason::Budget), None, 0, 0),
            (REFUSED.0, REFUSED.1, 0, 0)
        ],
        "a tick with no write left and a tick with one"
    );
    assert_eq!(cell.shard(1), shard_before, "shard 1's record");
    records_stand(&cell, spare, slot);
}

/// Provisions a volume under shard 2 that shard 2's record names in no role, stores its record as active, and
/// enters its retirement in the loop's `displaced` map with no failed attempt, so the retirement's turn comes
/// behind the unmarked planned steps of the next tick.
fn queued_retirement(cell: &mut Cell) -> VolumeId {
    let volume = VolumeId::new("vol-0d2").unwrap();
    let layout = cell.bounds.config().replacement;
    let provisioned = peer(cell).provision_for(shard(2), volume, layout);
    assert!(provisioned.is_ok(), "{provisioned:?}");
    plant_record(cell, volume, |held| held.state = VolumeState::Active);
    cell.zone.displaced.insert((shard(2), volume), None);
    volume
}

/// FLIP-ENTRY at a budget of one write a tick. Shard 1's `Replace` step reaches its flip with that write, and the
/// retirement of a volume of shard 2 has its turn behind the step. A flip that refuses its spare `ForeignVolume`
/// wrote nothing: the retirement runs on the same tick and the volume reads retired. A flip whose shard write
/// times out uncommitted has written its fence, one new version of the spare's record: the retirement stays
/// queued and the volume reads active at the end of the tick.
#[test]
fn a_refused_flip_leaves_its_write_to_a_later_retirement_and_a_flip_failed_behind_its_fence_keeps_it()
 {
    let mut rows = Vec::new();
    for unnamed in [true, false] {
        let (mut cell, lost) = lost_zone();
        let spare = named(&mut cell);
        let key = Key::Volume(spare);
        if unnamed {
            plant_record(&cell, spare, |held| held.shard = None);
        } else {
            fail_next_write_to(&cell, Key::Shard(shard(1)), None);
        }
        let queued = queued_retirement(&mut cell);
        spent_writes(&mut cell, 1);
        let fenced = cell.store().0.borrow().versions(&key).len();
        let step = step_of(&mut cell, 1);
        assert!(!flipped(&cell, &lost), "unnamed {unnamed}: shard 1 flips");
        rows.push((
            step,
            cell.store().0.borrow().versions(&key).len() - fenced,
            record_of(&cell, queued).state,
            cell.zone.displaced.contains_key(&(shard(2), queued)),
        ));
    }
    let unknown = (Verdict::Wait(Reason::Unknown), None);
    assert_eq!(
        rows,
        [
            (REFUSED, 0, VolumeState::Retired, false),
            (unknown, 1, VolumeState::Active, true)
        ],
        "the step, the spare's fence writes, the queued volume's state and whether its retirement stays queued"
    );
}
