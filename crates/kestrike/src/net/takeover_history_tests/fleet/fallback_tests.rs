use super::hosts::{self, FAULTED};
use super::oracles::Judged;
use super::*;

const ROOTS: [u64; 3] = [1, 2, 3];

fn versions(report: &Report) -> &[ShardRecord] {
    &report.evidence.histories[FAULTED].1
}

fn tenure_of(record: &ShardRecord) -> Tenure {
    Tenure {
        g: record.generation.get(),
        a: u64::from(record.attempts) * 2,
    }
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
    let named_again: Edit<'_> = &|report| {
        let last = report.evidence.histories[FAULTED].1.len() - 1;
        record(report, last, &|cold| cold.checkpoint = seeded);
    };
    let behind = 3..versions(&legal).len();
    for at in behind {
        for capture in [0, -1, 1] {
            let named = seeded.map(|mut named| {
                named.capture = named.capture.wrapping_add_signed(capture);
                named
            });
            let renamed = altered(&|report| record(report, at, &|cold| cold.checkpoint = named));
            let rule = hosts::expected(&renamed).rule();
            let checkpoint = "a shard record dropped or replaced its named checkpoint";
            assert_eq!(rule, Some(checkpoint), "version {at}, capture {capture:+}");
        }
    }
    let edits = [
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
        ("the seeded checkpoint named again", named_again),
    ];
    let checkpoint = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(checkpoint, hosts::CHECKPOINT);
    for (name, edit) in edits {
        let rule = hosts::expected(&altered(edit)).rule();
        assert_eq!(rule, Some(checkpoint), "{name}");
    }
    let reopened = Verdict::Unrun(hosts::COLD_REOPENED);
    let unrecovered: Edit<'_> = &|report| report.shards[FAULTED].recoveries.clear();
    let warm: Edit<'_> = &|report| report.shards[FAULTED].recoveries[0].sweep = Some((1, 1));
    let elsewhere: Edit<'_> = &|report| {
        report.shards[FAULTED].recoveries[0].host = report.shards[FAULTED].standby;
    };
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
