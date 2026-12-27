use super::*;
use crate::storage::IO_UNIT;
use crate::storage::warm_sim::{block_unit, region};

#[test]
fn a_restart_over_a_certified_block_that_reads_blank_drops_the_checkpoint_and_the_next_start_opens_cold()
 {
    let world = World::warm(false);
    let media = world.media.clone().expect("the warm volume's media");
    let at = block_unit(region()) as usize * IO_UNIT;
    let stands = media.borrow()[at..at + IO_UNIT]
        .iter()
        .any(|&byte| byte != 0);
    assert!(stands, "premise: the suffix block stands on the media");
    media.borrow_mut()[at..at + IO_UNIT].fill(0);

    let refused = incarnation(&world, &Link::default(), Drive::plain());
    let refused = refused.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(refused.exit, Exit::Held { .. }),
        "{:?}",
        refused.exit
    );
    assert!(
        matches!(refused.fallback, Some(Fell::Back(Fallback::Dropped(_)))),
        "{:?}",
        refused.fallback
    );
    let record = shard_now(&world.store);
    assert_eq!((record.attempts, record.checkpoint), (5, None));

    let ran = incarnation(&world, &Link::default(), Drive::plain());
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.open, Opening::Cold(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(
        (ending.exit, shard_now(&world.store).attempts),
        (Exit::Stopped, 6)
    );
}
