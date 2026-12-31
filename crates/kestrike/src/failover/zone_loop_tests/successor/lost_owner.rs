use super::*;

use super::super::takeover_fence::{advanced_end, first_at};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Beside {
    Enrolled,
    Restarted,
    LostTogether,
    Recorded,
    AgeGone,
}

fn taken_over_behind(beside: Beside) -> (Cell, Host, Host, Vec<(u64, Vec<Outcome>)>) {
    let (mut cell, standby, reserved) = succeeding(6);
    let owner = cell.shard(1).owner;
    cell.fixture.stopped.insert((reserved.get(), 1));
    cell.fixture.stopped.remove(&(standby.get(), 1));
    if beside == Beside::Recorded {
        cell.unenrolled.push(reserved.get());
    }
    if beside == Beside::Restarted {
        cell.restart();
    }
    let reached = |cell: &Cell| {
        let held = cell.volume(1);
        let enrolled = held.enrolled(reserved).is_some();
        held.live(reserved).is_some() && enrolled == (beside != Beside::Recorded)
    };
    for at in 0..40 {
        if at >= 4 && reached(&cell) {
            break;
        }
        let (survey, named, slot) = tick(&mut cell);
        let steps = kinds(&survey);
        assert!(steps.iter().all(|step| step.0 != "end"), "{steps:?}");
        assert_eq!((named, slot), (Some(standby), Some(reserved)), "{beside:?}");
    }
    assert!(reached(&cell), "{beside:?}: premise");
    cell.lose(owner.get());
    if beside == Beside::LostTogether {
        cell.lose(reserved.get());
    }
    let config = cell.bounds.config();
    let bound = (cell.bounds.fence_us() / config.tick_us) as usize;
    let mut seen = Vec::new();
    for _ in 0..bound {
        let aged = beside == Beside::AgeGone && cell.volume(1).ended(owner);
        let age_us = if aged { None } else { FRESH_US };
        let at = cell.now_us;
        let (_, outcomes) = nominated_tick(&mut cell, standby, age_us);
        seen.push((at, outcomes));
        if cell.volume(1).fenced_beside(standby).is_ok() {
            break;
        }
    }
    (cell, standby, reserved, seen)
}

/// The takeover fence ends the attach of the host the census names in the standby's stead once the owner's host
/// stops reading live, so the standby can take over within the fence's working bound.
#[test]
fn a_standby_displaced_at_its_owner_s_loss_fences_the_host_reserved_in_its_stead_and_takes_over() {
    let arms = [
        Beside::Enrolled,
        Beside::Restarted,
        Beside::LostTogether,
        Beside::Recorded,
        Beside::AgeGone,
    ];
    let read = |beside: Beside| {
        let (cell, standby, reserved, seen) = taken_over_behind(beside);
        let owner = cell.shard(1).owner;
        let fenced = |outcome: &Outcome| {
            let end = Step::End {
                shard: shard(1),
                host: reserved,
                fenced: true,
            };
            outcome.step == end && outcome.verdict == Verdict::Advance
        };
        let overdue = |outcome: &Outcome| outcome.verdict == Verdict::Alarm(Reason::Fence);
        assert_eq!(cell.shard(1).standby, Some(standby), "{beside:?}");
        (
            beside,
            first_at(&seen, advanced_end(owner)).is_some(),
            first_at(&seen, fenced).is_some(),
            first_at(&seen, overdue).is_some(),
            cell.volume(1).fenced_beside(standby),
        )
    };
    let passed = |beside: Beside| (beside, true, true, false, Ok(()));
    assert_eq!(arms.map(read), arms.map(passed));
}
