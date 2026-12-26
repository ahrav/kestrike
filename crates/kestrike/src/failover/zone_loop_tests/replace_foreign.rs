use crate::failover::records::Host;
use crate::failover::zone_loop::evidence::loss_run;

use super::super::turns::replace_of;
use super::*;

const TICKS: u32 = 60;

fn name(cell: &Cell, named: Option<u32>) {
    plant_volume(cell, 1, |held| held.shard = named.map(shard));
}

#[derive(Debug, PartialEq)]
struct Left {
    receipt: Option<Receipt>,
    receipts: usize,
    spare: Option<(VolumeId, Host)>,
    replacement: Option<VolumeRecord>,
    provider: [usize; 4],
    attaches: usize,
}

fn left(cell: &Cell) -> Left {
    let receipt = receipt(cell, 1);
    let made = receipt.as_ref().and_then(|held| held.phase.volume());
    let provider = &cell.fixture.world.provider;
    let key = Key::Replacement(shard(1));
    Left {
        receipts: cell.store().0.borrow().versions(&key).len(),
        spare: cell.shard(1).spare,
        replacement: made.map(|made| record_of(cell, made)),
        provider: [
            provider.calls,
            provider.reads,
            provider.volume_reads,
            provider.created.len(),
        ],
        attaches: made.map_or(0, |made| attach_requests(cell, made)),
        receipt,
    }
}

fn stands_still(cell: &mut Cell, row: (ShardState, Blocker), unread: u32) {
    name(cell, Some(9));
    let before = left(cell);
    let refused = Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume));
    for tick in 0..TICKS {
        let (survey, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 1).map(|step| (step.verdict, step.replaced));
        let (state, blocker) = state_of(survey.plan(), 1);
        let undecided = matches!(
            state,
            ShardState::VolumeImpaired | ShardState::LossUnconfirmed
        );
        if tick < unread && undecided {
            assert_eq!(step, None, "tick {tick}");
            continue;
        }
        assert_eq!((state, blocker), (row.0, Some(row.1)), "tick {tick}");
        assert_eq!(step, Some((refused, None)), "tick {tick}");
        assert_eq!(left(cell), before, "tick {tick}");
    }
    cell.clean();
}

fn replaces_once(cell: &mut Cell, lost: &Lost) {
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, lost));
    replaced_once(cell, lost, false).unwrap();
    cell.clean();
}

#[test]
fn a_lost_volume_under_another_shard_s_name_gets_no_receipt_and_no_create_until_it_names_its_own() {
    for own in [Some(1), None] {
        let (mut cell, lost) = lost_zone();
        let run = loss_run(cell.bounds.config().loss_ticks);
        let row = (
            ShardState::Replacing { phase: Phase::Open },
            Blocker::ForeignVolume,
        );
        stands_still(&mut cell, row, run);
        assert_eq!((receipt(&cell, 1), calls(&cell)), (None, 0));
        name(&cell, own);
        replaces_once(&mut cell, &lost);
    }
}

#[test]
fn a_receipt_that_stood_ahead_of_another_shard_s_name_stays_as_it_is_and_goes_on_behind_it() {
    let phases: [fn(&Phase) -> bool; 3] = [
        |phase| *phase == Phase::Open,
        |phase| *phase == Phase::Issued,
        |phase| matches!(phase, Phase::Created(_)),
    ];
    for reached in phases {
        let (mut cell, lost) = lost_zone();
        cell.fixture.world.provider.lose = 1;
        let phase = |cell: &Cell| receipt(cell, 1).map(|held| held.phase);
        cell.run_until(80, |cell| phase(cell).as_ref().is_some_and(reached));
        let phase = phase(&cell).unwrap();
        let made = usize::from(phase != Phase::Open);
        assert_eq!(cell.fixture.world.provider.created.len(), made);
        let row = (ShardState::Replacing { phase }, Blocker::ForeignVolume);
        stands_still(&mut cell, row, 0);
        name(&cell, Some(1));
        replaces_once(&mut cell, &lost);
    }
}

#[test]
fn a_loss_beside_an_impaired_volume_writes_its_hold_once_the_record_names_its_own_shard() {
    let open = ShardState::Replacing { phase: Phase::Open };
    for (stood, row) in [
        (
            false,
            (ShardState::ReplacementHeld, Blocker::CorrelatedHold),
        ),
        (true, (open, Blocker::ForeignVolume)),
    ] {
        let (mut cell, lost) = lost_zone();
        cell.fixture.world.volume(volume(2), warning());
        if stood {
            let layout = cell.bounds.config().replacement;
            open_with(&mut cell, &lost, layout, false);
        }
        let run = loss_run(cell.bounds.config().loss_ticks);
        stands_still(&mut cell, row, run);
        name(&cell, Some(1));
        cell.tick();
        assert!(receipt(&cell, 1).is_some_and(|held| held.held), "{stood}");
        assert_eq!(calls(&cell), 0, "{stood}");
    }
}
