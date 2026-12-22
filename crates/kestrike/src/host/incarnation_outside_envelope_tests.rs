use super::*;
use crate::host::serve::tests::warm_volume_holding;
use crate::storage::EngineBudgetExceeded;
const REPLAY_BLOCK: usize = 111_556;

fn reserved(end: u64) -> World {
    let (store, media, _) = warm_volume_holding((1, end), false, |replace, _| vec![replace]);
    World {
        store,
        media: Some(media),
        ..World::warm(false)
    }
}

fn refused(world: &World, budget: usize) -> (Exit, EngineBudgetExceeded, Option<Fell>) {
    let drive = Drive {
        budget,
        ..Drive::plain()
    };
    let ran = incarnation(world, &Link::default(), drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let Opening::Refused(Cause::Open(OpenReason::Attach(AttachError::Envelope(exceeded)))) =
        ending.open
    else {
        panic!("{:?}", ending.open);
    };
    (ending.exit, exceeded, ending.fallback)
}

#[test]
fn a_warm_envelope_above_the_engine_budget_faults_each_restart_and_keeps_the_checkpoint() {
    let world = reserved(1);
    let (_, arrays, _) = refused(&world, 1);
    assert_eq!((arrays.used, arrays.limit), (0, 1), "{arrays:?}");
    let short = arrays.requested;
    let (exit, envelope, fallback) = refused(&world, short);
    assert_eq!((envelope.limit, envelope.used), (short, short));
    assert!(envelope.requested > REPLAY_BLOCK, "{envelope:?}");
    let Exit::Fault(text) = &exit else {
        panic!("{exit:?}");
    };
    assert!(text.starts_with("volume attach: Envelope"), "{text}");
    assert_eq!(fallback, Some(Fell::Back(Fallback::Kept)));
    assert_eq!(refused(&world, short), (exit, envelope, fallback));
    let held = short + envelope.requested - 1;
    assert_eq!(refused(&world, held).1.requested, envelope.requested);
    let ran = incarnation(&world, &Link::default(), Drive::plain());
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
}

#[test]
fn outside_probe_prints_the_envelope_of_a_restart_by_its_reserved_end() {
    for end in [1u64, 2, 3, 4, 8, 16, 64] {
        let world = reserved(end);
        let arrays = refused(&world, 1).1.requested;
        let envelope = refused(&world, arrays).1.requested;
        println!("end {end} arrays {arrays} envelope {envelope}");
    }
}
