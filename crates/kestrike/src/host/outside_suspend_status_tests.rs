use super::*;
use crate::failover::report::Withdrawal;

#[test]
fn a_bring_up_that_a_suspend_holds_leaves_a_held_status_that_names_the_suspend() {
    let mut held = 0;
    for at in 1..=READINGS {
        let (world, link) = (World::warm(false), Link::default());
        let passes = Some((at, Passes::Suspend(3_600 * SECOND_US)));
        let ran = start(&world, &link, passes, RecoveryStatus::NO_ATTEMPT);
        let ending = ran.ending.as_ref().expect("the sequence ran");
        if !matches!(ending.exit, Exit::Held { .. }) {
            continue;
        }
        held += 1;
        let taken: Vec<Status> = std::iter::from_fn(|| link.status.take()).collect();
        let left = taken.iter().chain(ending.unpublished.as_deref());
        let named = |status: &Status| {
            let suspend = status
                .entry
                .is_some_and(|entry| entry.withdrawal == Some(Withdrawal::Suspend));
            status.phase == Phase::Held && suspend
        };
        let forms: Vec<_> = left
            .clone()
            .map(|status| (status.phase, status.ended, status.entry.is_some()))
            .collect();
        assert!(left.clone().any(named), "reading {at}: {forms:?}");
    }
    assert!(held > 0, "no suspend held a bring-up");
}
