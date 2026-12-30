//! The exit of a split volume's leading shard, which waits for the ranges that follow it, and the exit of such a range
//! beside it.

use super::*;

/// Whether each withdrawal of `trace` stands behind a reading that every follower is out, as the newest one, with no
/// reading of a failed drain ahead of it.
fn withdraws_behind_the_followers(trace: &[(Input, Step)]) -> bool {
    let withdraws = |(_, step): &(Input, Step)| matches!(step, Step::Withdraw(_));
    let Some(at) = trace.iter().position(withdraws) else {
        return true;
    };
    let said: Vec<Follower> = (trace[..at].iter())
        .filter_map(|(input, _)| match input {
            Input::Follower(said) => Some(*said),
            _ => None,
        })
        .collect();
    said.last() == Some(&Follower::Out) && !said.contains(&Follower::Failed)
}

const LED: [usize; 9] = [
    TICK, LATE, CLEAR, WRITTEN, STRAYED, SETTLED, OUT, DRAINING, FAILED,
];

fn led(kind: ExitKind) -> Orders {
    orders_from(machine(kind).leading(), &LED, |trace| {
        withdraws_behind_the_followers(trace) && withdrawal_follows_the_cut(kind, trace)
    })
}

#[test]
fn every_exit_of_a_leading_shard_withdraws_behind_its_followers_alone_or_ends_by_its_deadline() {
    on_threads(kinds().len(), |at| {
        let kind = kinds()[at];
        let seen = led(kind);
        assert!(seen.withdrew > 0, "{kind:?}: an order withdraws");
        assert_eq!(seen.broken.first(), None, "{kind:?}");
        assert_eq!(seen.unended.first(), None, "{kind:?}: an order ends");
    });
}

/// The planted machine reads no word of a follower: it withdraws beside one that still drains.
#[test]
fn control_a_withdrawal_that_ignores_the_followers_goes_out_beside_a_draining_one() {
    on_threads(kinds().len(), |at| {
        let kind = kinds()[at];
        let seen = with_plant(Plant::FollowerIgnored, || led(kind));
        let beside = seen.broken.iter().any(|trace| {
            let at = left_at(trace).expect("a broken order left the drain");
            trace[at - 1].0 == Input::Follower(Follower::Draining)
        });
        assert!(beside, "W8: {kind:?}");
    });
}

#[test]
fn a_follower_s_failed_drain_resumes_its_leading_shard_in_each_state_ahead_of_the_withdrawal() {
    for kind in kinds() {
        let script = progress(kind);
        for ahead in 0..script.len() {
            let mut planned = machine(kind).leading();
            let _ = run(&mut planned, &script[..ahead]);
            assert_eq!(
                planned.step(Input::Follower(Follower::Failed)),
                Step::Resume(Resume::Cut),
                "{kind:?} behind {ahead} inputs"
            );
        }
    }
}

/// The confirm of a tenure whose log never opened withdraws under W8 as the certify does.
#[test]
fn an_unopened_leading_shard_withdraws_behind_its_followers_alone() {
    let kind = ExitKind::Roll { publish: false };
    let withdraws = Step::Withdraw(Then::Restart);
    for (said, step) in [
        (None, Step::Resume(Resume::Cut)),
        (Some(Follower::Draining), Step::Resume(Resume::Cut)),
        (Some(Follower::Out), withdraws),
    ] {
        let mut planned = unopened(kind).leading();
        let _ = run(&mut planned, &to_unopened(kind));
        assert_eq!(planned.step(Input::Clock(20)), Step::Confirm);
        if let Some(said) = said {
            assert_eq!(planned.step(Input::Follower(said)), Step::Wait);
        }
        let step_taken = planned.step(acknowledged(predecessor_only()));
        assert_eq!(step_taken, step, "{said:?}");
    }
}

/// Whether each withdrawal of `trace` stands behind a reading, newer than the last clock, that the device ended every
/// write, with no reading of a failed one ahead of it.
fn withdraws_with_its_writes_ended(trace: &[(Input, Step)]) -> bool {
    let withdraws = |(_, step): &(Input, Step)| matches!(step, Step::Withdraw(_));
    let Some(at) = trace.iter().position(withdraws) else {
        return true;
    };
    let read = |(input, _): &(Input, Step)| match input {
        Input::Clock(_) => Some(Writes::Open),
        Input::Writes(writes) => Some(*writes),
        _ => None,
    };
    let read: Vec<Writes> = trace[..at].iter().filter_map(read).collect();
    read.last() == Some(&Writes::Ended) && !read.contains(&Writes::Strayed)
}

/// A range that stands down takes the restart's road. Beside a transfer of its leading shard it withdraws under W7 as
/// that transfer does, and beside a restart an open write holds it no longer than it holds any restart.
#[test]
fn a_range_beside_a_move_restarts_with_its_writes_ended_alone() {
    let drawn = [TICK, LATE, CLEAR, WRITTEN, WRITING, STRAYED, SETTLED];
    let beside = || Planned::beside(&session(), 0, deadline());
    assert_eq!(beside(), machine(ExitKind::Restart));
    let rule = |trace: &[(Input, Step)]| {
        withdraws_with_its_writes_ended(trace)
            && withdrawal_follows_the_cut(ExitKind::Restart, trace)
    };
    let moves = orders_from(beside().beside_a_move(), &drawn, rule);
    assert!(moves.withdrew > 0 && moves.held_to_the_deadline > 0);
    assert_eq!(moves.broken.first(), None);
    assert_eq!(moves.unended.first(), None);

    let restarts = orders_from(beside(), &drawn, rule);
    let open = restarts.broken.iter().any(|trace| {
        let at = left_at(trace).expect("a broken order left the drain");
        trace[at - 1].0 == Input::Writes(Writes::Open)
    });
    assert!(open, "a restart withdraws beside an open write");
}
