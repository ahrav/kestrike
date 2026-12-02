use super::hosts::{self, FAULTED};
use super::oracles::Judged;
use super::*;
use crate::storage::store::sim::Arm;

const ROOTS: [u64; 3] = [1, 2, 3];

fn versions(report: &Report) -> &[ShardRecord] {
    &report.evidence.histories[FAULTED].1
}

fn tenure_of(record: &ShardRecord) -> Tenure {
    owners::tenure_at(crate::failover::retire::Target::of(record))
}

/// When saved-state verification fails on a healthy device, the next incarnation starts cold automatically.
#[test]
fn a_damaged_certified_suffix_block_drops_the_checkpoint_and_the_next_incarnation_serves_cold() {
    for root in ROOTS {
        let config = Config::cold_fallback(root, true);
        let report = run_shared(&config).expect("a run that ends");
        let summary = report.summary();
        let judged = report.evidence.retention[FAULTED].judged;
        assert_eq!(judged, Judged::Passed, "root {root}: {summary}");
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "root {root}: {summary}"
        );
        assert_eq!(report.credit(), Verdict::Pass, "root {root}: {summary}");
        assert_eq!(
            replay(&config, &report.recording()).as_ref(),
            Ok(&report),
            "root {root}"
        );
        let shard = &report.shards[FAULTED];
        assert_eq!(shard.blockers, ["Unloadable(StaleWrite)"], "root {root}");
        // The refusing tenure writes `bump` and `dropped`; `cold` starts with the next tenure's bump and includes
        // its subsequent views.
        let [seed, bump, dropped, cold @ ..] = versions(&report) else {
            panic!("root {root}: {:?}", versions(&report));
        };
        assert_eq!(bump.checkpoint, seed.checkpoint, "root {root}");
        assert_eq!((bump.cut, bump.ancestry), (seed.cut, seed.ancestry));
        let certified = bump.ancestry.as_slice()[0];
        assert!(certified.certified > certified.start, "root {root}");
        let cleared = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Default::default(),
            ..*bump
        };
        assert_eq!(
            *dropped, cleared,
            "root {root}: the drop keeps every other field"
        );
        assert!(!cold.is_empty(), "root {root}");
        for record in cold {
            assert_eq!(record.checkpoint, None, "root {root}");
            assert_eq!(record.attempts, bump.attempts + 1, "root {root}");
            assert_eq!((record.owner, record.active), (bump.owner, bump.active));
        }
        let (refusing, serving) = (tenure_of(bump), tenure_of(&cold[0]));
        let recorded = Dropped {
            shard: shard.placement.shard,
            tenure: refusing,
            checkpoint: seed.checkpoint.expect("a seeded checkpoint"),
            version: report.evidence.shard_versions[FAULTED].1[2],
            cause: crate::oracle::LoadCause::Saved,
        };
        assert_eq!(report.evidence.drops, [recorded], "root {root}");
        let owner = shard.owner;
        assert_eq!(
            shard.activated,
            [(refusing, owner), (serving, owner)],
            "root {root}"
        );
        let [recovered] = &shard.recoveries[..] else {
            panic!("root {root}: {:?}", shard.recoveries);
        };
        assert_eq!(
            (recovered.tenure, recovered.host, recovered.sweep),
            (serving, owner, Some((0, 0))),
            "root {root}: the cold tenure's sweep asked for every object and received none"
        );
        assert_eq!(report.hosts.stale_hits, 0, "root {root}");
        let settle = &report.evidence.settle[FAULTED];
        assert!(
            settle.serving,
            "root {root}: the cold tenure serves when the run ends"
        );
        assert_eq!((settle.blockers, settle.withdrawals), (0, 0), "root {root}");
        assert_eq!((report.takeovers, report.crashes), (0, 0), "root {root}");
        for (at, other) in report.shards.iter().enumerate() {
            if at == FAULTED {
                continue;
            }
            let records = &report.evidence.histories[at].1;
            assert!(
                records
                    .iter()
                    .all(|record| record.checkpoint == records[0].checkpoint),
                "root {root}: shard {} keeps its checkpoint",
                at + 1
            );
            assert_eq!(other.recoveries.len(), 1, "root {root}: shard {}", at + 1);
            assert_eq!(report.evidence.retention[at].judged, Judged::Passed);
        }
    }
}

#[test]
fn an_intact_certified_suffix_block_restores_warm_and_the_record_keeps_its_checkpoint() {
    for root in ROOTS {
        let config = Config::cold_fallback(root, false);
        let report = run_shared(&config).expect("a run that ends");
        let summary = report.summary();
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "root {root}: {summary}"
        );
        assert_eq!(report.credit(), Verdict::Pass, "root {root}: {summary}");
        assert_eq!(
            replay(&config, &report.recording()).as_ref(),
            Ok(&report),
            "root {root}"
        );
        let shard = &report.shards[FAULTED];
        assert!(
            shard.blockers.is_empty(),
            "root {root}: {:?}",
            shard.blockers
        );
        assert_eq!(report.evidence.drops, [], "root {root}");
        let seed = versions(&report)[0];
        for record in versions(&report) {
            assert_eq!(record.checkpoint, seed.checkpoint, "root {root}");
        }
        let [recovered] = &shard.recoveries[..] else {
            panic!("root {root}: {:?}", shard.recoveries);
        };
        // The certified suffix block removes one seeded object, so the warm load restores the remaining objects.
        let restored = u32::from(report.config.shape.objects) - 1;
        assert_eq!(recovered.sweep, Some((restored, restored)), "root {root}");
        assert_eq!(report.hosts.stale_hits, 0, "root {root}");
        assert_eq!(report.evidence.retention[FAULTED].judged, Judged::Passed);
    }
}

#[test]
fn an_altered_drop_fails_the_checkpoint_rule_and_an_altered_cold_recovery_misses_its_witness() {
    let legal = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(hosts::expected(&legal), Verdict::Pass);
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let altered = |edit: Edit<'_>| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    let record = |report: &mut Report, at: usize, edit: &dyn Fn(&mut ShardRecord)| {
        edit(&mut report.evidence.histories[FAULTED].1[at]);
    };
    let seeded = versions(&legal)[0].checkpoint;
    let undropped: Edit<'_> = &|report| {
        report.evidence.histories[FAULTED].1.remove(2);
    };
    let next_tenure: Edit<'_> = &|report| record(report, 2, &|dropped| dropped.attempts += 1);
    let kept_cut: Edit<'_> = &|report| record(report, 2, &|dropped| dropped.cut = 1);
    let ancestry = versions(&legal)[0].ancestry;
    let kept_suffix: Edit<'_> = &|report| record(report, 2, &|dropped| dropped.ancestry = ancestry);
    let other_cap: Edit<'_> = &|report| {
        record(report, 2, &|dropped| {
            dropped.page_cap = dropped.page_cap.saturating_add(1)
        });
    };
    let unnamed_standby: Edit<'_> = &|report| record(report, 2, &|dropped| dropped.standby = None);
    let served: Edit<'_> = &|report| {
        let mut refusing = report.shards[FAULTED].recoveries[0];
        refusing.tenure.a -= 2;
        report.shards[FAULTED].recoveries.insert(0, refusing);
    };
    let elsewhere_activated: Edit<'_> = &|report| {
        report.shards[FAULTED].activated[0].1 = report.shards[FAULTED].standby;
    };
    let unactivated: Edit<'_> = &|report| {
        report.shards[FAULTED].activated.remove(0);
    };
    let checkpoint = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(checkpoint, hosts::CHECKPOINT);
    assert!(
        !legal.config.scenario.plans(),
        "no tenure publishes a checkpoint"
    );
    let behind = 3..versions(&legal).len();
    for at in behind {
        let renamed = altered(&|report| record(report, at, &|cold| cold.checkpoint = seeded));
        let rule = hosts::expected(&renamed).rule();
        assert_eq!(
            rule,
            Some(checkpoint),
            "version {at} names an unpublished checkpoint"
        );
    }
    let drop = |report: &mut Report, edit: &dyn Fn(&mut Dropped)| {
        edit(&mut report.evidence.drops[0]);
    };
    let unrecorded: Edit<'_> = &|report| report.evidence.drops.clear();
    let twice_recorded: Edit<'_> = &|report| {
        let recorded = report.evidence.drops[0];
        report.evidence.drops.push(recorded);
    };
    let other_version: Edit<'_> = &|report| drop(report, &|drop| drop.version += 1);
    let other_tenure: Edit<'_> = &|report| drop(report, &|drop| drop.tenure.a += 2);
    let other_capture: Edit<'_> = &|report| drop(report, &|drop| drop.checkpoint.capture += 1);
    let other_shard: Edit<'_> = &|report| {
        let shard = report.shards[(FAULTED + 1) % report.shards.len()]
            .placement
            .shard;
        drop(report, &|drop| drop.shard = shard);
    };
    let twice_cleared: Edit<'_> = &|report| {
        let (named, cleared) = (versions(report)[1], versions(report)[2]);
        report.evidence.histories[FAULTED]
            .1
            .extend([named, cleared]);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let last = *stored.last().expect("a stored version");
        stored.extend([last + 1, last + 2]);
        let mut second = report.evidence.drops[0];
        second.version = last + 2;
        report.evidence.drops.push(second);
    };
    let orphan: Edit<'_> = &|report| {
        let mut extra = report.evidence.drops[0];
        extra.version = *report.evidence.shard_versions[FAULTED]
            .1
            .last()
            .expect("a version");
        report.evidence.drops.push(extra);
    };
    let unlisted: Edit<'_> = &|report| {
        let mut extra = report.evidence.drops[0];
        extra.shard = crate::net::ownership::Shard::new(u32::MAX).expect("a shard id");
        report.evidence.drops.push(extra);
    };
    let apart: Edit<'_> = &|report| {
        for version in &mut report.evidence.shard_versions[FAULTED].1[2..] {
            *version += 1;
        }
        report.evidence.drops[0].version += 1;
    };
    let edits = [
        (
            "a clear whose store version does not follow the named version",
            apart,
        ),
        (
            "an extra recorded drop at a version that cleared nothing",
            orphan,
        ),
        (
            "an extra recorded drop of a shard with no history",
            unlisted,
        ),
        ("a second recorded clear behind the first", twice_cleared),
        ("a clear with no recorded drop", unrecorded),
        ("a drop recorded twice", twice_recorded),
        ("a drop recorded at another store version", other_version),
        ("a drop recorded for another tenure", other_tenure),
        ("a drop recorded for another checkpoint", other_capture),
        ("a drop recorded for another shard", other_shard),
        ("no drop version", undropped),
        ("a drop at the next attempt", next_tenure),
        ("a drop that keeps the cut", kept_cut),
        ("a drop that keeps the suffix", kept_suffix),
        ("a drop that changes the page cap", other_cap),
        ("a drop that clears the standby", unnamed_standby),
        ("a dropping tenure that recovered", served),
        ("a dropping tenure that never activated", unactivated),
        (
            "a dropping tenure activated on another host",
            elsewhere_activated,
        ),
    ];
    for (name, edit) in edits {
        let rule = hosts::expected(&altered(edit)).rule();
        assert_eq!(rule, Some(checkpoint), "{name}");
    }
    let uncertified: Edit<'_> = &|report| {
        record(report, 1, &|bump| {
            let mut suffix = bump.ancestry.as_slice()[0];
            suffix.certified = suffix.start;
            bump.ancestry = crate::failover::records::Ancestry::new(&[suffix]).expect("one suffix");
        });
    };
    assert_eq!(
        hosts::expected(&altered(uncertified)),
        Verdict::Unrun(hosts::CHECKPOINT_DROPPED),
        "a dropped checkpoint with no certified suffix block"
    );
    let intact = run_shared(&Config::cold_fallback(1, false)).expect("a run that ends");
    assert_eq!(hosts::expected(&intact), Verdict::Pass);
    let mut unserved = intact.clone();
    unserved.shards[FAULTED].recoveries[0].sweep = Some((0, 0));
    unserved.verdicts = unserved.judged();
    assert_eq!(
        hosts::situations(&unserved),
        [(false, hosts::SUFFIX_RESTORED)],
        "a warm recovery that served nothing"
    );
    let reopened = Verdict::Unrun(hosts::COLD_REOPENED);
    let unrecovered: Edit<'_> = &|report| report.shards[FAULTED].recoveries.clear();
    let warm: Edit<'_> = &|report| report.shards[FAULTED].recoveries[0].sweep = Some((0, 1));
    let elsewhere: Edit<'_> = &|report| {
        report.shards[FAULTED].recoveries[0].host = report.shards[FAULTED].standby;
    };
    let limit: Edit<'_> = &|report| {
        drop(report, &|drop| drop.cause = crate::oracle::LoadCause::Limit);
    };
    assert_eq!(
        hosts::situations(&altered(limit)),
        [
            (false, hosts::CHECKPOINT_DROPPED),
            (false, hosts::COLD_REOPENED)
        ],
        "a drop recorded with another cause"
    );
    for (name, edit) in [
        ("no recovery", unrecovered),
        ("a sweep that served an object", warm),
        ("a recovery on another host", elsewhere),
    ] {
        assert_eq!(hosts::expected(&altered(edit)), reopened, "{name}");
    }
    let lost = "a retained entry outside every damage set was lost on host loss";
    let violated = altered(&|report| {
        report.evidence.retention[FAULTED].judged = Judged::Violated(lost);
    });
    assert_eq!(hosts::expected(&violated), reopened);
    assert_eq!(violated.credit().rule(), Some(lost));
}

#[test]
fn a_report_whose_lists_are_reordered_or_cut_credits_no_witness_from_another_shards_row() {
    let legal = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(hosts::expected(&legal), Verdict::Pass);
    let other = (FAULTED + 1) % legal.shards.len();
    let lost = "a retained entry outside every damage set was lost on host loss";
    let mut swapped = legal.clone();
    swapped.evidence.retention[FAULTED].judged = Judged::Violated(lost);
    swapped.evidence.retention.swap(FAULTED, other);
    assert_eq!(swapped.evidence.retention[FAULTED].judged, Judged::Passed);
    assert_eq!(
        hosts::expected(&swapped),
        Verdict::Unrun(hosts::COLD_REOPENED)
    );
    let mut reordered = legal.clone();
    reordered.evidence.retention.swap(FAULTED, other);
    reordered.evidence.histories.swap(FAULTED, other);
    assert_eq!(hosts::situations(&reordered), hosts::situations(&legal));
    let mut moved = legal.clone();
    let standby = moved.shards[FAULTED].standby;
    let last = moved.evidence.histories[FAULTED].1.last_mut();
    last.expect("a version").owner = standby;
    let stall = (FAULTED as u32 + 1, 0, None);
    assert_eq!(hosts::moved_in_stall(&moved, stall), 1);
    moved.evidence.histories.swap(FAULTED, other);
    assert_eq!(hosts::moved_in_stall(&moved, stall), 1);
    moved.evidence.histories.remove(other);
    assert_eq!(hosts::moved_in_stall(&moved, stall), 0);
    let mut unlisted = legal.clone();
    unlisted.evidence.retention.remove(FAULTED);
    assert_eq!(
        hosts::situations(&unlisted),
        [
            (false, hosts::CHECKPOINT_DROPPED),
            (false, hosts::COLD_REOPENED)
        ]
    );
}

#[derive(Debug, Clone, Copy)]
enum Then {
    End,
    Refill(u8),
    RefusedSweep,
    Captured(u8),
    Release,
}

fn hosted_drop(arm: Arm, then: Then, passes: u32) -> Report {
    use crate::storage::warm_sim::{block_unit, region};
    let config = Config::cold_fallback(1, false);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let fill = fleet.config.shape.objects + 1;
        fleet.send(live, FAULTED, fill, Purpose::Sweep);
        fleet.drain(live)?;
        let member = fleet.cells[FAULTED].holder;
        fleet.cells[FAULTED].world.corrupt(block_unit(region()));
        {
            let mut faults = fleet.faults.store.borrow_mut();
            let actor = restarting::owner_actor(member);
            for _ in 0..passes {
                faults.arm_write(actor, Arm::Pass);
            }
            faults.arm_write(actor, arm);
        }
        let serving = live[FAULTED].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        fleet.run_hosts(live, slots)?;
        if matches!(then, Then::End) {
            return Ok(());
        }
        if matches!(then, Then::Release) {
            assert_eq!((fleet.attempts.len(), fleet.drops.len()), (1, 0));
            assert!(
                live[FAULTED].is_none(),
                "no incarnation follows a pending drop"
            );
            assert_eq!(fleet.store.release().len(), 1, "the parked drop");
            return fleet.run_hosts(live, slots);
        }
        let recorded = fleet.drops[0];
        let world = &fleet.cells[FAULTED].world;
        let step = crate::oracle::ownership::Step::Dropped {
            tenure: recorded.tenure,
            cut: world.cut_of(recorded.checkpoint),
        };
        assert!(world.steps.borrow().list.contains(&step), "{step:?}");
        let serving = live[FAULTED].as_mut().expect("the cold tenure");
        let tenure = serving.tenure;
        match then {
            Then::Refill(n) | Then::Captured(n) => {
                assert!(filled(&mut fleet.cells[FAULTED].world, serving, n));
            }
            _ => fleet.refuse_sweep = true,
        }
        if let Then::Captured(n) = then {
            let dropped = fleet.drops[0].checkpoint;
            let world = &mut fleet.cells[FAULTED].world;
            let later = crate::failover::records::NamedCheckpoint {
                capture: dropped.capture + 1,
                ..dropped
            };
            let cut = world.cut_of(later);
            world.record_cut(later, cut);
            let (label, units) = (first(n), (1 << 20, 1 << 21));
            world.events.push(super::super::Event::Captured {
                n,
                label,
                units,
                cut,
            });
            let cut = Some(cut);
            world
                .events
                .push(super::super::Event::Activate { tenure, cut });
        }
        let swept = fleet.recovered(live, FAULTED, tenure, 0, (false, false));
        fleet.refuse_sweep = false;
        swept
    });
    ran.expect("a run that ends")
}

const UNCOMMITTED: Arm = Arm::Timeout { commit: false };
const COMMITTED: Arm = Arm::Timeout { commit: true };

fn drop_write() -> (u32, Report) {
    let uncommitted: Vec<(u32, Report)> = (0..8)
        .map(|passes| (passes, hosted_drop(UNCOMMITTED, Then::End, passes)))
        .filter(|(_, report)| {
            let last = versions(report).last().expect("a seeded record");
            last.checkpoint.is_some() && report.shards[FAULTED].blockers == [STALE]
        })
        .collect();
    let [found] = &uncommitted[..] else {
        panic!("one write of the owner's actor is the drop: {uncommitted:?}");
    };
    found.clone()
}

#[test]
fn a_hosted_drop_that_commits_behind_an_unknown_reply_is_recorded_and_the_next_incarnation_serves_cold()
 {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let (passes, unanswered) = drop_write();
    let boot = unanswered.shards[FAULTED].recoveries[0];
    assert_eq!(unanswered.evidence.drops, []);
    assert_eq!(unanswered.shards[FAULTED].recoveries, [boot]);
    assert_eq!(
        unanswered.evidence.retention[FAULTED].judged,
        Judged::Violated(lost)
    );
    for (arm, then) in [(COMMITTED, Then::End), (Arm::Hold, Then::Release)] {
        let report = hosted_drop(arm, then, passes);
        let shard = &report.shards[FAULTED];
        let records = versions(&report);
        let stored = &report.evidence.shard_versions[FAULTED].1;
        let at = (records.iter())
            .position(|record| record.checkpoint.is_none())
            .expect("a cleared version");
        let (named, cleared) = (&records[at - 1], &records[at]);
        let emptied = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Default::default(),
            ..*named
        };
        assert_eq!(*cleared, emptied, "{arm:?}");
        let refusing = tenure_of(cleared);
        assert!(refusing.a > boot.tenure.a, "the hosts ran at the drop");
        let recorded = Dropped {
            shard: shard.placement.shard,
            tenure: refusing,
            checkpoint: named.checkpoint.expect("the seeded checkpoint"),
            version: stored[at],
            cause: crate::oracle::LoadCause::Saved,
        };
        assert_eq!(report.evidence.drops, [recorded], "{arm:?}");
        assert_eq!(shard.blockers, [STALE], "{arm:?}");
        let judged = report.evidence.retention[FAULTED].judged;
        assert_eq!(judged, Judged::Passed, "{arm:?}");
        let [warm, cold] = &shard.recoveries[..] else {
            panic!("{arm:?}: {:?}", shard.recoveries);
        };
        assert_eq!(*warm, boot, "{arm:?}");
        let serving = Tenure {
            g: refusing.g,
            a: refusing.a + 2,
        };
        assert_eq!(
            (cold.tenure, cold.host, cold.sweep),
            (serving, shard.owner, Some((0, 0))),
            "{arm:?}"
        );
        assert_eq!(records.last().map(|last| last.checkpoint), Some(None));
    }
}

const STALE: &str = "Unloadable(StaleWrite)";

#[test]
fn a_cold_sweep_of_a_dropped_cell_counts_an_object_the_cold_tenure_served() {
    let (passes, _) = drop_write();
    let again = |then: Then| {
        let report = hosted_drop(COMMITTED, then, passes);
        let [.., cold, again] = &report.shards[FAULTED].recoveries[..] else {
            panic!("{then:?}: {:?}", report.shards[FAULTED].recoveries);
        };
        assert_eq!((cold.tenure, cold.sweep), (again.tenure, Some((0, 0))));
        again.sweep
    };
    let fresh = Config::cold_fallback(1, false).shape.objects + 2;
    let refilled = again(Then::Refill(fresh));
    assert_eq!(refilled, Some((0, 1)), "the sweep counts the served object");
    assert_eq!(again(Then::RefusedSweep), None, "a sweep of refused GETs");
    let captured = again(Then::Captured(fresh));
    assert_eq!(captured, Some((1, 1)), "the captured object");
}
