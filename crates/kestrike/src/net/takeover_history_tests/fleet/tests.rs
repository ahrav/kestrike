use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::{Event, Left};
use super::bounds::{LIMITS, Limits, Refused};
use super::oracles::{self, HostUse, Judged, Retention, Settle, Volumes, Watched};
use super::*;
use crate::oracle::Label;
use crate::sim::choice::ChoiceError;

pub(super) fn passing(config: &Config) -> Report {
    let report = run_shared(config).expect("a run inside the limits");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    report
}

pub(super) fn assert_two_swept_recoveries(report: &Report, objects: u32) {
    for shard in &report.shards {
        assert!(shard.blockers.is_empty());
        let order: Vec<bool> = shard.recoveries.iter().map(|r| r.after_crash).collect();
        assert_eq!(order, [false, true]);
        let recovered: Vec<(Tenure, Host)> = (shard.recoveries.iter())
            .map(|recovered| (recovered.tenure, shard.owner))
            .collect();
        assert_eq!(
            report.activated(shard.placement.shard),
            recovered,
            "each recovery activated once"
        );
        for recovered in &shard.recoveries {
            let charged = recovered.share.owners > 1;
            assert_eq!(recovered.peak_bytes > 0, charged, "{recovered:?}");
            assert!(recovered.read_bytes > 0, "{recovered:?}");
            assert_eq!(recovered.sweep, Some((objects, objects)));
            assert!(recovered.rounds <= SETTLE_ROUNDS);
        }
    }
}

/// Six hosts restart their six shards warm with no takeover on roots 1 and 2. Root 2's report is the shared run
/// that `a_run_with_no_credit_or_no_report_stops_the_pinned_case_and_the_root_sweep` reads, so the second root adds
/// no fleet run to the fast tier. The scheduled case runs roots 2 and 3.
#[test]
fn six_hosts_restart_six_shards_warm_with_no_takeover() {
    for root in [1, 2] {
        six_hosts_restart_six_shards_warm_with_no_takeover_on(root);
    }
}

pub(super) fn six_hosts_restart_six_shards_warm_with_no_takeover_on(root: u64) {
    let report = passing(&Config::six(root));
    assert_eq!((report.takeovers, report.crashes), (0, 6));
    let surveyed = Reconciled {
        ticks: 24,
        unnamed: 0,
    };
    assert_eq!(report.reconciled, surveyed);
    let owners: BTreeSet<u64> = (report.shards.iter())
        .map(|shard| shard.owner.get())
        .collect();
    assert_eq!(owners.len(), 6, "each host owns one shard");
    assert_two_swept_recoveries(&report, 8);
    for shard in &report.shards {
        assert_eq!(shard.attempts, 6, "two restarts from E = 4");
        let tenures: Vec<u64> = shard.recoveries.iter().map(|r| r.tenure.a).collect();
        assert_eq!(tenures, [10, 12]);
    }
    let (offered, served) = (report.shards.iter()).fold((0, 0), |sum, shard| {
        (
            sum.0 + shard.neighbour.offered,
            sum.1 + shard.neighbour.served,
        )
    });
    assert_eq!(
        (offered, served),
        (12, 12),
        "two requests in each of six recoveries"
    );
}

#[test]
fn a_live_owner_renews_its_report_window_while_other_shards_recover() {
    let report = passing(&Config::six(1));
    for shard in &report.shards {
        assert!(
            shard.reports as u64 > SETTLE_ROUNDS,
            "shard {} submitted {} Reports",
            shard.placement.shard.get(),
            shard.reports
        );
    }
}

#[test]
fn hosts_that_own_several_shards_in_two_zones_restart_them_warm() {
    hosts_that_own_several_shards_in_two_zones_restart_them_warm_on(1);
}

pub(super) fn hosts_that_own_several_shards_in_two_zones_restart_them_warm_on(root: u64) {
    let report = passing(&Config::dense(root));
    assert_eq!((report.takeovers, report.crashes), (0, 8));
    let surveyed = Reconciled {
        ticks: 64,
        unnamed: 0,
    };
    assert_eq!(report.reconciled, surveyed, "two stand-ins in each zone");
    assert_two_swept_recoveries(&report, 4);
    for shard in &report.shards {
        assert_ne!(shard.owner, shard.standby);
        assert_eq!(shard.owner.get() / 1000, u64::from(shard.placement.zone.0));
        assert_eq!(
            shard.standby.get() / 1000,
            u64::from(shard.placement.zone.0)
        );
        assert!(shard.recoveries.iter().all(|r| r.share.owners == 4));
    }
}

#[test]
fn a_legal_run_earns_credit_only_when_every_shard_restarted_twice_with_no_blocker() {
    for config in [Config::six(1), Config::dense(1)] {
        let report = passing(&config);
        let at = report.shards.len() - 1;
        let shard = format!("shard {}", report.shards[at].placement.shard.get());
        let incomplete = Verdict::Fail(INCOMPLETE, shard);

        let mut blocked = report.clone();
        blocked.shards[at].blockers.push("Refused".into());
        assert_eq!(blocked.credit(), incomplete);

        let mut down = report.clone();
        down.shards[at].recoveries.pop();
        assert_eq!(down.credit(), incomplete);

        let mut unswept = report.clone();
        unswept.shards[at].recoveries[1].sweep = None;
        assert_eq!(unswept.credit(), incomplete);

        let failed = Verdict::Fail(oracles::LATE, "shard 1".into());
        let mut late = report.clone();
        late.verdicts.settles = failed.clone();
        assert_eq!(late.credit(), failed);

        let unrun = Verdict::Unrun(oracles::NO_NEIGHBOUR);
        let mut alone = report.clone();
        alone.verdicts.untouched = unrun.clone();
        assert_eq!(alone.credit(), unrun);

        let mut both = late.clone();
        both.verdicts.one_owner = Verdict::Unrun(oracles::NO_ACTIVATION);
        assert_eq!(both.credit(), failed, "a failure precedes an earlier Unrun");

        let mut unswept_and_blocked = blocked.clone();
        unswept_and_blocked.verdicts.retained = Verdict::Unrun(oracles::UNSWEPT);
        assert_eq!(unswept_and_blocked.credit(), incomplete);

        let mut taken = report.clone();
        taken.takeovers = 1;
        let took_over = Verdict::Fail(TOOK_OVER, "1 owner changes".into());
        assert_eq!(taken.credit(), took_over);

        let mut hostile = report;
        hostile.config = config.hostile(Plant::TwinTenure, 99);
        assert_eq!(hostile.credit(), Verdict::Unrun(HOSTILE));
    }
}

#[test]
fn one_identity_and_its_recorded_choices_replay_to_an_equal_report() {
    let config = Config::six(7);
    let report = passing(&config);
    assert_eq!(run(&config).as_ref(), Ok(&report));
    let recording = report.recording();
    let replayed = replay(&config, &recording).expect("the recording replays");
    assert_eq!((&replayed, replayed.digest()), (&report, report.digest()));
    let other = passing(&Config::six(8));
    assert_ne!(other.tape, report.tape, "another root decides otherwise");
    assert_ne!(other.digest(), report.digest());
    let mut longer = report.clone();
    longer.tape.push(0);
    assert_ne!(
        longer.digest(),
        report.digest(),
        "the digest covers the tape"
    );
}

#[test]
fn the_digest_changes_with_every_part_of_a_report() {
    let report = passing(&Config::six(1));
    let later = Tenure { g: 3, a: 14 };
    type Edit = fn(&mut Report);
    let edits: [(&str, Edit); 21] = [
        ("the takeovers", |r| r.takeovers += 1),
        ("the crashes", |r| r.crashes += 1),
        ("the rounds", |r| r.rounds += 1),
        ("the reconciler ticks", |r| r.reconciled.ticks += 1),
        ("the unnamed standbys", |r| r.reconciled.unnamed += 1),
        ("the decisions", |r| r.decisions += 1),
        ("the actor turns", |r| r.actor_turns += 1),
        ("a shard's owner", |r| {
            r.shards[5].owner = r.shards[5].standby
        }),
        ("a shard's standby", |r| {
            r.shards[5].standby = r.shards[5].owner;
        }),
        ("a shard's attempts", |r| r.shards[5].attempts += 1),
        ("a shard's served requests", |r| {
            r.shards[5].neighbour.served += 1;
        }),
        ("a shard's requested objects", |r| {
            r.shards[5].requested.push(1);
        }),
        ("a shard's Reports", |r| r.shards[5].reports += 1),
        ("a shard's blockers", |r| {
            r.shards[5].blockers.push("Unheld".into());
        }),
        ("a shard's activations", |r| {
            r.evidence.activations.pop();
        }),
        ("a recovery's sweep", |r| {
            r.shards[5].recoveries[1].sweep = Some((8, 7));
        }),
        ("a recovery's rounds", |r| {
            r.shards[5].recoveries[1].rounds += 1;
        }),
        ("a period of a shard's standby wait", |r| {
            r.shards[5].waits.push((2, 0));
        }),
        ("an exit of a shard's standby wait", |r| {
            r.shards[5].wait_exits.push(owners::WaitExit {
                round: 0,
                host: 1006,
                exit: crate::host::Exit::Fault("a device".into()),
            });
        }),
        // No printed line carries a blocker run, so this part reaches the digest through the whole report's hash alone.
        ("a blocker run of the status rows", |r| {
            let blocker = crate::failover::zone_loop::status::Blocker::CensusFull;
            r.recon.runs.push((6, blocker, 1, None));
        }),
        // No printed line carries an outcome row either.
        ("an outcome row of the reconcilers' log", |r| {
            use crate::failover::zone_loop::actuate::{Reason, Verdict};
            use crate::failover::zone_loop::plan::Step;
            let (shard, host) = (r.shards[5].placement.shard, r.shards[5].owner);
            r.recon.outcomes.push(reconcile::Stepped {
                round: 1,
                actor: 6,
                step: Step::Detach { shard, host },
                verdict: Verdict::Wait(Reason::Settling),
                sent: false,
            });
        }),
    ];
    for (part, edit) in edits {
        let mut edited = report.clone();
        edit(&mut edited);
        assert_ne!(edited.digest(), report.digest(), "{part}");
    }
    let mut failing = report.clone();
    failing.verdicts.one_owner = Verdict::Fail(oracles::TWO_OWNERS, "shard 1".into());
    assert_ne!(failing.digest(), report.digest(), "the first verdict");
    let later_verdicts: [Edit; 5] = [
        |r| r.verdicts.keeps_volume = Verdict::Unrun(oracles::NO_CRASH),
        |r| r.verdicts.retained = Verdict::Unrun(oracles::UNSWEPT),
        |r| r.verdicts.settles = Verdict::Unrun(oracles::NO_CRASH),
        |r| r.verdicts.within_share = Verdict::Unrun(oracles::UNCHARGED),
        |r| r.verdicts.untouched = Verdict::Unrun(oracles::NO_NEIGHBOUR),
    ];
    for (at, edit) in later_verdicts.into_iter().enumerate() {
        let mut edited = failing.clone();
        edit(&mut edited);
        assert_eq!(edited.credit(), failing.credit(), "the first failure");
        assert_ne!(edited.digest(), failing.digest(), "verdict {}", at + 2);
    }
    let mut renamed = report.clone();
    renamed.shards[5].recoveries[1].tenure = later;
    assert_ne!(renamed.digest(), report.digest(), "a recovery's tenure");
    let mut charged = report.clone();
    charged.shards[5].recoveries[1].peak_bytes += 1;
    assert_ne!(charged.digest(), report.digest(), "a recovery's peak");
    let mut shared = report.clone();
    shared.shards[5].recoveries[1].share.owners += 1;
    assert_ne!(shared.digest(), report.digest(), "a recovery's share");
}

#[test]
fn a_replay_whose_choices_differ_is_refused_before_the_differing_choice_applies() {
    let config = Config::six(7);
    let recording = passing(&config).recording();
    let refused = |config: &Config, tape: Vec<u8>| {
        let identity = config.identity();
        match replay(config, &Recording { identity, tape }) {
            Err(Stopped::Choice(refusal)) => refusal,
            other => panic!("{other:?}"),
        }
    };

    let other = Config::six(8);
    let stopped = replay(&other, &recording).unwrap_err();
    assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    // A recording of the same configuration under another format tag is refused before its tape is read, an
    // unreadable tape included.
    let earlier = Recording {
        identity: config.identity_tagged(b"fleet-v25"),
        tape: vec![0xff; 3],
    };
    assert_ne!(earlier.identity, config.identity());
    let stopped = replay(&config, &earlier).unwrap_err();
    assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    // For the restart outage cell, replay reports the `fleet-v49-successors` identity mismatch even when the tape is
    // malformed.
    let outage = Config::restart(1, restarting::Cell::Outage);
    let scripted = Recording {
        identity: outage.identity_tagged(b"fleet-v49-successors"),
        tape: vec![0xff; 3],
    };
    assert_ne!(scripted.identity, outage.identity());
    let stopped = replay(&outage, &scripted).unwrap_err();
    assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    // `replay` returns `Stopped::Identity` on an identity mismatch before reading the tape.
    for tag in [
        b"fleet-v108-a-supervisor-core-numbers-each-run-and-a-host-s-agent-receives-the-statuses-its-incarnations-publish"
            .as_slice(),
        b"fleet-v109-a-takeover-waits-for-the-fence-mark-and-retries-at-it",
        b"fleet-v109-a-successor-of-a-hold-carries-the-held-label-and-a-drawn-stall-charges-a-takeover-of-each-shard-its-host-holds",
        b"fleet-v110-a-takeover-waits-for-the-fence-mark-and-a-successor-of-a-hold-carries-the-held-label",
        b"fleet-v110-a-held-successor-s-label-a-drawn-stall-s-takeovers-and-a-recovery-s-second-read-of-its-suffix-s-tail",
        b"fleet-v111-a-takeover-waits-for-the-fence-mark-a-held-successor-s-label-a-drawn-stall-s-takeovers-and-a-recovery-s-second-read-of-its-suffix-s-tail",
        b"fleet-v111-no-nomination-of-a-silent-suspect-heard-again-and-a-returning-cell-s-witness-held-by-its-store-outage",
        b"fleet-v112-a-takeover-waits-for-the-fence-mark-and-no-silent-suspect-heard-again-is-nominated-with-a-returning-cell-s-witness-held-by-its-store-outage",
        b"fleet-v112-a-tenure-s-suffix-step-of-six-blocks-and-a-recovery-read-of-four-blocks-where-the-host-share-admits-it",
        b"fleet-v113-a-takeover-waits-for-the-fence-mark-no-silent-suspect-heard-again-is-nominated-a-returning-cell-s-witness-is-held-by-its-store-outage-and-a-tenure-s-suffix-step-is-six-blocks",
        b"fleet-v113-an-end-of-a-paired-attach-waits-for-the-owner-s-service-and-a-standby-takes-over-at-the-mark-with-no-attempt-of-its-own",
        b"fleet-v114-each-activation-names-how-its-bring-up-ended-and-the-shard-row-holds-the-history-s-judgment",
        b"fleet-v114-a-nomination-starts-the-fence-only-where-the-standby-s-detector-stands-behind-it-at-the-seal",
        b"fleet-v115-a-nomination-starts-the-fence-only-where-the-standby-s-detector-stands-behind-it-at-the-seal-and-each-activation-names-how-its-bring-up-ended",
        b"fleet-v116-each-hold-publishes-the-status-the-product-builds-and-a-held-restart-on-an-impaired-volume-runs-again-with-its-owner-in-place",
        b"fleet-v116-a-nomination-starts-the-fence-only-where-the-standby-s-detector-stands-behind-it-at-the-seal-each-activation-names-how-its-bring-up-ended-no-silent-suspect-heard-again-is-nominated-and-a-returning-cell-s-witness-is-held-by-its-store-outage",
        b"fleet-v117-each-hold-publishes-the-status-the-product-builds-a-held-restart-on-an-impaired-volume-runs-again-with-its-owner-in-place-and-no-silent-suspect-heard-again-is-nominated-while-a-returning-cell-s-witness-is-held-by-its-store-outage",
        b"fleet-v118-each-look-that-ends-a-bring-up-names-the-store-version-of-its-volume-s-record",
        b"fleet-v119-a-duty-exit-names-the-store-version-at-which-its-turn-read-the-owner-s-attach-ended",
        b"fleet-v120-a-duty-exit-names-the-store-version-at-which-its-turn-read-the-owner-s-attach-ended",
        b"fleet-v121-a-duty-exit-names-the-withdrawal-cause-its-tenure-s-authority-held",
        b"fleet-v122-a-duty-exit-names-whether-its-turn-read-the-tenure-s-lapse-verified",
        b"fleet-v123-a-hold-s-row-names-the-first-report-sealed-under-it-and-a-composition-s-hold-reaches-the-agent-through-its-cell",
        b"fleet-v124-a-paused-host-s-clock-runs-on-and-a-flip-request-for-a-tenure-its-record-left-counts-apart-and-each-get-no-watch-judges-counts",
        b"fleet-v125-a-cold-tenure-of-the-drawn-cycles-takes-the-standing-policy-and-no-capture-pass-by-time",
        b"fleet-v125-a-loss-flip-s-fence-dates-its-first-clean-listing-by-the-next-survey-s-time-where-it-dated-it-by-the-listing-s-own-and-a-loss-flip-comes-one-survey-later",
        b"fleet-v126-a-watch-counts-the-record-view-of-a-deposed-tenure-apart-from-the-serving-tenure-s-views",
        b"fleet-v126-a-loss-flip-s-fence-dates-its-first-clean-listing-by-the-next-survey-s-time-where-it-dated-it-by-the-listing-s-own-and-a-loss-flip-comes-one-survey-later",
        b"fleet-v127-a-loss-flip-s-fence-dates-its-first-clean-listing-by-the-next-survey-s-time-where-it-dated-it-by-the-listing-s-own-and-a-loss-flip-comes-one-survey-later",
        b"fleet-v128-a-shard-s-report-names-the-checkpoint-slot-units-that-each-recovery-s-load-read",
    ] {
        let fenceless = Recording {
            identity: config.identity_tagged(tag),
            tape: vec![0xff; 3],
        };
        assert_ne!(fenceless.identity, config.identity());
        let stopped = replay(&config, &fenceless).unwrap_err();
        assert!(matches!(stopped, Stopped::Identity { .. }), "{stopped:?}");
    }

    let mut wider = config;
    wider.shape.hosts = 7;
    let refusal = refused(&wider, recording.tape.clone());
    assert_eq!(
        (refusal.applied, refusal.error),
        (0, ChoiceError::Candidates)
    );

    let mut fuller = config;
    fuller.shape.objects = 9;
    let refusal = refused(&fuller, recording.tape.clone());
    assert_eq!(refusal.error, ChoiceError::Candidates);
    assert_eq!(
        refusal.applied,
        12 + 12 + 2,
        "placement, both orders and one request's shard and round"
    );

    let short = recording.tape[..recording.tape.len() - 32].to_vec();
    assert_eq!(refused(&config, short).error, ChoiceError::Short);
    let long = [&recording.tape[..], &recording.tape[..32]].concat();
    let trailing = refused(&config, long);
    assert_eq!(trailing.error, ChoiceError::Trailing { bytes: 32 });
}

#[test]
fn a_recorded_decision_replayed_among_other_candidates_returns_no_value() {
    let mut recorded = Draws::record(5);
    let picked = recorded.value(draws::NEXT, Tag::Shard, &[1, 2, 3]).unwrap();
    let tape = recorded.finish().unwrap();
    let mut same = Draws::replay(tape.clone());
    assert_eq!(same.value(draws::NEXT, Tag::Shard, &[1, 2, 3]), Ok(picked));
    assert!(same.finish().is_ok());
    let mut other = Draws::replay(tape.clone());
    let refusal = other.value(draws::NEXT, Tag::Shard, &[1, 2]).unwrap_err();
    assert_eq!(
        (refusal.applied, refusal.error),
        (0, ChoiceError::Candidates)
    );
    let mut renamed = Draws::replay(tape.clone());
    let refusal = renamed
        .value(draws::NEXT, Tag::Shard, &[1, 2, 4])
        .unwrap_err();
    assert_eq!(
        (refusal.applied, refusal.error),
        (0, ChoiceError::Candidates),
        "as many candidates with one other value"
    );
    let mut moved = Draws::replay(tape);
    let refusal = moved
        .value(draws::NEIGHBOUR, Tag::Shard, &[1, 2, 3])
        .unwrap_err();
    assert_eq!(refusal.error, ChoiceError::Identity);
}

#[test]
fn a_topology_past_a_limit_is_refused_before_any_draw_or_allocation() {
    let limits = Limits {
        zones: 2,
        partitions: 7,
        hosts: 16,
        shards: 32,
        tenures: 144,
        objects: 50,
        reconcilers: 2,
        requests: 2,
        roles: 64,
    };
    assert_eq!(LIMITS, limits);
    let largest = Shape {
        zones: 2,
        partitions: 7,
        hosts: 16,
        shards: 32,
        objects: 50,
        reconcilers: 2,
        placing: Placing::Drawn,
        cap: 32,
        roles_max: LIMITS.roles,
        share_bytes: 4_194_304,
    };
    assert_eq!(largest.check(), Ok(()));
    type Case = (fn(&mut Shape), Refused);
    let cases: [Case; 21] = [
        (|s| s.zones = 3, Refused::Zones(3)),
        (|s| s.zones = 0, Refused::Zones(0)),
        (|s| s.partitions = 8, Refused::Partitions(8)),
        (|s| s.partitions = 0, Refused::Partitions(0)),
        (|s| (s.partitions, s.hosts) = (7, 6), Refused::Partitions(7)),
        (|s| s.hosts = 17, Refused::Hosts(17)),
        (|s| (s.partitions, s.hosts) = (1, 1), Refused::Hosts(1)),
        (|s| s.shards = 33, Refused::Shards(33)),
        (|s| s.shards = 0, Refused::Shards(0)),
        (|s| s.objects = 51, Refused::Objects(51)),
        (|s| s.objects = 0, Refused::Objects(0)),
        (|s| s.reconcilers = 3, Refused::Reconcilers(3)),
        (|s| s.reconcilers = 0, Refused::Reconcilers(0)),
        (
            |s| s.placing = Placing::Small,
            Refused::Placing(Placing::Small),
        ),
        (|s| s.cap = 0, Refused::Cap(0)),
        (|s| s.cap = 33, Refused::Cap(33)),
        (|s| s.roles_max = 0, Refused::RolesMax(0)),
        (|s| s.roles_max = 65, Refused::RolesMax(65)),
        (|s| s.share_bytes = 0, Refused::ShareBytes(0)),
        (
            |s| s.share_bytes = 4_194_305,
            Refused::ShareBytes(4_194_305),
        ),
        (
            |s| s.placing = Placing::Tiny,
            Refused::Placing(Placing::Tiny),
        ),
    ];
    for (edit, refused) in cases {
        let mut config = Config::six(1);
        config.shape = largest;
        edit(&mut config.shape);
        let stopped = play(&config, || panic!("a draw preceded the shape check"));
        assert_eq!(stopped, Err(Stopped::Shape(refused)));
    }
}

#[test]
fn a_request_count_past_one_peers_allowance_is_refused_before_any_draw() {
    assert_eq!(bounds::requests(0), Ok(()));
    assert_eq!(bounds::requests(2), Ok(()));
    let mut config = Config::six(1);
    config.requests = 3;
    let refused = Err(Stopped::Shape(Refused::Requests(3)));
    let stopped = play(&config, || panic!("a draw preceded the request check"));
    assert_eq!(stopped, refused);
    let identity = config.identity();
    let tape = Vec::new();
    assert_eq!(replay(&config, &Recording { identity, tape }), refused);

    config.requests = 0;
    let none = run(&config).unwrap();
    let unrun = Verdict::Unrun("no request reached an untouched shard during a recovery");
    assert_eq!(none.verdicts.untouched, unrun);
    assert_eq!(none.credit(), unrun);
}

#[test]
fn fleet_plants_share_the_cycle_table_and_take_codes_2_13_to_74_80_to_90_95_to_108_110_and_118_to_121()
 {
    let codes: Vec<u8> = Plant::ALL.iter().map(|plant| plant.code()).collect();
    assert_eq!(
        codes,
        [
            13, 14, 2, 15, 16, 17, 18, 19, 20, 21, 95, 22, 23, 24, 25, 26, 40, 45, 50, 68, 69, 70,
            71, 72, 51, 52, 53, 54, 55, 56, 57, 58, 59, 41, 42, 43, 44, 96, 119, 118, 97, 98, 99,
            100, 101, 102, 103, 104, 110, 105, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 46, 47, 48,
            49, 60, 61, 62, 63, 64, 65, 66, 67, 73, 74, 27, 28, 29, 80, 81, 82, 83, 84, 85, 86, 87,
            88, 89, 106, 90, 107, 108, 120, 121
        ]
    );
    let identities: BTreeSet<String> = (Plant::ALL.iter())
        .map(|plant| Config::six(1).hostile(*plant, 0).identity())
        .chain([Config::six(1).identity()])
        .collect();
    assert_eq!(identities.len(), 94);
}

#[test]
fn the_identity_changes_with_every_field_of_a_configuration() {
    let base = Config::six(1).hostile(Plant::TwinTenure, 0);
    let edits: [fn(&mut Config); 18] = [
        |c| c.root = 2,
        |c| c.shape.zones = 2,
        |c| c.shape.partitions = 2,
        |c| c.shape.hosts = 7,
        |c| c.shape.shards = 5,
        |c| c.shape.objects = 7,
        |c| c.shape.reconcilers = 1,
        |c| c.requests = 3,
        |c| c.profile = Profile::Hostile(Plant::TwinTenure, 1),
        |c| c.shape.placing = Placing::Small,
        |c| c.scenario = hosts::Scenario::HostLoss,
        |c| c.profile = Profile::Arm(faults::Hostile::Clock),
        |c| c.shape.cap = 5,
        |c| c.shape.roles_max = 5,
        |c| c.shape.share_bytes = 24_576,
        |c| c.scenario = hosts::Scenario::Reenroll,
        |c| {
            let cell = super::reconcile::CrashCell::all()[1];
            c.scenario = hosts::Scenario::Crash(cell);
        },
        |c| c.drawn = c.drawn.with(super::cycles::Kind::LinkDelay),
    ];
    let mut identities = BTreeSet::from([base.identity()]);
    for edit in edits {
        let mut config = base;
        edit(&mut config);
        identities.insert(config.identity());
    }
    assert_eq!(identities.len(), 19);
    let cells = super::reconcile::CrashCell::all().into_iter();
    let crashes: BTreeSet<String> = cells
        .map(|cell| Config::crash(1, cell).identity())
        .collect();
    assert_eq!(
        crashes.len(),
        30,
        "each crash-table cell has its own identity"
    );
}

/// On root 1 of `Config::six`, the shard that receives the first GET sent in shard 3's crash episode.
const FIRST_GET_OF_SHARD_3: u32 = 6;

fn verdict<'r>(report: &'r Report, name: &str) -> &'r Verdict {
    let verdicts = report.verdicts.named();
    let found = verdicts.iter().find(|(of, _)| *of == name);
    found.expect("a named verdict").1
}

/// Fast witnesses of the hostile profiles over the legal six-host run on root 1, each its evidence altered as the
/// plant alters a run and judged again by its named check, with the credit naming the failure: a second owner of
/// one of s2's attempts (`TwinTenure`), a generation change with no volume lost (`LossEvidence`), a sweep of s2's
/// restored set one object short (`RestoredEntryMiss`), s2 ended unserved with no blocker (`SilentBlocker`), a share
/// built over one owner on a host with two roles (`WholeShare`), one GET refused by the untouched shard that
/// receives the first GET of s2's crash episode ([`FIRST_GET_OF_SHARD_3`], `NeighborRefusal`), no crash episode
/// (`NoCrashEpisode`) and a skipped sweep (`SkippedSweep`). The scheduled case runs the live profiles
/// ([`hostile_profiles_on`]) on root 1.
#[test]
fn each_hostile_profiles_alteration_of_the_legal_report_fails_or_reads_unrun_through_its_named_check()
 {
    /// One alteration of the legal run's report.
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let legal = passing(&Config::six(1));
    let judged = |edit: &dyn Fn(&mut Report)| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    assert_eq!(judged(&|_| {}).verdicts, legal.verdicts);
    let s2 = 2;
    let last = *legal.evidence.histories[s2].1.last().expect("s2's record");
    let other = (legal.shards.iter())
        .map(|shard| shard.owner)
        .find(|host| *host != last.owner)
        .expect("another owner");
    let shared = (legal.shards.iter())
        .position(|shard| shard.recoveries[0].share.owners > 1)
        .expect("a host with two roles");
    let host = legal.shards[shared].owner;
    let roles = legal.shards[shared].recoveries[0].share.owners;
    let attempt = (last.generation.get(), last.attempts);
    let twin = move |report: &mut Report| {
        let twin = ShardRecord {
            owner: other,
            ..last
        };
        report.evidence.histories[s2].1.push(twin);
    };
    let moved = move |report: &mut Report| {
        let moved = ShardRecord {
            generation: crate::net::ownership::ShardGeneration::new(last.generation.get() + 1)
                .expect("a generation"),
            ..last
        };
        report.evidence.histories[s2].1.push(moved);
    };
    let short = |report: &mut Report| {
        let sweep = &mut report.shards[s2].recoveries[1].sweep;
        let (eligible, _) = sweep.expect("s2's sweep after its crash");
        *sweep = Some((eligible, eligible - 1));
    };
    let silent = |report: &mut Report| {
        let settle = &mut report.evidence.settle[s2];
        (settle.serving, settle.blockers) = (false, 0);
    };
    let whole = move |report: &mut Report| {
        let used = (report.evidence.host_use.iter_mut()).find(|used| used.host == host);
        let used = used.expect("the host's share");
        used.shares.iter_mut().for_each(|share| share.owners = 1);
    };
    let refused = |report: &mut Report| {
        let shard = FIRST_GET_OF_SHARD_3;
        let gets = report.evidence.neighbour_gets.iter_mut();
        let get = gets.into_iter().find(|(of, _)| of.get() == shard);
        get.expect("a GET of the shard").1 = false;
    };
    let eligible = legal.shards[s2].recoveries[1].sweep;
    let eligible = eligible.expect("s2's sweep").0;
    let failing: [(Edit, &str, &str, String); 6] = [
        (
            &twin,
            "one owner per tenure",
            "two hosts own one attempt of a shard",
            format!("shard 3 attempt {attempt:?}"),
        ),
        (
            &moved,
            "volume kept",
            "a generation or an active volume changed with no volume lost",
            "shard 3".to_string(),
        ),
        (
            &short,
            "retained set",
            "a retained entry was not served its exact bytes at the recovered tenure",
            format!("shard 3 served {} of {eligible}", eligible - 1),
        ),
        (
            &silent,
            "settle or blocker",
            "a shard neither serves with a standby nor reports a blocker",
            "shard 3".to_string(),
        ),
        (
            &whole,
            "host share",
            "a host's roles exceed the owners its recovery share divides over",
            format!("host {} roles {roles} owners 1", host.get()),
        ),
        (
            &refused,
            "untouched shards",
            "an untouched shard did not serve a request its object's bytes",
            format!("shard {FIRST_GET_OF_SHARD_3}"),
        ),
    ];
    for (edit, name, rule, location) in failing {
        let report = judged(edit);
        let failed = Verdict::Fail(rule, location);
        assert_eq!(verdict(&report, name), &failed, "{name}");
        assert_eq!(report.credit(), failed, "{name}");
    }

    let uncrashed = |report: &mut Report| {
        report.crashes = 0;
        report.evidence.neighbour_gets.clear();
    };
    let skipped = |report: &mut Report| {
        report.shards[0].recoveries[1].sweep = None;
        report.config.profile = Profile::Hostile(Plant::SkippedSweep, 0);
    };
    // Each row ends with the credit's reason, that of the first open verdict in the order `Verdicts::named` lists
    // the checks: the report with no crash holds three open verdicts, and the volume check's comes first.
    let unrun: [(Edit, &str, &str, &str); 4] = [
        (
            &uncrashed,
            "volume kept",
            "no crash episode ran",
            "no crash episode ran",
        ),
        (
            &uncrashed,
            "settle or blocker",
            "no crash episode ran",
            "no crash episode ran",
        ),
        (
            &uncrashed,
            "untouched shards",
            "no request reached an untouched shard during a recovery",
            "no crash episode ran",
        ),
        (
            &skipped,
            "retained set",
            "the retained-set sweep did not run",
            "the retained-set sweep did not run",
        ),
    ];
    for (edit, name, why, credit) in unrun {
        let report = judged(edit);
        assert_eq!(verdict(&report, name), &Verdict::Unrun(why), "{name}");
        assert_eq!(report.credit(), Verdict::Unrun(credit), "{name}");
    }
}

#[test]
fn a_report_whose_settle_rows_are_not_one_a_shard_fails_the_settle_verdict_and_its_credit() {
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let judged = |legal: &Report, edit: Edit<'_>| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    let rows =
        "the settle rows of a run with no reconciler are not one for each shard of its shape";
    assert_eq!(rows, oracles::SETTLE_ROWS);
    let unrostered = |held: &[u32], shards: u32| {
        let at = format!("settle rows of shards {held:?} in a shape of {shards}");
        Verdict::Fail(rows, at)
    };

    let restarts = passing(&Config::six(1));
    assert_eq!(restarts.config.scenario, hosts::Scenario::Restarts);
    assert_eq!(restarts.verdicts.settles, Verdict::Pass);
    let silent: Edit<'_> = &|report| {
        let settle = &mut report.evidence.settle[2];
        (settle.serving, settle.blockers) = (false, 0);
    };
    let unsettled = Verdict::Fail(oracles::SILENT, "shard 3".to_string());
    assert_eq!(judged(&restarts, silent).credit(), unsettled);
    let removed: Edit<'_> = &|report| {
        silent(report);
        report.evidence.settle.remove(2);
    };
    let copied: Edit<'_> = &|report| {
        silent(report);
        report.evidence.settle[2] = report.evidence.settle[3].clone();
    };
    let doubled: Edit<'_> = &|report| {
        let row = report.evidence.settle[2].clone();
        report.evidence.settle.push(row);
    };
    let emptied: Edit<'_> = &|report| report.evidence.settle.clear();
    let rows = restarts.evidence.settle.len();
    assert_eq!(judged(&restarts, copied).evidence.settle.len(), rows);
    let altered: [(&str, Edit<'_>, &[u32]); 4] = [
        (
            "a silent shard's settle row removed",
            removed,
            &[1, 2, 4, 5, 6],
        ),
        (
            "a copy of shard 4's row in the silent shard's place",
            copied,
            &[1, 2, 4, 4, 5, 6],
        ),
        ("shard 3's row twice", doubled, &[1, 2, 3, 3, 4, 5, 6]),
        ("no settle row", emptied, &[]),
    ];
    for (name, edit, held) in altered {
        let report = judged(&restarts, edit);
        let failed = unrostered(held, 6);
        assert_eq!(verdict(&report, "settle or blocker"), &failed, "{name}");
        assert_eq!(report.credit(), failed, "{name}");
    }
    let beside: Edit<'_> = &|report| {
        silent(report);
        report.evidence.settle.remove(0);
    };
    assert_eq!(
        judged(&restarts, beside).credit(),
        unsettled,
        "a present row's failure beside a missing row"
    );
    let reordered = judged(&restarts, &|report| report.evidence.settle.reverse());
    assert_eq!(
        reordered.verdicts, restarts.verdicts,
        "one row a shard in another order"
    );
    assert_eq!(reordered.credit(), Verdict::Pass);

    let hosted = passing(&Config::host_loss(1));
    assert!(hosted.config.scenario.hosted() && hosted.recon.incarnations.is_empty());
    let unrun = Verdict::Unrun(oracles::NO_RECONCILER);
    assert_eq!(hosted.verdicts.settles, unrun);
    let withdrawn: Edit<'_> = &|report| report.evidence.settle[3].withdrawals = 1;
    let stopped = judged(&hosted, withdrawn);
    assert_eq!(stopped.verdicts.settles.rule(), Some(oracles::WITHDRAWN));
    assert_eq!(stopped.credit().rule(), Some(oracles::WITHDRAWN));
    let cut: Edit<'_> = &|report| {
        withdrawn(report);
        report.evidence.settle.remove(3);
    };
    let shards = hosted.config.shape.shards;
    let held: Vec<u32> = (1..=shards).filter(|&shard| shard != 4).collect();
    let report = judged(&hosted, cut);
    let failed = unrostered(&held, shards);
    assert_eq!(
        report.verdicts.settles, failed,
        "a withdrawn tenure's settle row removed from a host run"
    );
    assert_eq!(report.credit(), failed);
    let reordered = judged(&hosted, &|report| report.evidence.settle.reverse());
    assert_eq!(reordered.verdicts.settles, unrun);
    assert_eq!(reordered.credit(), Verdict::Pass);
}

#[test]
fn a_reconciler_incarnation_logged_in_a_scenario_that_runs_none_selects_no_reconciler_rule() {
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let judged = |legal: &Report, edit: Edit<'_>| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    let hosted = passing(&Config::host_loss(1));
    assert!(!hosted.config.scenario.repairs() && hosted.recon.incarnations.is_empty());
    assert_eq!(hosted.verdicts.census, None);
    let unrun = Verdict::Unrun(oracles::NO_RECONCILER);
    assert_eq!(hosted.verdicts.settles, unrun);
    let logged: Edit<'_> = &|report| report.recon.incarnations.push(1);
    let withdrawn: Edit<'_> = &|report| {
        logged(report);
        report.evidence.settle[3].withdrawals = 1;
    };
    let stopped = Verdict::Fail(oracles::WITHDRAWN, "shard 4 1 tenures".to_string());
    let cut: Edit<'_> = &|report| {
        logged(report);
        report.evidence.settle.remove(3);
    };
    let shards = hosted.config.shape.shards;
    let held: Vec<u32> = (1..=shards).filter(|&shard| shard != 4).collect();
    let at = format!("settle rows of shards {held:?} in a shape of {shards}");
    let unrostered = Verdict::Fail(oracles::SETTLE_ROWS, at);
    let restarts = passing(&Config::six(1));
    assert!(!restarts.config.scenario.repairs() && restarts.recon.incarnations.is_empty());
    let silent: Edit<'_> = &|report| {
        logged(report);
        let settle = &mut report.evidence.settle[2];
        (settle.serving, settle.blockers) = (false, 0);
    };
    let unsettled = Verdict::Fail(oracles::SILENT, "shard 3".to_string());
    let controls: [(&str, &Report, Edit<'_>, (Verdict, Verdict)); 5] = [
        (
            "a host loss's report with a logged incarnation",
            &hosted,
            logged,
            (unrun, Verdict::Pass),
        ),
        (
            "a restart's report with a logged incarnation",
            &restarts,
            logged,
            (Verdict::Pass, Verdict::Pass),
        ),
        (
            "a host loss's report with a logged incarnation and a withdrawn tenure",
            &hosted,
            withdrawn,
            (stopped.clone(), stopped),
        ),
        (
            "a host loss's report with a logged incarnation and a shard's settle row removed",
            &hosted,
            cut,
            (unrostered.clone(), unrostered),
        ),
        (
            "a restart's report with a logged incarnation and a silent shard",
            &restarts,
            silent,
            (unsettled.clone(), unsettled),
        ),
    ];
    let mut routed = Vec::new();
    for (name, legal, edit, (settles, credit)) in controls {
        let report = judged(legal, edit);
        let read = (
            report.verdicts.settles.clone(),
            report.verdicts.census.clone(),
            report.credit(),
        );
        let required = (settles, None, credit);
        routed.extend(Some((name, read)).filter(|(_, read)| *read != required));
    }
    assert!(routed.is_empty(), "{routed:#?}");

    let repaired = passing(&Config::settle(1));
    assert!(repaired.config.scenario.repairs() && !repaired.recon.incarnations.is_empty());
    assert_eq!(repaired.verdicts.settles, Verdict::Pass);
    assert!(repaired.verdicts.census.is_some());
    let unlogged = judged(&repaired, &|report| report.recon.incarnations.clear());
    assert_eq!(
        (unlogged.verdicts.settles.clone(), &unlogged.verdicts.census),
        (Verdict::Unrun(oracles::NO_RECONCILER), &None),
        "a repair's report with no reconciler incarnation logged"
    );
}

#[test]
fn a_restarts_settle_row_is_held_to_the_rounds_of_its_shards_recoveries_behind_a_crash() {
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let judged = |legal: &Report, edit: Edit<'_>| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    let restarts = passing(&Config::six(1));
    assert_eq!(restarts.config.scenario, hosts::Scenario::Restarts);
    let recovered = restarts.shards[2].recoveries[1];
    assert!(recovered.after_crash && recovered.rounds <= SETTLE_ROUNDS);
    assert_eq!(restarts.evidence.settle[2].rounds, [recovered.rounds]);
    let late = SETTLE_ROUNDS + 1;
    let slow: Edit<'_> = &|report| report.shards[2].recoveries[1].rounds = late;
    let emptied: Edit<'_> = &|report| {
        slow(report);
        report.evidence.settle[2].rounds.clear();
    };
    let relabeled: Edit<'_> = &|report| {
        slow(report);
        let shard = report.evidence.settle[2].shard;
        report.evidence.settle[2] = Settle {
            shard,
            ..report.evidence.settle[3].clone()
        };
    };
    let unlisted: Edit<'_> = &|report| report.evidence.settle[2].rounds.clear();
    let surplus: Edit<'_> = &|report| report.evidence.settle[2].rounds.push(1);
    let untimed = "a settle row of a run with no reconciler holds other rounds than its shard's recoveries after a crash";
    assert_eq!(untimed, oracles::UNTIMED);
    let unbacked = Verdict::Fail(untimed, "shard 3".to_string());
    let forms: [(&str, Edit<'_>); 5] = [
        (
            "a recovery past the bound beside its shard's unchanged settle row",
            slow,
        ),
        (
            "a recovery past the bound beside a settle row that holds no rounds",
            emptied,
        ),
        (
            "a recovery past the bound beside a copy of the next shard's row under its shard's id",
            relabeled,
        ),
        (
            "a settle row that holds no rounds beside a recovery inside the bound",
            unlisted,
        ),
        (
            "a settle row that holds one more recovery than its shard's row",
            surplus,
        ),
    ];
    let mut passed = Vec::new();
    for (name, edit) in forms {
        let report = judged(&restarts, edit);
        let read = (report.verdicts.settles.clone(), report.credit());
        let required = (unbacked.clone(), unbacked.clone());
        passed.extend(Some((name, read)).filter(|(_, read)| *read != required));
    }
    assert!(passed.is_empty(), "{passed:#?}");

    let both: Edit<'_> = &|report| {
        slow(report);
        report.evidence.settle[2].rounds = vec![late];
    };
    let failed = Verdict::Fail(oracles::LATE, format!("shard 3 took {late} rounds"));
    let report = judged(&restarts, both);
    assert_eq!(
        (report.verdicts.settles.clone(), report.credit()),
        (failed.clone(), failed),
        "a recovery past the bound that its shard's settle row holds"
    );
    let cut: Edit<'_> = &|report| {
        slow(report);
        report.evidence.settle.remove(3);
    };
    let at = "settle rows of shards [1, 2, 3, 5, 6] in a shape of 6".to_string();
    let unrostered = Verdict::Fail(oracles::SETTLE_ROWS, at);
    let report = judged(&restarts, cut);
    assert_eq!(
        (report.verdicts.settles.clone(), report.credit()),
        (unrostered.clone(), unrostered),
        "another shard's settle row removed beside a recovery past the bound that its row leaves out"
    );
    let booted = judged(&restarts, &|report| {
        report.shards[2].recoveries[0].rounds = late
    });
    assert!(!restarts.shards[2].recoveries[0].after_crash);
    assert_eq!(
        (booted.verdicts.settles.clone(), booted.credit()),
        (Verdict::Pass, Verdict::Pass),
        "a boot recovery, which follows no crash, past the bound"
    );
}

#[test]
fn a_host_runs_settle_row_is_held_to_the_rounds_of_its_shards_recoveries_behind_a_crash() {
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let judged = |legal: &Report, edit: Edit<'_>| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        (report.verdicts.settles.clone(), report.credit())
    };
    let untimed = "a settle row of a run with no reconciler holds other rounds than its shard's recoveries after a crash";
    assert_eq!(untimed, oracles::UNTIMED);
    let unbacked = |shard: u32| {
        let failed = Verdict::Fail(untimed, format!("shard {shard}"));
        (failed.clone(), failed)
    };
    let hosted = passing(&Config::host_loss(1));
    assert!(hosted.config.scenario.hosted() && !hosted.config.scenario.repairs());
    let unrun = Verdict::Unrun(oracles::NO_RECONCILER);
    assert_eq!(hosted.verdicts.settles, unrun);
    let taken = hosted.shards[2].recoveries[1];
    assert!(taken.after_crash);
    let rows = &hosted.evidence.settle;
    assert_eq!(
        (&rows[2].rounds[..], &rows[3].rounds[..]),
        (&[taken.rounds][..], &[][..])
    );
    let withdrawn: Edit<'_> = &|report| report.evidence.settle[2].withdrawals = 1;
    let stopped = Verdict::Fail(oracles::WITHDRAWN, "shard 3 1 tenures".to_string());
    assert_eq!(
        judged(&hosted, withdrawn),
        (stopped.clone(), stopped),
        "a withdrawn tenure of a shard a standby took over"
    );
    let relabeled: Edit<'_> = &|report| {
        withdrawn(report);
        let shard = report.evidence.settle[2].shard;
        report.evidence.settle[2] = Settle {
            shard,
            ..report.evidence.settle[3].clone()
        };
    };
    assert_eq!(
        judged(&hosted, relabeled),
        unbacked(3),
        "that shard's settle row replaced by a copy, under its id, of the row of a shard that no crash reached"
    );
    let late = SETTLE_ROUNDS + 1;
    assert_eq!(
        judged(&hosted, &|report| report.evidence.settle[3]
            .rounds
            .push(late)),
        unbacked(4),
        "a settle row that holds a round its shard's recoveries do not"
    );
    let slow: Edit<'_> = &|report| {
        report.shards[2].recoveries[1].rounds = late;
        report.evidence.settle[2].rounds = vec![late];
    };
    assert_eq!(
        judged(&hosted, slow),
        (unrun, Verdict::Pass),
        "a takeover past the restart's bound that its settle row holds: a host run's settle verdict judges no bound"
    );
}

#[test]
fn a_second_recovery_on_the_tenure_and_host_of_the_first_fails_the_retained_set_and_the_credit() {
    let restarts = passing(&Config::six(1));
    let hosted = passing(&Config::host_loss(1));
    let reports = [
        (
            "a restart's second recovery on the tenure and host of its shard's boot recovery",
            &restarts,
            2,
        ),
        (
            "a host loss's takeover recovery on the tenure and host of its shard's boot recovery",
            &hosted,
            0,
        ),
    ];
    let mut credited = Vec::new();
    for (name, legal, at) in reports {
        let unbacked = Verdict::Fail(oracles::UNSERVED_RECOVERY, format!("shard {}", at + 1));
        assert_eq!(legal.verdicts.retained, Verdict::Pass, "{name}");
        let row = &legal.shards[at];
        let [first, second] = row.recoveries[..] else {
            panic!("{name}: two recoveries: {:?}", row.recoveries);
        };
        let recovered = [(first.tenure, first.host), (second.tenure, second.host)];
        assert_eq!(
            legal.activated(row.placement.shard),
            recovered,
            "{name}: each activated tenure recovered once"
        );
        assert_ne!(first.tenure, second.tenure, "{name}");
        let mut report = legal.clone();
        let again = &mut report.shards[at].recoveries[1];
        (again.tenure, again.host) = (first.tenure, first.host);
        report.verdicts = report.judged();
        assert_eq!(report.evidence, legal.evidence, "{name}");
        let judged = (report.verdicts.retained.clone(), report.credit());
        let required = (unbacked.clone(), unbacked);
        credited.extend(Some((name, judged)).filter(|(_, judged)| *judged != required));
    }
    assert!(credited.is_empty(), "{credited:#?}");
}

type Judgment = (Verdict, Verdict);
type Edit<'e> = &'e dyn Fn(&mut Report);
type Arm<'e> = (&'e str, Edit<'e>, Judgment);

fn retained_and_credit(report: &Report) -> Judgment {
    (report.verdicts.retained.clone(), report.credit())
}

fn misread(legal: &Report, arms: &[Arm<'_>]) -> Vec<(String, Judgment)> {
    let mut misread = Vec::new();
    for (name, edit, required) in arms {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        let judged = retained_and_credit(&report);
        if judged != *required {
            misread.push((name.to_string(), judged));
        }
    }
    misread
}

fn failing(rule: &'static str, shard: u32) -> Judgment {
    let failed = Verdict::Fail(rule, format!("shard {shard}"));
    (failed.clone(), failed)
}

fn unlisted(rows: &[u32]) -> Judgment {
    let at = format!("shard rows {rows:?} of 6 shards");
    let failed = Verdict::Fail(oracles::SHARD_ROWS, at);
    (failed.clone(), failed)
}

fn unborne(shard: u32, tenure: Tenure, ended: BringUp) -> Judgment {
    let at = format!("shard {shard} tenure {tenure:?} {ended:?}");
    let failed = Verdict::Fail(oracles::UNBORNE, at);
    (failed.clone(), failed)
}

fn resweep(report: &mut Report, (at, nth): (usize, usize), sweep: Option<(u32, u32)>) {
    report.shards[at].recoveries[nth].sweep = sweep;
}

fn renumber_the_stored_versions(report: &mut Report, at: usize) {
    let records = report.evidence.histories[at].1.len() as u64;
    report.evidence.shard_versions[at].1 = (1..=records).collect();
}

fn plant_a_drop_ahead(report: &mut Report, at: usize) {
    let (shard, versions) = &report.evidence.histories[at];
    let earliest = report.shards[at].recoveries.iter().map(|r| r.tenure).min();
    assert!(earliest.is_some_and(|tenure| Tenure::INITIAL < tenure));
    let planted = Dropped {
        shard: *shard,
        tenure: Tenure::INITIAL,
        checkpoint: versions[0].checkpoint.expect("the seeded checkpoint"),
        version: 1,
        cause: crate::oracle::LoadCause::Saved,
    };
    report.evidence.drops.push(planted);
}

fn drop_the_checkpoint_of(report: &mut Report, at: usize, tenure: Tenure) {
    plant_a_drop_ahead(report, at);
    let planted = report.evidence.drops.last_mut();
    planted.expect("the planted drop").tenure = tenure;
}

fn names(version: &ShardRecord, tenure: Tenure) -> bool {
    super::owners::tenure_at(crate::failover::retire::Target::of(version)) == tenure
}

fn looks_of(report: &Report, shard: u32, tenure: Tenure) -> Vec<u64> {
    let looks = report.evidence.looks.iter();
    let own = looks.filter(|(of, named, ..)| (of.get(), *named) == (shard, tenure));
    own.map(|&(.., version)| version).collect()
}

fn mark_of(report: &Report, volume: crate::failover::records::VolumeId, host: Host) -> u64 {
    use crate::failover::records::EventKind;
    let mut histories = report.evidence.volume_histories.iter();
    let (_, versions) = histories
        .find(|(of, _)| *of == volume)
        .expect("the volume's history");
    let mut ended = versions.iter().filter(|(_, held)| {
        (held.latest_entry(host)).is_some_and(|(_, entry)| entry.kind == EventKind::Ended)
    });
    let first = ended
        .next()
        .expect("a version that holds the host's entry ended");
    first.0
}

fn relook(report: &mut Report, shard: u32, tenure: Tenure, version: u64) {
    let looks = report.evidence.looks.iter_mut();
    for look in looks.filter(|(of, named, ..)| (of.get(), *named) == (shard, tenure)) {
        look.3 = version;
    }
}

fn look_at_a_replacement(report: &mut Report, shard: u32, tenure: Tenure, host: Host) {
    use crate::failover::records::{EventKind, VolumeId};
    let mut looks = report.evidence.looks.iter_mut();
    let look = looks.find(|(of, named, ..)| (of.get(), *named) == (shard, tenure));
    let look = look.expect("the tenure's look");
    let (lost, version) = (look.2, look.3);
    let replacement = VolumeId::new("vol-0fe").expect("a volume id");
    look.2 = replacement;
    let histories = &mut report.evidence.volume_histories;
    let held = histories.iter().find(|(of, _)| *of == lost);
    let (_, versions) = held.expect("the lost volume's history");
    let attached = versions.iter().find(|(_, held)| {
        (held.latest_entry(host)).is_some_and(|(_, entry)| entry.kind == EventKind::Attach)
    });
    let (_, live) = attached.expect("a version that holds the host's attach live");
    let record = VolumeRecord {
        volume: replacement,
        ..live.clone()
    };
    histories.push((replacement, vec![(version, record)]));
}

fn name_the_replacement_too(report: &mut Report, at: usize, tenure: Tenure) {
    let look = report.evidence.looks.iter().find(|look| look.1 == tenure);
    let replacement = look.expect("the tenure's look").2;
    let (_, versions) = &mut report.evidence.histories[at];
    let named: Vec<usize> = (0..versions.len())
        .filter(|&version| names(&versions[version], tenure))
        .collect();
    assert!(
        named.len() > 1,
        "two versions that name the tenure: {named:?}"
    );
    versions[named[named.len() - 1]].active = replacement;
}

fn unname_the_loaded_checkpoint(report: &mut Report, at: usize, tenure: Tenure) {
    let (_, versions) = &mut report.evidence.histories[at];
    let first = versions.iter_mut().find(|version| names(version, tenure));
    let first = first.expect("a version that names the tenure");
    assert!(first.checkpoint.take().is_some(), "a warm load");
}

fn add_a_seventh_shard_row(report: &mut Report) {
    assert_eq!((report.config.shape.shards, report.shards.len()), (6, 6));
    let mut again = report.shards[0].clone();
    again.placement.shard = crate::net::ownership::Shard::new(7).expect("a shard id");
    report.shards.push(again);
}

fn seventh() -> Judgment {
    unlisted(&[1, 2, 3, 4, 5, 6, 7])
}

fn misread_of_a_planned_handoff() -> Vec<(String, Judgment)> {
    let planned = passing(&Config::planned_handoff(1));
    assert!(!planned.config.scenario.judges("retained set"));
    let [boot] = planned.shards[0].recoveries[..] else {
        panic!("one recovery: {:?}", planned.shards[0].recoveries);
    };
    assert_eq!(boot.sweep, Some((8, 8)));
    assert_eq!(planned.shards[0].unserved, []);
    let unserved = Verdict::Fail(oracles::UNSERVED, "shard 1 served 7 of 8".to_string());
    let unswept = Verdict::Unrun(oracles::UNSWEPT);
    misread(
        &planned,
        &[
            (
                "a planned run's short boot sweep",
                &|report| resweep(report, (0, 0), Some((8, 7))),
                (unserved.clone(), unserved),
            ),
            (
                "a planned run's skipped boot sweep",
                &|report| resweep(report, (0, 0), None),
                (unswept, Verdict::Pass),
            ),
            (
                "an unserved object listed under a tenure whose recovery skipped its sweep",
                &|report| {
                    resweep(report, (0, 0), None);
                    report.shards[0].unserved.push((boot.tenure, 2));
                },
                failing(oracles::UNACCOUNTED, 1),
            ),
            (
                "a shard with no shard row",
                &|report| {
                    report.shards.remove(1);
                },
                unlisted(&[1, 3, 4, 5, 6]),
            ),
            (
                "a shard with a second shard row, which lists no recovery",
                &|report| {
                    let mut again = report.shards[1].clone();
                    again.recoveries.clear();
                    report.shards.push(again);
                },
                unlisted(&[1, 2, 3, 4, 5, 6, 2]),
            ),
            (
                "a shard row under an id above the shape's shards beside a skipped sweep",
                &|report| {
                    add_a_seventh_shard_row(report);
                    resweep(report, (0, 0), None);
                },
                seventh(),
            ),
            (
                "a planned run's shard rows in the other order",
                &|report| report.shards.reverse(),
                unlisted(&[6, 5, 4, 3, 2, 1]),
            ),
        ],
    )
}

fn misread_of_a_damaged_cold_fallback() -> Vec<(String, Judgment)> {
    let cold = passing(&Config::cold_fallback(1, true));
    assert!(cold.config.scenario.judges("retained set"));
    let (fifth, sixth) = (&cold.shards[4], &cold.shards[5]);
    let ([own], [next]) = (&fifth.recoveries[..], &sixth.recoveries[..]) else {
        panic!("one recovery each: {fifth:?} {sixth:?}");
    };
    assert_eq!((own.tenure, own.sweep), (next.tenure, next.sweep));
    assert_ne!(own.host, next.host);
    assert_eq!(
        cold.activated(fifth.placement.shard),
        [(own.tenure, own.host)]
    );
    assert_eq!(fifth.unserved, []);
    let never = Tenure {
        a: own.tenure.a + 2,
        ..own.tenure
    };
    let [dropped] = cold.evidence.drops[..] else {
        panic!("one recorded drop: {:?}", cold.evidence.drops);
    };
    let faulted = &cold.shards[hosts::FAULTED];
    let [reopened] = faulted.recoveries[..] else {
        panic!("one recovery: {:?}", faulted.recoveries);
    };
    assert_eq!(dropped.shard, faulted.placement.shard);
    assert!(dropped.tenure < reopened.tenure);
    assert_eq!(reopened.sweep, Some((0, 0)));
    let lines = &cold.duties.lines;
    assert!(!lines.contains(&(dropped.shard.get(), reopened.tenure)));
    let refused = (
        dropped.shard,
        dropped.tenure,
        reopened.host,
        BringUp::Refused,
    );
    assert!(cold.evidence.activations.contains(&refused));
    assert!(Tenure::INITIAL < own.tenure);
    let undecided: Edit<'_> = &|report| report.shards[0].judged = Judged::Undecided;
    let refiled: Edit<'_> = &|report| report.shards[1].recoveries[0].tenure = never;
    let inconclusive = Verdict::Inconclusive(oracles::INCONCLUSIVE);
    let unswept = Verdict::Unrun(oracles::UNSWEPT);
    misread(
        &cold,
        &[
            (
                "the next shard's recovery in a shard's row, on a host that shard did not activate",
                &|report| {
                    report.shards[4].recoveries = report.shards[5].recoveries.clone();
                },
                failing(oracles::UNSERVED_RECOVERY, 5),
            ),
            (
                "an unserved object listed beside a sweep that served every object",
                &|report| report.shards[4].unserved.push((own.tenure, 2)),
                failing(oracles::UNACCOUNTED, 5),
            ),
            (
                "an unserved object listed under a tenure that holds no recovery",
                &|report| report.shards[4].unserved.push((never, 2)),
                failing(oracles::UNACCOUNTED, 5),
            ),
            (
                "another shard's undecided history alone",
                undecided,
                (inconclusive.clone(), inconclusive),
            ),
            (
                "a shard row under an id above the shape's shards beside an undecided history",
                &|report| {
                    undecided(report);
                    add_a_seventh_shard_row(report);
                },
                seventh(),
            ),
            (
                "a recovery under a tenure its shard did not activate beside another shard's undecided history",
                &|report| {
                    undecided(report);
                    refiled(report);
                },
                failing(oracles::UNSERVED_RECOVERY, 2),
            ),
            (
                "a skipped sweep",
                &|report| resweep(report, (0, 0), None),
                (unswept.clone(), unswept),
            ),
            (
                "a recovery under a tenure its shard did not activate beside another shard's skipped sweep",
                &|report| {
                    resweep(report, (0, 0), None);
                    refiled(report);
                },
                failing(oracles::UNSERVED_RECOVERY, 2),
            ),
            (
                "an unserved object listed under a tenure above a recorded drop whose sweep asked no object",
                &|report| {
                    let unserved = &mut report.shards[hosts::FAULTED].unserved;
                    unserved.push((reopened.tenure, 2));
                },
                failing(oracles::UNACCOUNTED, 4),
            ),
            (
                "the recovery behind a recorded drop refiled under the drop's tenure",
                &|report| {
                    report.shards[hosts::FAULTED].recoveries[0].tenure = dropped.tenure;
                },
                failing(oracles::UNSERVED_RECOVERY, 4),
            ),
            (
                "a cold sweep that asked no object and served one, at a tenure above another shard's recorded drop",
                &|report| {
                    report.evidence.drops[0].tenure = Tenure::INITIAL;
                    resweep(report, (4, 0), Some((0, 1)));
                    unname_the_loaded_checkpoint(report, 4, own.tenure);
                },
                failing(oracles::UNACCOUNTED, 5),
            ),
        ],
    )
}

fn misread_of_a_restart() -> Vec<(String, Judgment)> {
    let restarts = passing(&Config::six(1));
    let rebooted = &restarts.shards[0];
    let [first, last] = rebooted.recoveries[..] else {
        panic!("two recoveries: {:?}", rebooted.recoveries);
    };
    assert_eq!(
        (first.sweep, &rebooted.unserved[..]),
        (Some((8, 8)), &[][..])
    );
    assert_eq!(restarts.evidence.drops, []);
    let unlisted = Tenure {
        a: first.tenure.a + 1,
        ..first.tenure
    };
    assert!((rebooted.recoveries.iter()).all(|r| r.tenure != unlisted));
    misread(
        &restarts,
        &[
            (
                "an unserved object listed under a restart's boot tenure beside its full sweep, above a recorded drop of its shard",
                &|report| {
                    plant_a_drop_ahead(report, 0);
                    report.shards[0].unserved.push((first.tenure, 2));
                },
                failing(oracles::UNACCOUNTED, 1),
            ),
            (
                "an unserved object listed under a tenure that holds no recovery, in a shard with a recorded drop",
                &|report| {
                    plant_a_drop_ahead(report, 0);
                    report.shards[0].unserved.push((unlisted, 2));
                },
                failing(oracles::UNACCOUNTED, 1),
            ),
            (
                "a copy of the first shard row under an id above the shape's shards",
                &add_a_seventh_shard_row,
                seventh(),
            ),
            (
                "a shard row under an id above the shape's shards beside a recovery under a tenure its shard did not activate",
                &|report| {
                    add_a_seventh_shard_row(report);
                    report.shards[1].recoveries[0].tenure = unlisted;
                },
                seventh(),
            ),
            (
                "a recorded drop that names a restart's last serving tenure",
                &|report| drop_the_checkpoint_of(report, 0, last.tenure),
                unborne(1, last.tenure, BringUp::Served),
            ),
            (
                "a restart's two recoveries that exchange their tenures",
                &|report| {
                    let [boot, again] = &mut report.shards[0].recoveries[..] else {
                        panic!("two recoveries");
                    };
                    std::mem::swap(&mut boot.tenure, &mut again.tenure);
                },
                failing(oracles::UNSERVED_RECOVERY, 1),
            ),
        ],
    )
}

fn misread_of_a_drop_behind_a_warm_boot() -> Vec<(String, Judgment)> {
    let cleared = super::fallback_tests::committed_drop();
    let late = &cleared.shards[hosts::FAULTED];
    let ([warm, behind], [recorded]) = (&late.recoveries[..], &cleared.evidence.drops[..]) else {
        panic!(
            "two recoveries and one drop: {late:?} {:?}",
            cleared.evidence.drops
        );
    };
    assert_eq!(recorded.shard, late.placement.shard);
    assert!(warm.tenure < recorded.tenure && recorded.tenure < behind.tenure);
    assert_eq!((warm.sweep, behind.sweep), (Some((7, 7)), Some((0, 0))));
    assert_eq!(late.unserved, []);
    let lines = &cleared.duties.lines;
    let line = |tenure: Tenure| lines.contains(&(recorded.shard.get(), tenure));
    assert!(line(warm.tenure) && !line(behind.tenure), "{lines:?}");
    let refused = (
        recorded.shard,
        recorded.tenure,
        behind.host,
        BringUp::Refused,
    );
    assert!(cleared.evidence.activations.contains(&refused));
    let versions = &cleared.evidence.histories[hosts::FAULTED].1;
    let last = *versions.last().expect("a version of the record");
    assert!(names(&last, behind.tenure));
    let foreign = ShardRecord {
        shard: cleared.evidence.histories[0].0,
        ..last
    };
    assert_ne!(foreign.shard, recorded.shard);
    assert!((versions.iter()).all(|v| !names(v, behind.tenure) || v.checkpoint.is_none()));
    assert_eq!(cleared.verdicts.retained, Verdict::Pass);
    let exited = cleared.credit();
    assert_eq!(exited.rule(), Some(hosts::DUTY_EXIT));
    let passed = (Verdict::Pass, exited.clone());
    let failed = |rule| (failing(rule, 4).0, exited.clone());
    let (at, warm_boot, cold) = (hosts::FAULTED, (hosts::FAULTED, 0), (hosts::FAULTED, 1));
    misread(
        cleared,
        &[
            (
                "an unserved object listed under the warm boot tenure ahead of a recorded drop, beside its full sweep",
                &|report| report.shards[at].unserved.push((warm.tenure, 2)),
                failed(oracles::UNACCOUNTED),
            ),
            (
                "a cold sweep ahead of a recorded drop that asked no object and served one",
                &|report| {
                    resweep(report, warm_boot, Some((0, 1)));
                    unname_the_loaded_checkpoint(report, at, warm.tenure);
                },
                failed(oracles::UNACCOUNTED),
            ),
            (
                "the recovery behind a recorded drop refiled under the drop's tenure, with no object asked and one served",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    report.shards[at].recoveries[1].tenure = recorded.tenure;
                },
                failed(oracles::UNSERVED_RECOVERY),
            ),
            (
                "a sweep above a recorded drop that asked one object and served two",
                &|report| resweep(report, cold, Some((1, 2))),
                failed(oracles::UNACCOUNTED),
            ),
            (
                "a cold sweep above a recorded drop that asked and served one object",
                &|report| resweep(report, cold, Some((1, 1))),
                failed(oracles::UNACCOUNTED),
            ),
            (
                "a cold sweep above a recorded drop that asked and served one object, beside a second history row of its shard",
                &|report| {
                    resweep(report, cold, Some((1, 1)));
                    let again = report.evidence.histories[at].clone();
                    report.evidence.histories.push(again);
                },
                failed(oracles::UNSOURCED),
            ),
            (
                "a cold sweep above a recorded drop that asked and served one object, behind another shard's record in its shard's history",
                &|report| {
                    resweep(report, cold, Some((1, 1)));
                    report.evidence.histories[at].1.insert(0, foreign);
                    renumber_the_stored_versions(report, at);
                },
                failed(oracles::UNSOURCED),
            ),
            (
                "a sweep above a recorded drop that asked and served one object, with an unserved object listed under its tenure",
                &|report| {
                    resweep(report, cold, Some((1, 1)));
                    report.shards[at].unserved.push((behind.tenure, 2));
                },
                failed(oracles::UNACCOUNTED),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one, with an unserved object listed under its tenure",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    report.shards[at].unserved.push((behind.tenure, 2));
                },
                failed(oracles::UNACCOUNTED),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one",
                &|report| resweep(report, cold, Some((0, 1))),
                passed.clone(),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one, beside an identical second history row of its shard",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    let again = report.evidence.histories[at].clone();
                    report.evidence.histories.push(again);
                },
                failed(oracles::UNSOURCED),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one, with another shard's record appended to its shard's history",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    report.evidence.histories[at].1.push(foreign);
                    renumber_the_stored_versions(report, at);
                },
                failed(oracles::UNSOURCED),
            ),
            (
                "the one history row of a shard that holds a recovery above a recorded drop taken out of the report",
                &|report| {
                    report.evidence.histories.remove(at);
                },
                failed(oracles::UNSOURCED),
            ),
            (
                "a cold sweep above a recorded drop, with each stored version of its shard numbered one higher",
                &|report| {
                    let stored = report.evidence.shard_versions[at].1.iter_mut();
                    stored.for_each(|version| *version += 1);
                },
                failed(oracles::UNSOURCED),
            ),
            (
                "the one history row of a shard with no recorded drop taken out of the report",
                &|report| {
                    report.evidence.histories.remove(0);
                },
                passed.clone(),
            ),
            (
                "the one history row of a shard whose recovery above its recorded drop is left out beside its activation",
                &|report| {
                    report.shards[at].recoveries.remove(1);
                    let named = (report.shards[at].placement.shard, behind.tenure);
                    let logged = &mut report.evidence.activations;
                    logged.retain(|&(shard, tenure, _, _)| (shard, tenure) != named);
                    report.evidence.histories.remove(at);
                },
                passed.clone(),
            ),
            (
                "a second history row of a shard with no recorded drop",
                &|report| {
                    let again = report.evidence.histories[0].clone();
                    report.evidence.histories.push(again);
                },
                passed.clone(),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one, at a tenure that no version of the record names",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    let (_, versions) = &mut report.evidence.histories[at];
                    versions.retain(|version| !names(version, behind.tenure));
                    renumber_the_stored_versions(report, at);
                },
                failed(oracles::UNACCOUNTED),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one, at a tenure whose later version alone names no checkpoint",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    let (_, versions) = &mut report.evidence.histories[at];
                    let first = versions.iter_mut().find(|v| names(v, behind.tenure));
                    let first = first.expect("a version that names the tenure");
                    first.checkpoint = Some(recorded.checkpoint);
                    versions.push(last);
                    renumber_the_stored_versions(report, at);
                },
                failed(oracles::UNACCOUNTED),
            ),
            (
                "the cold recovery behind a recorded drop, whose tenure has no recovery line, refiled under the warm boot tenure and host",
                &|report| {
                    let refiled = &mut report.shards[at].recoveries[1];
                    (refiled.tenure, refiled.host) = (warm.tenure, warm.host);
                },
                failed(oracles::UNSERVED_RECOVERY),
            ),
            (
                "a warm boot recovery whose line a serving turn read left out",
                &|report| {
                    report.shards[at].recoveries.remove(0);
                },
                failed(oracles::UNSERVED_RECOVERY),
            ),
            (
                "a cold recovery that served no object left out",
                &|report| {
                    report.shards[at].recoveries.remove(1);
                },
                failed(oracles::UNSERVED_RECOVERY),
            ),
            (
                "a cold recovery that served no object left out beside its tenure's activation",
                &|report| {
                    report.shards[at].recoveries.remove(1);
                    let logged = &mut report.evidence.activations;
                    logged.retain(|&(shard, tenure, ..)| {
                        (shard, tenure) != (recorded.shard, behind.tenure)
                    });
                },
                passed.clone(),
            ),
            (
                "a sweep above a recorded drop that asked no object and served one, at a tenure whose later version names a checkpoint",
                &|report| {
                    resweep(report, cold, Some((0, 1)));
                    report.evidence.histories[at].1.push(ShardRecord {
                        checkpoint: Some(recorded.checkpoint),
                        ..last
                    });
                    renumber_the_stored_versions(report, at);
                },
                passed,
            ),
        ],
    )
}

fn misread_of_a_host_loss() -> Vec<(String, Judgment)> {
    let hosted = passing(&Config::host_loss(1));
    let sweeps = hosted.shards[0].recoveries.iter().map(|r| r.sweep);
    assert_eq!(sweeps.collect::<Vec<_>>(), [Some((8, 8)), Some((7, 7))]);
    assert_eq!(hosted.activated_at(0).len(), 2);
    let boot = hosted.shards[0].recoveries[0].tenure;
    assert_eq!(hosted.shards[0].placement.shard.get(), 1);
    assert!(hosted.duties.lines.contains(&(1, boot)));
    let without_the_boot: Edit<'_> = &|report| {
        report.shards[0].recoveries.remove(0);
    };
    let entry = (hosted.evidence.activations.iter())
        .position(|(of, tenure, ..)| (of.get(), *tenure) == (1, boot));
    let entry = entry.expect("the boot tenure's activation");
    let booted = hosted.shards[0].recoveries[0].host;
    let mark = mark_of(&hosted, hosted.shards[0].placement.volume, booted);
    let swept = looks_of(&hosted, 1, boot);
    assert!(
        matches!(swept[..], [look] if look < mark),
        "{swept:?} ahead of {mark}"
    );
    misread(
        &hosted,
        &[
            (
                "a boot recovery left out beside an activation that names the boot tenure's bring-up fenced",
                &|report| {
                    without_the_boot(report);
                    report.evidence.activations[entry].3 = BringUp::Fenced;
                },
                unborne(1, boot, BringUp::Fenced),
            ),
            (
                "that report with the boot tenure's look moved to the version that ended its host's attach",
                &|report| {
                    without_the_boot(report);
                    report.evidence.activations[entry].3 = BringUp::Fenced;
                    relook(report, 1, boot, mark);
                },
                (Verdict::Pass, Verdict::Pass),
            ),
            (
                "a boot recovery left out beside an activation that names the boot tenure's bring-up crashed",
                &|report| {
                    without_the_boot(report);
                    report.evidence.activations[entry].3 = BringUp::Crashed;
                },
                failing(oracles::UNOPENED_LINE, 1),
            ),
            (
                "a host loss's two recoveries in the other order",
                &|report| report.shards[0].recoveries.reverse(),
                failing(oracles::UNSERVED_RECOVERY, 1),
            ),
            (
                "a boot recovery left out",
                without_the_boot,
                failing(oracles::UNSERVED_RECOVERY, 1),
            ),
            (
                "a boot recovery left out beside an activation that names the boot tenure deposed before its session opened",
                &|report| {
                    without_the_boot(report);
                    report.evidence.activations[entry].3 = BringUp::Deposed;
                },
                failing(oracles::UNOPENED_LINE, 1),
            ),
            (
                "a boot recovery left out beside activations that leave the boot tenure's entry out",
                &|report| {
                    without_the_boot(report);
                    let logged = &mut report.evidence.activations;
                    logged.retain(|&(shard, tenure, _, _)| (shard.get(), tenure) != (1, boot));
                },
                failing(oracles::UNOPENED_LINE, 1),
            ),
        ],
    )
}

fn misread_of_a_deposed_bring_up() -> Vec<(String, Judgment)> {
    let reread = passing(&Config::impaired_reread(1));
    let at = hosts::FAULTED;
    let shard = reread.shards[at].placement.shard;
    let entries = &reread.evidence.activations;
    let fenced: Vec<usize> = (0..entries.len())
        .filter(|&entry| entries[entry].3 == BringUp::Fenced)
        .collect();
    let [fenced] = fenced[..] else {
        panic!("one fenced bring-up: {entries:?}");
    };
    let (of, deposed, host, _) = entries[fenced];
    assert_eq!(of, shard);
    let drops = &reread.evidence.drops;
    assert!(
        drops
            .iter()
            .all(|drop| (drop.shard, drop.tenure) != (shard, deposed))
    );
    assert_eq!(reread.shards[at].recoveries.len(), 2);
    let own = reread.shards[at].recoveries[1].tenure;
    assert!(reread.duties.lines.contains(&(shard.get(), own)));
    let (_, versions) = &reread.evidence.histories[at];
    let named = versions.iter().find(|version| names(version, deposed));
    let named = named.expect("a version that names the fenced tenure");
    let mark = mark_of(&reread, named.active, named.owner);
    let looked = looks_of(&reread, shard.get(), deposed);
    assert!(
        mark > 1 && matches!(looked[..], [look] if mark <= look),
        "{looked:?} behind {mark}"
    );
    let refiled: Edit<'_> = &|report| {
        report
            .duties
            .lines
            .retain(|line| *line != (shard.get(), own));
        let served = &mut report.shards[at].recoveries[1];
        (served.tenure, served.host) = (deposed, host);
    };
    misread(
        &reread,
        &[
            (
                "a recovery refiled under a tenure whose bring-up the takeover fence ended, with its own tenure's recovery line taken out",
                refiled,
                failing(oracles::UNSERVED_RECOVERY, shard.get()),
            ),
            (
                "a recovery refiled under a tenure that a takeover deposed before its session opened, with its own tenure's recovery line taken out",
                &|report| {
                    refiled(report);
                    report.evidence.activations[fenced].3 = BringUp::Deposed;
                },
                failing(oracles::UNSERVED_RECOVERY, shard.get()),
            ),
            (
                "the look of the tenure the fence ended, moved to the version ahead of the one that ended its host's attach",
                &|report| relook(report, shard.get(), deposed, mark - 1),
                unborne(shard.get(), deposed, BringUp::Fenced),
            ),
            (
                "the look of the tenure the fence ended, taken at a replacement volume whose record of that version holds the host's attach live",
                &|report| look_at_a_replacement(report, shard.get(), deposed, host),
                unborne(shard.get(), deposed, BringUp::Fenced),
            ),
            (
                "that look, with the tenure's last version naming the replacement volume and its earlier versions the lost volume",
                &|report| {
                    look_at_a_replacement(report, shard.get(), deposed, host);
                    name_the_replacement_too(report, at, deposed);
                },
                (
                    unborne(shard.get(), deposed, BringUp::Fenced).0,
                    Verdict::Fail(
                        "a tenure's serving duties ended at an exit its scenario does not script",
                        format!(
                            "shard {} tenure {deposed:?} exit Rerun(RecordedHolder)",
                            shard.get()
                        ),
                    ),
                ),
            ),
            (
                "the look of the tenure the fence ended left out",
                &|report| {
                    let looks = &mut report.evidence.looks;
                    looks.retain(|&(of, tenure, ..)| (of, tenure) != (shard, deposed));
                },
                unborne(shard.get(), deposed, BringUp::Fenced),
            ),
        ],
    )
}

fn misread_of_an_incarnation_with_no_session() -> Vec<(String, Judgment)> {
    use super::restarting::{Ending, Takeover};
    let taken = passing(&Config::takeover(1, Takeover::Outage));
    let log = &taken.degraded.restarts.incarnations;
    let last = log.last().expect("an incarnation");
    let Ending::Tenure { tenure, .. } = last.ending else {
        panic!("the last incarnation served: {last:?}");
    };
    let at = format!("shard {} tenure {tenure:?}", last.shard);
    let failed = Verdict::Fail(oracles::UNOPENED_SERVED, at);
    let log_the_last_as = |report: &mut Report, ending: Ending| {
        let log = &mut report.degraded.restarts.incarnations;
        log.last_mut().expect("an incarnation").ending = ending;
    };
    let mut discarded = taken.clone();
    log_the_last_as(&mut discarded, Ending::Discarded);
    assert_eq!(discarded.judged().retained, failed);
    misread(
        &taken,
        &[(
            "the last incarnation of a takeover behind an outage logged with no session",
            &|report| log_the_last_as(report, Ending::Unopened),
            (failed.clone(), failed.clone()),
        )],
    )
}

fn misread_of_a_checkpoint_of_no_entry() -> Vec<(String, Judgment)> {
    let (emptied, _) = super::driven::taken_over_from_no_entry();
    let taken = emptied.shards[0].recoveries[1];
    assert_eq!(taken.sweep, Some((0, 0)));
    assert_eq!(retained_and_credit(emptied), (Verdict::Pass, Verdict::Pass));
    let (shard, versions) = &emptied.evidence.histories[0];
    let loaded = versions.iter().find(|version| names(version, taken.tenure));
    let unnamed = ShardRecord {
        checkpoint: None,
        ..*loaded.expect("a version that names the tenure")
    };
    let foreign = ShardRecord {
        shard: emptied.evidence.histories[1].0,
        ..unnamed
    };
    let boot = emptied.shards[0].recoveries[0].tenure;
    let unauthorized = Verdict::Fail(oracles::UNAUTHORIZED, format!("shard 1 tenure {boot:?}"));
    let served_one: Edit<'_> = &|report| {
        plant_a_drop_ahead(report, 0);
        resweep(report, (0, 1), Some((0, 1)));
    };
    misread(
        emptied,
        &[
            (
                "a sweep above a recorded drop, at a tenure that loaded a checkpoint of no entry, that asked no object and served one",
                served_one,
                failing(oracles::UNACCOUNTED, 1),
            ),
            (
                "that sweep, behind another shard's record in the shard's history that names the tenure and no checkpoint",
                &|report| {
                    served_one(report);
                    report.evidence.histories[0].1.insert(0, foreign);
                    renumber_the_stored_versions(report, 0);
                },
                failing(oracles::UNSOURCED, 1),
            ),
            (
                "that sweep, behind a record that no store version backs and that names the tenure and no checkpoint",
                &|report| {
                    served_one(report);
                    report.evidence.histories[0].1.insert(0, unnamed);
                },
                failing(oracles::UNSOURCED, 1),
            ),
            (
                "that sweep, behind a second history row of the shard that names the tenure and no checkpoint",
                &|report| {
                    served_one(report);
                    report.evidence.histories.insert(0, (*shard, vec![unnamed]));
                },
                (failing(oracles::UNSOURCED, 1).0, unauthorized),
            ),
        ],
    )
}

#[test]
fn a_bring_up_that_reads_another_end_than_its_history_fails_the_retained_set_and_the_credit() {
    use BringUp::{Crashed, Deposed, Fenced, Opened, Refused, Rising, Served};
    let unborne_rule = "an activation names an end of its bring-up that the report's histories and logs do not bear out";
    assert_eq!(unborne_rule, oracles::UNBORNE);
    let cold = passing(&Config::cold_fallback(1, true));
    let crashed = super::host_tests::crashed_inside_a_rise();
    let mut misread = Vec::new();
    for (base, held, readings) in [
        (
            &cold,
            Refused,
            &[Rising, Crashed, Deposed, Fenced, Opened, Served][..],
        ),
        (&crashed, Crashed, &[Refused, Served][..]),
    ] {
        let entries = &base.evidence.activations;
        let of_held: Vec<usize> = (0..entries.len())
            .filter(|&at| entries[at].3 == held)
            .collect();
        let [at] = of_held[..] else {
            panic!("one bring-up that reads {held:?}: {entries:?}");
        };
        let (shard, tenure, ..) = entries[at];
        assert_eq!(base.verdicts.retained, Verdict::Pass, "{held:?}");
        for &reading in readings {
            let mut report = base.clone();
            report.evidence.activations[at].3 = reading;
            let required = match reading {
                Served => failing(oracles::UNSERVED_RECOVERY, shard.get()),
                _ => unborne(shard.get(), tenure, reading),
            };
            report.verdicts = report.judged();
            let judged = retained_and_credit(&report);
            if judged != required {
                misread.push((held, reading, judged));
            }
        }
    }
    let faulted = cold.shards[hosts::FAULTED].placement.shard;
    let refused = (cold.evidence.activations.iter()).position(|(.., ended)| *ended == Refused);
    let refused = refused.expect("the refused bring-up");
    let (_, dropped, host, _) = cold.evidence.activations[refused];
    let mut opened = cold.clone();
    opened.evidence.activations[refused].3 = Opened;
    opened.duties.lines.push((faulted.get(), dropped));
    opened.evidence.losses.hosts.push((faulted.get(), host));
    let six = passing(&Config::six(1));
    let mut rowless = Vec::new();
    for reading in [Rising, Opened, Served] {
        let mut report = six.clone();
        let seventh = crate::net::ownership::Shard::new(7).expect("a shard id");
        let (_, tenure, host, _) = report.evidence.activations[0];
        let entry = (seventh, tenure, host, reading);
        report.evidence.activations.push(entry);
        rowless.push((report, 7, tenure, reading));
    }
    let mut succeeded = six.clone();
    let (first, seeded) = (
        six.shards[0].placement.shard,
        &six.evidence.histories[0].1[0],
    );
    let foreign = ShardRecord {
        shard: six.shards[1].placement.shard,
        attempts: seeded.attempts + 40,
        owner: Host::new(seeded.owner.get() + 1).expect("another host"),
        ..*seeded
    };
    let at_the_seed = super::owners::tenure_at(crate::failover::retire::Target::of(seeded));
    let deposed = (first, at_the_seed, seeded.owner, Deposed);
    succeeded.evidence.activations.insert(0, deposed);
    succeeded.evidence.histories[0].1.push(foreign);
    renumber_the_stored_versions(&mut succeeded, 0);
    let mut cases = vec![
        (opened, faulted.get(), dropped, Opened),
        (succeeded, first.get(), at_the_seed, Deposed),
    ];
    for reading in [Rising, Crashed, Deposed, Fenced, Opened] {
        let mut report = cold.clone();
        report.evidence.drops.clear();
        report.evidence.activations[refused].3 = reading;
        cases.push((report, faulted.get(), dropped, reading));
    }
    let hosted = passing(&Config::host_loss(1));
    let (emptied, _) = super::driven::taken_over_from_no_entry();
    for (base, reading) in [
        (&hosted, Crashed),
        (&hosted, Deposed),
        (&hosted, Fenced),
        (emptied, Crashed),
    ] {
        let mut report = base.clone();
        let taken = report.shards[0].recoveries.remove(1).tenure;
        report.duties.lines.retain(|line| *line != (1, taken));
        let mut entries = report.evidence.activations.iter_mut();
        let entry = entries.find(|(of, tenure, ..)| (of.get(), *tenure) == (1, taken));
        entry.expect("the taker's activation").3 = reading;
        cases.push((report, 1, taken, reading));
    }
    let mut doubled = passing(&Config::impaired_reread(1));
    let again = doubled.evidence.histories[hosts::FAULTED].clone();
    let entries = &doubled.evidence.activations;
    let fenced = entries.iter().find(|(.., ended)| *ended == Fenced);
    let (shard, tenure, ..) = *fenced.expect("one fenced bring-up");
    doubled.evidence.histories.push(again);
    cases.push((doubled, shard.get(), tenure, Fenced));
    cases.extend(rowless);
    for (report, shard, tenure, reading) in cases {
        let judged = report.judged().retained;
        let required = unborne(shard, tenure, reading).0;
        if judged != required {
            misread.push((reading, reading, (judged, required)));
        }
    }
    assert!(misread.is_empty(), "{misread:#?}");
}

#[test]
fn a_shard_row_that_the_reports_logs_do_not_back_fails_the_retained_set_and_the_credit() {
    let rules = [
        (
            oracles::UNSERVED_RECOVERY,
            "a shard's recoveries are not, in order, the tenures and hosts of its activations that read served",
        ),
        (
            oracles::UNOPENED_LINE,
            "a recovery line names a tenure that no activation of its shard reads fenced, opened or served",
        ),
        (
            oracles::UNSOURCED,
            "a recovery above a recorded drop of its shard has no one history row that its store versions number",
        ),
        (
            oracles::UNACCOUNTED,
            "a shard's unserved objects do not account for the sweeps of its recoveries",
        ),
        (
            oracles::UNOPENED_SERVED,
            "an incarnation that ended with no session returned a tenure that its shard's activation reads served",
        ),
    ];
    for (rule, text) in rules {
        assert_eq!(rule, text);
    }
    let misread = [
        misread_of_a_planned_handoff(),
        misread_of_a_host_loss(),
        misread_of_a_damaged_cold_fallback(),
        misread_of_a_restart(),
        misread_of_a_drop_behind_a_warm_boot(),
        misread_of_a_deposed_bring_up(),
        misread_of_an_incarnation_with_no_session(),
        misread_of_a_checkpoint_of_no_entry(),
    ]
    .concat();
    assert!(misread.is_empty(), "{misread:#?}");
}

/// The live hostile profiles on root 1, the one root whose refusing shard [`FIRST_GET_OF_SHARD_3`] names: any other
/// root is refused before a run. Each plant fails or reads `Unrun` through its named check, and the credit and the
/// summary name it.
pub(super) fn hostile_profiles_on(root: u64) {
    assert_eq!(root, 1, "FIRST_GET_OF_SHARD_3 is root 1's refusing shard");
    let legal = passing(&Config::six(root));
    let shared = (legal.shards.iter())
        .position(|shard| shard.recoveries[0].share.owners > 1)
        .expect("a host with two roles");
    let host = legal.shards[shared].owner.get();
    let roles = legal.shards[shared].recoveries[0].share.owners;
    let failing = [
        (
            Plant::TwinTenure,
            2,
            "one owner per tenure",
            "two hosts own one attempt of a shard",
            "shard 3 attempt (3, 6)".to_string(),
        ),
        (
            Plant::LossEvidence,
            2,
            "volume kept",
            "a generation or an active volume changed with no volume lost",
            "shard 3".to_string(),
        ),
        (
            Plant::RestoredEntryMiss,
            2,
            "retained set",
            "a retained entry was not served its exact bytes at the recovered tenure",
            "shard 3 served 7 of 8".to_string(),
        ),
        (
            Plant::SilentBlocker,
            2,
            "settle or blocker",
            "a shard neither serves with a standby nor reports a blocker",
            "shard 3".to_string(),
        ),
        (
            Plant::WholeShare,
            shared as u32,
            "host share",
            "a host's roles exceed the owners its recovery share divides over",
            format!("host {host} roles {roles} owners 1"),
        ),
    ];
    for (plant, at, name, rule, location) in failing {
        let report = run(&Config::six(root).hostile(plant, at)).unwrap();
        assert!(report.planted, "{plant:?} took effect");
        let failed = Verdict::Fail(rule, location);
        assert_eq!(verdict(&report, name), &failed, "{plant:?}");
        assert_eq!(report.credit(), failed, "{plant:?}");
        let named = format!("; plant {plant:?} at {at}");
        assert!(report.summary().ends_with(&named));
        assert_eq!(report.takeovers, u32::from(plant == Plant::TwinTenure));
        if plant == Plant::RestoredEntryMiss {
            for (index, shard) in report.shards.iter().enumerate() {
                let sweeps: Vec<_> = shard.recoveries.iter().map(|r| r.sweep).collect();
                let after_crash = if index == 2 { (8, 7) } else { (8, 8) };
                assert_eq!(sweeps, [Some((8, 8)), Some(after_crash)], "index {index}");
                let dropped = (index == 2).then(|| (shard.recoveries[1].tenure, 1));
                let unserved: Vec<_> = dropped.into_iter().collect();
                assert_eq!(shard.unserved, unserved, "index {index}");
            }
        }
    }

    let report = run(&Config::six(root).hostile(Plant::NeighborRefusal, 2)).unwrap();
    assert!(report.planted);
    assert!(report.summary().ends_with("; plant NeighborRefusal at 2"));
    let short: Vec<(u32, u32)> = (report.shards.iter())
        .map(|shard| (shard.neighbour.offered, shard.neighbour.served))
        .collect();
    let offered: Vec<u32> = (legal.shards.iter())
        .map(|shard| shard.neighbour.offered)
        .collect();
    let refused = FIRST_GET_OF_SHARD_3 as usize - 1;
    let expected: Vec<(u32, u32)> = (offered.iter().enumerate())
        .map(|(index, &offered)| (offered, offered - u32::from(index == refused)))
        .collect();
    assert_eq!(short, expected, "one GET refused, by the pinned shard");
    let failed = Verdict::Fail(
        "an untouched shard did not serve a request its object's bytes",
        format!("shard {FIRST_GET_OF_SHARD_3}"),
    );
    assert_eq!(verdict(&report, "untouched shards"), &failed);
    assert_eq!(report.credit(), failed);

    // Each row ends with the credit's reason, that of the run's first open verdict.
    let unrun = [
        (
            Plant::NoCrashEpisode,
            "volume kept",
            "no crash episode ran",
            "no crash episode ran",
        ),
        (
            Plant::NoCrashEpisode,
            "settle or blocker",
            "no crash episode ran",
            "no crash episode ran",
        ),
        (
            Plant::NoCrashEpisode,
            "untouched shards",
            "no request reached an untouched shard during a recovery",
            "no crash episode ran",
        ),
        (
            Plant::SkippedSweep,
            "retained set",
            "the retained-set sweep did not run",
            "the retained-set sweep did not run",
        ),
    ];
    for (plant, name, why, credit) in unrun {
        // The three NoCrashEpisode checks read one run of the process.
        let report = run_shared(&Config::six(root).hostile(plant, 0)).unwrap();
        assert!(report.planted, "{plant:?} took effect");
        assert_eq!(verdict(&report, name), &Verdict::Unrun(why), "{plant:?}");
        assert_eq!(report.credit(), Verdict::Unrun(credit), "{plant:?}");
        assert!(
            report
                .summary()
                .ends_with(&format!("; plant {plant:?} at 0"))
        );
    }
}

#[test]
fn a_skipped_sweep_leaves_one_tenure_unswept_and_every_other_sweep_whole() {
    let report = run(&Config::six(1).hostile(Plant::SkippedSweep, 4)).unwrap();
    assert!(report.planted);
    for (at, shard) in report.shards.iter().enumerate() {
        let sweeps: Vec<_> = shard.recoveries.iter().map(|r| r.sweep).collect();
        let after_crash = if at == 4 { None } else { Some((8, 8)) };
        assert_eq!(sweeps, [Some((8, 8)), after_crash], "shard index {at}");
    }
    let unrun = Verdict::Unrun("the retained-set sweep did not run");
    assert_eq!(report.verdicts.retained, unrun);

    let past = run(&Config::six(1).hostile(Plant::SkippedSweep, 6)).unwrap();
    assert!(!past.planted, "an index past the last cell plants nothing");
    assert_eq!(past.verdicts.retained, Verdict::Pass);
}

#[test]
fn a_hostile_profile_whose_plant_changes_nothing_earns_no_credit() {
    let report = run(&Config::six(1).hostile(Plant::TwinTenure, 99)).unwrap();
    assert!(!report.planted);
    let verdicts = report.verdicts.named();
    assert!(verdicts.iter().all(|(_, verdict)| verdict.passed()));
    assert_eq!(report.credit(), Verdict::Unrun(HOSTILE));

    let legal = passing(&Config::six(1));
    let alone = (legal.shards.iter())
        .position(|shard| shard.recoveries[0].share.owners == 1)
        .expect("a host with one role") as u32;
    let same = run(&Config::six(1).hostile(Plant::WholeShare, alone)).unwrap();
    assert!(!same.planted, "one role's whole share is its legal share");
    assert_eq!(same.credit(), Verdict::Unrun(HOSTILE));

    // An agent mutant takes effect at a host agent's turn, and only a host scenario takes those turns.
    let idle = [Plant::EmitOnce, Plant::UnhealthyOnAnyHold].map(|plant| {
        let idle = run(&Config::tiny(1).hostile(plant, 0)).unwrap();
        (plant, idle.planted, idle.credit())
    });
    let unrun = Verdict::Unrun(HOSTILE);
    let unchanged = [
        (Plant::EmitOnce, false, unrun.clone()),
        (Plant::UnhealthyOnAnyHold, false, unrun),
    ];
    assert_eq!(idle, unchanged);
}

fn failed(rule: Option<&'static str>, at: &str) -> Verdict {
    Verdict::Fail(rule.expect("a rule"), at.into())
}

#[test]
fn each_oracle_fails_each_rule_by_name_and_reads_a_missing_event_unrun() {
    let shard = |n| crate::net::ownership::Shard::new(n).unwrap();
    let host = |n| Host::new(n).unwrap();
    let record = ShardRecord {
        shard: shard(1),
        ..restart_tests::shard_record(5)
    };
    let tenure = Tenure { g: 3, a: 10 };
    let history = vec![(shard(1), vec![record])];
    let served = BringUp::Served;
    let once = [(shard(1), tenure, record.owner, served)];
    assert_eq!(oracles::one_owner(&history, &once), Verdict::Pass);
    let stranger = host(record.owner.get() + 1);
    let twin = [once[0], (shard(1), tenure, stranger, served)];
    let judged = oracles::one_owner(&history, &twin);
    assert_eq!(judged.rule(), Some("two hosts activated one tenure"));
    let judged = oracles::one_owner(&history, &[once[0], once[0]]);
    assert_eq!(judged.rule(), Some("one tenure activated twice"));
    let unnamed = "a tenure activated that no record version names for its host";
    let unknown = [(shard(1), Tenure { g: 3, a: 12 }, record.owner, served)];
    assert_eq!(oracles::one_owner(&history, &unknown).rule(), Some(unnamed));
    let wrong = [(shard(1), tenure, stranger, served)];
    assert_eq!(oracles::one_owner(&history, &wrong).rule(), Some(unnamed));
    let regenerated = [(shard(1), Tenure { g: 4, a: 10 }, record.owner, served)];
    let judged = oracles::one_owner(&history, &regenerated);
    assert_eq!(judged.rule(), Some(unnamed), "another generation");
    let foreign = vec![(shard(1), vec![restart_tests::shard_record(5)])];
    assert_eq!(oracles::one_owner(&foreign, &once).rule(), Some(unnamed));
    let unrun = Verdict::Unrun("no tenure activated");
    assert_eq!(oracles::one_owner(&history, &[]), unrun);

    let quiet = Volumes::default();
    assert_eq!(
        oracles::keeps_volume(&history, quiet, 1, &oracles::Losses::default()),
        Verdict::Pass
    );
    let unrun = Verdict::Unrun("no crash episode ran");
    assert_eq!(
        oracles::keeps_volume(&history, quiet, 0, &oracles::Losses::default()),
        unrun
    );
    let cases = [
        (
            Volumes { flips: 1, ..quiet },
            "a generation or an active volume changed with no volume lost",
        ),
        (
            Volumes {
                volume_writes: 1,
                ..quiet
            },
            "a volume record or a replacement receipt was written with no volume lost",
        ),
        (
            Volumes {
                receipts: 1,
                ..quiet
            },
            "a volume record or a replacement receipt was written with no volume lost",
        ),
        (
            Volumes {
                flip_requests: 1,
                ..quiet
            },
            "a recovery requested a flip with no volume lost",
        ),
    ];
    for (volumes, rule) in cases {
        let judged = oracles::keeps_volume(&history, volumes, 1, &oracles::Losses::default());
        assert_eq!(judged.rule(), Some(rule));
    }
    let elsewhere = ShardRecord {
        active: crate::failover::records::VolumeId::new("vol-0f000000000000aaa").unwrap(),
        ..record
    };
    let moved = vec![(shard(1), vec![record, elsewhere])];
    let judged = oracles::keeps_volume(&moved, quiet, 1, &oracles::Losses::default());
    assert_eq!(
        judged.rule(),
        Some("a generation or an active volume changed with no volume lost")
    );

    let kept = Retention {
        shard: shard(1),
        activations: 1,
        sweeps: vec![Some((8, 8))],
        judged: Judged::Passed,
    };
    assert_eq!(
        oracles::retained(std::slice::from_ref(&kept)),
        Verdict::Pass
    );
    let unswept = Verdict::Unrun("the retained-set sweep did not run");
    assert_eq!(oracles::retained(&[]), unswept);
    let rule = Some("a rule of the history oracle");
    let violated = Retention {
        judged: Judged::Violated("a rule of the history oracle"),
        ..kept.clone()
    };
    let judged = oracles::retained(std::slice::from_ref(&violated));
    assert_eq!(judged.rule(), rule);
    let undecided = Retention {
        judged: Judged::Undecided,
        ..kept.clone()
    };
    let inconclusive = Verdict::Inconclusive("the history oracle decided nothing");
    assert_eq!(
        oracles::retained(std::slice::from_ref(&undecided)),
        inconclusive
    );
    let unserved = Some("a retained entry was not served its exact bytes at the recovered tenure");
    let short = Retention {
        shard: shard(2),
        sweeps: vec![Some((8, 7))],
        ..kept.clone()
    };
    let never = "a retained entry outside every damage set was never served after host loss";
    let skipped = Retention {
        activations: 2,
        sweeps: vec![Some((8, 8)), None],
        judged: Judged::Unserved(never),
        ..kept.clone()
    };
    let lost = Retention {
        judged: Judged::Unserved(never),
        ..kept.clone()
    };
    let judged = oracles::retained(std::slice::from_ref(&lost));
    assert_eq!(judged, failed(Some(never), "shard 1"));
    let skipped_and_violated = Retention {
        judged: Judged::Violated("a rule of the history oracle"),
        ..skipped.clone()
    };
    let judged = oracles::retained(&[skipped_and_violated]);
    assert_eq!(judged, failed(rule, "shard 1"));
    let later = Retention {
        shard: shard(2),
        ..violated
    };
    for first in [&undecided, &skipped] {
        let judged = oracles::retained(&[first.clone(), short.clone()]);
        assert_eq!(judged, failed(unserved, "shard 2 served 7 of 8"));
        let judged = oracles::retained(&[first.clone(), later.clone()]);
        assert_eq!(judged, failed(rule, "shard 2"));
    }
    assert_eq!(oracles::retained(&[kept.clone(), skipped]), unswept);
    let unreached = Retention {
        activations: 2,
        ..kept.clone()
    };
    // A violated history fails by its rule in a run where no tenure swept.
    let unswept_violated = Retention {
        sweeps: Vec::new(),
        judged: Judged::Violated("a rule of the history oracle"),
        ..kept.clone()
    };
    let judged = oracles::retained(std::slice::from_ref(&unswept_violated));
    assert_eq!(judged, failed(rule, "shard 1"));
    // A shard with no activation and no sweep beside a swept one leaves the run's sweep a missing witness, whatever
    // its history decided, and an unserved entry there is not judged as an unserved one.
    for judged in [Judged::Passed, Judged::Undecided, Judged::Unserved(never)] {
        let unactivated = Retention {
            shard: shard(2),
            activations: 0,
            sweeps: Vec::new(),
            judged,
        };
        let pair = [kept.clone(), unactivated];
        assert_eq!(oracles::retained(&pair), unswept, "{judged:?}");
    }
    assert_eq!(oracles::retained(&[unreached, kept]), unswept);

    let settled = Settle {
        shard: shard(1),
        serving: true,
        standby: true,
        blockers: 0,
        withdrawals: 0,
        rounds: vec![19],
    };
    let one = std::slice::from_ref(&settled);
    assert_eq!(oracles::settles(one, 19, 1), Verdict::Pass);
    assert_eq!(
        oracles::settles(one, 18, 1).rule(),
        Some("a recovery passed the settle bound")
    );
    let blocked = Settle {
        serving: false,
        blockers: 1,
        ..settled.clone()
    };
    assert_eq!(oracles::settles(&[blocked], 19, 1), Verdict::Pass);
    let silent = Some("a shard neither serves with a standby nor reports a blocker");
    let unnamed = Settle {
        standby: false,
        ..settled.clone()
    };
    assert_eq!(oracles::settles(&[unnamed], 19, 1).rule(), silent);
    let dark = Settle {
        serving: false,
        ..settled.clone()
    };
    assert_eq!(oracles::settles(&[dark], 19, 1).rule(), silent);
    let withdrawn = Settle {
        withdrawals: 1,
        ..settled
    };
    assert_eq!(
        oracles::settles(&[withdrawn], 19, 1).rule(),
        Some("a tenure that no fault deposed stopped serving")
    );

    let share = HostShare {
        bytes: 100,
        interval: 10,
        owners: 2,
    };
    let used = HostUse {
        host: host(1),
        roles: 2,
        shares: vec![share],
        peak_bytes: 200,
        pass_bytes: 0,
    };
    let one = std::slice::from_ref(&used);
    assert_eq!(oracles::within_share(one), Verdict::Pass);
    let crowded = HostUse {
        roles: 3,
        ..used.clone()
    };
    assert_eq!(
        oracles::within_share(&[crowded]),
        failed(
            Some("a host's roles exceed the owners its recovery share divides over"),
            "host 1 roles 3 owners 2"
        ),
        "one role past the share's owners"
    );
    let over = HostUse {
        peak_bytes: 201,
        ..used.clone()
    };
    assert_eq!(
        oracles::within_share(&[over]).rule(),
        Some("a host's recovery reads passed twice its share")
    );
    // `within_share` applies the inclusive twice-share limit separately to `pass_bytes` and `peak_bytes`.
    let passes = |pass_bytes| HostUse {
        pass_bytes,
        ..used.clone()
    };
    assert_eq!(oracles::within_share(&[passes(200)]), Verdict::Pass);
    assert_eq!(
        oracles::within_share(&[passes(201)]),
        failed(
            Some("a host's recovery reads passed twice its share"),
            "host 1 pass read 201 of 100"
        ),
        "one read-back byte past twice the share"
    );
    let widest = HostUse {
        shares: vec![HostShare {
            bytes: u64::MAX,
            ..share
        }],
        peak_bytes: u64::MAX,
        ..used.clone()
    };
    assert_eq!(oracles::within_share(&[widest]), Verdict::Pass);
    let idle = HostUse {
        peak_bytes: 0,
        ..used
    };
    let unrun = Verdict::Unrun("no recovery charged its share");
    assert_eq!(oracles::within_share(&[idle]), unrun);

    let watch = Watched {
        shard: shard(1),
        requested: false,
        moved: false,
        views: oracles::Views {
            volume: 3,
            shard: 3,
            other: 0,
            writes: 0,
            drops: 0,
            moved: 0,
            rounds: 9,
            faulted: 0,
            splits: 0,
            deposed: oracles::DeposedViews::default(),
        },
        waits: None,
    };
    let served = [(shard(1), true)];
    assert_eq!(oracles::untouched(&[watch], &served, 1), Verdict::Pass);
    let late = Verdict::Unrun(
        "a request to an untouched shard was not served before the recovering session was active",
    );
    assert_eq!(oracles::untouched(&[watch], &served, 0), late);
    let twice = [served[0], served[0]];
    assert_eq!(oracles::untouched(&[watch], &twice, 2), Verdict::Pass);
    assert_eq!(
        oracles::untouched(&[watch], &twice, 1),
        late,
        "one of two requests served once the recovering session was active"
    );
    let unwatched = Verdict::Unrun("a request reached a shard that no watch covers");
    assert_eq!(oracles::untouched(&[], &served, 1), unwatched);
    let elsewhere = Watched {
        shard: shard(2),
        ..watch
    };
    assert_eq!(oracles::untouched(&[elsewhere], &served, 1), unwatched);
    let requested = Watched {
        requested: true,
        ..watch
    };
    let judged = oracles::untouched(&[requested], &served, 1);
    assert_eq!(
        judged.rule(),
        Some("an untouched shard's records took a store request other than its own record views")
    );
    // The standby's wait in a run with hosts: every period within two reads and no write passes, a period with a
    // third read or a write fails, and watches whose standbys read no record in any period read the rule unrun.
    let waiting = |waits: &[(u64, u64)]| {
        let watch = Watched {
            waits: Some(oracles::Waits::of(waits)),
            ..watch
        };
        oracles::untouched(&[watch], &served, 1)
    };
    assert_eq!(waiting(&[(2, 0), (1, 0), (2, 0)]), Verdict::Pass);
    let bound = "an untouched shard's standby made more than two record reads or a write in a view period of its wait";
    let third = waiting(&[(2, 0), (3, 0)]);
    assert_eq!(
        third,
        Verdict::Fail(bound, "shard 1 reads 3 writes 0".into())
    );
    assert_eq!(
        waiting(&[(2, 1)]).rule(),
        Some(bound),
        "a write in a period"
    );
    // The bound is per period: periods whose totals match the passing (2, 0), (2, 0) still fail when one of them
    // makes a third read or a write.
    assert_eq!(waiting(&[(2, 0), (2, 0)]), Verdict::Pass);
    assert_eq!(
        waiting(&[(1, 0), (3, 0)]).rule(),
        Some(bound),
        "a third read in one period"
    );
    assert_eq!(
        waiting(&[(1, 1)]).rule(),
        Some(bound),
        "a write within two requests"
    );
    // The failure's place names the most reads of one period and the writes of all the periods.
    assert_eq!(
        waiting(&[(1, 1), (2, 1)]),
        Verdict::Fail(bound, "shard 1 reads 2 writes 2".into())
    );
    // The premise is a period with a read: a period whose reads did not reach the store judges no read, so periods
    // of that kind alone read the rule unrun, and one period with a read beside them passes.
    let idle =
        "no untouched shard's standby read a record in a view period of its wait during a recovery";
    assert_eq!(waiting(&[]), Verdict::Unrun(idle));
    assert_eq!(waiting(&[(0, 0)]), Verdict::Unrun(idle));
    assert_eq!(waiting(&[(0, 0), (0, 0)]), Verdict::Unrun(idle));
    assert_eq!(waiting(&[(0, 0), (1, 0)]), Verdict::Pass);
    // A watch that fails a rule reads that failure before the premise, whether or not its standby waited.
    let unwaited = Watched {
        waits: Some(oracles::Waits::of(&[])),
        ..requested
    };
    let request =
        "an untouched shard's records took a store request other than its own record views";
    assert_eq!(
        oracles::untouched(&[unwaited], &served, 1),
        Verdict::Fail(request, "shard 1".into())
    );
    // One watched standby with a read is the premise for every watch: a shard whose standby ran no period passes
    // beside one whose standby waited, in either order, and two shards whose standbys ran no period read unrun.
    let unwaited = |shard| Watched {
        shard,
        waits: Some(oracles::Waits::of(&[])),
        ..watch
    };
    let waited = Watched {
        shard: shard(2),
        waits: Some(oracles::Waits::of(&[(2, 0)])),
        ..watch
    };
    let beside = [unwaited(shard(1)), waited];
    assert_eq!(oracles::untouched(&beside, &served, 1), Verdict::Pass);
    let beside = [waited, unwaited(shard(1))];
    assert_eq!(oracles::untouched(&beside, &served, 1), Verdict::Pass);
    let neither = [unwaited(shard(1)), unwaited(shard(2))];
    assert_eq!(
        oracles::untouched(&neither, &served, 1),
        Verdict::Unrun(idle)
    );
    let reads = "an untouched shard's reads were other than one volume-record and one shard-record read a view period and one shard-record read more behind each new version of the volume record";
    let read_with = |views: oracles::Views| {
        let watch = Watched { views, ..watch };
        oracles::untouched(&[watch], &served, 1)
    };
    let once_more = read_with(oracles::Views {
        shard: 4,
        ..watch.views
    });
    let at = "shard 1 reads volume 3 shard 4 other 0 over 9 rounds".to_owned();
    assert_eq!(
        once_more,
        Verdict::Fail(reads, at),
        "one shard-record read past its volume read"
    );
    let behind_a_version = read_with(oracles::Views {
        shard: 4,
        moved: 1,
        ..watch.views
    });
    assert_eq!(
        behind_a_version,
        Verdict::Pass,
        "one shard-record read more behind one new version of the volume record"
    );
    let kept_pair = read_with(oracles::Views {
        moved: 1,
        ..watch.views
    });
    assert_eq!(
        kept_pair.rule(),
        Some(reads),
        "a view that kept its pair's shard read behind a new version of the volume record"
    );
    let twice_behind = read_with(oracles::Views {
        shard: 5,
        moved: 1,
        ..watch.views
    });
    assert_eq!(
        twice_behind.rule(),
        Some(reads),
        "two shard-record reads more behind one new version"
    );
    let fewer = read_with(oracles::Views {
        shard: 2,
        moved: 1,
        ..watch.views
    });
    assert_eq!(
        fewer.rule(),
        Some(reads),
        "a volume-record read with no shard-record read"
    );
    let another = read_with(oracles::Views {
        other: 1,
        ..watch.views
    });
    assert_eq!(another.rule(), Some(reads), "a coverage-page read");
    let past = read_with(oracles::Views {
        volume: 4,
        shard: 4,
        ..watch.views
    });
    assert_eq!(
        past.rule(),
        Some(reads),
        "four views over nine rounds of three-round periods"
    );
    let still = read_with(oracles::Views {
        volume: 0,
        shard: 0,
        rounds: 0,
        ..watch.views
    });
    assert_eq!(still, Verdict::Pass, "no view over no round");
    let early = read_with(oracles::Views {
        volume: 1,
        shard: 1,
        rounds: 0,
        ..watch.views
    });
    assert_eq!(early.rule(), Some(reads), "a view over no round");
    let short = read_with(oracles::Views {
        volume: 2,
        shard: 2,
        ..watch.views
    });
    assert_eq!(
        short.rule(),
        Some(reads),
        "two views over nine rounds of three-round periods"
    );
    let none = read_with(oracles::Views {
        volume: 0,
        shard: 0,
        ..watch.views
    });
    let at = "shard 1 reads volume 0 shard 0 other 0 over 9 rounds".to_owned();
    assert_eq!(none, Verdict::Fail(reads, at), "no view over nine rounds");
    let part = read_with(oracles::Views {
        rounds: 11,
        ..watch.views
    });
    assert_eq!(
        part,
        Verdict::Pass,
        "three views over eleven rounds, whose fourth period is not whole"
    );
    let once = oracles::DeposedViews {
        tenures: 1,
        volume: 1,
        shard: 2,
        other: 0,
        writes: 0,
        moved: 1,
    };
    let beside = |deposed: oracles::DeposedViews| {
        read_with(oracles::Views {
            deposed,
            ..watch.views
        })
    };
    assert_eq!(
        beside(once),
        Verdict::Pass,
        "one view of a deposed tenure behind a version of the volume record new to it"
    );
    let unviewed = oracles::DeposedViews {
        tenures: 1,
        ..oracles::DeposedViews::default()
    };
    assert_eq!(
        beside(unviewed),
        Verdict::Pass,
        "a deposed tenure with no view"
    );
    let apart = "an untouched shard's deposed tenures made requests other than one record view each at most: one volume-record and one shard-record read, and one shard-record read more behind a version of the volume record new to the tenure";
    let twice = beside(oracles::DeposedViews {
        volume: 2,
        shard: 3,
        ..once
    });
    let at = "shard 1 deposed tenures 1 reads volume 2 shard 3 moved 1 other 0 writes 0".to_owned();
    assert_eq!(
        twice,
        Verdict::Fail(apart, at),
        "two views of one deposed tenure"
    );
    let unmoved = beside(oracles::DeposedViews { moved: 0, ..once });
    assert_eq!(
        unmoved.rule(),
        Some(apart),
        "a second shard-record read behind no new version"
    );
    let none_deposed = beside(oracles::DeposedViews { tenures: 0, ..once });
    assert_eq!(
        none_deposed.rule(),
        Some(apart),
        "a view of another host's duties with no deposed tenure at the sample"
    );
    let rewrote = beside(oracles::DeposedViews { writes: 1, ..once });
    assert_eq!(rewrote.rule(), Some(apart), "a write of a deposed tenure");
    let wrote = Watched {
        views: oracles::Views {
            writes: 1,
            ..watch.views
        },
        ..watch
    };
    let judged = oracles::untouched(&[wrote], &served, 1);
    let write = "an untouched shard's serving duties wrote its records";
    assert_eq!(judged, Verdict::Fail(write, "shard 1 1 writes".into()));
    // A drop of ended pairs is the one write of the duties the rule counts apart: a watch that holds one passes.
    let dropped = Watched {
        views: oracles::Views {
            drops: 1,
            ..watch.views
        },
        ..watch
    };
    assert_eq!(oracles::untouched(&[dropped], &served, 1), Verdict::Pass);
    let moved = Watched {
        moved: true,
        ..watch
    };
    let judged = oracles::untouched(&[moved], &served, 1);
    assert_eq!(judged.rule(), Some("an untouched shard changed its tenure"));
    // The floor of views a store fault reached drops by the faulted rounds' periods and one view a window, and the
    // ceiling stays; the watch's other rules judge them unchanged.
    let faulted = |views: oracles::Views| Watched {
        views: oracles::Views {
            faulted: 9,
            splits: 1,
            ..views
        },
        ..watch
    };
    let partly = |shard: u64| Watched {
        views: oracles::Views {
            volume: shard,
            shard,
            faulted: 3,
            splits: 1,
            ..watch.views
        },
        ..watch
    };
    assert_eq!(
        partly(0).views.due(),
        1,
        "six clean rounds less one for the split"
    );
    assert_eq!(oracles::untouched(&[partly(1)], &served, 1), Verdict::Pass);
    assert_eq!(
        oracles::untouched(&[partly(0)], &served, 1).rule(),
        Some(reads),
        "no view over the clean rounds"
    );
    let behind = faulted(oracles::Views {
        volume: 0,
        shard: 0,
        ..watch.views
    });
    assert_eq!(
        oracles::untouched(&[behind], &served, 1),
        Verdict::Pass,
        "no view over nine rounds of a faulted watch"
    );
    let over = faulted(oracles::Views {
        volume: 4,
        shard: 4,
        ..watch.views
    });
    assert_eq!(
        oracles::untouched(&[over], &served, 1).rule(),
        Some(reads),
        "four faulted views over nine rounds of three-round periods"
    );
    let uneven = faulted(oracles::Views {
        volume: 1,
        ..behind.views
    });
    assert_eq!(
        oracles::untouched(&[uneven], &served, 1).rule(),
        Some(reads)
    );
    let elsewhere = faulted(oracles::Views {
        other: 1,
        ..behind.views
    });
    assert_eq!(
        oracles::untouched(&[elsewhere], &served, 1).rule(),
        Some(reads)
    );
    let store = "an untouched shard's records took a store request other than its own record views";
    let ruled = [
        (
            Watched {
                requested: true,
                ..behind
            },
            store,
        ),
        (
            Watched {
                views: oracles::Views {
                    writes: 1,
                    ..behind.views
                },
                ..behind
            },
            write,
        ),
        (
            Watched {
                moved: true,
                ..behind
            },
            "an untouched shard changed its tenure",
        ),
        (
            Watched {
                waits: Some(oracles::Waits::of(&[(3, 0)])),
                ..behind
            },
            bound,
        ),
    ];
    for (watch, rule) in ruled {
        assert_eq!(
            oracles::untouched(&[watch], &served, 1).rule(),
            Some(rule),
            "a faulted watch: {watch:?}"
        );
    }
}

#[test]
fn an_owner_change_that_returns_counts_twice() {
    let record = restart_tests::shard_record(5);
    let taken = ShardRecord {
        owner: Host::new(record.owner.get() + 1).unwrap(),
        ..record
    };
    assert_eq!(owner_changes(&[record]), 0);
    assert_eq!(owner_changes(&[record, record]), 0);
    assert_eq!(owner_changes(&[record, taken]), 1);
    assert_eq!(owner_changes(&[record, taken, record]), 2);
}

#[test]
fn a_swept_tenure_is_accounted_only_with_every_object_served_and_none_excused() {
    let tenure = Tenure { g: 3, a: 10 };
    let swept = Recovered {
        tenure,
        host: Host::new(1).unwrap(),
        after_crash: false,
        rounds: 19,
        sweep: Some((8, 8)),
        share: HostShare {
            bytes: 100,
            interval: 10,
            owners: 1,
        },
        peak_bytes: 1,
        read_bytes: 0,
        pass_bytes: 0,
        saturated: 0,
    };
    let whole = Preserved {
        tenure,
        members: 8,
        served: 8,
        served_bytes: 8 * 44,
        excused: Vec::new(),
        dropped: 0,
    };
    assert!(accounted(std::slice::from_ref(&whole), &[swept]));
    let unswept = Recovered {
        sweep: None,
        ..swept
    };
    assert!(
        accounted(&[], &[unswept]),
        "a skipped sweep owes no account"
    );
    let excused = (crate::oracle::KeyId(1), crate::oracle::Label(1));
    let short: [(&str, Preserved); 4] = [
        (
            "one member unserved",
            Preserved {
                served: 7,
                ..whole.clone()
            },
        ),
        (
            "one member excused",
            Preserved {
                served: 7,
                excused: vec![excused],
                ..whole.clone()
            },
        ),
        (
            "fewer members than the sweep counted eligible",
            Preserved {
                members: 7,
                served: 7,
                ..whole.clone()
            },
        ),
        (
            "another tenure's account",
            Preserved {
                tenure: Tenure { g: 3, a: 12 },
                ..whole
            },
        ),
    ];
    for (name, account) in short {
        assert!(!accounted(&[account], &[swept]), "{name}");
    }
    assert!(!accounted(&[], &[swept]), "no account");
}

fn seeded(config: &Config) -> Fleet<'_> {
    let mut draws = Draws::record(config.root);
    Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology")
}

/// A store class whose every write unwinds.
pub(super) struct Unwinding(pub(super) Shared);

impl Store for Unwinding {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, crate::storage::store::Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, _: &Key, _: &Write) -> Outcome {
        panic!("a store write that unwinds")
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// A restart that unwinds fails the run. `host::recover` contains the unwind of the first cell's owner, whose store
/// unwinds at the restart's first write, and ends `Rerun(Unwound)`; `owners::incarnate` fails the incarnation on
/// that exit, outside that boundary, for each of the fleet's restarts and fresh activations.
#[test]
#[should_panic(expected = "the Restart sequence unwound")]
fn a_restart_that_unwinds_inside_recover_fails_the_incarnation() {
    let config = Config::six(1);
    let fleet = seeded(&config);
    let cell = &fleet.cells[0];
    let member = cell.placement.owner;
    let grounds = Grounds::shared(fleet.share_on(member));
    let store = Unwinding(fleet.store.clone());
    let log = crate::storage::store::sim::MemLog::default();
    let mut client =
        crate::storage::store::Client::open(store, log).expect("a host's store client");
    let mut local = owners::OwnerLocal(Stored(cell.local.0.clone()), cell.hold.clone());
    let mut plane = crate::failover::fresh::tests::plane();
    let mut refusals = crate::failover::fresh::Refusals::default();
    let _ = owners::incarnate(
        (cell, fleet.topology.members[member], cell.pair),
        (
            fleet.round,
            fleet.run_or_start(member, 0),
            None,
            fleet.wire(member, 0),
        ),
        &grounds,
        &mut client,
        (&mut local, &mut plane, &mut refusals),
    );
}

#[test]
fn a_shards_request_count_covers_its_receipt_and_every_page_and_no_other_shard() {
    let config = Config::dense(1);
    let fleet = seeded(&config);
    let (watched, other) = (&fleet.cells[0], &fleet.cells[1]);
    let shard = watched.placement.shard;
    let mut store = fleet.store.clone();
    let keys = [
        Key::Shard(shard),
        Key::Volume(watched.placement.volume),
        Key::Replacement(shard),
        Key::Page(shard, 0),
        Key::Page(shard, watched.pages - 1),
    ];
    for key in keys {
        let before = (watched.requests(&fleet.store), other.requests(&fleet.store));
        let _ = Store::read(&mut store, &key);
        let after = (watched.requests(&fleet.store), other.requests(&fleet.store));
        assert_eq!(after, (before.0 + 1, before.1), "{key:?}");
    }
    let before = watched.requests(&fleet.store);
    let (history, seen) = (watched.history(&fleet.store), watched.seen(&fleet.store));
    let after = watched.requests(&fleet.store);
    assert_eq!(after, before, "sampling a tenure sends no request");

    let record = history[0];
    assert_eq!(seen.named, (3, 4, record.owner.get()));
    let bumped = ShardRecord {
        attempts: record.attempts + 1,
        ..record
    };
    let item = (fleet.store.0.borrow().current(&Key::Shard(shard))).cloned();
    let write = Write::Exact {
        expect: item.unwrap().version,
        value: bumped.encode(),
    };
    let committed = Store::write(&mut store, &Key::Shard(shard), &write);
    assert!(matches!(committed, Outcome::Committed(_)));
    assert_eq!(watched.seen(&fleet.store).named, (3, 5, record.owner.get()));
    assert_ne!(watched.seen(&fleet.store), seen);
}

#[test]
fn a_hosts_use_takes_each_shards_largest_attach_peak_and_every_share() {
    let config = Config::dense(1);
    let mut fleet = seeded(&config);
    let member = fleet.cells[0].placement.owner;
    let owned: Vec<usize> = (0..fleet.cells.len())
        .filter(|&at| fleet.cells[at].placement.owner == member)
        .collect();
    assert!(owned.len() > 1, "the host owns {} shards", owned.len());
    let share = fleet.share(owned[0]);
    let host = fleet.topology.members[member].host;
    let charge = |load| Charge {
        host,
        share,
        load,
        pass: 0,
    };
    fleet.cells[owned[0]].charges = vec![charge(900), charge(100)];
    fleet.cells[owned[1]].charges = vec![charge(30)];
    let used = &fleet.host_use()[member];
    assert_eq!((used.peak_bytes, used.shares.len()), (930, 3));
    assert_eq!(used.roles, share.owners);
    let idle = fleet.host_use();
    let others = idle.iter().enumerate().filter(|(at, _)| *at != member);
    assert!(others.into_iter().all(|(_, used)| used.peak_bytes == 0));
}

/// A fleet with no reconciler reads each host's roles from its topology alone and decodes no stored record for them:
/// a value under a census key that decodes as no census leaves every host's use as it was.
#[test]
fn a_fleet_with_no_reconciler_reads_each_hosts_roles_from_its_topology_alone() {
    let config = Config::dense(1);
    assert!(!config.scenario.repairs());
    let fleet = seeded(&config);
    let used = fleet.host_use();
    let roles: Vec<u32> = used.iter().map(|used| used.roles).collect();
    let members = 0..fleet.topology.members.len();
    let placed: Vec<u32> = members.map(|at| fleet.topology.roles(at)).collect();
    assert_eq!(roles, placed);
    let key = Key::Standbys(crate::failover::standbys::Zone(1));
    let write = Write::Create(b"no census".to_vec());
    let written = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    assert_eq!(fleet.host_use(), used);
}

#[test]
fn a_neighbour_get_counts_inside_the_window_only_while_it_is_open() {
    let config = Config::six(1);
    let mut fleet = seeded(&config);
    fleet.window = true;
    let got = Got {
        served: true,
        whole: true,
        ..Got::default()
    };
    fleet.settle(0, (Purpose::Neighbour, None), got);
    fleet.window = false;
    fleet.settle(1, (Purpose::Neighbour, None), got);
    let inside: Vec<bool> = fleet.neighbours.iter().map(|s| s.inside).collect();
    assert_eq!(inside, [true, false]);
}

#[test]
fn a_neighbour_get_counts_inside_a_recovery_only_while_another_cell_s_rise_is_in_progress() {
    let config = Config::six(1);
    let mut fleet = seeded(&config);
    let got = Got {
        served: true,
        whole: true,
        ..Got::default()
    };
    let member = fleet.cells[1].holder;
    let rise = |active_at| owners::Rise {
        at: 1,
        tenure: Tenure { g: 1, a: 4 },
        member,
        since: 0,
        opened: true,
        booted_at: Some(0),
        active_at,
        then: owners::Then::Fresh { lost_at: 0 },
    };
    let inside = |fleet: &mut Fleet<'_>, at: usize| {
        fleet.settle(at, (Purpose::Neighbour, None), got);
        fleet.neighbours.last().expect("the settled GET").inside
    };
    assert!(!fleet.window, "the loss window is closed");
    assert!(!inside(&mut fleet, 0), "no rise listed");
    fleet.rises.push(rise(None));
    assert!(inside(&mut fleet, 0), "another cell's rise in progress");
    fleet.rises[0] = rise(Some(fleet.round));
    assert!(
        !inside(&mut fleet, 0),
        "a listed rise whose session read active"
    );
    fleet.rises[0] = rise(None);
    assert!(!inside(&mut fleet, 1), "the rise of the GET's own cell");
    fleet.cells[1].holder = (member + 1) % fleet.topology.members.len();
    assert!(
        !inside(&mut fleet, 0),
        "a rise whose cell another member has taken"
    );
}

#[test]
#[should_panic(expected = "a served GET surfaced its object's whole bytes")]
fn a_settle_of_a_served_get_with_no_whole_bytes_is_refused() {
    let config = Config::six(1);
    let got = Got {
        served: true,
        ..Got::default()
    };
    seeded(&config).settle(0, (Purpose::Sweep, None), got);
}

#[test]
fn the_survey_counts_an_unnamed_standby_and_panics_on_an_unreadable_record() {
    use crate::storage::store::sim::Arm;
    let config = Config::six(1);
    let fleet = seeded(&config);
    let shards: Vec<_> = fleet
        .cells
        .iter()
        .map(|cell| cell.placement.shard)
        .collect();
    let commits = |fleet: &Fleet<'_>| fleet.commits(|_| true);
    let before = commits(&fleet);
    assert_eq!(actors::reconcile(&fleet.store, &shards), 0);

    let key = Key::Shard(shards[0]);
    let item = (fleet.store.0.borrow().current(&key)).cloned().unwrap();
    let unnamed = ShardRecord {
        standby: None,
        ..ShardRecord::decode(&item.value).unwrap()
    };
    let write = Write::Exact {
        expect: item.version,
        value: unnamed.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
    assert_eq!(actors::reconcile(&fleet.store, &shards), 1);
    assert_eq!(commits(&fleet), before + 1, "a survey commits nothing");

    fleet.store.0.borrow_mut().schedule(Arm::Unavailable);
    let survey = || actors::reconcile(&fleet.store, &shards);
    let refused = catch_unwind(AssertUnwindSafe(survey)).unwrap_err();
    let message = *refused.downcast::<String>().expect("a formatted panic");
    let named = format!("shard {}:", shards[0].get());
    assert!(message.starts_with(&named), "{message}");
    assert_eq!(commits(&fleet), before + 1);
}

#[test]
fn a_volume_record_or_a_receipt_committed_after_seeding_reads_provisioned() {
    let config = Config::six(1);
    let fleet = seeded(&config);
    assert_eq!(fleet.volumes(), Volumes::default());
    let histories: Vec<_> = (fleet.cells.iter())
        .map(|cell| (cell.placement.shard, cell.history(&fleet.store)))
        .collect();
    let judged = oracles::keeps_volume(&histories, fleet.volumes(), 1, &oracles::Losses::default());
    assert_eq!(judged, Verdict::Pass);
    let provisioned =
        Some("a volume record or a replacement receipt was written with no volume lost");
    let mut store = fleet.store.clone();
    let seeded = Key::Volume(fleet.cells[0].placement.volume);
    let value = (fleet.store.0.borrow().current(&seeded).unwrap())
        .value
        .clone();
    let unseen = crate::failover::records::VolumeId::new("vol-0f000000000000bbb").unwrap();
    let created = Store::write(
        &mut store,
        &Key::Volume(unseen),
        &Write::Create(value.clone()),
    );
    assert!(matches!(created, Outcome::Committed(_)));
    let volumes = fleet.volumes();
    assert_eq!((volumes.volume_writes, volumes.receipts), (1, 0));
    let judged = oracles::keeps_volume(&histories, volumes, 1, &oracles::Losses::default());
    assert_eq!(judged.rule(), provisioned);

    let receipt = Key::Replacement(fleet.cells[1].placement.shard);
    let created = Store::write(&mut store, &receipt, &Write::Create(value));
    assert!(matches!(created, Outcome::Committed(_)));
    let receipts = Volumes {
        volume_writes: 0,
        ..fleet.volumes()
    };
    assert_eq!(receipts.receipts, 1);
    let judged = oracles::keeps_volume(&histories, receipts, 1, &oracles::Losses::default());
    assert_eq!(judged.rule(), provisioned);
}

/// With a reconciler running, a rewrite of a seeded volume record, as an attach record or an enrollment makes,
/// counts no volume write, and a volume record created after seeding counts one and fails the volume check.
#[test]
fn a_volume_record_created_in_a_reconciler_run_reads_provisioned_and_a_rewrite_does_not() {
    let config = Config::settle(1);
    let mut fleet = seeded(&config);
    fleet.reconcilers.push(reconcile::ReconcilerActor::new(
        0,
        crate::failover::standbys::Zone(1),
        6,
    ));
    assert!(fleet.repairs());
    assert_eq!(fleet.volumes(), Volumes::default());
    let histories: Vec<_> = (fleet.cells.iter())
        .map(|cell| (cell.placement.shard, cell.history(&fleet.store)))
        .collect();
    let mut store = fleet.store.clone();
    let seeded = Key::Volume(fleet.cells[0].placement.volume);
    let item = (fleet.store.0.borrow().current(&seeded).cloned()).expect("a seeded volume record");
    let rewrite = Write::Exact {
        expect: item.version,
        value: item.value.clone(),
    };
    let rewritten = Store::write(&mut store, &seeded, &rewrite);
    assert!(matches!(rewritten, Outcome::Committed(_)));
    assert_eq!(fleet.volumes(), Volumes::default());
    assert_eq!(
        oracles::keeps_volume(&histories, fleet.volumes(), 1, &oracles::Losses::default()),
        Verdict::Pass
    );

    let unseen = crate::failover::records::VolumeId::new("vol-0f000000000000bbb").unwrap();
    let created = Store::write(&mut store, &Key::Volume(unseen), &Write::Create(item.value));
    assert!(matches!(created, Outcome::Committed(_)));
    assert_eq!(fleet.volumes().volume_writes, 1);
    let judged = oracles::keeps_volume(&histories, fleet.volumes(), 1, &oracles::Losses::default());
    let provisioned = "a volume record or a replacement receipt was written with no volume lost";
    assert_eq!(judged.rule(), Some(provisioned));
}

#[test]
fn a_shard_record_committed_at_the_next_generation_counts_one_flip() {
    let config = Config::six(1);
    let fleet = seeded(&config);
    let before: Vec<_> = (fleet.cells.iter())
        .map(|cell| (cell.placement.shard, cell.history(&fleet.store)))
        .collect();
    let cell = &fleet.cells[2];
    let key = Key::Shard(cell.placement.shard);
    let item = (fleet.store.0.borrow().current(&key).cloned()).unwrap();
    let record = cell.decoded(&item);
    let next = crate::net::ownership::ShardGeneration::new(record.generation.get() + 1);
    let flipped = ShardRecord {
        generation: next.unwrap(),
        attempts: 0,
        ..record
    };
    let write = Write::Exact {
        expect: item.version,
        value: flipped.encode(),
    };
    let committed = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
    let flips = Volumes {
        flips: 1,
        ..Volumes::default()
    };
    assert_eq!(fleet.volumes(), flips);
    let rule = Some("a generation or an active volume changed with no volume lost");
    let judged = oracles::keeps_volume(&before, fleet.volumes(), 1, &oracles::Losses::default());
    assert_eq!(judged, failed(rule, "1 flips"));
}

#[test]
fn a_fixture_bound_method_refuses_a_fleet_world_before_any_store_request() {
    let config = Config::dense(1);
    let mut fleet = seeded(&config);
    let fixture = crate::storage::store_tests::shard();
    let at = (fleet.cells.iter())
        .position(|cell| cell.placement.shard == fixture)
        .expect("a cell with the fixture's shard number");
    let requests = |fleet: &Fleet<'_>| -> Vec<u64> {
        let cells = fleet.cells.iter();
        cells.map(|cell| cell.requests(&fleet.store)).collect()
    };
    let before = requests(&fleet);
    let world = &mut fleet.cells[at].world;
    let refused = catch_unwind(AssertUnwindSafe(|| world.invalidate(1)));
    let message = *refused.unwrap_err().downcast::<String>().unwrap();
    assert!(
        message.contains("invalidate acts on the single-shard fixture"),
        "{message}"
    );
    let world = &fleet.cells[at].world;
    let calls: [fn(&World); 3] = [
        |world| drop(world.evidence()),
        |world| drop(world.restart_of_a()),
        |world| drop(world.takeover(restart_tests::host())),
    ];
    for call in calls {
        assert!(catch_unwind(AssertUnwindSafe(|| call(world))).is_err());
    }
    assert_eq!(requests(&fleet), before);
}

#[test]
fn a_wait_accepts_its_last_turn_and_a_stall_stops_the_run_with_its_identity() {
    let config = Config::six(1);
    let inline = || crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get);
    let before = inline();
    let within = |wait: u32| play_within(&config, || Draws::record(config.root), wait);
    let stalled = within(1).unwrap_err();
    let Stopped::Stalled(stall) = &stalled else {
        panic!("{stalled:?}");
    };
    assert_eq!(stall.identity, config.identity());
    assert_eq!(stall.waited, "the bootstrap");
    assert!(stall.shard.is_some() && stall.round > DOWN_ROUNDS);
    assert_eq!(inline(), before, "a stalled run restores inline recovery");

    let mut previous = stalled;
    let fitted = (2..200).find_map(|wait| match within(wait) {
        Ok(report) => Some(report),
        Err(stopped) => {
            previous = stopped;
            None
        }
    });
    assert!(matches!(previous, Stopped::Stalled(_)), "{previous:?}");
    assert_eq!(
        fitted,
        run(&config).ok(),
        "the least budget fits its last turn"
    );
    assert_eq!(inline(), before);
}

/// The panic text of `run` under a thread-local control that `arm(true)` arms and `arm(false)` disarms. The control
/// is disarmed once the run is caught and before its result is unwrapped, so a run that returns fails its test with
/// the control disarmed, and no later test on the thread reads it armed.
fn refused_under(arm: &dyn Fn(bool), run: &dyn Fn() -> Result<Report, Stopped>) -> String {
    arm(true);
    let caught = catch_unwind(AssertUnwindSafe(run));
    arm(false);
    // A run that returned fails here by how it ended, without its report's text.
    let caught = caught.map(|ended| ended.map(|_report| "a report"));
    let refused = caught.expect_err("a run under an armed control is refused");
    *refused.downcast::<String>().expect("a formatted panic")
}

/// A run that returns under an armed control fails its test with the control disarmed: `refused_under` over a flag
/// of this test's own, which the run reads armed, unwinds with the flag cleared.
#[test]
fn a_run_that_returns_under_an_armed_control_fails_with_the_control_disarmed() {
    let (armed, ran_armed) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
    let returns = || {
        ran_armed.set(armed.get());
        let (recorded, replayed) = (String::new(), String::new());
        Err(Stopped::Identity { recorded, replayed })
    };
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        refused_under(&|on| armed.set(on), &returns)
    }));
    assert!(ran_armed.get(), "the run ran under the armed control");
    assert!(unwound.is_err(), "a run that returns is no refusal");
    assert!(!armed.get(), "the control is disarmed before the unwrap");
}

#[test]
fn a_run_refuses_an_armed_fault_control_by_name_and_restores_inline_recovery() {
    use crate::host::agent::tests as agent;
    use crate::storage::checkpoint::{PLANT, Plant as Armed};
    let config = Config::six(1);
    let inline = || crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get);
    let before = inline();
    // A run whose first draw panics by the name of the check that should have preceded it.
    let undrawn =
        |check: &'static str| move || play(&config, || panic!("a draw preceded the {check} check"));
    let checkpoint = |on: bool| PLANT.with(|plant| plant.set(on.then_some(Armed::AllOrNothing)));
    let agent_plant = |plant: &'static str| {
        move |on| match on {
            true => agent::arm(plant),
            false => agent::disarm(plant),
        }
    };

    let refused = refused_under(&checkpoint, &|| run(&config));
    assert!(refused.contains("checkpoint::PLANT is armed"), "{refused}");

    let park = |on| crate::storage::PARK_RECOVERY.with(|park| park.set(on));
    let refused = refused_under(&park, &|| run(&config));
    assert!(refused.contains("PARK is armed"), "{refused}");

    // The write guard's disarming restores the value its arming replaced.
    let outer = std::cell::Cell::new(false);
    let guard = |on| match on {
        true => outer.set(crate::storage::write_guard::arm(true)),
        false => {
            crate::storage::write_guard::arm(outer.get());
        }
    };
    let refused = refused_under(&guard, &undrawn("guard"));
    assert!(refused.contains("the write guard is armed"), "{refused}");

    let agent_plants = [
        "unbound",
        "unrevalidated",
        "published-only",
        "any-hold",
        "unordered",
        "kept-order",
        "early-credit",
        "unmarked",
    ];
    for plant in agent_plants {
        let refused = refused_under(&agent_plant(plant), &undrawn("agent plant"));
        assert!(
            refused.contains("a host agent plant is armed"),
            "{plant}: {refused}"
        );
        assert!(!agent::armed(), "{plant} cleared");
    }
    // The held-restart latch's plant changes what the agent seals, so a run refuses it as it refuses the others.
    let refused = refused_under(&agent_plant("fresh-latch"), &undrawn("agent plant"));
    assert!(
        refused.contains("a host agent plant is armed"),
        "fresh-latch: {refused}"
    );
    let keeps = |on| crate::host::fencer::KEEPS_COMMAND.with(|keeps| keeps.set(on));
    let refused = refused_under(&keeps, &|| run(&config));
    assert!(refused.contains("KEEPS_COMMAND is armed"), "{refused}");
    let lost = &crate::failover::zone_loop::plan::LOST_PROBERS_COUNTED;
    let refused = refused_under(&|on| lost.with(|counted| counted.set(on)), &|| run(&config));
    assert!(
        refused.contains("LOST_PROBERS_COUNTED is armed"),
        "{refused}"
    );
    let unshown = |on| crate::failover::zone_loop::UNSHOWN.set(on);
    let refused = refused_under(&unshown, &|| run(&config));
    assert!(refused.contains("UNSHOWN is armed"), "{refused}");
    let ignore = |on| crate::storage::IGNORE_SHARE.with(|ignore| ignore.set(on));
    let refused = refused_under(&ignore, &|| run(&config));
    assert!(
        refused.contains("the recovery share's IGNORE is armed"),
        "{refused}"
    );
    let unreserved = |on| crate::storage::NO_RESERVE_SHARE.with(|unreserved| unreserved.set(on));
    let refused = refused_under(&unreserved, &|| run(&config));
    assert!(
        refused.contains("the recovery share's NO_RESERVE is armed"),
        "{refused}"
    );
    use crate::failover::flip::plant::{BREAK, Break};
    use crate::host::fallback::{PLANT as FALLBACK, Plant as Decision};
    let decision =
        |on: bool| FALLBACK.with(|plant| plant.set(on.then_some(Decision::IgnoresUnread)));
    let refused = refused_under(&decision, &undrawn("fallback plant"));
    assert!(
        refused.contains("the fallback's PLANT is armed"),
        "{refused}"
    );
    let broken = |on: bool| BREAK.with(|plant| plant.set(on.then_some(Break::KeepsCheckpoint)));
    let refused = refused_under(&broken, &undrawn("flip break"));
    assert!(
        refused.contains("the tenure writers' BREAK is armed"),
        "{refused}"
    );
    use crate::storage::page_coverage::SHRINKS;
    use crate::storage::warm_sim::{
        FLOORLESS, HOLD_SKIPS_RESTORE, KEPT_PAIRS_ALONE, NO_QUEUE, OVER_RESERVE, REFUSE_ABSENT,
        RETAIN_ABSENT,
    };
    type Control = std::thread::LocalKey<std::cell::Cell<bool>>;
    let controls: [(&Control, &str); 8] = [
        (&SHRINKS, "the coverage merge's SHRINKS is armed"),
        (
            &HOLD_SKIPS_RESTORE,
            "the warm load's HOLD_SKIPS_RESTORE is armed",
        ),
        (&REFUSE_ABSENT, "the warm load's REFUSE_ABSENT is armed"),
        (&RETAIN_ABSENT, "the warm load's RETAIN_ABSENT is armed"),
        (
            &KEPT_PAIRS_ALONE,
            "the warm load's KEPT_PAIRS_ALONE is armed",
        ),
        (&OVER_RESERVE, "the warm load's OVER_RESERVE is armed"),
        (&NO_QUEUE, "the suffix's NO_QUEUE is armed"),
        (&FLOORLESS, "the suffix's FLOORLESS is armed"),
    ];
    for (control, name) in controls {
        let arm = |on| control.with(|armed| armed.set(on));
        let refused = refused_under(&arm, &undrawn("guard"));
        assert!(refused.contains(name), "{name}: {refused}");
    }

    assert!(run(&config).is_ok(), "an unarmed run is admitted");

    // A shared run refuses the caller's armed control on a warm cache as a cold run does.
    assert!(
        run_shared(&config).is_ok(),
        "an unarmed shared run is admitted"
    );
    let refused = refused_under(&checkpoint, &|| run_shared(&config));
    assert!(refused.contains("checkpoint::PLANT is armed"), "{refused}");
    for plant in agent_plants {
        let refused = refused_under(&agent_plant(plant), &|| run_shared(&config));
        assert!(
            refused.contains("a host agent plant is armed"),
            "{plant}: {refused}"
        );
    }
    let refused = refused_under(&agent_plant("fresh-latch"), &|| run_shared(&config));
    assert!(
        refused.contains("a host agent plant is armed"),
        "fresh-latch: {refused}"
    );

    let unwound = catch_unwind(|| play(&config, || panic!("a draw that unwinds")));
    assert!(unwound.is_err());
    assert_eq!(inline(), before, "an unwound run restores inline recovery");
}

/// A fleet's script plays only under inline recovery. On a thread with the flag unset a seeded fleet refuses to play,
/// where its owners' recovery pools would start `recovery-N` threads, and the same configuration's fleet plays its
/// script once the thread binds the flag.
#[test]
fn a_scripted_run_refuses_a_thread_without_inline_recovery() {
    let config = Config::host_loss(1);
    let inline = || crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get);
    assert!(!inline(), "a test thread starts without inline recovery");
    let seeded = || {
        let mut draws = Draws::record(config.root);
        let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        (fleet, draws)
    };
    let (fleet, draws) = seeded();
    let refused = catch_unwind(AssertUnwindSafe(|| fleet.play_script(draws).is_ok()));
    let refused = refused.expect_err("a script played without inline recovery");
    let refused = refused.downcast::<&str>().expect("an unformatted panic");
    assert_eq!(*refused, "a fleet's script plays under inline recovery");
    let (fleet, draws) = seeded();
    let _inline = Inline::set();
    let played = fleet.play_script(draws);
    assert!(played.is_ok(), "{:?}", played.err());
}

/// An owner rises only under inline recovery, whichever caller brings it up. On a thread with the flag unset the boot
/// of cell 6 of a seeded fleet through `Fleet::recover`, with no script played, refuses where the tenure would rise,
/// and the same boot of the same configuration's fleet returns once the thread binds the flag.
#[test]
fn an_owner_refuses_to_rise_on_a_thread_without_inline_recovery() {
    let config = Config::zone_loss(1);
    let inline = || crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get);
    assert!(!inline(), "a test thread starts without inline recovery");
    let boot = || {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        let owner = fleet.cells[6].placement.owner;
        let grounds = Grounds::shared(fleet.share_on(owner));
        let pools = Pools::new(&grounds);
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        fleet.recover(&mut live, (&grounds, &pools), (6, false), &mut draws)
    };
    let refused = catch_unwind(AssertUnwindSafe(|| boot().is_ok()));
    let refused = refused.expect_err("an owner rose without inline recovery");
    let refused = refused.downcast::<&str>().expect("an unformatted panic");
    assert_eq!(*refused, "a fleet's owner rises under inline recovery");
    let _inline = Inline::set();
    assert_eq!(boot(), Ok(()));
}

/// A run refuses, by name and before any draw, the recovery controls a warm load reads on the run's thread: the
/// delta replay's planted defect and every control of the checkpoint jobs, the negative controls `PER_WINDOW`,
/// `KEEP_SUPERSEDED` and `SKIP_UNCLASSIFIED`, the planted panics `PANIC`, `WINDOW_PANIC` and `REPLAY_PANIC` and the
/// planted refusals `SEAL_REFUSED`, `ROOM_REFUSED` and `CHUNKS_REFUSED`. Each changes what a load restores or how
/// it ends while the run's identity encodes none of them.
#[test]
fn a_run_refuses_an_armed_recovery_replay_or_checkpoint_control_by_name() {
    use crate::storage::{
        DELTA_REPLAY_PLANT, DeltaReplayPlant, RECOVERY_CHUNKS_REFUSED, RECOVERY_KEEP_SUPERSEDED,
        RECOVERY_PANIC, RECOVERY_PER_WINDOW, RECOVERY_REPLAY_PANIC, RECOVERY_ROOM_REFUSED,
        RECOVERY_SEAL_REFUSED, RECOVERY_SKIP_UNCLASSIFIED, RECOVERY_WINDOW_PANIC,
    };
    let config = Config::six(1);
    let undrawn = || play(&config, || panic!("a draw preceded the guard check"));
    let refusal = |arm: &dyn Fn(bool)| refused_under(arm, &undrawn);
    let replay = |on: bool| {
        DELTA_REPLAY_PLANT.with(|plant| plant.set(on.then_some(DeltaReplayPlant::DropInserts)));
    };
    let refused = refusal(&replay);
    assert!(
        refused.contains("delta_replay::PLANT is armed"),
        "{refused}"
    );
    let refused = refusal(&|on| RECOVERY_SEAL_REFUSED.with(|dest| dest.set(on.then_some(0))));
    assert!(
        refused.contains("the checkpoint jobs' SEAL_REFUSED is armed"),
        "{refused}"
    );
    type Control = std::thread::LocalKey<std::cell::Cell<bool>>;
    let controls: [(&Control, &str); 8] = [
        (&RECOVERY_PER_WINDOW, "PER_WINDOW"),
        (&RECOVERY_KEEP_SUPERSEDED, "KEEP_SUPERSEDED"),
        (&RECOVERY_SKIP_UNCLASSIFIED, "SKIP_UNCLASSIFIED"),
        (&RECOVERY_PANIC, "PANIC"),
        (&RECOVERY_WINDOW_PANIC, "WINDOW_PANIC"),
        (&RECOVERY_REPLAY_PANIC, "REPLAY_PANIC"),
        (&RECOVERY_ROOM_REFUSED, "ROOM_REFUSED"),
        (&RECOVERY_CHUNKS_REFUSED, "CHUNKS_REFUSED"),
    ];
    for (control, name) in controls {
        let refused = refusal(&|on| control.with(|armed| armed.set(on)));
        let named = format!("the checkpoint jobs' {name} is armed");
        assert!(refused.contains(&named), "{name}: {refused}");
    }
    assert!(run(&config).is_ok(), "an unarmed run is admitted");
}

/// The withdrawn-loop witness needs the operator's restart: in each reconciler-read run the log holds a completed
/// tick of the withdrawn loop's actor at a later incarnation, and the report with that actor's later ticks removed
/// reads the witness `Unrun`, with the withdrawal, its alarm and the withdrawn loop's own tick still logged. The
/// later ticks of another actor do not stand in for them.
#[test]
fn control_a_withdrawn_loop_with_no_ticking_successor_fails_the_loop_withdrawn_witness() {
    for namespace in [true, false] {
        let report = run_shared(&Config::reconciler_read(1, namespace)).expect("a run that ends");
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{namespace}");
        let [(actor, ended)] = report.recon.withdrawn_by[..] else {
            panic!("{:?}", report.recon.withdrawn_by)
        };
        let ticked = &report.recon.ticked;
        assert!(ticked.contains(&(actor, ended)), "{ticked:?}");
        let later = |&(by, incarnation): &(usize, u32)| by == actor && incarnation > ended;
        assert!(ticked.iter().any(later), "{ticked:?}");
        assert!(report.recon.incarnations[actor] > ended);
        let mut unrestarted = report.clone();
        unrestarted.recon.ticked.retain(|tick| !later(tick));
        unrestarted.recon.ticked.insert((actor + 1, ended + 1));
        assert_eq!(
            hosts::expected(&unrestarted),
            Verdict::Unrun(hosts::LOOP_WITHDRAWN),
            "{namespace}"
        );
    }
}

/// A standby extra-read control whose index names a read cell outside the layout plants nothing: the host-loss run
/// under it reads no record past the standby's own views, is unplanted, and reports the unplanted run.
#[test]
fn a_standby_extra_read_of_a_cell_outside_the_layout_plants_nothing() {
    let clean = run_shared(&Config::host_loss(1)).expect("a run inside the limits");
    let shards = clean.shards.len();
    let index = super::standby_extra_index(hosts::DUTY_CELL, shards + 7);
    let config = Config::host_loss(1).hostile(Plant::StandbyExtraRead, index);
    let report = run(&config).expect("a run inside the limits");
    assert!(
        !report.planted,
        "a read cell outside the layout plants nothing"
    );
    assert_eq!(report.verdicts, clean.verdicts);
}

/// The store-instance scenario's kill of the store is suppressed only on the cell its read addresses: under
/// `NamespaceUnserved` at s4, the duty cell, the run reads no record under another namespace and runs, and under the
/// same plant at another cell the stale read is served, so the run is refused before any draw as a store kill its
/// profile does not admit, as it is under every other plant.
#[test]
fn an_off_target_namespace_plant_leaves_the_store_kill_admission_in_force() {
    let config = Config::record_namespace(1);
    let duty = config.hostile(Plant::NamespaceUnserved, hosts::DUTY_CELL as u32);
    assert!(
        run(&duty).is_ok(),
        "the addressed cell's plant serves no stale read"
    );
    let refused = |config: &Config| {
        let stopped = run(config).err();
        matches!(
            stopped,
            Some(Stopped::Inadmissible(faults::Inadmissible {
                kind: faults::Kind::Hostile(faults::Hostile::StoreKill),
                ..
            }))
        )
    };
    let other = config.hostile(Plant::NamespaceUnserved, hosts::DUTY_CELL as u32 + 1);
    assert!(
        refused(&other),
        "an off-target plant: {:?}",
        run(&other).err()
    );
    let unrelated = config.hostile(Plant::IgnoredShare, 0);
    assert!(refused(&unrelated), "{:?}", run(&unrelated).err());
}

/// The racing case's guard for an unfired race: a race hook on reconciler 0's census read that its actuation left
/// unfired stops the racing run by name, and the same unfired hook in a run of another scenario stops nothing.
#[test]
fn an_unfired_race_hook_stops_the_racing_run_by_name_and_no_other() {
    let unfired = |config: &Config| {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.start_hosts();
        let zone = fleet.reconcilers[0].zone;
        let hook: Box<dyn FnOnce()> = Box::new(|| panic!("the hook ran"));
        fleet.reconcilers[0].effects.borrow_mut().hook = Some((Key::Standbys(zone), hook));
        catch_unwind(AssertUnwindSafe(|| fleet.raced_back()))
            .map_err(|panic| *panic.downcast::<&str>().expect("a static panic"))
    };
    assert_eq!(
        unfired(&Config::racing(1)),
        Err("reconciler 0 read no census, so the race never ran")
    );
    assert_eq!(unfired(&Config::settle(1)), Ok(()));
}

/// Each logged actuation counts its status's zone host hold once, under the reconciler that surveyed it. Both
/// reconcilers of the racing fleet survey the hosts' first round, ahead of every host report, so both statuses read
/// the hold. Reconciler 1's survey comes back from the race with its loop, as the race's hook leaves them, and the log
/// counts one held tick under reconciler 1 and none under reconciler 0; reconciler 0's own turn then counts one under
/// reconciler 0 and leaves reconciler 1's count at one.
#[test]
fn a_raced_actuation_counts_its_zone_host_hold_under_reconciler_1_and_a_turn_under_its_own() {
    let config = Config::racing(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.start_hosts();
    let [own, raced] = [0, 1].map(|r| fleet.survey_turn(r));
    let held = [&own, &raced].map(|survey| survey.status().holds.zone_host);
    assert_eq!(held, [true; 2], "surveys ahead of every host report");
    let other = fleet.reconcilers[1].zone_loop.take();
    let other = other.expect("reconciler 1's loop");
    *fleet.raced.borrow_mut() = Some((other, raced, Vec::new()));
    fleet.raced_back();
    let round = fleet.round - fleet.host_start;
    let counted = |fleet: &Fleet<'_>| {
        let log = &fleet.recon;
        let ticks = [log.held_ticks_of(0), log.held_ticks_of(1)];
        (ticks, log.zone_held_rounds.clone())
    };
    assert!(fleet.recon.raced && fleet.reconcilers[1].zone_loop.is_some());
    assert_eq!(counted(&fleet), ([0, 1], vec![round]), "the raced tick");
    fleet.actuate_turn(0, own);
    assert_eq!(
        counted(&fleet),
        ([1, 1], vec![round; 2]),
        "reconciler 0's turn"
    );
}

/// The panic text of `run`, or `None` when it returns.
fn panic_text(run: impl FnOnce()) -> Option<String> {
    let panic = catch_unwind(AssertUnwindSafe(run)).err()?;
    match panic.downcast::<String>() {
        Ok(text) => Some(*text),
        Err(panic) => Some(
            panic
                .downcast::<&str>()
                .map_or_else(|_| String::new(), |t| t.to_string()),
        ),
    }
}

/// A seeded fleet of `config` with its hosts started and one host loss counted, as the reconciler plants read it
/// after a loss.
fn after_a_loss(config: &Config) -> Fleet<'_> {
    let mut fleet = seeded(config);
    fleet.start_hosts();
    fleet.log.host_losses = 1;
    fleet
}

/// The first shard of loop 0's zone whose census slot the stored census lists, with that slot's entry.
fn first_slot(
    fleet: &Fleet,
) -> (
    crate::net::ownership::Shard,
    crate::failover::standbys::Entry,
) {
    let zone = fleet.reconcilers[0].zone;
    let census = fleet.census_now(zone).expect("a stored census");
    let slots = fleet.cells.iter().map(|cell| cell.placement.shard);
    let mut slots = slots.filter_map(|shard| Some((shard, census.slot(shard)?)));
    slots.next().expect("a listed slot")
}

/// The reconciler turn's guard for an unexpected discard: a loop's second actuation of the survey it already actuated
/// is discarded as `Repeated`, and the turn stops the run by name.
#[test]
fn a_repeated_actuation_of_a_tick_s_survey_stops_the_reconciler_turn_by_name() {
    let config = Config::settle(1);
    let mut fleet = after_a_loss(&config);
    let survey = fleet.survey_turn(0);
    assert_eq!(panic_text(|| fleet.actuate_turn(0, survey.clone())), None);
    let repeated = panic_text(|| fleet.actuate_turn(0, survey));
    let expected = "reconciler 0's actuation of its tick's survey: Repeated";
    assert_eq!(repeated.as_deref(), Some(expected));
}

/// The racing case's guard for an unexpected discard: the race's actuation of reconciler 1's survey, run inside
/// reconciler 0's census read, stops the run by name when reconciler 1's loop already actuated that survey, and
/// returns the loop with its outcomes when it did not.
#[test]
fn a_race_over_a_survey_its_loop_already_actuated_stops_by_name() {
    let raced = |repeat: bool| {
        let config = Config::racing(1);
        let mut fleet = after_a_loss(&config);
        let (shard, entry) = first_slot(&fleet);
        let mut first = fleet.survey_turn(0);
        let second = fleet.survey_turn(1);
        if repeat {
            assert_eq!(panic_text(|| fleet.actuate_turn(1, second.clone())), None);
        }
        fleet.race_queue = Some(second);
        let reserve = crate::failover::zone_loop::plan::Step::Reserve {
            shard,
            host: entry.host,
            target: entry.target,
        };
        first.edit().plan.steps.push(reserve);
        fleet.race(0, &first, super::reconcile::loop_now(fleet.round));
        let hook = fleet.reconcilers[0].effects.borrow_mut().hook.take();
        let (_, then) = hook.expect("the race's read hook");
        let stopped = panic_text(then);
        (stopped, fleet.raced.borrow().is_some())
    };
    let expected = "the race's actuation of its own tick's survey: Repeated";
    assert_eq!(raced(true), (Some(expected.to_string()), false));
    assert_eq!(raced(false), (None, true));
}

/// The slot-moved case's guard for a wrong incumbent: the read hook that moves a designation's census slot stops the
/// run by name when the slot names a host other than the designation's, and moves the slot to another running host
/// when it names the designation's host.
#[test]
fn a_slot_move_whose_slot_names_another_host_than_the_designation_stops_by_name() {
    let moved = |wrong: bool| {
        let config = Config::slot_moved(1);
        let mut fleet = after_a_loss(&config);
        let (shard, entry) = first_slot(&fleet);
        let zone = fleet.reconcilers[0].zone;
        let members = fleet.topology.members.iter();
        let mut others = members.filter(|of| of.zone == zone && of.host != entry.host);
        let host = match wrong {
            true => others.next().expect("another host of the zone").host,
            false => entry.host,
        };
        let mut survey = fleet.survey_turn(0);
        let designate = crate::failover::zone_loop::plan::Step::Designate {
            shard,
            host,
            target: entry.target,
        };
        survey.edit().plan.steps.push(designate);
        fleet.move_slot(0, &survey);
        let hook = fleet.reconcilers[0].effects.borrow_mut().hook.take();
        let (_, then) = hook.expect("the move's read hook");
        let stopped = panic_text(then);
        let moved = fleet.moved.borrow().map(|(_, planned, _)| planned);
        (stopped, moved)
    };
    let (stopped, unmoved) = moved(true);
    let text = stopped.expect("the wrong incumbent stops the hook");
    assert!(
        text.contains("the slot names the designation's host"),
        "{text}"
    );
    assert_eq!(unmoved, None);
    let (stopped, planned) = moved(false);
    assert_eq!(stopped, None);
    assert!(planned.is_some(), "the move committed");
}

/// The `large` layout as its documentation states it, a shape `Shape::check` accepts, placed with no decision: two
/// zones of six hosts in the partitions (H0, H1), (H2, H3), (H4) and (H5), and eight shards a zone. In each zone H0
/// owns four shards, H2 and H4 two each, and H1, H3 and H5 none; H1 stands by for two shards, H3 and H5 for three
/// each, and H0, H2 and H4 for none; each of H1, H3 and H5 stands by for shards of two owners; every standby stands in
/// its shard's zone outside its owner's partition; and zone 2 places its hosts and shards as zone 1 does.
#[test]
fn the_large_layout_places_eight_shards_a_zone_on_three_owners_with_each_standby_outside_its_owners_partition()
 {
    use crate::failover::arbiter::Partition;
    use crate::failover::standbys::Zone;
    let shape = Config::large(1).shape;
    assert_eq!(shape.check(), Ok(()));
    assert_eq!(shape.placing.counts(), Some((2, 4, 6, 16)));
    let mut draws = Draws::record(1);
    let topology = Topology::draw(&shape, &mut draws).unwrap();
    assert_eq!(draws.decisions(), 0, "the large layout takes no decision");
    let (members, placements) = (&topology.members, &topology.placements);
    assert_eq!((members.len(), placements.len()), (12, 16));
    for (at, member) in members.iter().enumerate() {
        let (zone, host) = (at / 6, at % 6);
        assert_eq!(member.zone, Zone(zone as u16 + 1), "member {at}");
        assert_eq!(
            member.partition,
            Partition([0, 0, 1, 1, 2, 3][host]),
            "member {at}"
        );
    }
    for zone in 0..2 {
        let of_zone = &placements[zone * 8..(zone + 1) * 8];
        // Each shard and its two hosts lie in the zone, so a member's index less the zone's first is its host.
        for (at, placement) in of_zone.iter().enumerate() {
            let (owner, standby) = (&members[placement.owner], &members[placement.standby]);
            assert_eq!(placement.zone, Zone(zone as u16 + 1), "zone {zone} s{at}");
            assert_eq!(
                (owner.zone, standby.zone),
                (placement.zone, placement.zone),
                "zone {zone} s{at}"
            );
        }
        let host = |member: usize| member - zone * 6;
        let owned = |h: usize| of_zone.iter().filter(|p| host(p.owner) == h).count();
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(owned),
            [4, 0, 2, 0, 2, 0],
            "zone {zone}"
        );
        let stood = |h: usize| of_zone.iter().filter(|p| host(p.standby) == h).count();
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(stood),
            [0, 2, 0, 3, 0, 3],
            "zone {zone}"
        );
        for standby in [1, 3, 5] {
            let owners: BTreeSet<usize> = (of_zone.iter())
                .filter(|p| host(p.standby) == standby)
                .map(|p| host(p.owner))
                .collect();
            assert_eq!(
                owners.len(),
                2,
                "zone {zone}: H{standby} stands by for {owners:?}"
            );
        }
        for (at, placement) in of_zone.iter().enumerate() {
            let (owner, standby) = (&members[placement.owner], &members[placement.standby]);
            assert_ne!(owner.partition, standby.partition, "zone {zone} s{at}");
            let first = &placements[at];
            assert_eq!(
                (host(placement.owner), host(placement.standby)),
                (first.owner, first.standby),
                "zone {zone} s{at} follows zone 1"
            );
        }
    }
}

#[test]
fn each_placement_takes_a_least_loaded_owner_and_a_standby_outside_its_partition() {
    let shape = Shape {
        zones: 2,
        partitions: 2,
        hosts: 5,
        shards: 14,
        objects: 1,
        reconcilers: 1,
        placing: Placing::Drawn,
        cap: 4,
        roles_max: super::ROLES_MAX,
        share_bytes: super::SHARE_BYTES,
    };
    for root in [1, 2, 3] {
        let topology = Topology::draw(&shape, &mut Draws::record(root)).unwrap();
        let members = &topology.members;
        let (mut owned, mut stood) = (vec![0; members.len()], vec![0; members.len()]);
        for placement in &topology.placements {
            let (owner, standby) = (&members[placement.owner], &members[placement.standby]);
            assert_eq!((owner.zone, standby.zone), (placement.zone, placement.zone));
            assert_ne!(owner.partition, standby.partition);
            let zone = |at: &usize| members[*at].zone == placement.zone;
            let fewest = (0..members.len()).filter(zone).map(|at| owned[at]).min();
            assert_eq!(Some(owned[placement.owner]), fewest);
            let apart = |at: &usize| zone(at) && members[*at].partition != owner.partition;
            let fewest = (0..members.len()).filter(apart).map(|at| stood[at]).min();
            assert_eq!(Some(stood[placement.standby]), fewest);
            owned[placement.owner] += 1;
            stood[placement.standby] += 1;
        }
        for at in 0..members.len() {
            assert_eq!(topology.roles(at), owned[at] + stood[at]);
        }
    }
    let one = Shape {
        partitions: 1,
        ..shape
    };
    let topology = Topology::draw(&one, &mut Draws::record(1)).unwrap();
    for placement in &topology.placements {
        assert_ne!(placement.owner, placement.standby);
        let standby = &topology.members[placement.standby];
        assert_eq!(
            standby.zone, placement.zone,
            "one partition holds the standby"
        );
    }
}

#[test]
fn the_pinned_runs_pass_and_the_root_sweep_prints_one_line_a_run() {
    let cells = super::reconcile::CrashCell::all();
    pinned_runs_repeat_their_digests(1);
    let table =
        crash_table(CRASH_TABLE_ROOT, &cells[..1], run_shared).expect("a credited crash cell");
    let digest = Sha256::digest(run(&Config::crash(1, cells[0])).unwrap().digest());
    let line = format!(
        "fleet: pinned crash-table root 1: credit pass; digest {}",
        hex(&digest)
    );
    assert_eq!(
        table, line,
        "the crash table's digest hashes its cells' digests in order"
    );
    let lines = roots(1..=1, run_shared).expect("root 1 passes");
    assert_eq!(lines.len(), 3);
    let settle = lines[2]
        .strip_prefix("fleet: roots: 2 runs passed, 0 takeovers, settle at most ")
        .and_then(|rest| rest.strip_suffix(" of 64 rounds"))
        .expect("the closing line");
    let slowest: u64 = settle.parse().expect("a round count");
    assert!(
        (DOWN_ROUNDS..=SETTLE_ROUNDS).contains(&slowest),
        "{slowest}"
    );
}

/// Takes each pinned run on `root` from the test process's shared runs ([`run_shared`]) and replays it, then runs
/// each afresh and asserts the same digest line. The fast tier checks root 1 and the scheduled tier root 2.
pub(super) fn pinned_runs_repeat_their_digests(root: u64) {
    let pinned = pinned_runs(Some(root), run_shared).expect("the pinned runs pass and replay");
    let on_root: Vec<_> = pins(Some(root)).collect();
    assert_eq!(pinned.len(), on_root.len());
    assert!(!pinned.is_empty(), "root {root} holds pinned runs");
    for (line, (name, config, root)) in pinned.iter().zip(on_root) {
        let digest = run(&config(root)).unwrap().digest();
        let again = format!("fleet: pinned {name} root {root}: credit pass; digest {digest}");
        assert_eq!(line, &again, "a second run reports the same digest");
    }
}

#[test]
fn a_run_with_no_credit_or_no_report_stops_the_pinned_case_and_the_root_sweep() {
    let hostile = Config::six(1).hostile(Plant::TwinTenure, 2);
    let lines = run_shared(&hostile).unwrap().lines().join("\n");
    assert!(
        lines.contains("credit FAIL [two hosts own one attempt of a shard]"),
        "{lines}"
    );
    assert_eq!(
        credited_replay("six", &hostile, run_shared).map(|report| report.digest()),
        Err(lines.clone())
    );
    assert_eq!(
        sweep([Config::six(1), hostile].into_iter(), run_shared),
        Err(lines)
    );

    let mut wide = Config::six(1);
    wide.shape.shards = 33;
    let refused = "root 1: Shape(Shards(33))";
    assert_eq!(
        credited_replay("six", &wide, run).map(|report| report.digest()),
        Err(format!("six {refused}"))
    );
    assert_eq!(sweep([wide].into_iter(), run), Err(refused.into()));

    let report = passing(&Config::six(1));
    assert_eq!(alike("six", &report, &Ok(report.clone())), Ok(()));
    let other = Ok(passing(&Config::six(2)));
    let differs = alike("six", &report, &other).unwrap_err();
    assert!(
        differs.starts_with("six root 1 replayed to Ok("),
        "{differs}"
    );
    let stopped = Err(Stopped::Shape(Refused::Shards(33)));
    let refused = "six root 1 replayed to Err(Shape(Shards(33)))";
    assert_eq!(alike("six", &report, &stopped), Err(refused.into()));
}

/// The three sweeps that decide the scheduled cases' credit refuse a run that stops before it runs: the catalog's
/// sweep over roots (`catalog::swept`) and its digest lines (`catalog::digests`) a shape the fleet refuses, and the
/// drawn cycles' sweep (`cycles::discover`) a shape the cycles refuse and a list of no configuration. The cases that
/// make runs are the scheduled tier's ([`the_sweeps_credit_only_the_required_outcome_beside_an_equal_replay`]).
#[test]
fn each_sweep_refuses_a_run_that_stops_before_it_runs() {
    use super::catalog::{Entry, digests, swept};
    let mut wide = Config::six(1);
    wide.shape.shards = 33;
    let wide = [Entry::new("wide", wide)];
    let refused = "wide root 1: Shape(Shards(33))";
    assert_eq!(
        swept(&wide, 1..=2),
        Err(format!(
            "2 of 2 runs failed: {refused}; wide root 2: Shape(Shards(33))\n"
        ))
    );
    assert_eq!(digests(&wide, 1), Err(refused.into()));
    let mut small = Config::large(1);
    small.shape.objects = 2;
    let stopped = cycles::discover([small].into_iter()).unwrap_err();
    assert!(
        stopped.starts_with("1 runs failed: root 1: Shape(Objects(2))"),
        "{stopped}"
    );
    // A sweep over no configuration judged no run, and its closing line would credit none.
    assert_eq!(
        cycles::discover(std::iter::empty()),
        Err("no run to judge".to_owned())
    );
}

/// The catalog's credit of one run and the sweeps' refusals of runs that miss it. An entry is met only by its
/// required outcome: a legal entry by credit pass, and not by a failed verdict or a missing witness; a hostile entry
/// and a required failure not by a legal pass, nor, in a run with no hosts, beside an unrun verdict, the census's
/// included, which the credit of such a run reads. An entry of a hostile profile requires the hostile outcome. On
/// copies of the host loss's report, a hosted scenario's hostile entry is met by the hostile credit beside every
/// witness alone, and its required failure by a verdict of its rule beside every witness or by an outcome of its
/// rule, and not beside a failed verdict of another rule that the credit reads. A run is credited only beside an
/// equal replay.
/// Each sweep returns an error for a run that misses its entry's outcome: the catalog's sweep over roots
/// (`catalog::swept`), its digest lines (`catalog::digests`) and the drawn cycles' sweep (`cycles::discover`). The
/// cycles' sweep requires credit pass under every profile, refuses a run whose replay is another report, and sends
/// its first passing run through the boundary controls, which refuse a run with no boundary sample; that refusal
/// keeps the runs that failed ahead of it.
#[test]
#[ignore = "the sweeps' credit of nine runs of the six-host and host-loss layouts; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn the_sweeps_credit_only_the_required_outcome_beside_an_equal_replay() {
    use super::catalog::{Entry, Required, digests, swept};
    let report = passing(&Config::six(1));
    let legal = Entry::new("restarts-six", Config::six(1));
    assert_eq!(legal.required, Required::Pass);
    // An entry of a hostile profile, a plant's or an armed one's, requires the hostile outcome.
    let planted = Config::six(1).hostile(Plant::TwinTenure, 2);
    for config in [planted, Config::six(1).arm(faults::Hostile::Clock)] {
        let required = Entry::new("hostile", config).required;
        assert_eq!(required, Required::Hostile, "{:?}", config.profile);
    }
    assert!(legal.met(&report));
    assert_eq!(legal.credited(&report, &Ok(report.clone())), Ok(()));
    let other = Ok(passing(&Config::six(2)));
    let differs = legal.credited(&report, &other).unwrap_err();
    assert!(differs.starts_with("replayed to Ok("), "{differs}");
    let stopped = Err(Stopped::Shape(Refused::Shards(33)));
    let refused = "replayed to Err(Shape(Shards(33)))";
    assert_eq!(legal.credited(&report, &stopped), Err(refused.into()));

    let mut failed = report.clone();
    failed.verdicts.one_owner = Verdict::Fail(oracles::TWO_OWNERS, "shard 1".into());
    assert!(!legal.met(&failed), "a failed verdict");
    let unmet = legal.credited(&failed, &Ok(failed.clone()));
    assert_eq!(unmet, Err(failed.credit().word()));
    let mut unrun = report.clone();
    unrun.verdicts.retained = Verdict::Unrun(oracles::UNSWEPT);
    assert!(!legal.met(&unrun), "an unrun verdict");
    let lost = passing(&Config::host_loss(1));
    let host_loss = Entry::new("host-loss", Config::host_loss(1));
    assert!(host_loss.met(&lost));
    let mut unwitnessed = lost.clone();
    unwitnessed.hosts.takeovers.clear();
    assert_eq!(
        unwitnessed.credit(),
        Verdict::Unrun(hosts::TAKEOVERS),
        "{}",
        unwitnessed.summary()
    );
    assert!(!host_loss.met(&unwitnessed), "a missing witness");

    let hostile = Entry {
        required: Required::Hostile,
        ..legal.clone()
    };
    assert!(!hostile.met(&report), "a legal pass is no hostile outcome");
    let failing = Entry {
        required: Required::Fails(oracles::TWO_OWNERS),
        ..legal.clone()
    };
    assert!(!failing.met(&report), "a legal pass is no required failure");
    assert!(failing.met(&failed));
    let another = Entry {
        required: Required::Fails(oracles::FLIP_REQUEST),
        ..legal.clone()
    };
    assert!(!another.met(&failed), "a failure of another rule");
    // Beside the required failure, every other verdict the credit would read has passed. The credit of a run with
    // no hosts reads every named verdict, the census's too, which its scenario does not judge: a copy of the passing
    // report with an unrun census verdict has that verdict as its credit. The failed copy with an unrun retained-set
    // verdict does not meet the entry, and neither does the failed copy with the unrun census verdict.
    let unreserved = Some(Verdict::Unrun(oracles::NO_RESERVATION));
    assert_eq!(report.verdicts.census, None);
    assert!(!report.config.scenario.judges("census cap"));
    let mut counted = report.clone();
    counted.verdicts.census = unreserved.clone();
    assert_eq!(Some(counted.credit()), unreserved);
    let mut unswept = failed.clone();
    unswept.verdicts.retained = Verdict::Unrun(oracles::UNSWEPT);
    assert!(!failing.met(&unswept), "beside an unrun verdict");
    let mut uncounted = failed.clone();
    uncounted.verdicts.census = unreserved;
    assert!(
        !failing.met(&uncounted),
        "beside an unrun verdict its scenario does not judge"
    );

    // A hosted scenario's entry reads the scenario's outcome beside the credit. A hostile entry is met by the hostile
    // credit of a run that reached every witness, and not by a hostile run short of one.
    let hostile_loss = Entry {
        required: Required::Hostile,
        ..host_loss.clone()
    };
    let mut armed = lost.clone();
    armed.config.profile = Profile::Arm(faults::Hostile::Clock);
    assert_eq!(
        armed.credit(),
        Verdict::Unrun(HOSTILE),
        "{}",
        armed.summary()
    );
    assert!(hostile_loss.met(&armed), "a hostile run with every witness");
    let mut short = armed.clone();
    short.hosts.takeovers.clear();
    assert_eq!(short.credit(), Verdict::Unrun(hosts::TAKEOVERS));
    assert!(
        !hostile_loss.met(&short),
        "a hostile run short of a witness"
    );
    // A required failure is met by a failed verdict of its rule beside every witness, and by an outcome that fails
    // with its rule. It is not met by its verdict's failure beside a missing witness, or beside an outcome that fails
    // with another rule.
    let two_owners = Verdict::Fail(oracles::TWO_OWNERS, "shard 1".into());
    let failing_loss = Entry {
        required: Required::Fails(oracles::TWO_OWNERS),
        ..host_loss.clone()
    };
    let mut twice_owned = lost.clone();
    twice_owned.verdicts.one_owner = two_owners.clone();
    assert!(hosts::expected(&twice_owned).passed());
    assert!(
        failing_loss.met(&twice_owned),
        "a failed verdict of its rule"
    );
    // The credit names the first failed verdict, and the entry reads them all: a second verdict that fails by
    // another rule leaves the credit as it was and the entry unmet, and the entry's credit of the run names it.
    let unserved = Verdict::Fail(oracles::UNSERVED, "shard 1".into());
    let mut second = twice_owned.clone();
    second.verdicts.retained = unserved.clone();
    assert_eq!(second.credit(), two_owners);
    assert!(hosts::expected(&second).passed());
    assert!(
        !failing_loss.met(&second),
        "beside a failed verdict of another rule"
    );
    let named = failing_loss.credited(&second, &Ok(second.clone()));
    assert_eq!(named, Err(unserved.word()));
    // The one failed verdict the credit does not read is the settle verdict's under a failed prober premise: the
    // entry is met beside it, and unmet beside the same verdict of a run whose premise held.
    let mut unsettled = twice_owned.clone();
    unsettled.verdicts.settles = Verdict::Fail(oracles::UNSETTLED, "shard 1".into());
    assert!(!failing_loss.met(&unsettled), "beside an unexcused settle");
    unsettled.recon.premise_failed = true;
    assert_eq!(unsettled.credit(), two_owners);
    assert!(hosts::expected(&unsettled).passed());
    assert!(failing_loss.met(&unsettled), "beside the excused settle");
    let stale = Entry {
        required: Required::Fails(hosts::STALE_HIT),
        ..host_loss.clone()
    };
    let mut stale_hit = lost.clone();
    stale_hit.hosts.stale_hits = 1;
    assert_eq!(hosts::expected(&stale_hit).rule(), Some(hosts::STALE_HIT));
    assert_eq!(stale_hit.credit().rule(), Some(hosts::STALE_HIT));
    assert!(stale.met(&stale_hit), "an outcome that fails with its rule");
    let mut unreached = unwitnessed.clone();
    unreached.verdicts.one_owner = two_owners.clone();
    assert_eq!(unreached.credit(), two_owners);
    assert!(!failing_loss.met(&unreached), "beside a missing witness");
    let mut both = stale_hit.clone();
    both.verdicts.one_owner = two_owners.clone();
    assert_eq!(both.credit(), two_owners);
    assert!(
        !failing_loss.met(&both),
        "beside an outcome of another rule"
    );

    let lines = report.lines().join("\n");
    let unmet = format!("1 of 1 runs failed: restarts-six root 1: pass\n{lines}");
    assert_eq!(swept(std::slice::from_ref(&hostile), 1..=1), Err(unmet));
    let unmet = format!("restarts-six root 1: pass\n{lines}");
    assert_eq!(digests(std::slice::from_ref(&hostile), 1), Err(unmet));

    // The drawn cycles' sweep: a run that ends without credit, a run under a hostile profile, a run whose replay is
    // another report, and a first passing run with no boundary sample for the boundary controls.
    let twin = Config::six(1).hostile(Plant::TwinTenure, 2);
    let uncredited = cycles::discover([twin].into_iter()).unwrap_err();
    assert!(
        uncredited
            .starts_with("1 runs failed: root 1: FAIL [two hosts own one attempt of a shard]"),
        "{uncredited}"
    );
    // Cycle discovery requires a passing run for credit; it reports a run armed with `Hostile::Clock` as unrun.
    let armed = Config::six(1).arm(faults::Hostile::Clock);
    let armed = cycles::discover([armed].into_iter()).unwrap_err();
    assert!(
        armed.starts_with(&format!("1 runs failed: root 1: unrun [{HOSTILE}]")),
        "{armed}"
    );
    let another = |_: &Config, _: &super::Recording| run(&Config::six(2));
    let replayed = cycles::discover_by([Config::six(1)].into_iter(), another).unwrap_err();
    assert!(
        replayed.starts_with("1 runs failed: root 1: replayed to Ok("),
        "{replayed}"
    );
    // The first passing run goes through the boundary controls, which a run with no boundary sample cannot carry.
    assert_eq!(
        cycles::discover([Config::six(1)].into_iter()),
        Err("the boundary controls need a report with a boundary sample".to_owned())
    );
    // A run that stopped ahead of the report the controls refuse stays in the error, behind the controls' text.
    let mut small = Config::large(1);
    small.shape.objects = 2;
    let behind = cycles::discover([small, Config::six(1)].into_iter()).unwrap_err();
    assert_eq!(
        behind,
        "the boundary controls need a report with a boundary sample\n1 runs failed: root 1: Shape(Objects(2))"
    );
    println!("fleet: scheduled sweeps credit-and-refusals root 1: pass");
}

const INVENTORY: &str = include_str!("../../../../../../scripts/test-inventory.json");

/// The tools crate's cycle-set judge defines four matching constants; a tools-crate test checks each fleet value
/// against its namesake in the judge.
const FLEET_LINK_ROUNDS: u64 = 40;
const FLEET_CYCLE_ROUNDS: u64 = 16;
const FLEET_CYCLE_ZONES: u64 = 2;
const FLEET_CYCLE_RECONCILERS: u64 = 2;

/// The lane's judge of the drawn cycles reads a link delay's rounds, a run's drawn rounds, the layout's zones and the
/// reconcilers a zone of the two-reconciler row as constants of its own, which must be the fleet's. The judge requires
/// the product of the last two as the row's ticking reconcilers, the count `Reconciled::complete` derives from the
/// shape of `cycles::reconciled_config`.
#[test]
fn the_cycle_set_judge_reads_the_fleets_delay_and_round_counts() {
    assert_eq!(FLEET_LINK_ROUNDS, super::cycles::LINK_ROUNDS);
    assert_eq!(FLEET_CYCLE_ROUNDS, super::cycles::ROUNDS as u64);
    let zones = Config::large(1).shape.zones;
    assert_eq!(FLEET_CYCLE_ZONES, u64::from(zones));
    let shape = super::cycles::reconciled_config(1).shape;
    assert_eq!(shape.zones, zones, "the two-reconciler row's zones");
    assert_eq!(FLEET_CYCLE_RECONCILERS, u64::from(shape.reconcilers));
}

/// `inventory_row` panics if qualified lane `lane` lacks a row with `id`.
fn inventory_row(lane: &str, id: &str) -> serde_json::Value {
    let inventory: serde_json::Value = serde_json::from_str(INVENTORY).expect("the inventory");
    let rows = inventory["qualified"][lane]["rows"].as_array();
    let row = (rows.expect("the lane's rows").iter()).find(|row| row["id"] == id);
    row.expect("the row").clone()
}

/// The members of row `id` of qualified lane `lane` in the test inventory, in their order; a missing row, a missing
/// member list or a member that is not a string panics.
pub(in crate::net::takeover_history_tests) fn inventory_members(
    lane: &str,
    id: &str,
) -> Vec<String> {
    let row = inventory_row(lane, id);
    let members = row["members"].as_array();
    (members.expect("the row's members").iter())
        .map(|member| member.as_str().expect("a member").to_owned())
        .collect()
}

#[test]
fn the_inventory_rows_list_the_pinned_runs_and_the_swept_roots() {
    use super::cycles::{DELAY_ROOTS, ERROR_ROOTS, RECONCILER_ROOTS};
    let members = inventory_members;
    let mut pinned: Vec<String> = (PINNED.iter())
        .map(|(name, _, root)| format!("{name} root {root}"))
        .collect();
    pinned.push(format!("crash-table root {CRASH_TABLE_ROOT}"));
    assert_eq!(members("campaigns", "fleet-replay"), pinned);
    let swept: Vec<String> = [Config::six, Config::dense]
        .into_iter()
        .flat_map(|config| ROOTS.map(config))
        .map(|config| {
            let shape = config.shape;
            let hosts = shape.hosts * u32::from(shape.zones);
            format!("root {} hosts {hosts} shards {}", config.root, shape.shards)
        })
        .collect();
    assert_eq!(members("long-run", "fleet-roots"), swept);
    let catalog = super::catalog::catalog();
    let scenarios: Vec<String> = (catalog.iter())
        .flat_map(|entry| ROOTS.map(move |root| format!("{} root {root}", entry.name)))
        .collect();
    assert_eq!(members("long-run", "fleet-scenarios"), scenarios);
    // Each drawn-cycles set with one change runs the roots of its range, and its row lists one member a root.
    for (id, roots) in [
        ("fleet-cycles-delay", DELAY_ROOTS),
        ("fleet-cycles-errors", ERROR_ROOTS),
        ("fleet-cycles-reconcilers", RECONCILER_ROOTS),
    ] {
        let roots: Vec<String> = roots.map(|root| format!("root {root}")).collect();
        assert_eq!(members("long-run", id), roots, "{id}");
    }
    // The `fleet-scenarios` member expression accepts a pass for names outside its exclusion list, so the list must
    // contain exactly the catalog names whose required outcome is other than `Pass`.
    let row = inventory_row("long-run", "fleet-scenarios");
    let member = row["member"].as_str().expect("the member expression");
    let excluded = (member.split_once("(?!(?:")).and_then(|(_, rest)| rest.split_once(") root )"));
    let excluded: Vec<&str> = excluded.expect("the exclusion").0.split('|').collect();
    let unpassed =
        (catalog.iter()).filter(|entry| entry.required != super::catalog::Required::Pass);
    let unpassed: Vec<&str> = unpassed.map(|entry| entry.name.as_str()).collect();
    assert_eq!(excluded, unpassed);
    // The sweep's count line counts a run as legal by its entry's required outcome, and the row's judge by the
    // profile its line names. An entry requires credit pass exactly when its profile is legal, so the two counts
    // agree.
    for entry in &catalog {
        assert_eq!(
            entry.required == super::catalog::Required::Pass,
            entry.config.profile == Profile::Legal,
            "{}",
            entry.name
        );
    }
}

/// The held-INVALIDATE settle's directed rows on a seeded cell: for each committed page
/// value, whether `Cell::settle_held` credits the held INVALIDATE of object 1 under tenure `T`, by the warm loader's
/// rule. A page version under `T`'s fence that holds an entry of the object's key, whatever the entry's interval,
/// excludes it (version 0 is judged by its key); one that holds only another key's entry does not; one under
/// another tenure's fence does not; a saturated version under `T`'s fence excludes every object on the page; a
/// saturated version whose entry bytes do not decode is no evidence; and an entry held for another tenure stays
/// unsettled. The history records the INVALIDATE of each excluded object once, as unanswered and covered, that of no other
/// object, and none as acknowledged. Each row states the count of entries left unsettled and the excluded objects.
#[test]
fn a_held_invalidate_settles_by_the_warm_loaders_exclusion_rule_on_each_directed_row() {
    use crate::failover::records::CoveragePage;
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Interval, encode_entries};
    const T: Tenure = Tenure { g: 3, a: 12 };
    let interval =
        |low, high| Interval::new(CacheVersion(low), CacheVersion(high)).expect("an interval");
    // A key of the same page as object 1's, so a value holding it alone is a valid page that omits the object.
    let other = |cell: &Cell| {
        let page = cell.world.page_key(1);
        (2..=cell.world.objects.len() as u8)
            .find(|&m| cell.world.page_key(m) == page)
            .map(object_key)
    };
    let settled = |row: &str, value: &dyn Fn(&Cell) -> CoveragePage, held_by: Tenure| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        let mut cell = fleet.cells.into_iter().next().expect("a cell");
        let page = cell.world.page_key(1);
        let mut client = crate::storage::store_tests::client(&cell.world.records);
        let read = client.read::<CoveragePage>(page).expect("a seeded page");
        client
            .replace(&read, value(&cell))
            .expect("the page commits");
        cell.unsettled.push((1, page, held_by));
        let events = cell.world.events.len();
        cell.settle_held(T);
        let logged = cell.world.events[events..].iter().map(|event| match event {
            Event::Unanswered {
                n,
                tenure: T,
                left: Some(Left::Covered),
                ..
            } => *n,
            _ => panic!("{row}: no client read an acknowledgment"),
        });
        let mut logged: Vec<u8> = logged.collect();
        logged.sort_unstable();
        let excluded: Vec<u8> = cell.invalidated.iter().copied().collect();
        assert_eq!(logged, excluded, "{row}: one row for each excluded object");
        (cell.unsettled.len(), excluded)
    };
    let fence = |tenure: Tenure| (tenure.g << 32) | tenure.a;
    let page = |tenure: Tenure, saturated, entries: Vec<u8>| CoveragePage {
        fence: fence(tenure),
        saturated,
        entries,
        ..CoveragePage::default()
    };
    let own_key = |low| {
        move |_: &Cell| {
            page(
                T,
                false,
                encode_entries(&[(object_key(1), interval(low, low + 4))]),
            )
        }
    };
    let none = Vec::new();
    assert_eq!(
        settled("the key at version 0", &own_key(0), T),
        (0, vec![1])
    );
    assert_eq!(
        settled("the key at versions 5 to 9", &own_key(5), T),
        (0, vec![1])
    );
    let others = |cell: &Cell| {
        let key = other(cell).expect("a second object on object 1's page");
        page(T, false, encode_entries(&[(key, interval(0, 4))]))
    };
    assert_eq!(settled("another key alone", &others, T), (0, none.clone()));
    let foreign = |_: &Cell| {
        let entries = encode_entries(&[(object_key(1), interval(0, 4))]);
        page(Tenure { g: 3, a: 14 }, false, entries)
    };
    assert_eq!(
        settled("another tenure's fence", &foreign, T),
        (0, none.clone())
    );
    let saturated = |_: &Cell| page(T, true, Vec::new());
    // Every object on object 1's page, and no other, leaves the retained set.
    let on_page: Vec<u8> = {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        let cell = &fleet.cells[0];
        let page = cell.page_key(1);
        let objects = cell.world.objects.iter().map(|object| object.n);
        objects.filter(|&n| cell.page_key(n) == page).collect()
    };
    assert_eq!(settled("saturated", &saturated, T), (0, on_page));
    // A key of another page beside the object's key is a page the warm loader refuses.
    let off_page = |cell: &Cell| {
        let own = cell.page_key(1);
        let off = (2..=cell.world.objects.len() as u8).find(|&m| cell.page_key(m) != own);
        let off = object_key(off.expect("an object on another page"));
        let entries = encode_entries(&[(object_key(1), interval(0, 4)), (off, interval(0, 4))]);
        page(T, false, entries)
    };
    assert_eq!(
        settled("a key of another page", &off_page, T),
        (0, none.clone())
    );
    let torn = |_: &Cell| page(T, true, vec![0xAB; 7]);
    assert_eq!(settled("undecodable entries", &torn, T), (0, none.clone()));
    let held = Tenure { g: 3, a: 10 };
    assert_eq!(
        settled("another tenure's hold", &own_key(0), held),
        (1, none)
    );
}

/// The directed rows of the settlement by a removal record, on a seeded cell whose shard record names one suffix of
/// three blocks: whether `Cell::settle_removed` takes the held INVALIDATE of an object under tenure `T` as settled. A
/// record settles the INVALIDATE exactly where it stands in the run that [`removal`] reads: the suffix's blocks from
/// the record's cut, up to the first that does not read whole. So none counts behind an unwritten block, none in a
/// block that opens or ends inside a record, none in one that repeats its predecessor's sequence, and none in one whose
/// payload fails its checksum, also under a decoder that admits a block by its magic alone. None counts where the
/// suffix is another tenure's, none of another entry of the object's key, and none of an object that the checkpoint did
/// not capture. A settled one leaves one unanswered INVALIDATE in the history, with the allocation that its record
/// names.
#[test]
fn a_held_invalidate_settles_by_a_removal_record_exactly_where_its_suffix_reads_whole_up_to_it() {
    use crate::failover::records::{Ancestry, Suffix};
    use crate::storage::owner_fixture::{admit_by_magic, missummed, suffix_blocks};
    use crate::storage::warm_sim::{block_unit, invalidation_of, region};
    const T: Tenure = Tenure { g: 3, a: 12 };
    const EARLIER: Tenure = Tenure { g: 3, a: 10 };
    // What lands of a run.
    #[derive(Clone, Copy, PartialEq)]
    enum Landed {
        // Its blocks as the suffix's writer packs them.
        Whole,
        // Its blocks with their payloads' checksums failed. `by_magic` arms the decoder that admits them all the same
        // over the settlement.
        Missummed { by_magic: bool },
        // Records of the allocation behind the captured entry's.
        OfLaterEntry,
    }
    // Each run is the removals of its objects, packed in order from the block and the sequence it names on. A long one
    // takes two blocks.
    type Run<'r> = (u64, u64, &'r [u8]);
    let settled_as = |landed: Landed, (cut, of): (u64, Tenure), runs: &[Run<'_>], n: u8| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a seeded fleet");
        let (start, session) = (region(), super::degraded::fence_of(of));
        let suffix = Suffix {
            session,
            start,
            certified: start,
            end: start + 3,
        };
        let record = ShardRecord {
            attempts: 6,
            cut: start + cut,
            ancestry: Ancestry::new(&[suffix]).expect("one suffix"),
            ..fleet.cells[0].record_read()
        };
        commit_shard(&fleet, &record);
        let cell = &mut fleet.cells[0];
        let captured = |cell: &Cell, n: u8| {
            let mut entries = cell.world.a.entries.iter();
            entries.find(|entry| entry.key == object_key(n)).cloned()
        };
        for &(at, seq, removed) in runs {
            let removal = |&n: &u8| {
                let mut entry = captured(cell, n).expect("a captured object");
                entry.allocation += u64::from(landed == Landed::OfLaterEntry);
                invalidation_of(&entry)
            };
            let records: Vec<_> = removed.iter().map(removal).collect();
            let (shard, lsn) = (cell.placement.shard, start + at);
            let blocks = suffix_blocks((shard, session, lsn), seq, &records);
            let long = removed.len() > 1;
            assert_eq!(
                blocks.len(),
                1 + usize::from(long),
                "premise: the run's blocks"
            );
            for (lsn, block) in (lsn..).zip(&blocks) {
                let missummed = matches!(landed, Landed::Missummed { .. })
                    .then(|| missummed((shard, session, lsn), &block[..]).expect("a whole block"));
                let block = missummed.as_ref().unwrap_or(block);
                cell.world.land(block_unit(lsn), &block[..]);
            }
        }
        let from = cell.world.events.len();
        let wrong = (landed == Landed::Missummed { by_magic: true }).then(admit_by_magic);
        cell.settle_removed(T, vec![n]);
        drop(wrong);
        let settled = match &cell.world.events[from..] {
            [] => false,
            [
                Event::Unanswered {
                    n: named,
                    tenure: T,
                    left: Some(Left::Removed { frozen }),
                    ..
                },
            ] => {
                let entry = captured(cell, n).expect("a captured object");
                assert_eq!((*named, *frozen), (n, entry.allocation));
                true
            }
            events => panic!("{} events for one INVALIDATE", events.len()),
        };
        assert_eq!(cell.invalidated.contains(&n), settled);
        settled
    };
    let settled = |cut, runs: &[Run<'_>], n| settled_as(Landed::Whole, cut, runs, n);
    let (own, above) = ((0, T), (1, T));
    assert!(settled(own, &[(0, 0, &[2])], 2), "in the first block");
    let behind = [(0, 0, &[3][..]), (1, 1, &[2])];
    assert!(settled(own, &behind, 2), "behind a whole block");
    let repeated = [(0, 0, &[3][..]), (1, 0, &[2])];
    assert!(!settled(own, &repeated, 2), "at a repeated sequence");
    let unwritten = settled(own, &[(1, 1, &[2])], 2);
    assert!(!unwritten, "behind an unwritten block");
    // The removal of 2 stands whole behind a hundred others, and then ahead of them.
    let last = [&[3; 100][..], &[2]].concat();
    let opens = settled(above, &[(0, 0, &last)], 2);
    assert!(!opens, "in a block that opens inside a record");
    let first = [&[2][..], &[3; 100]].concat();
    let ends = settled(own, &[(0, 0, &first)], 2);
    assert!(!ends, "in a block that ends inside a record");
    let below = [(0, 0, &[2][..]), (1, 1, &[3])];
    assert!(!settled(above, &below, 2), "below the cut");
    assert!(settled(above, &[(1, 1, &[2])], 2), "at the cut");
    let past = [(0, 0, &[3][..]), (1, 1, &[3]), (2, 2, &[3]), (3, 3, &[2])];
    assert!(!settled(own, &past, 2), "past the suffix's end");
    assert!(!settled(own, &[(0, 0, &[3])], 2), "of another object");
    let later = settled_as(Landed::OfLaterEntry, own, &[(0, 0, &[2])], 2);
    assert!(!later, "of another entry of the object's key");
    for by_magic in [false, true] {
        let missummed = Landed::Missummed { by_magic };
        let damaged = settled_as(missummed, own, &[(0, 0, &[2])], 2);
        assert!(!damaged, "in a damaged block, by its magic: {by_magic}");
    }
    let earlier = settled((0, EARLIER), &[(0, 0, &[2])], 2);
    assert!(!earlier, "of another tenure");
    assert!(!settled(own, &[(0, 0, &[2])], 9), "for no captured object");
}

/// The tenure whose checkpoint a Publish at an open restores in [`omitted_at_an_open`].
const LOST: Tenure = Tenure { g: 3, a: 10 };

/// The count of omitted entries ([`Opened`]) of a Publish at an open on a seeded cell. Behind `ahead`, whose removals
/// stay in the cell's set of invalidated objects, the history holds a checkpoint of [`LOST`] with the entries `restored`,
/// the next tenure's activation from it, and that tenure's own checkpoint with the entries `own`.
fn omitted_at_an_open(ahead: Vec<Event>, restored: &[(u8, Label)], own: &[(u8, Label)]) -> u32 {
    const NEXT: Tenure = Tenure { g: 3, a: 12 };
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    let mut cell = fleet.cells.into_iter().next().expect("a cell");
    let (seeded, _) = cell.world.cuts[0];
    let removed = ahead.iter().filter_map(|event| match event {
        Event::Invalidate { n, .. } | Event::Unanswered { n, .. } => Some(*n),
        _ => None,
    });
    cell.invalidated.extend(removed);
    let record = |cell: &mut Cell, tenure, entries: &[(u8, Label)]| {
        let named = crate::failover::records::NamedCheckpoint {
            session: super::degraded::fence_of(tenure),
            ..seeded
        };
        let cut = cell.world.cut_of(named);
        cell.world.record_cut(named, cut);
        let captured = entries.iter().map(|&(n, label)| Event::Captured {
            n,
            label,
            units: (0, 0),
            cut,
            version: 0,
        });
        cell.world.events.extend(captured);
        (named, cut)
    };
    cell.world.events.extend(ahead);
    let (from, cut) = record(&mut cell, LOST, restored);
    cell.world.events.push(Event::Activate {
        tenure: NEXT,
        cut: Some(cut),
    });
    let (named, _) = record(&mut cell, NEXT, own);
    let [opened] = cell.opened()[..] else {
        panic!("one Publish at an open: {:?}", cell.opened());
    };
    let pair = (opened.shard, opened.restored, opened.named);
    assert_eq!(pair, (cell.placement.shard, from, named));
    opened.omitted
}

/// The removal of object `n` under [`LOST`] that no client read an acknowledgment of.
fn unanswered(n: u8, left: Left) -> Event {
    Event::Unanswered {
        n,
        label: first(n),
        tenure: LOST,
        left: Some(left),
    }
}

/// A Publish at an open whose load left out two of the entries that its checkpoint captured, one by a committed coverage
/// page and one by a whole removal record in the lost tenure's suffix, counts both as omitted ([`Opened`]). Where the new
/// checkpoint still holds one of the two and has lost another entry in its place, the numbers fit, and it counts none.
#[test]
fn a_publish_at_an_open_counts_an_entry_left_out_by_its_page_and_one_by_its_removal_record() {
    let omitted = |own: &[u8]| {
        let ahead = vec![
            unanswered(1, Left::Covered),
            unanswered(2, Left::Removed { frozen: 2 }),
        ];
        let entries = |objects: &[u8]| objects.iter().map(|&n| (n, first(n))).collect::<Vec<_>>();
        omitted_at_an_open(ahead, &entries(&[1, 2, 3, 4, 5, 6, 7, 8]), &entries(own))
    };
    assert_eq!(omitted(&[3, 4, 5, 6, 7, 8]), 2);
    assert_eq!(omitted(&[2, 4, 5, 6, 7, 8]), 0, "2 is kept and 3 is lost");
}

/// A removal ends the entry that stands in the cache ahead of it, and not one that a later FILL puts there. So a Publish at
/// an open counts no entry of a FILL behind its object's removal as omitted, and it counts one of a FILL ahead of it. Where
/// the restored checkpoint holds the entry from ahead of the removal, that one counts whatever FILL stands behind. Each
/// holds for an acknowledged INVALIDATE, for one that a coverage page holds and for one that its removal record shows.
#[test]
fn a_publish_at_an_open_counts_an_entry_only_where_its_removal_stands_behind_its_own_fill() {
    let refill = (1, super::super::readmitted::relabelled(1, 0));
    let rest: Vec<(u8, Label)> = (2..=8).map(|n| (n, first(n))).collect();
    let filled = || Event::Publish {
        n: refill.0,
        label: refill.1,
        tenure: Some(LOST),
    };
    let removals: [&dyn Fn() -> Event; 3] = [
        &|| Event::Invalidate {
            n: 1,
            tenure: Some(LOST),
        },
        &|| unanswered(1, Left::Covered),
        &|| unanswered(1, Left::Removed { frozen: 1 }),
    ];
    let counts = removals.map(|removal| {
        let omitted = |ahead, entry| {
            let restored = [&[entry], &rest[..]].concat();
            omitted_at_an_open(ahead, &restored, &rest)
        };
        [
            omitted(vec![removal(), filled()], refill),
            omitted(vec![filled(), removal()], refill),
            omitted(vec![removal(), filled()], (1, first(1))),
        ]
    });
    assert_eq!(counts, [[0, 1, 1]; 3]);
}

#[test]
fn a_saturated_page_excludes_a_captured_object_at_every_version() {
    use crate::failover::records::CoveragePage;
    use crate::storage::page_coverage::encode_entries;
    const T: Tenure = Tenure { g: 3, a: 12 };
    let excluded = |saturated| {
        let config = Config::host_loss(1);
        let mut draws = Draws::record(config.root);
        let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        let mut cell = fleet.cells.into_iter().next().expect("a cell");
        let page = cell.world.page_key(1);
        let mut client = crate::storage::store_tests::client(&cell.world.records);
        let read = client.read::<CoveragePage>(page).expect("a seeded page");
        let entries = encode_entries(&[(object_key(1), super::super::interval())]);
        let value = CoveragePage {
            fence: super::degraded::fence_of(T),
            saturated,
            entries,
            ..CoveragePage::default()
        };
        client.replace(&read, value).expect("the page commits");
        cell.unsettled.push((1, page, T));
        cell.settle_held(T);
        assert!(cell.invalidated.contains(&1));
        let cut = crate::oracle::CutId(u64::MAX);
        cell.world.events.push(super::super::Event::Captured {
            n: 1,
            label: crate::oracle::Label(101),
            units: (0, 0),
            cut,
            version: 1,
        });
        let activated = super::super::Event::Activate {
            tenure: T,
            cut: Some(cut),
        };
        cell.world.events.push(activated);
        assert_eq!(cell.captured_version(T, 1), Some(1));
        cell.excludes(T, 1)
    };
    assert_eq!((excluded(false), excluded(true)), (false, true));
}

/// A fresh activation's retry is bound to the replacement it installed: after a failed role
/// read over the replacement the record names active, for the member the record names owner, the activation retries
/// from a later round; once the record names another volume active or another owner, the retry flag is no longer
/// borne out and the replacement the record names installs as a first activation would.
#[test]
fn a_fresh_activation_retries_only_over_the_replacement_and_owner_it_installed() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    let record = fleet.record_now(0);
    let owner = fleet.member_of(record.owner).expect("the owner's member");
    fleet.round = 5;
    fleet.cells[0].fresh_unread = Some((4, record.active, owner));
    assert!(
        fleet.fresh_retries(0, &record),
        "the installed replacement, a later round"
    );
    fleet.cells[0].fresh_unread = Some((5, record.active, owner));
    assert!(
        !fleet.fresh_retries(0, &record),
        "the round of the failed read"
    );
    let other = fleet.cells[1].placement.volume;
    fleet.cells[0].fresh_unread = Some((4, other, owner));
    assert!(
        !fleet.fresh_retries(0, &record),
        "a later replacement is active"
    );
    fleet.cells[0].fresh_unread =
        Some((4, record.active, (owner + 1) % fleet.topology.members.len()));
    assert!(!fleet.fresh_retries(0, &record), "another owner");
}

/// Commits `record` as the next version of its shard's stored record.
pub(super) fn commit_shard(fleet: &Fleet<'_>, record: &ShardRecord) {
    let key = Key::Shard(record.shard);
    let stored = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored record");
    let write = Write::Exact {
        expect: stored.version,
        value: record.encode(),
    };
    let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

/// A fresh activation's retry is bound to the owner's uninterrupted ownership since the activation stayed due: a
/// held fresh activation of the record's owner reruns as a retry, and once the record names another owner and then
/// that owner again over the same replacement, the retry is no longer borne out and holds no host loop open, while
/// a bump by the owner itself keeps it. The rule reads the hold as the activation's by its mark, so it holds alike
/// for the hold of a first activation, of kind `Fresh`, and for the hold of a retry that ran the restart sequence.
#[test]
fn a_fresh_retry_is_not_due_again_after_the_shard_left_its_owner_and_came_back() {
    for role in [crate::host::Role::Fresh, crate::host::Role::Restart] {
        a_held_activation_s_retry_is_not_due_again_after_the_shard_came_back(role);
    }
}

/// The case of `a_fresh_retry_is_not_due_again_after_the_shard_left_its_owner_and_came_back` for an activation's hold
/// whose incarnation read `role`.
fn a_held_activation_s_retry_is_not_due_again_after_the_shard_came_back(role: crate::host::Role) {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.start_hosts();
    let at = 0;
    let record = fleet.record_now(at);
    let owner = fleet.member_of(record.owner).expect("the owner's member");
    fleet.round = 5;
    fleet.held(at, owner, super::volumes::Held::of_activation(role, None));
    fleet.rerun_held(at);
    fleet.round = 6;
    let bumped = ShardRecord {
        attempts: record.attempts + 1,
        ..record
    };
    commit_shard(&fleet, &bumped);
    assert!(
        fleet.fresh_retries(at, &fleet.record_now(at)),
        "the owner's own bump"
    );
    assert!(fleet.fresh_first());
    let taker = fleet.cells[at].placement.standby;
    let taken = ShardRecord {
        owner: fleet.topology.members[taker].host,
        standby: Some(record.owner),
        attempts: bumped.attempts + 1,
        ..bumped
    };
    commit_shard(&fleet, &taken);
    let back = ShardRecord {
        owner: record.owner,
        standby: Some(taken.owner),
        attempts: taken.attempts + 1,
        ..taken
    };
    commit_shard(&fleet, &back);
    let now = fleet.record_now(at);
    assert_eq!((now.active, now.owner), (record.active, record.owner));
    assert!(
        !fleet.fresh_retries(at, &now),
        "the shard left its owner and came back"
    );
    assert!(
        !fleet.fresh_first(),
        "a stale retry holds the host loop open"
    );
}

/// Commits two versions of cell `at`'s shard record after `record`: one that names the cell's standby owner, and
/// one that names `record`'s owner again, over the same volume.
fn away_and_back(fleet: &Fleet<'_>, at: usize, record: ShardRecord) {
    let taker = fleet.cells[at].placement.standby;
    let taken = ShardRecord {
        owner: fleet.topology.members[taker].host,
        standby: Some(record.owner),
        attempts: record.attempts + 1,
        ..record
    };
    commit_shard(fleet, &taken);
    let back = ShardRecord {
        owner: record.owner,
        standby: Some(taken.owner),
        attempts: taken.attempts + 1,
        ..taken
    };
    commit_shard(fleet, &back);
}

/// A held fresh activation's ownership boundary is the count of record versions at its hold, and a later mark of
/// the same activation keeps it. With the record naming another owner and then the first owner again before the
/// device returns, the rerun of the hold marks no retry and queues the hold's next incarnation as a restart; with
/// those two versions committed between the device's return and the owner's crash, the crash's mark is no retry
/// either, and the cell stays among those the host's return restarts. A crash with no owner change between keeps
/// the retry, and so do two such versions committed before the hold, which stand behind the boundary the hold sets.
/// The hold sets the boundary, and a mark keeps it, by the hold's mark that it is an activation's: each case holds
/// for the hold of a first activation, of kind `Fresh`, and for the hold of a retry that ran the restart sequence.
#[test]
fn a_second_mark_of_a_held_fresh_activation_keeps_the_boundary_of_its_hold() {
    for role in [crate::host::Role::Fresh, crate::host::Role::Restart] {
        a_second_mark_keeps_the_boundary_of_an_activation_s_hold(role);
    }
}

/// The cases of `a_second_mark_of_a_held_fresh_activation_keeps_the_boundary_of_its_hold` for an activation's hold
/// whose incarnation read `role`.
fn a_second_mark_keeps_the_boundary_of_an_activation_s_hold(role: crate::host::Role) {
    let config = Config::host_loss(1);
    let at = 0;
    let seeded = || {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.start_hosts();
        let record = fleet.record_now(at);
        let owner = fleet.member_of(record.owner).expect("the owner's member");
        fleet.round = 5;
        (fleet, record, owner)
    };
    let held = || {
        let (mut fleet, record, owner) = seeded();
        fleet.held(at, owner, super::volumes::Held::of_activation(role, None));
        (fleet, record, owner)
    };
    let away_and_back = |fleet: &Fleet<'_>, record: ShardRecord| away_and_back(fleet, at, record);
    let crash = |fleet: &mut Fleet<'_>, owner: usize| {
        let mut live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
        let lost = fleet.lose_host(&mut live, owner, hosts::Up::Down);
        assert!(lost.is_ok(), "the owner's crash");
        fleet.round += 1;
    };

    let (mut fleet, record, owner) = held();
    away_and_back(&fleet, record);
    fleet.rerun_held(at);
    fleet.round = 6;
    let now = fleet.record_now(at);
    assert_eq!((now.active, now.owner), (record.active, record.owner));
    assert!(
        fleet.cells[at].fresh_unread.is_none(),
        "the shard left its owner and came back before the device returned: the rerun marks no retry"
    );
    assert!(
        fleet.refused.contains_key(&(at, owner)),
        "the hold's next incarnation is queued as a restart"
    );

    let (mut fleet, record, owner) = held();
    fleet.rerun_held(at);
    fleet.round = 6;
    assert!(fleet.fresh_retries(at, &fleet.record_now(at)));
    away_and_back(&fleet, record);
    crash(&mut fleet, owner);
    assert!(fleet.cells[at].fresh_unread.is_some(), "the crash's mark");
    assert!(
        !fleet.fresh_retries(at, &fleet.record_now(at)),
        "the shard left its owner and came back before the owner's crash"
    );
    assert!(
        fleet.held_at_stop.contains(&(at, owner)),
        "the crashed host's return restarts the cell"
    );

    let (mut fleet, _, owner) = held();
    fleet.rerun_held(at);
    fleet.round = 6;
    crash(&mut fleet, owner);
    assert!(
        fleet.fresh_retries(at, &fleet.record_now(at)),
        "a crash with no owner change between"
    );

    let (mut fleet, record, owner) = seeded();
    away_and_back(&fleet, record);
    fleet.held(at, owner, super::volumes::Held::of_activation(role, None));
    fleet.rerun_held(at);
    fleet.round = 6;
    assert!(
        fleet.fresh_retries(at, &fleet.record_now(at)),
        "the shard left its owner and came back before the hold"
    );
}

/// A hold that is no activation's neither sets the boundary of an activation's retry nor keeps it at a later mark,
/// though it reports kind `Fresh`: `Fleet::held` and `Fleet::mark_fresh` read the hold's mark and not its kind. With
/// an activation due from the seeded boundary and the record naming another owner and then the first owner again,
/// the retry is not borne out, and such a hold recorded after those versions leaves it so. A mark made while such a
/// hold stands sets its own boundary, behind which those versions stand, so the retry is due.
#[test]
fn a_hold_that_is_no_activation_s_sets_and_keeps_no_retry_boundary() {
    let config = Config::host_loss(1);
    let at = 0;
    let plain = super::volumes::Held::of_role(crate::host::Role::Fresh, None);
    let seeded = || {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.start_hosts();
        let record = fleet.record_now(at);
        let owner = fleet.member_of(record.owner).expect("the owner's member");
        fleet.round = 6;
        (fleet, record, owner)
    };

    let (mut fleet, record, owner) = seeded();
    fleet.cells[at].fresh_unread = Some((5, record.active, owner));
    away_and_back(&fleet, at, record);
    assert!(!fleet.fresh_retries(at, &fleet.record_now(at)));
    fleet.held(at, owner, plain);
    assert!(
        !fleet.fresh_retries(at, &fleet.record_now(at)),
        "a hold that is no activation's set the retry's boundary"
    );

    let (mut fleet, record, owner) = seeded();
    fleet.held(at, owner, plain);
    away_and_back(&fleet, at, record);
    fleet.mark_fresh(at, (5, record.active, owner));
    assert!(
        fleet.fresh_retries(at, &fleet.record_now(at)),
        "a mark kept the boundary of a hold that is no activation's"
    );
}

/// A crash of the host of an activation's hold keeps the activation due and queues no restart of the cell for the
/// host's return, whichever kind the hold reports: the replacement never attached, so the host held no tenure of
/// the cell to restart. `Fleet::lose_host` reads the hold's mark and not its kind. The same crash under a hold of
/// kind `Fresh` that is no activation's, or under a held restart, leaves no activation due and queues the cell's
/// restart.
#[test]
fn a_crash_under_an_activation_s_hold_keeps_the_activation_due_and_queues_no_restart() {
    use super::volumes::Held;
    use crate::host::Role;
    let cases = [
        (
            "a first activation's hold",
            Held::of_activation(Role::Fresh, None),
        ),
        ("a retry's hold", Held::of_activation(Role::Restart, None)),
        (
            "a hold of kind Fresh that is no activation's",
            Held::of_role(Role::Fresh, None),
        ),
        ("a held restart", Held::of_restart(None)),
    ];
    let config = Config::host_loss(1);
    let at = 0;
    for (case, hold) in cases {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.start_hosts();
        let record = fleet.record_now(at);
        let owner = fleet.member_of(record.owner).expect("the owner's member");
        assert_eq!(fleet.cells[at].holder, owner);
        fleet.round = 5;
        fleet.held(at, owner, hold);
        let mut live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
        let lost = fleet.lose_host(&mut live, owner, hosts::Up::Down);
        assert!(lost.is_ok(), "the owner's crash");
        let due = fleet.cells[at].fresh_unread == Some((5, record.active, owner));
        let queued = fleet.held_at_stop.contains(&(at, owner));
        assert_eq!((due, queued), (hold.activation, !hold.activation), "{case}");
    }
}

/// A crash leaves a fresh activation that stays due with no hold as it stood, and its host's return queues no
/// restart of the activation's cell. s0's cell carries the marker of its owner's activation, set when the
/// activation's incarnation ended, and no hold; the owner's own bump commits after that. The owner's crash keeps
/// the marker and its boundary, and counts s0 among the shards the owner held. The owner's return queues the restart
/// of each other shard it held and none of s0, whose retry stays due. Control: under a marker that names another
/// member, the crashed owner's return restarts s0.
#[test]
fn a_crash_keeps_a_due_fresh_activation_that_holds_nothing_as_it_stood_and_its_return_restarts_no_such_cell()
 {
    let config = Config::host_loss(1);
    let at = 0;
    // The fleet with s0's marker naming the owner, or the standby when `other`, and the owner's later bump.
    let marked = |other: bool| {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.start_hosts();
        let record = fleet.record_now(at);
        let owner = fleet.member_of(record.owner).expect("the owner's member");
        assert_eq!(fleet.cells[at].holder, owner);
        let named = match other {
            true => fleet.cells[at].placement.standby,
            false => owner,
        };
        fleet.round = 5;
        fleet.mark_fresh(at, (4, record.active, named));
        assert!(
            fleet.cells[at].held.is_empty(),
            "the activation holds nothing"
        );
        let bumped = ShardRecord {
            attempts: record.attempts + 1,
            ..record
        };
        commit_shard(&fleet, &bumped);
        (fleet, owner)
    };
    // The owner's crash, and then the cells its return queues a restart of.
    let returned = |fleet: &mut Fleet<'_>, owner: usize| -> (Vec<usize>, Vec<usize>) {
        let mut live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
        let lost = fleet.lose_host(&mut live, owner, hosts::Up::Down);
        let lost = lost.expect("the owner's crash");
        fleet.round += 1;
        fleet.boot_host(owner);
        fleet.queue_returns(owner);
        assert!(fleet.held_at_stop.is_empty(), "{:?}", fleet.held_at_stop);
        let queued = fleet.returns.iter().map(|&(cell, _)| cell).collect();
        (lost, queued)
    };

    let (mut fleet, owner) = marked(false);
    let stood = (fleet.cells[at].fresh_unread, fleet.cells[at].fresh_from);
    let (lost, queued) = returned(&mut fleet, owner);
    assert!(lost.contains(&at) && lost.len() > 1, "{lost:?}");
    let others: Vec<usize> = lost.iter().copied().filter(|&cell| cell != at).collect();
    assert_eq!(
        queued, others,
        "the return restarts the owner's other shards"
    );
    let cell = &fleet.cells[at];
    assert_eq!(
        (cell.fresh_unread, cell.fresh_from),
        stood,
        "the crash marks no activation that holds nothing"
    );
    assert!(
        fleet.fresh_retries(at, &fleet.record_now(at)),
        "the retry stays due"
    );

    let (mut fleet, owner) = marked(true);
    let (lost, queued) = returned(&mut fleet, owner);
    assert_eq!(queued, lost, "another member's marker");
    assert!(queued.contains(&at), "{queued:?}");
}

/// A crash leaves a cell to its activation's retry only while the cell's marker still stands for one: the record
/// names the marker's replacement active and its member owner, and every version committed since the marker's
/// boundary names that member (`Fleet::fresh_stands`). s0's cell carries the marker of its owner's activation and no
/// hold. With the record naming the standby owner and then the first owner again over the same replacement, the
/// marker is no retry, and the owner's return restarts s0 with the owner's other shards; so it does under a marker
/// over another volume than the record's active one. Control: a marker set in the crash's own round stands, though
/// its retry is due from a later round, and the return restarts no s0.
#[test]
fn a_crash_under_a_fresh_marker_that_stands_for_no_retry_leaves_the_cell_to_its_hosts_return() {
    let config = Config::host_loss(1);
    let at = 0;
    // The fleet in round 5 with s0's record and its owner's member, s0 held by that member.
    let seeded = || {
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.start_hosts();
        let record = fleet.record_now(at);
        let owner = fleet.member_of(record.owner).expect("the owner's member");
        assert_eq!(fleet.cells[at].holder, owner);
        fleet.round = 5;
        (fleet, record, owner)
    };
    // The owner's crash, and then the cells its return queues a restart of.
    let returned = |fleet: &mut Fleet<'_>, owner: usize| -> (Vec<usize>, Vec<usize>) {
        assert!(fleet.cells[at].held.is_empty(), "no hold");
        let mut live: Live<'_> = (0..fleet.cells.len()).map(|_| None).collect();
        let lost = fleet.lose_host(&mut live, owner, hosts::Up::Down);
        let lost = lost.expect("the owner's crash");
        fleet.round += 1;
        fleet.boot_host(owner);
        fleet.queue_returns(owner);
        assert!(fleet.held_at_stop.is_empty(), "{:?}", fleet.held_at_stop);
        let queued = fleet.returns.iter().map(|&(cell, _)| cell).collect();
        (lost, queued)
    };

    let (mut fleet, record, owner) = seeded();
    fleet.mark_fresh(at, (4, record.active, owner));
    let taker = fleet.cells[at].placement.standby;
    let taken = ShardRecord {
        owner: fleet.topology.members[taker].host,
        standby: Some(record.owner),
        attempts: record.attempts + 1,
        ..record
    };
    commit_shard(&fleet, &taken);
    let back = ShardRecord {
        owner: record.owner,
        standby: Some(taken.owner),
        attempts: taken.attempts + 1,
        ..taken
    };
    commit_shard(&fleet, &back);
    let now = fleet.record_now(at);
    assert_eq!((now.active, now.owner), (record.active, record.owner));
    assert!(!fleet.fresh_retries(at, &now), "no retry is due");
    let (lost, queued) = returned(&mut fleet, owner);
    assert!(lost.contains(&at) && lost.len() > 1, "{lost:?}");
    assert_eq!(queued, lost, "the shard left its owner and came back");

    let (mut fleet, record, owner) = seeded();
    let other = fleet.cells[1].placement.volume;
    assert_ne!(other, record.active);
    fleet.mark_fresh(at, (4, other, owner));
    assert!(!fleet.fresh_retries(at, &record), "no retry is due");
    let (lost, queued) = returned(&mut fleet, owner);
    assert_eq!(queued, lost, "a marker over another volume");
    assert!(queued.contains(&at), "{queued:?}");

    let (mut fleet, record, owner) = seeded();
    fleet.mark_fresh(at, (fleet.round, record.active, owner));
    assert!(!fleet.fresh_retries(at, &record), "due from a later round");
    let (lost, queued) = returned(&mut fleet, owner);
    let others: Vec<usize> = lost.iter().copied().filter(|&cell| cell != at).collect();
    assert_eq!(queued, others, "a marker of the crash's own round stands");
    assert!(
        fleet.fresh_retries(at, &fleet.record_now(at)),
        "the retry is due in the round after"
    );
}

/// The host loop waits for a first-refused fresh activation's retry only while that retry can still fall due
/// (`Fleet::fresh_first`): the marker's replacement is the record's active volume and its member is the record's
/// owner, as `Fleet::fresh_due` requires. A marker the record no longer bears out holds no host loop open.
#[test]
fn a_fresh_marker_the_record_no_longer_bears_out_holds_no_host_loop_open() {
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.start_hosts();
    let record = fleet.record_now(0);
    let owner = fleet.member_of(record.owner).expect("the owner's member");
    assert_eq!(fleet.cells[0].holder, owner);
    fleet.round = 5;
    fleet.cells[0].fresh_unread = Some((4, record.active, owner));
    assert!(fleet.fresh_first(), "a retry that can fall due");
    let other = fleet.cells[1].placement.volume;
    fleet.cells[0].fresh_unread = Some((4, other, owner));
    assert!(!fleet.fresh_retries(0, &record));
    assert!(!fleet.fresh_first(), "a later replacement is active");
    let taker = (owner + 1) % fleet.topology.members.len();
    fleet.cells[0].fresh_unread = Some((4, record.active, taker));
    assert!(!fleet.fresh_retries(0, &record));
    assert!(!fleet.fresh_first(), "the record names another owner");
}

thread_local! {
    /// The round of the host loop, from its start, at which a test's episode first found a fresh activation due.
    static FRESH_DUE_AT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The lost-alone run of `config` with its host loop stopped in the round before the reconciler's flip makes the
/// fresh activation of s3 due, and then turned once, so the activation is due and has not run. `then` takes the
/// stopped fleet and its slots, under the scenario's horizon. An episode with no effect, a store arm that reaches no
/// actor, finds the activation's round in a first run and runs in the second too, so both draw alike.
pub(super) fn at_the_due_fresh_activation<'c>(
    config: &'c Config,
    then: impl for<'w> FnOnce(&mut Fleet<'c>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>,
) -> Result<Report, Stopped> {
    use super::faults::{Action, Episode, Faults, Trigger};
    use crate::storage::store::sim::Arm;
    let fleet = |horizon: u64| {
        let mut script = hosts::Scenario::LostAlone.episodes(false);
        script.push(Episode {
            trigger: Trigger::When(|fleet| {
                let due = fleet.fresh_due().is_some();
                if due && FRESH_DUE_AT.with(std::cell::Cell::get).is_none() {
                    FRESH_DUE_AT.with(|at| at.set(Some(fleet.round - fleet.host_start)));
                }
                due
            }),
            scope: Vec::new(),
            action: Action::Store(Arm::Pass),
            heal: None,
        });
        let mut draws = Draws::record(config.root);
        let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
        fleet.faults = Faults::new(script, fleet.topology.members.len());
        fleet.alarms.scripted = true;
        fleet.horizon = horizon;
        (fleet, draws)
    };
    let _inline = Inline::set();
    FRESH_DUE_AT.with(|at| at.set(None));
    let (first, draws) = fleet(hosts::HORIZON_ROUNDS);
    first.play_script(draws).expect("the lost-alone run");
    let due = FRESH_DUE_AT
        .with(std::cell::Cell::take)
        .expect("a due fresh activation");
    let (second, draws) = fleet(due - 2);
    second.play_script_with(draws, |fleet, live, slots| {
        let stopped = fleet.run_hosts(live, slots);
        assert!(matches!(stopped, Err(Stopped::Stalled(_))), "{stopped:?}");
        assert_eq!(fleet.fresh_due(), None, "the round before the flip");
        fleet.turn(live);
        assert_eq!(fleet.fresh_due(), Some(hosts::FAULTED));
        fleet.horizon = hosts::HORIZON_ROUNDS;
        then(fleet, live, slots)
    })
}

/// A fresh activation waits for a free tenure slot of its owner, as a held restart's rerun does. s3's volume is lost
/// alone and the reconciler replaces it and flips the record onto its spare host H0. With the activation due, every
/// tenure slot of H0 is taken: the host loop counts the activation unslotted and keeps it due, and once one slot is
/// free the activation serves the shard cold over the replacement.
#[test]
fn a_fresh_activation_with_no_free_slot_of_its_owner_waits_for_one() {
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        let owner = fleet
            .member_of(fleet.record_now(at).owner)
            .expect("the owner");
        let mut taken = Vec::new();
        while slots.free(owner) {
            taken.push(slots.take(owner).0);
        }
        fleet.horizon = fleet.round - fleet.host_start + 4;
        let waited = fleet.run_hosts(live, slots);
        assert!(matches!(waited, Err(Stopped::Stalled(_))), "{waited:?}");
        assert!(fleet.log.unslotted > 0, "the activation counted unslotted");
        assert_eq!(fleet.fresh_due(), Some(at), "the activation stays due");
        assert!(fleet.volumes.cold.is_empty(), "{:?}", fleet.volumes.cold);
        fleet.horizon = hosts::HORIZON_ROUNDS;
        slots.put_back(owner, taken.pop().expect("a taken slot"));
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.volumes.cold, [at as u32 + 1]);
    let last = *report.evidence.histories[at].1.last().unwrap();
    let s3 = &report.shards[at];
    let served = s3.recoveries.last().expect("the replacement's recovery");
    assert_eq!((served.host, served.sweep), (last.owner, Some((0, 0))));
}

/// A first fresh activation drops each status a wait published on the volume its replacement displaces. s3's volume
/// is lost alone. Just before the replacement's activation, `published` holds one entry: the status of s3's named
/// standby on the lost volume. The test injects into `published` the
/// `Standby` status a wait of H1, neither owner nor standby of s3, would have published on the lost volume, which
/// every listed run reaches the activation without. Once the activation ran and the run settled, every status the
/// cell keeps is of another volume.
#[test]
fn a_first_fresh_activation_drops_each_status_a_wait_published_on_the_displaced_volume() {
    use crate::failover::report::Phase;
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        let (shard, lost) = (
            fleet.cells[at].placement.shard,
            fleet.cells[at].placement.volume,
        );
        assert_ne!(fleet.record_now(at).active, lost);
        let standby = fleet.topology.members[fleet.cells[at].placement.standby].host;
        let held: Vec<_> = (fleet.cells[at].published.borrow().iter())
            .map(|(of, status)| (*of, status.volume))
            .collect();
        assert_eq!(
            held,
            [(standby, lost)],
            "the standby's wait on the lost volume"
        );
        let waiter = 1;
        let placement = fleet.cells[at].placement;
        assert!(placement.owner != waiter && placement.standby != waiter);
        let status = crate::host::link::Status::idle(
            shard,
            lost,
            fleet.run_or_start(waiter, at),
            Phase::Standby,
        );
        let host = fleet.topology.members[waiter].host;
        fleet.cells[at].published.borrow_mut().push((host, status));
        fleet.run_hosts(live, slots)?;
        assert_eq!(fleet.volumes.cold, [at as u32 + 1]);
        let kept: Vec<_> = (fleet.cells[at].published.borrow().iter())
            .filter(|(_, status)| status.volume == lost)
            .map(|(of, _)| *of)
            .collect();
        assert_eq!(kept, [], "statuses of the displaced volume");
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// A first fresh activation ends every recovery status kept for the volume its replacement displaces: a status
/// counts one volume's attempts. s3's volume is lost alone, and with the activation of its replacement due the test
/// writes a status of three attempts for the replacement's owner and for H1 on s3, and for H1 on s0. Once the
/// activation ran, H1's status on s3 reads no attempt, the owner's reads the activation's own sequence as its first
/// attempt, a completed fresh acquisition, and H1's status on s0 stands.
#[test]
fn a_first_fresh_activation_ends_each_recovery_status_of_the_displaced_volume() {
    use crate::failover::report::{RecoveryKind, RecoveryOutcome, RecoveryStatus};
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        let owner = fleet.record_now(at).owner;
        let waiter = fleet.topology.members[2].host;
        assert_ne!(owner, waiter);
        let mut aged = RecoveryStatus::NO_ATTEMPT;
        for _ in 0..3 {
            aged.start(RecoveryKind::Restart, 0);
        }
        for (cell, host) in [(at, owner), (at, waiter), (0, waiter)] {
            fleet.cells[cell].mark(host, aged);
        }
        fleet.run_hosts(live, slots)?;
        assert_eq!(fleet.volumes.cold, [at as u32 + 1]);
        assert_eq!(fleet.cells[at].marked(waiter), RecoveryStatus::NO_ATTEMPT);
        let first = fleet.cells[at].marked(owner).recovery(0);
        assert_eq!(
            (first.kind, first.outcome, first.attempts),
            (
                Some(RecoveryKind::Fresh),
                Some(RecoveryOutcome::Completed),
                Some(1)
            ),
            "the activation's own attempt"
        );
        assert_eq!(
            fleet.volume_now(0).enrolled(waiter),
            None,
            "H3 keeps its standby role of s0 behind its hold, so the loop enrolls no pair of H1 there"
        );
        assert_eq!(fleet.cells[0].marked(waiter), aged, "another cell's volume");
        Ok(())
    });
    ran.expect("a run inside the limits");
}

/// Commits `record` as the next version of its volume's stored record.
fn commit_volume(fleet: &Fleet<'_>, record: &VolumeRecord) {
    let key = Key::Volume(record.volume);
    let stored = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored record");
    let write = Write::Exact {
        expect: stored.version,
        value: record.encode(),
    };
    let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

/// A reclaim is due by the entries of the volume the shard record names active, the record the zone loop plans
/// its reclaims from, and only at `E > 0`, where the loop plans one (`plan::reclaimable`). s3's volume is lost alone
/// and the reconciler flips the record onto a replacement. With the fresh activation due, the record reads `E = 0`
/// and names the replacement active and H0 owner with no standby, while the cell still runs the displaced volume,
/// whose record keeps the attach of H3, the displaced owner: no reclaim is due, and none is with an `Ended` entry
/// of H3 on the replacement's record. The test then commits the record at `E = 1`, as the activation's bump leaves
/// it: the reclaim of that entry is due. Control: at `E = 1` with H3's entry ended on the displaced volume's record
/// alone, none is due.
#[test]
fn a_reclaim_is_due_by_the_ended_entries_of_the_volume_the_shard_record_names_active() {
    use crate::failover::records::{AttachmentEvent, EventKind};
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let mut due = None;
    let ran = at_the_due_fresh_activation(&config, |fleet, _, _| {
        let record = fleet.record_now(at);
        let displaced = fleet.cells[at].placement.volume;
        assert_ne!(record.active, displaced, "the flip moved the record alone");
        assert_eq!(record.attempts, 0, "the flip's record");
        let stored = |volume| fleet.volume_record(volume);
        let old = stored(displaced).expect("the displaced volume's record");
        let new = stored(record.active).expect("the replacement's record");
        let other = fleet.topology.members[fleet.cells[at].placement.owner].host;
        assert!(other != record.owner && record.standby != Some(other));
        let (_, attach) = old
            .latest_entry(other)
            .expect("H3's entry on the displaced volume");
        assert_eq!(
            attach.kind,
            EventKind::Ended,
            "H3's entry, the displaced owner's, reads ended by the flip's mark"
        );
        let closed = old.latest(other).map(|(_, event)| event.kind);
        assert_eq!(
            closed,
            Some(EventKind::Ended),
            "the flip's mark leaves H3's ended entry its latest event"
        );
        assert_eq!(
            new.latest(other),
            None,
            "the replacement holds no entry of H3"
        );
        let before = fleet.unwinding();
        let mut ended = new.clone();
        ended.events.push(AttachmentEvent {
            seq: new.next,
            kind: EventKind::Ended,
            ..*attach
        });
        ended.next += 1;
        commit_volume(fleet, &ended);
        let unbumped = fleet.unwinding();
        let bumped = ShardRecord {
            attempts: 1,
            ..record
        };
        commit_shard(fleet, &bumped);
        let on_active = fleet.unwinding();
        commit_volume(fleet, &new);
        commit_volume(fleet, &old);
        let on_displaced = fleet.unwinding();
        due = Some((before, unbumped, on_active, on_displaced));
        Ok(())
    });
    assert!(ran.is_ok(), "{ran:?}");
    assert_eq!(due, Some((false, false, true, false)));
}

/// The end of a live attach is due by the entries of the volume the shard record names active, for a down host
/// outside the shard record's roles, and only at `E > 0` (`Fleet::end_due`). With the fresh activation of s3 due,
/// the record reads `E = 0` and names the replacement active and H0 owner with no standby. The test gives the
/// replacement's record a live attach of H3, the displaced owner, marks H3 down and commits the record at `E = 1`,
/// as the activation's bump leaves it: the end of that attach is due. Controls, each one change to that state: at
/// `E = 0` none is due; with H3 running, or paused, none is; with the record naming H3 standby none is; and with
/// H3's entry ended none is, while the reclaim of that entry is (`Fleet::unwinding`). The end stays due with H3
/// down for `LOSS_ROUNDS` rounds, and one round more than that none is due.
#[test]
fn the_end_of_a_live_attach_is_due_for_a_down_host_outside_the_shard_record_s_roles() {
    use crate::failover::records::{AttachmentEvent, EventKind};
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let mut due = None;
    let mut beside = None;
    let ran = at_the_due_fresh_activation(&config, |fleet, _, _| {
        let record = fleet.record_now(at);
        assert_eq!(record.attempts, 0, "the flip's record");
        let displaced = fleet.cells[at].placement.volume;
        let stored = |volume| fleet.volume_record(volume);
        let old = stored(displaced).expect("the displaced volume's record");
        let new = stored(record.active).expect("the replacement's record");
        let member = fleet.cells[at].placement.owner;
        let other = fleet.topology.members[member].host;
        assert!(other != record.owner && record.standby != Some(other));
        let (_, attach) = old
            .latest_entry(other)
            .expect("H3's entry on the displaced volume");
        assert_eq!(
            attach.kind,
            EventKind::Ended,
            "H3's entry, the displaced owner's, reads ended by the flip's mark"
        );
        let closed = old.latest(other).map(|(_, event)| event.kind);
        assert_eq!(
            closed,
            Some(EventKind::Ended),
            "the flip's mark leaves H3's ended entry its latest event"
        );
        assert_eq!(fleet.hosts[member].up, hosts::Up::Running);
        let holding = |kind| {
            let mut held = new.clone();
            held.events.push(AttachmentEvent {
                seq: new.next,
                kind,
                ..*attach
            });
            held.next += 1;
            held
        };
        commit_volume(fleet, &holding(EventKind::Attach));
        fleet.hosts[member].up = hosts::Up::Down;
        fleet.hosts[member].stopped = fleet.round;
        let others = |fleet: &Fleet<'_>| -> Vec<usize> {
            let cells = 0..fleet.cells.len();
            cells
                .filter(|&cell| cell != at && fleet.end_due_at(cell))
                .collect()
        };
        let while_down = others(fleet);
        let unbumped = fleet.end_due_at(at);
        let bumped = ShardRecord {
            attempts: 1,
            ..record
        };
        commit_shard(fleet, &bumped);
        let down = (fleet.end_due_at(at), fleet.unwinding());
        let crashed = fleet.round;
        fleet.hosts[member].stopped = crashed - reconcile::LOSS_ROUNDS;
        let at_the_bound = fleet.end_due_at(at);
        fleet.hosts[member].stopped = crashed - reconcile::LOSS_ROUNDS - 1;
        let past_the_bound = fleet.end_due_at(at);
        fleet.recon.retired = vec![other.get()];
        let retired = fleet.end_due_at(at);
        fleet.recon.retired.clear();
        fleet.hosts[member].stopped = crashed;
        fleet.hosts[member].up = hosts::Up::Running;
        let running = fleet.end_due_at(at);
        beside = Some((while_down, others(fleet)));
        fleet.hosts[member].up = hosts::Up::Paused;
        let paused = fleet.end_due_at(at);
        fleet.hosts[member].up = hosts::Up::Down;
        let named = ShardRecord {
            standby: Some(other),
            ..bumped
        };
        commit_shard(fleet, &named);
        let standby = fleet.end_due_at(at);
        commit_shard(fleet, &bumped);
        commit_volume(fleet, &holding(EventKind::Ended));
        let ended = (fleet.end_due_at(at), fleet.unwinding());
        fleet.hosts[member].up = hosts::Up::Running;
        let bound = (at_the_bound, past_the_bound, retired);
        due = Some((unbumped, down, bound, running, paused, standby, ended));
        Ok(())
    });
    assert!(ran.is_ok(), "{ran:?}");
    let (down, bound, ended) = ((true, false), (true, false, true), (false, true));
    let expected = (false, down, bound, false, false, false, ended);
    assert_eq!(due, Some(expected));
    assert_eq!(
        beside,
        Some((vec![], vec![])),
        "H3 holds s3 on the lost volume and reads healthy, so the records of shards 1 and 2 keep it standby: \
         its live attaches of their volumes stand inside those records' roles, and no end of them is due \
         while H3 is down"
    );
}

/// A first fresh activation that waits for a tenure slot holds the host loop open, as a held restart's rerun does.
/// With s3's activation due and every tenure slot of H0 taken for the rest of the run, the loop passes its quiet
/// tail with the activation still due and stops at its horizon as a stall with the run's identity.
#[test]
fn a_first_fresh_activation_that_waits_for_a_slot_holds_the_host_loop_open() {
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        let owner = fleet
            .member_of(fleet.record_now(at).owner)
            .expect("the owner");
        while slots.free(owner) {
            slots.take(owner);
        }
        assert_eq!(fleet.cells[at].fresh_unread, None, "a first activation");
        fleet.horizon = hosts::HORIZON_ROUNDS;
        let waited = fleet.run_hosts(live, slots);
        assert_eq!(fleet.fresh_due(), Some(at), "the activation stays due");
        assert!(fleet.volumes.cold.is_empty(), "{:?}", fleet.volumes.cold);
        waited
    });
    assert!(matches!(ran, Err(Stopped::Stalled(_))), "{ran:?}");
}

/// A replacement's first activation ends every incarnation queued for its cell. The displaced volume's processes
/// hold no local record on the replacement, so none of them runs there. With s3's activation due on H0, the queue
/// holds a next incarnation of H3, the displaced volume's first owner, for s3 and for s0, each with its return
/// marker, its start round, its mark of a refusal that recurred and a held return, and the rerun of an ended tenure
/// of s3. The activation drops the entries of s3 with their marks and counts them, and keeps those of s0; the run
/// then serves s3 cold over the replacement.
#[test]
fn a_first_fresh_activation_drops_the_incarnations_queued_for_its_cell() {
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        // The host loop fires the round's episodes ahead of the due activation.
        fleet.episodes(live, slots)?;
        assert_eq!(fleet.fresh_due(), Some(at));
        let owner = fleet.member_of(fleet.record_now(at).owner);
        let other = fleet.cells[at].placement.owner;
        assert_ne!(
            owner,
            Some(other),
            "the replacement's owner is another host"
        );
        assert_eq!(fleet.hosts[other].up, hosts::Up::Running);
        let (stale, kept) = ((at, other), (0, other));
        let queued = (fleet.refused.keys())
            .filter(|key| key.0 == at && **key != stale)
            .count();
        let queued = queued + usize::from(fleet.reruns.contains_key(&at));
        let dropped = fleet.log.rerun_dropped + u32::try_from(queued).expect("a few entries");
        for key in [stale, kept] {
            fleet.refused.insert(key, (fleet.round - 1, true));
            fleet.returning.insert(key);
            fleet.rerun_starts.insert(key, 0);
            fleet.recurred.insert(key);
            fleet.held_returns.insert(key);
        }
        let ended = Tenure { g: 1, a: 2 };
        fleet.reruns.insert(at, (other, ended, fleet.round - 1));
        fleet.activate_fresh(live, slots, at)?;
        let cells = |keys: Vec<(usize, usize)>| -> Vec<usize> {
            keys.into_iter().map(|(cell, _)| cell).collect()
        };
        let marks = [
            cells(fleet.refused.keys().copied().collect()),
            cells(fleet.returning.iter().copied().collect()),
            cells(fleet.rerun_starts.keys().copied().collect()),
            cells(fleet.recurred.iter().copied().collect()),
            cells(fleet.held_returns.iter().copied().collect()),
        ];
        assert_eq!(marks, [(); 5].map(|()| vec![kept.0]));
        assert!(fleet.reruns.is_empty(), "{:?}", fleet.reruns);
        assert_eq!(fleet.log.rerun_dropped, dropped + 2);
        fleet.refused.remove(&kept);
        fleet.returning.remove(&kept);
        fleet.rerun_starts.remove(&kept);
        fleet.recurred.remove(&kept);
        fleet.held_returns.remove(&kept);
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.volumes.cold, [at as u32 + 1]);
}

/// The host loop runs no incarnation queued for a cell whose first activation is due. With s3's activation due on
/// the replacement's owner, the queue holds a due next incarnation of that owner's process for s3, left by the
/// volume the replacement displaces, with its start round and its mark of a refusal that recurred. The loop's next
/// pass drops the entry with its marks and counts it ahead of the queue's turn, so no restart runs on the displaced
/// volume's cell before the activation: beside the same run with no such entry, the run counts one more dropped
/// rerun and no more reruns of a refused incarnation, and it serves s3 cold over the replacement.
#[test]
fn the_host_loop_drops_an_incarnation_queued_for_a_cell_ahead_of_its_due_first_activation() {
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let counts = |queued: bool| {
        let mut marks = None;
        let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
            assert_eq!(fleet.fresh_due(), Some(at));
            let owner = fleet.member_of(fleet.record_now(at).owner);
            let key = (at, owner.expect("the replacement's owner"));
            assert!(!fleet.refused.contains_key(&key), "{:?}", fleet.refused);
            if queued {
                fleet.refused.insert(key, (fleet.round - 1, true));
                fleet.rerun_starts.insert(key, 0);
                fleet.recurred.insert(key);
                assert_eq!(fleet.refused_due(), Some((at, key.1, true)));
                fleet.refused.insert(key, (fleet.round - 1, true));
            }
            let ran = fleet.run_hosts(live, slots);
            marks = Some((
                fleet.rerun_starts.contains_key(&key),
                fleet.recurred.contains(&key),
            ));
            ran
        });
        let report = ran.expect("a run inside the limits");
        assert_eq!(report.volumes.cold, [at as u32 + 1], "queued {queued}");
        assert_eq!(marks, Some((false, false)), "queued {queued}");
        (report.hosts.refused_reruns, report.hosts.rerun_dropped)
    };
    let (reruns, dropped) = counts(false);
    assert_eq!(counts(true), (reruns, dropped + 1));
}

/// A replacement's first activation ends the wait a standby held on the volume it displaces. With s3's
/// activation due on H0, H3, the displaced volume's first owner, stands as a standby that published its wait on
/// that volume (`Cell::waiting`). The activation moves the cell to the replacement and retires the cell's
/// supervisors: the wait ends with the statuses it published, so the turn of H3's agent behind the
/// activation builds no `Standby` status of the displaced volume, and takes no start for one from the core the
/// replacement's first process would start from. The run then serves s3 cold over the replacement.
#[test]
fn a_first_fresh_activation_ends_the_wait_a_standby_published_on_the_displaced_volume() {
    use crate::failover::report::Phase;
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let mut read = None;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        // The host loop fires the round's episodes ahead of the due activation.
        fleet.episodes(live, slots)?;
        assert_eq!(fleet.fresh_due(), Some(at));
        let other = fleet.cells[at].placement.owner;
        assert_eq!(fleet.hosts[other].up, hosts::Up::Running);
        let record = fleet.record_now(at);
        let displaced = fleet.cells[at].placement.volume;
        assert_ne!(record.active, displaced, "the record names the replacement");
        assert_ne!(fleet.member_of(record.owner), Some(other));
        let target = crate::failover::retire::Target::of(&record);
        fleet.cells[at].waiting = Some((other, target, displaced));
        let host = fleet.topology.members[other].host;
        let own = |fleet: &Fleet<'_>| -> Vec<supervised::Supervised> {
            let log = fleet.cells[at].supervised.borrow();
            let own = log.iter().filter(|entry| entry.host() == host);
            own.copied().collect()
        };
        let before = own(fleet);
        fleet.activate_fresh(live, slots, at)?;
        let waiting = fleet.cells[at].waiting;
        let now = fleet.detector_now();
        let statuses = fleet.statuses(live, other, now);
        let standby = (statuses.iter())
            .filter(|status| status.volume == displaced && status.phase == Phase::Standby)
            .count();
        read = Some((waiting, standby, before, own(fleet)));
        fleet.run_hosts(live, slots)
    });
    let (waiting, standby, before, after) = read.expect("the script ran");
    assert_eq!(
        waiting, None,
        "the activation ended the displaced volume's wait"
    );
    assert_eq!(standby, 0, "no Standby status of the displaced volume");
    assert_eq!(
        after, before,
        "H3's supervisor for the cell starts no child for the displaced volume's wait"
    );
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.volumes.cold, [at as u32 + 1]);
}

/// A replacement's first activation ends the return of a host for its cell. A host that stopped while it held the
/// cell on the displaced volume keeps the cell among the shards it held at its stop (`Fleet::held_at_stop`), and
/// its return queues the cell's restart (`Fleet::returns`). The replacement enrolls no process of that host, so the
/// restart would run nowhere. With s3's activation due on H0, the lists hold s3 for H3, the displaced volume's
/// first owner. In the first run H3 has returned and its restart of s3 is queued: the host loop's pass drops it
/// ahead of the activation. In the second H3 is down with s3 and s0 among the shards it held: the activation drops
/// s3 and keeps s0, and H3's return queues no restart of s3. Each run then serves s3 cold.
#[test]
fn a_first_fresh_activation_ends_the_return_of_a_host_that_stopped_holding_its_cell() {
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    for returned in [true, false] {
        let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
            // The host loop fires the round's episodes ahead of the due activation.
            fleet.episodes(live, slots)?;
            assert_eq!(fleet.fresh_due(), Some(at));
            let other = fleet.cells[at].placement.owner;
            let owner = fleet.member_of(fleet.record_now(at).owner);
            assert_ne!(
                owner,
                Some(other),
                "the replacement's owner is another host"
            );
            assert!(fleet.cells[at].local_of(other).is_some());
            assert!(fleet.returns.is_empty(), "{:?}", fleet.returns);
            assert!(fleet.held_at_stop.is_empty(), "{:?}", fleet.held_at_stop);
            if returned {
                fleet.returns.push((at, other));
                return fleet.run_hosts(live, slots);
            }
            let lost = fleet.lose_host(live, other, hosts::Up::Down)?;
            assert_eq!(lost, [at], "H3 holds s3's cell on the displaced volume");
            assert_eq!(fleet.held_at_stop, [(at, other)]);
            fleet.held_at_stop.push((0, other));
            fleet.activate_fresh(live, slots, at)?;
            assert_eq!(fleet.held_at_stop, [(0, other)]);
            fleet.held_at_stop.clear();
            fleet.boot_host(other);
            fleet.queue_returns(other);
            assert!(fleet.returns.is_empty(), "{:?}", fleet.returns);
            fleet.run_hosts(live, slots)
        });
        let report = ran.expect("a run inside the limits");
        assert_eq!(report.volumes.cold, [at as u32 + 1], "returned {returned}");
    }
}

/// A replacement's first activation ends the restart a cleared stall queued for its cell. With s3's activation due,
/// the cell stands in `Fleet::restarts`, as an `Unstall` of the displaced volume leaves it, and the host loop takes
/// that queue ahead of a due activation. The loop's pass drops the cell from the queue first, so no restart runs
/// on the displaced volume's cell: beside the same run with no such entry the run parks no more processes, and it
/// serves s3 cold over the replacement.
#[test]
fn the_host_loop_drops_a_restart_queued_for_a_cell_ahead_of_its_due_first_activation() {
    let config = Config::lost_alone(1);
    let at = hosts::FAULTED;
    let parks = |queued: bool| {
        let mut left = None;
        let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
            assert_eq!(fleet.fresh_due(), Some(at));
            assert!(fleet.restarts.is_empty(), "{:?}", fleet.restarts);
            if queued {
                fleet.restarts.push_back(at);
            }
            let ran = fleet.run_hosts(live, slots);
            left = Some(fleet.restarts.len());
            ran
        });
        let report = ran.expect("a run inside the limits");
        assert_eq!(report.volumes.cold, [at as u32 + 1], "queued {queued}");
        assert_eq!(left, Some(0), "queued {queued}");
        report.hosts.parks.len()
    };
    let unqueued = parks(false);
    assert_eq!(parks(true), unqueued);
}

/// The host loop runs the first due fresh activation whose owner has a free tenure slot. The lost-alone run on the
/// `trio` layout, where the shards before s3 have other owners than H0: with s3's activation due on H0, an earlier
/// cell carries a due retry whose owner has every tenure slot taken. The loop counts the waiting retry unslotted,
/// keeps it due, and runs s3's activation, which installs the replacement; the run then serves s3 cold.
#[test]
fn a_due_fresh_activation_runs_past_an_earlier_one_that_waits_for_a_slot() {
    let mut config = Config::lost_alone(1);
    (config.shape.placing, config.shape.hosts) = (Placing::Trio, 8);
    let at = hosts::FAULTED;
    let ran = at_the_due_fresh_activation(&config, |fleet, live, slots| {
        let owner = fleet.member_of(fleet.record_now(at).owner);
        let earlier = (0..at)
            .find(|&cell| {
                let member = fleet.member_of(fleet.record_now(cell).owner);
                member != owner && member == Some(fleet.cells[cell].holder)
            })
            .expect("an earlier cell of another owner");
        let record = fleet.record_now(earlier);
        let member = fleet.cells[earlier].holder;
        fleet.mark_fresh(earlier, (fleet.round - 1, record.active, member));
        assert_eq!(
            fleet.fresh_due(),
            Some(earlier),
            "the earlier retry is first"
        );
        let mut taken = Vec::new();
        while slots.free(member) {
            taken.push(slots.take(member).0);
        }
        fleet.horizon = fleet.round - fleet.host_start + 6;
        let waited = fleet.run_hosts(live, slots);
        assert!(matches!(waited, Err(Stopped::Stalled(_))), "{waited:?}");
        assert_eq!(fleet.fresh_due(), Some(earlier), "the retry stays due");
        assert_eq!(
            fleet.cells[at].placement.volume,
            fleet.record_now(at).active,
            "the activation whose owner has a free slot installed its replacement"
        );
        assert!(
            fleet.log.unslotted > 0,
            "the waiting retry counted unslotted"
        );
        fleet.cells[earlier].fresh_unread = None;
        for ground in taken {
            slots.put_back(member, ground);
        }
        fleet.horizon = hosts::HORIZON_ROUNDS;
        fleet.run_hosts(live, slots)
    });
    let report = ran.expect("a run inside the limits");
    assert_eq!(report.volumes.cold, [at as u32 + 1]);
}

/// The fast tier's further roots and replays, each check printing one line and the last line counting them: the
/// six-host restart on roots 2 and 3, the host loss in several roles on root 2, the host loss run again, replayed with
/// its digest and run with one request on root 3, the two-reconciler and owner-and-standby repair runs replayed with a
/// short tape on root 1, the impaired volume's replay with its short tape on root 1, and the live hostile profiles on
/// root 1.
#[test]
#[ignore = "the restart run on roots 2 and 3, the host loss on root 2, the host-loss, repair and volume replays and short tapes, and the live hostile profiles on root 1; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn the_restart_host_loss_and_replay_checks_pass_on_their_scheduled_roots() {
    type Check = (&'static str, u64, fn(u64));
    let checks: [Check; 7] = [
        ("restarts-six", 2, six_hosts_restart_six_shards_warm_with_no_takeover_on),
        ("restarts-six", 3, six_hosts_restart_six_shards_warm_with_no_takeover_on),
        (
            "host-loss",
            2,
            super::host_tests::a_host_lost_in_several_roles_hands_its_shards_to_their_named_standbys_warm_on,
        ),
        (
            "host-loss-replay",
            3,
            super::host_tests::a_host_loss_replays_its_recording_and_an_extra_arrival_moves_no_other_decision_on,
        ),
        (
            "repair-replay",
            1,
            super::repair_tests::a_repair_run_replays_its_recording_and_a_short_tape_is_refused_on,
        ),
        ("impaired-replay", 1, |root| {
            super::volume_tests::replays_and_refuses_a_short_tape(&Config::impaired(root))
        }),
        ("hostile-profiles", 1, hostile_profiles_on),
    ];
    for (name, root, check) in checks {
        check(root);
        println!("fleet: scheduled roots-and-replays {name} root {root}: pass");
    }
    println!(
        "fleet: scheduled roots-and-replays: {} checks passed",
        checks.len()
    );
}

/// The delay row's draw (`cycles::delayed_discovery`) is `cycles::DELAY_KINDS` on roots 1 to 4: `Kinds::DRAWN` with
/// the link delay, which is the eleven kinds, the link drop, the volume impairment, the link delay, the volume loss,
/// the reconciler crash and the restart with an unknown bump reply. The row's credit judges a drawn loss and its
/// release on those roots, so a change of `Kinds::DRAWN`, of the row's set or of the roots that moves the row's draw
/// off this set fails here. The scripts those roots draw from the set hold a volume loss and a link delay between
/// them. The row's witness of a loss and its release holds for a run that drew none, so this test is the one that
/// fails when a draw moves the loss off the four roots.
#[test]
fn the_delay_row_draws_the_drawn_kinds_with_a_link_delay_on_roots_1_to_4() {
    use super::cycles::{DELAY_KINDS, DELAY_ROOTS, Kind, Kinds};
    let set = Kinds::ELEVEN
        .with(Kind::LinkDrop)
        .with(Kind::VolumeImpair)
        .with(Kind::LinkDelay)
        .with(Kind::VolumeLoss)
        .with(Kind::ReconcilerCrash)
        .with(Kind::RestartUnknown);
    assert_eq!(DELAY_KINDS, set);
    assert_eq!(DELAY_ROOTS, 1..=4);
    let (mut losses, mut delays) = (Vec::new(), Vec::new());
    for root in DELAY_ROOTS {
        let config = Config {
            drawn: DELAY_KINDS,
            ..Config::large(root)
        };
        let mut draws = Draws::record(root);
        let topology = Topology::draw(&config.shape, &mut draws).expect("a placement");
        let roster = super::roster::Roster::of(&config);
        let of = (&topology, &roster);
        let (_, rounds) =
            super::cycles::draw(of, &mut draws, config.drawn).expect("a drawn script");
        let drew = |kind: Kind| rounds.iter().any(|(of, _)| *of == kind);
        if drew(Kind::VolumeLoss) {
            losses.push(root);
        }
        if drew(Kind::LinkDelay) {
            delays.push(root);
        }
    }
    assert!(!losses.is_empty(), "no root of the row draws a volume loss");
    assert!(!delays.is_empty(), "no root of the row draws a link delay");
}

/// The device-error witness's control: on root 1 of the drawn cycles with the window of device errors in the draw, the
/// device double fails no command while the window is in force, and the run fails the witness by name. The control
/// draws the device-error row's set, `Kinds::DRAWN` with the window, so its tape is that row's root 1. It asserts
/// that root 1 draws a window before it judges the witness, so a draw set that leaves root 1 without one fails that
/// assertion and not the witness. The plant counts as planted when a window found a device command ready to
/// withhold, which the control asserts next: the plant withheld a command of a window in force.
#[test]
#[ignore = "the device-error witness's live control; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn control_a_withheld_error_window_fails_the_device_error_witness() {
    use super::cycles::{ERROR_KINDS, Kind};
    let config = Config {
        drawn: ERROR_KINDS,
        ..Config::large(1)
    };
    let report = run(&config.hostile(Plant::ErrorsWithheld, 0)).expect("a run inside the limits");
    let drawn = (report.cycles.kinds.iter()).any(|(kind, _)| *kind == Kind::DeviceError);
    assert!(drawn, "root 1 draws a window of device errors");
    assert!(
        report.planted,
        "a device command was ready under the window"
    );
    assert_eq!(report.volumes.errored, 0);
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness device-errors-delivered missing"),
        "{}",
        report.summary()
    );
    println!("fleet: scheduled cycles control errors-withheld root 1: pass");
}

/// A serving duty's volume-record write counts apart from its other writes, as a drop, only when it is the owner's
/// drop of ended pairs: an exact-version replace that names a committed version and writes that version with one
/// recorded pair or more removed, each pinning an `Ended` entry of it, and nothing else changed. The drop counts so
/// whether it commits or loses its version to a later write. A removal of a live attach's pair, of an ended pair
/// together with a live one, a write that removes nothing, an ended-pair removal with another field changed, and
/// one whose record fails to decode count with the duties' shard-record and page writes, which the untouched-shard
/// rule fails.
#[test]
fn a_duty_volume_write_counts_as_a_drop_only_when_it_removes_pairs_of_ended_entries() {
    use crate::failover::records::EventKind;
    let config = Config::settle(1);
    let fleet = seeded(&config);
    let key = Key::Volume(fleet.cells[0].placement.volume);
    let exact = |expect: u64, value: &VolumeRecord| Write::Exact {
        expect: crate::storage::store::Version::new(expect).expect("a version"),
        value: value.encode(),
    };
    let current = |fleet: &Fleet<'_>| {
        let store = fleet.store.0.borrow();
        let item = store.current(&key).expect("the cell's volume record");
        let record = VolumeRecord::decode(&item.value).expect("a stored volume record");
        (item.version.get(), record)
    };
    let counted = |fleet: &Fleet<'_>| {
        let views = fleet.duty_views(0);
        (views.drops, views.writes)
    };
    let (seed, live) = current(&fleet);
    assert!(live.pairs.len() >= 2, "the owner's and the standby's pairs");
    assert_eq!(live.ended_pairs().count(), 0);
    // The zone loop's write ends the attach the last pair pins, in place.
    let last = *live.pairs.last().expect("a seeded pair");
    let mut ended = live.clone();
    let entry = (ended.events.iter_mut()).find(|event| event.seq == last.attach);
    entry.expect("the pinned attach").kind = EventKind::Ended;
    assert_eq!(ended.ended_pairs().collect::<Vec<_>>(), [&last]);
    let mut store = fleet.store.clone();
    let written = Store::write(&mut store, &key, &exact(seed, &ended));
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    let (at, _) = current(&fleet);
    let mut duties = fleet.duty_store();
    let without = |record: &VolumeRecord, pairs: &[usize]| {
        let mut fewer = record.clone();
        let mut at = 0;
        fewer.pairs.retain(|_| {
            at += 1;
            !pairs.contains(&(at - 1))
        });
        fewer
    };
    let tail = ended.pairs.len() - 1;
    // Writes that are no drop of ended pairs, each conditioned on the version that holds the ended pair.
    let mut refenced = without(&ended, &[tail]);
    // A fence the codec admits, the activated session of generation 1 and epoch 2: the write decodes, and only its
    // fence tells it from the drop.
    refenced.fence = (1u64 << 32) | 2;
    assert_ne!(refenced.fence, ended.fence);
    assert_eq!(
        VolumeRecord::decode(&refenced.encode()).as_ref(),
        Ok(&refenced),
        "the refenced record decodes"
    );
    // A fence the codec refuses, a nonzero one that is no activated session: the write does not decode.
    let mut undecoded = without(&ended, &[tail]);
    undecoded.fence = 1;
    assert!(
        VolumeRecord::decode(&undecoded.encode()).is_err(),
        "the record under fence 1 fails to decode"
    );
    let others = [
        ("a live attach's pair", without(&ended, &[0])),
        ("an ended pair with a live one", without(&ended, &[0, tail])),
        ("no pair", ended.clone()),
        ("an ended pair under another fence", refenced),
        ("an ended pair in a record that fails to decode", undecoded),
    ];
    for (count, (what, value)) in others.iter().enumerate() {
        let refused = Store::write(&mut duties, &key, &exact(at, value));
        // Each is judged against the version its condition names; the first commits and the rest lose that version.
        assert_eq!(
            matches!(refused, Outcome::Committed(_)),
            count == 0,
            "{what}"
        );
        assert_eq!(counted(&fleet), (0, count as u64 + 1), "{what}");
    }
    let wrote = others.len() as u64;
    // The owner's drop of the ended pair, conditioned on the version that held it: refused under the newer version
    // the first write committed, it still counts as a drop, and so does the drop of the current version.
    let dropped = without(&ended, &[tail]);
    let stale = Store::write(&mut duties, &key, &exact(at, &dropped));
    assert!(!matches!(stale, Outcome::Committed(_)), "{stale:?}");
    assert_eq!(counted(&fleet), (1, wrote));
    let (now, held) = current(&fleet);
    let last_now = held.pairs.len() - 1;
    assert_eq!(held.ended_pairs().collect::<Vec<_>>(), [&last]);
    let committed = Store::write(&mut duties, &key, &exact(now, &without(&held, &[last_now])));
    assert!(matches!(committed, Outcome::Committed(_)), "{committed:?}");
    assert_eq!(counted(&fleet), (2, wrote));
    // A create and a write whose condition names no committed version are no drop.
    let (gone, _) = current(&fleet);
    let unversioned = Store::write(&mut duties, &key, &exact(gone + 7, &dropped));
    assert!(!matches!(unversioned, Outcome::Committed(_)));
    let created = Store::write(&mut duties, &key, &Write::Create(dropped.encode()));
    assert!(!matches!(created, Outcome::Committed(_)));
    assert_eq!(counted(&fleet), (2, wrote + 2));
}

/// The evidence's volume-record histories hold each committed version of every volume record with its store version,
/// and only those: an exact write and a timed-out write that committed each add a version, while a timed-out write
/// that did not commit, a write the store acknowledged without applying it and a write at a stale version, which the
/// store refuses on its condition, add none.
#[test]
fn the_volume_histories_hold_every_committed_volume_record_write_and_no_other() {
    use crate::storage::store::Refusal;
    use crate::storage::store::sim::Arm;
    let config = Config::settle(1);
    let fleet = seeded(&config);
    let volume = fleet.cells[0].placement.volume;
    let key = Key::Volume(volume);
    let history = |fleet: &Fleet<'_>| {
        let histories = fleet.volume_histories();
        let versions = histories.iter().find(|(of, _)| *of == volume);
        versions.expect("the cell's volume history").1.clone()
    };
    let seeded = history(&fleet);
    let stored = fleet.store.0.borrow().versions(&key).len();
    assert_eq!(seeded.len(), stored);
    let volumes = (fleet.store.0.borrow().keys())
        .filter(|key| matches!(key, Key::Volume(_)))
        .count();
    assert_eq!(
        fleet.volume_histories().len(),
        volumes,
        "every volume record"
    );
    let (version, record) = seeded.last().cloned().expect("the seeded version");
    let mut store = fleet.store.clone();
    let mut fewer = record.clone();
    fewer.pairs.pop().expect("a seeded pair");
    let exact = |expect: u64, value: &VolumeRecord| Write::Exact {
        expect: crate::storage::store::Version::new(expect).expect("a version"),
        value: value.encode(),
    };
    let written = Store::write(&mut store, &key, &exact(version, &fewer));
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    fleet.store.schedule(Arm::Timeout { commit: true });
    let timed_out = Store::write(&mut store, &key, &exact(version + 1, &record));
    assert_eq!(timed_out, Outcome::Unknown);
    fleet.store.schedule(Arm::Timeout { commit: false });
    let lost = Store::write(&mut store, &key, &exact(version + 2, &fewer));
    assert_eq!(lost, Outcome::Unknown);
    fleet.store.schedule(Arm::LostWrite);
    let unapplied = Store::write(&mut store, &key, &exact(version + 2, &fewer));
    assert!(matches!(unapplied, Outcome::Committed(_)), "{unapplied:?}");
    let stale = Store::write(&mut store, &key, &exact(version, &fewer));
    assert_eq!(stale, Outcome::NotCommitted(Refusal::Condition));
    let after = history(&fleet);
    let added: Vec<(u64, VolumeRecord)> = after[seeded.len()..].to_vec();
    assert_eq!(added, [(version + 1, fewer), (version + 2, record)]);
    assert_eq!(after[..seeded.len()], seeded[..]);
}

/// `pairs_committed` passes a read whose version the volume's history holds with exactly the read's record, and fails
/// `UNCOMMITTED_PAIRS` by name for the same record at another version, a version the history lacks, another volume,
/// a pair missing, the pairs in another order, one pair's host changed, one pair's pin moved and one event's kind
/// changed with the pairs kept.
#[test]
fn a_volume_record_read_binds_to_its_committed_version_and_fails_on_any_other() {
    use crate::failover::records::EventKind;
    let rule = "a judgment read a volume record that differs from its committed version at the read's store version";
    assert_eq!(oracles::UNCOMMITTED_PAIRS, rule);
    let config = Config::settle(1);
    let fleet = seeded(&config);
    let (version, record) = fleet.volume_read(0);
    assert!(record.pairs.len() >= 2, "two recorded pairs");
    let mut fewer = record.clone();
    fewer.pairs.pop();
    let volume = record.volume;
    let histories: oracles::VolumeHistories = vec![(
        volume,
        vec![(version, record.clone()), (version + 1, fewer.clone())],
    )];
    let read = |version: u64, record: &VolumeRecord| oracles::PairRead {
        shard: 1,
        volume,
        version,
        record: record.clone(),
    };
    let judged = |read: &oracles::PairRead| oracles::pairs_committed(&histories, read);
    assert_eq!(judged(&read(version, &record)), Verdict::Pass);
    assert_eq!(judged(&read(version + 1, &fewer)), Verdict::Pass);
    let at = format!("shard 1 volume {} version {}", volume.as_str(), version + 1);
    assert_eq!(judged(&read(version + 1, &record)), Verdict::Fail(rule, at));
    assert_eq!(judged(&read(version + 2, &fewer)).rule(), Some(rule));
    assert_eq!(
        judged(&read(version, &fewer)).rule(),
        Some(rule),
        "a pair missing"
    );
    let other = crate::failover::records::VolumeId::new("vol-0f000000000000bbb").unwrap();
    let elsewhere = oracles::PairRead {
        volume: other,
        ..read(version, &record)
    };
    assert_eq!(judged(&elsewhere).rule(), Some(rule));
    /// One named alteration of the committed record.
    type Edit = (&'static str, fn(&mut VolumeRecord));
    let edits: [Edit; 4] = [
        ("pairs reordered", |record| record.pairs.reverse()),
        ("a host changed", |record| {
            record.pairs[0].host = Host::new(record.pairs[0].host.get() + 100).unwrap();
        }),
        ("a pin moved", |record| record.pairs[0].attach += 1),
        ("an event's kind changed", |record| {
            let event = record
                .events
                .iter_mut()
                .find(|event| event.kind == EventKind::Attach);
            event.expect("a live attach").kind = EventKind::Ended;
        }),
    ];
    for (name, edit) in edits {
        let mut altered = record.clone();
        edit(&mut altered);
        assert_eq!(altered.pairs.len(), record.pairs.len(), "{name}");
        assert_eq!(
            judged(&read(version, &altered)).rule(),
            Some(rule),
            "{name}"
        );
    }
}

/// A logged read names the volume key its cell read, so a read of s0's record that returns another volume's
/// committed record at the same store version fails `UNCOMMITTED_PAIRS` under s0's volume. Under its own volume
/// that record binds, which is the premise.
#[test]
fn a_read_that_returns_another_volumes_committed_record_fails_under_the_volume_its_cell_read() {
    let rule = "a judgment read a volume record that differs from its committed version at the read's store version";
    let config = Config::settle(1);
    let fleet = seeded(&config);
    let histories = fleet.volume_histories();
    let (version, own) = fleet.volume_read(0);
    let others = (1..fleet.cells.len()).map(|at| fleet.volume_read(at));
    let (_, other) = others
        .into_iter()
        .find(|(read, record)| *read == version && record.volume != own.volume)
        .expect("another volume's record at the same store version");
    let elsewhere = oracles::PairRead {
        shard: 1,
        volume: other.volume,
        version,
        record: other.clone(),
    };
    assert_eq!(
        oracles::pairs_committed(&histories, &elsewhere),
        Verdict::Pass,
        "premise: the other volume committed the record at this version"
    );

    assert_eq!(fleet.log_read(0, version, other.clone()), other);
    let reads = fleet.volume_reads.borrow();
    let logged = reads.last().expect("the logged read");
    let at = format!("shard 1 volume {} version {version}", own.volume.as_str());
    assert_eq!(
        oracles::pairs_committed(&histories, logged),
        Verdict::Fail(rule, at)
    );
    assert_eq!(logged.volume, own.volume, "the volume the cell read");
}

/// The `UncommittedPairs` plant alters a read only where a run takes one through `Fleet::volume_now`, and fails a run
/// only where its credit binds the read log. The host loss runs no reconciler, so its one read of a cell's volume
/// record is its report's, taken where the shard record names a standby. Planted at s3, whose record names H0, that
/// read loses its last pair, and the outcomes and the credit fail `UNCOMMITTED_PAIRS` naming s3's volume at its last
/// committed version. Planted at s0, whose record names no standby once H3 took the shard over, the run logs no read
/// of s0's record: the plant alters none, `Report::planted` reads false and the credit is `Unrun(HOSTILE)`. A restart
/// run planted at s0 logs its report's read of s0's record one pair short, and its credit, which binds no logged
/// read, is `Unrun(HOSTILE)`.
#[test]
fn the_uncommitted_pairs_plant_fails_only_a_run_whose_credit_binds_a_read_it_altered() {
    let rule = "a judgment read a volume record that differs from its committed version at the read's store version";
    let plant = Plant::UncommittedPairs;
    let standby = |report: &Report, at: usize| {
        let (_, history) = &report.evidence.histories[at];
        let last = history.last().expect("a committed shard record");
        last.standby.map(|host| host.get())
    };
    // The first logged read of cell `at` is its record's last committed version less the last pair, and the binding
    // fails it by name at that version: the verdict returned.
    let unbound = |report: &Report, at: usize| {
        let placement = report.shards[at].placement;
        let histories = &report.evidence.volume_histories;
        let (version, committed) = (oracles::versions_of(histories, placement.volume).last())
            .expect("a committed version of the cell's volume record");
        let shard = placement.shard.get();
        let read = (report.evidence.pair_reads.iter()).find(|read| read.shard == shard);
        let read = read.expect("a logged read of the cell");
        let kept = committed.pairs.len() - 1;
        assert_eq!(read.record.pairs[..], committed.pairs[..kept]);
        let at = format!(
            "shard {shard} volume {} version {version}",
            placement.volume.as_str()
        );
        let failed = Verdict::Fail(rule, at);
        assert_eq!(oracles::pairs_committed(histories, read), failed);
        failed
    };

    let bound = run(&Config::host_loss(1).hostile(plant, 3)).unwrap();
    assert_eq!(standby(&bound, 3), Some(1001), "s3's record names H0");
    assert!(bound.planted);
    let failed = unbound(&bound, 3);
    assert_eq!(hosts::expected(&bound), failed);
    assert_eq!(bound.credit(), failed);

    let unread = run(&Config::host_loss(1).hostile(plant, 0)).unwrap();
    assert_eq!(standby(&unread, 0), None, "s0's record names no standby");
    let named = (0..unread.shards.len()).filter(|&at| standby(&unread, at).is_some());
    let named: Vec<u32> = named
        .map(|at| unread.shards[at].placement.shard.get())
        .collect();
    let read: Vec<u32> = (unread.evidence.pair_reads.iter())
        .map(|read| read.shard)
        .collect();
    assert_eq!(
        read, named,
        "one read of each cell whose record names a standby"
    );
    assert!(!unread.planted);
    assert_eq!(unread.credit(), Verdict::Unrun(HOSTILE));

    let restarted = run(&Config::six(1).hostile(plant, 0)).unwrap();
    assert!(restarted.planted);
    unbound(&restarted, 0);
    assert_eq!(restarted.credit(), Verdict::Unrun(HOSTILE));
}

/// A reconciler run binds every volume-record read it took through `Fleet::volume_now`, by a step of the driver or by
/// the report, to a committed version: the no-fault settle run logs reads of every cell's volume record and passes.
/// Control: under `UncommittedPairs` (code 97) the first read of s0's volume record returns the record without its
/// last pair to its caller, on this run a wait step of the driver (`Fleet::unnamed_waits`) and no read of the report,
/// and logs that record, the committed version at the read's store version less its last pair, and the host
/// scenario's outcomes fail `UNCOMMITTED_PAIRS` at s0's shard, its volume and that store version, as does the credit.
#[test]
fn a_volume_record_read_that_no_committed_version_holds_fails_the_scenario_by_name() {
    let rule = "a judgment read a volume record that differs from its committed version at the read's store version";
    let settled = passing(&Config::settle(1));
    let evidence = &settled.evidence;
    let read: BTreeSet<u32> = evidence.pair_reads.iter().map(|read| read.shard).collect();
    let shards: BTreeSet<u32> = settled
        .shards
        .iter()
        .map(|s| s.placement.shard.get())
        .collect();
    assert_eq!(read, shards, "a read of each cell's volume record");
    for read in &evidence.pair_reads {
        let bound = oracles::pairs_committed(&evidence.volume_histories, read);
        assert_eq!(bound, Verdict::Pass, "{read:?}");
    }
    let planted = run(&Config::settle(1).hostile(Plant::UncommittedPairs, 0)).unwrap();
    assert!(planted.planted);
    let volume = settled.shards[0].placement.volume;
    let altered = (planted.evidence.pair_reads.iter())
        .find(|read| read.shard == 1)
        .expect("s0's first read");
    let versions = oracles::versions_of(&planted.evidence.volume_histories, volume);
    let committed = versions
        .iter()
        .find(|(version, _)| *version == altered.version);
    let mut short = committed.expect("the read's committed version").1.clone();
    short.pairs.pop().expect("the pair the plant removed");
    assert_eq!(altered.record, short, "the last pair alone is gone");
    let at = format!(
        "shard 1 volume {} version {}",
        volume.as_str(),
        altered.version
    );
    let failed = Verdict::Fail(rule, at);
    assert_eq!(hosts::expected(&planted), failed);
    assert_eq!(planted.credit(), failed);
}

/// The volume-record cap is judged over every committed version of every volume record: the attach-closed run
/// passes it, and its evidence altered to hold, for a volume no shard names, three versions of which the middle one
/// alone has a fourth live attach fails `OVER_ATTACHED` naming that volume and that version's store version, which
/// is not its position in the history, while every shard's own peak stays at three. A run reads each shard's peak
/// from the same histories, so its report of a fourth live attach on a shard's volume holds that version beside the
/// shard's peak of four: the evidence altered to hold both, a version after the volume's last and the peak, fails
/// naming the volume and that version.
#[test]
fn a_fourth_live_attach_on_any_committed_volume_version_fails_the_attach_cap() {
    use crate::failover::records::{AttachmentEvent, EventKind, MAX_ATTACHED};
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let mut crowded = closed.clone();
    let most = (closed.evidence.volume_histories.iter())
        .flat_map(|(_, versions)| versions.iter())
        .max_by_key(|(_, record)| record.live_hosts().count())
        .expect("a committed volume version");
    let (_, mut record) = most.clone();
    assert_eq!(record.live_hosts().count(), MAX_ATTACHED);
    let spare = crate::failover::records::VolumeId::new("vol-0f000000000000bbb").unwrap();
    record.volume = spare;
    let under = record.clone();
    let template = *(record.events.iter())
        .find(|event| event.kind == EventKind::Attach)
        .unwrap();
    record.events.push(AttachmentEvent {
        seq: record.next,
        host: Host::new(9_999).unwrap(),
        ..template
    });
    record.next += 1;
    assert_eq!(record.live_hosts().count(), MAX_ATTACHED + 1);
    let versions = vec![(1, under.clone()), (5, record), (6, under)];
    crowded.evidence.volume_histories.push((spare, versions));
    assert!(
        crowded
            .evidence
            .attached
            .iter()
            .all(|(_, peak)| *peak <= MAX_ATTACHED)
    );
    let at = format!("volume {} version 5 holds 4", spare.as_str());
    assert_eq!(
        hosts::expected(&crowded),
        Verdict::Fail(hosts::OVER_ATTACHED, at)
    );
    let mut reported = closed.clone();
    let (_, mut fourth) = most.clone();
    let volume = fourth.volume;
    fourth.events.push(AttachmentEvent {
        seq: fourth.next,
        host: Host::new(9_999).unwrap(),
        ..template
    });
    fourth.next += 1;
    let histories = &mut reported.evidence.volume_histories;
    let history = histories.iter_mut().find(|(of, _)| *of == volume);
    let versions = &mut history.expect("the volume's history").1;
    let next = versions.last().expect("a committed version").0 + 1;
    versions.push((next, fourth));
    let cell = (closed.shards.iter()).position(|cell| cell.placement.volume == volume);
    let cell = cell.expect("the shard on the volume");
    let peak = oracles::most_attached(&reported.evidence.volume_histories, volume);
    reported.evidence.attached[cell].1 = peak;
    assert_eq!(
        reported.evidence.attached[cell],
        (closed.shards[cell].placement.shard, MAX_ATTACHED + 1)
    );
    let at = format!("volume {} version {next} holds 4", volume.as_str());
    assert_eq!(
        hosts::expected(&reported),
        Verdict::Fail(hosts::OVER_ATTACHED, at)
    );
}

/// The attach-closed witness binds the committed end to a host an `End` step of the loop named for the shard: s2's
/// whole history with the reclaimed entry and its pair given in every version to a host no step of the loop names
/// reads the witness `Unrun`. The commit side holds for that host, the seeded third attach: the history ends its
/// attach in place, drops its pair and marks its entry `Gone`. The log holds the shard's `End`, `Detach` and
/// `ReleaseAttach` steps under the host the run reclaimed, which ends no attach in the altered history.
#[test]
fn the_attach_closed_witness_needs_the_committed_end_of_a_host_the_loop_ended() {
    use super::reconcile::Reclaim;
    use crate::failover::records::EventKind;
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
    let at = (closed.evidence.volume_histories.iter()).position(|(of, _)| *of == volume);
    let at = at.expect("s2's volume history");
    let (_, records) = &closed.evidence.histories[hosts::ATTACH_CELL];
    let mut foreign = closed.clone();
    let versions = &mut foreign.evidence.volume_histories[at].1;
    let ended = |record: &VolumeRecord| {
        let mut events = record.events.iter();
        events.position(|event| event.kind == EventKind::Ended)
    };
    let ending = (versions.iter()).position(|(_, record)| ended(record).is_some());
    let ending = ending.expect("the version that ends the attach");
    let reclaimed = ended(&versions[ending].1).expect("the ended entry");
    let (host, seq) = {
        let event = &versions[ending].1.events[reclaimed];
        (event.host, event.seq)
    };
    assert_eq!(versions[ending - 1].1.live(host), Some(seq));
    let stranger = Host::new(9_999).unwrap();
    for (_, record) in versions.iter_mut() {
        let own = record.events.iter_mut().filter(|event| event.host == host);
        own.for_each(|event| event.host = stranger);
        let own = record.pairs.iter_mut().filter(|pair| pair.host == host);
        own.for_each(|pair| pair.host = stranger);
    }
    assert_eq!(oracles::third_attach(versions, &records[0]), Some(stranger));
    assert!(oracles::attach_ended(versions, stranger));
    assert!(oracles::ended_pair_dropped(versions, stranger));
    assert!(oracles::ended_entry_gone(versions, stranger));
    assert!(!oracles::attach_ended(versions, host));
    let shard = hosts::ATTACH_CELL as u32 + 1;
    let logged = &foreign.recon.reclaims;
    let own: Vec<Reclaim> = (logged.iter())
        .filter(|&&(of, _, by)| (of, by) == (shard, host.get()))
        .map(|&(_, phase, _)| phase)
        .collect();
    assert_eq!(own, [Reclaim::End, Reclaim::Detach, Reclaim::Release]);
    let unnamed = logged.iter().all(|&(_, _, by)| by != stranger.get());
    assert!(unnamed, "no step of the loop names the stranger");
    // The reads of the versions the edit changed would fail their binding first; the edit judges the witness alone.
    foreign.evidence.pair_reads.clear();
    let unrun = Verdict::Unrun("witness attach-reclaimed missing");
    assert_eq!(hosts::expected(&foreign), unrun);
}

/// The attach-closed witness binds the committed history to the seeded third attach's own entry: s2's volume history
/// with that entry kept live in every version, and its end, the drop of its pair and its release moved to a later
/// entry of the same host, reads the witness `Unrun`, though the loop's phase log and each history predicate of the
/// host alone still hold.
#[test]
fn control_a_later_attach_of_the_third_host_fails_the_attach_closed_witness() {
    use crate::failover::records::EventKind;
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
    let at = (closed.evidence.volume_histories.iter()).position(|(of, _)| *of == volume);
    let at = at.expect("s2's volume history");
    let (_, records) = &closed.evidence.histories[hosts::ATTACH_CELL];
    let mut later = closed.clone();
    let versions = &mut later.evidence.volume_histories[at].1;
    let third = oracles::third_attach(versions, &records[0]).expect("the seeded third attach");
    let seeded = versions[0].1.live(third).expect("its live entry");
    let moved = versions
        .iter()
        .map(|(_, record)| record.next)
        .max()
        .unwrap();
    for (version, record) in versions.iter_mut().skip(1) {
        *version += 1;
        let own = (record.events.iter()).position(|event| event.seq == seeded);
        let own = own.expect("the seeded entry in every version");
        let mut entry = record.events[own];
        entry.seq = moved;
        record.events[own].kind = EventKind::Attach;
        record.events.push(entry);
        record.next = moved + 1;
        let pinned = record.pairs.iter_mut();
        (pinned.filter(|pair| pair.host == third && pair.attach == seeded))
            .for_each(|pair| pair.attach = moved);
    }
    // The later entry attaches in a version of its own, after the seeded one, with its pair recorded as the seeded
    // entry's was.
    let (version, mut attached) = versions[0].clone();
    let mut entry = *attached.event(seeded).expect("the seeded entry");
    entry.seq = moved;
    attached.events.push(entry);
    attached.next = moved + 1;
    let pair = *(attached.pairs.iter())
        .find(|pair| pair.host == third && pair.attach == seeded)
        .expect("the seeded entry's pair");
    attached.pairs.push(crate::failover::records::RecordedPair {
        attach: moved,
        ..pair
    });
    versions.insert(1, (version + 1, attached));
    assert!(oracles::attach_ended(versions, third));
    assert!(oracles::ended_pair_dropped(versions, third));
    assert!(oracles::ended_entry_gone(versions, third));
    let kept = (versions.iter()).all(|(_, record)| {
        (record.event(seeded)).is_some_and(|event| event.kind == EventKind::Attach)
    });
    assert!(kept, "the seeded entry stays live");
    // The reads of the versions the edit changed would fail their binding first; the edit judges the witness alone.
    later.evidence.pair_reads.clear();
    let unrun = Verdict::Unrun("witness attach-reclaimed missing");
    assert_eq!(hosts::expected(&later), unrun);
}

/// The attach-closed witness binds the committed end to H1, the host the loop's `End` step names: the report keeps
/// H1's `End` log, its history cut before the version that ends H1's attach, with the last kept version followed by
/// one in which the owner H0's live entry turns `Ended` at its own sequence number in place while H1 stays live. That
/// version ends an attach in place, H0's, so the witness reads `Unrun` by its commit side alone.
///
/// The end the witness binds to H1 is one in place. A second history keeps every version of the run and holds,
/// ahead of the one that ends H1's attach, a version in which H1's live entry reads `Detach` and H0's turns `Ended`
/// in place. H1's entry then reads `Ended` only after it left the live state, so no version ends H1's attach in
/// place, while the drop of H1's pair, the `Gone` mark of its entry and the loop's `End`, `Detach` and
/// `ReleaseAttach` of H1 stand as the run left them. Of what the witness needs, only H1's in-place end is missing,
/// and it reads `Unrun`.
#[test]
fn control_another_hosts_in_place_end_under_h1s_end_log_fails_the_attach_closed_witness() {
    use super::reconcile::Reclaim;
    use crate::failover::records::{EventKind, Host, VolumeRecord};
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
    let at = (closed.evidence.volume_histories.iter()).position(|(of, _)| *of == volume);
    let at = at.expect("s2's volume history");
    let (h0, h1) = (Host::new(1001).unwrap(), Host::new(1002).unwrap());
    let shard = hosts::ATTACH_CELL as u32 + 1;
    let ends_h1 = |entry: &(u32, super::reconcile::Reclaim, u64)| {
        *entry == (shard, super::reconcile::Reclaim::End, h1.get())
    };
    assert!(
        closed.recon.reclaims.iter().any(ends_h1),
        "the loop's End of H1"
    );
    let mut swapped = closed.clone();
    let versions = &mut swapped.evidence.volume_histories[at].1;
    let ending_of = |versions: &[(u64, VolumeRecord)]| {
        (1..=versions.len()).find(|&len| oracles::attach_ended(&versions[..len], h1))
    };
    let h1_ends = ending_of(versions).expect("the version that ends H1's attach");
    versions.truncate(h1_ends - 1);
    let (version, mut last) = versions.last().expect("a version before H1's end").clone();
    let seq = last.live(h0).expect("H0's live attach");
    assert!(last.live(h1).is_some(), "H1 is live before its end");
    let own = (last.events.iter_mut()).filter(|event| event.seq == seq && event.host == h0);
    own.for_each(|event| event.kind = EventKind::Ended);
    assert_eq!(last.live(h0), None);
    versions.push((version + 1, last));
    assert!(oracles::attach_ended(versions, h0));
    assert!(!oracles::attach_ended(versions, h1));
    assert!(
        swapped.recon.reclaims.iter().any(ends_h1),
        "H1's End log stays"
    );
    // The reads of the versions the edit changed would fail their binding first; the edit judges the witness alone.
    swapped.evidence.pair_reads.clear();
    let unrun = Verdict::Unrun("witness attach-reclaimed missing");
    assert_eq!(hosts::expected(&swapped), unrun);
    let mut detoured = closed.clone();
    let versions = &mut detoured.evidence.volume_histories[at].1;
    let (version, mut between) = versions[h1_ends - 2].clone();
    let own = between.live(h1).expect("H1's live attach");
    let other = between.live(h0).expect("H0's live attach");
    for event in &mut between.events {
        if (event.host, event.seq) == (h1, own) {
            event.kind = EventKind::Detach;
        } else if (event.host, event.seq) == (h0, other) {
            event.kind = EventKind::Ended;
        }
    }
    // Every version from H1's end on stands one store version later, behind the added one.
    for (later, _) in &mut versions[h1_ends - 1..] {
        *later += 1;
    }
    versions.insert(h1_ends - 1, (version + 1, between));
    let (_, records) = &closed.evidence.histories[hosts::ATTACH_CELL];
    assert_eq!(oracles::third_attach(versions, &records[0]), Some(h1));
    assert!(oracles::attach_ended(versions, h0));
    assert!(!oracles::attach_ended(versions, h1));
    assert!(oracles::ended_pair_dropped(versions, h1));
    assert!(oracles::ended_entry_gone(versions, h1));
    let phases: Vec<Reclaim> = (detoured.recon.reclaims.iter())
        .filter(|&&(of, _, by)| (of, by) == (shard, h1.get()))
        .map(|&(_, phase, _)| phase)
        .collect();
    assert_eq!(phases, [Reclaim::End, Reclaim::Detach, Reclaim::Release]);
    // The reads of the versions the edit renumbered would fail their binding first; the edit judges the witness
    // alone.
    detoured.evidence.pair_reads.clear();
    assert_eq!(hosts::expected(&detoured), unrun);
}

/// The attach-closed witness reads `Unrun` when `oracles::attach_ended` alone reads false for the third attach's
/// host, H1: in s2's whole history H1's entry reads `Detach` in the one version that ended its attach, and every
/// other version stands as the run committed it. That history drops H1's pair, marks H1's entry `Gone` and ends the
/// owner's and the standby's attaches in place, and the loop's log holds its `End`, `Detach` and `ReleaseAttach` of
/// H1.
///
/// No store write commits the altered history, so the control judges the witness on altered evidence and on no
/// run's history. `VolumeRecord::succeeds` lets a retained entry keep its kind, move from `Attach` to `Ended` or
/// move from an unpinned `Ended` to `Gone`: it refuses the altered version behind its prior and the next version
/// behind the altered one. Over versions that each succeed their prior, H1's seeded entry, a live attach in the
/// first version, reads `Ended` only behind a version in which it reads `Attach`, so a history that drops that
/// entry's pair ends it in place, and no committed history isolates `oracles::attach_ended`.
#[test]
fn control_the_whole_history_without_h1s_in_place_end_fails_the_attach_closed_witness() {
    use super::reconcile::Reclaim;
    use crate::failover::records::{EventKind, Host, Record, SuccessorRule, VolumeRecord};
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
    let at = (closed.evidence.volume_histories.iter()).position(|(of, _)| *of == volume);
    let at = at.expect("s2's volume history");
    let (_, records) = &closed.evidence.histories[hosts::ATTACH_CELL];
    let h1 = Host::new(1002).unwrap();
    let mut unended = closed.clone();
    let versions = &mut unended.evidence.volume_histories[at].1;
    assert_eq!(oracles::third_attach(versions, &records[0]), Some(h1));
    // The store's successor rule over a history: each version's verdict behind its prior.
    let follows = |versions: &[(u64, VolumeRecord)]| -> Vec<Result<(), SuccessorRule>> {
        let pairs = versions.windows(2);
        pairs.map(|pair| pair[1].1.succeeds(&pair[0].1)).collect()
    };
    let committed = follows(versions);
    assert!(committed.iter().all(Result::is_ok), "{committed:?}");
    let ending = (1..=versions.len()).find(|&len| oracles::attach_ended(&versions[..len], h1));
    let ending = ending.expect("the version that ends H1's attach") - 1;
    let entry = (versions[ending].1.events.iter_mut()).find(|event| event.host == h1);
    let entry = entry.expect("H1's entry in the version that ends its attach");
    assert_eq!(entry.kind, EventKind::Ended);
    entry.kind = EventKind::Detach;
    // The rule refuses the altered version behind its prior and the next version behind the altered one.
    let mut refused = committed;
    refused[ending - 1] = Err(SuccessorRule::Events);
    refused[ending] = Err(SuccessorRule::Events);
    assert_eq!(follows(versions), refused);
    assert!(!oracles::attach_ended(versions, h1));
    assert!(oracles::ended_pair_dropped(versions, h1));
    assert!(oracles::ended_entry_gone(versions, h1));
    let others: Vec<Host> = (versions[0].1.live_hosts())
        .filter(|&host| host != h1)
        .collect();
    assert_eq!(others.len(), 2, "the owner's and the standby's attaches");
    for host in others {
        assert!(oracles::attach_ended(versions, host), "{host:?}");
    }
    let shard = hosts::ATTACH_CELL as u32 + 1;
    let own: Vec<Reclaim> = (unended.recon.reclaims.iter())
        .filter(|&&(of, _, by)| (of, by) == (shard, h1.get()))
        .map(|&(_, phase, _)| phase)
        .collect();
    assert_eq!(own, [Reclaim::End, Reclaim::Detach, Reclaim::Release]);
    // The reads of the version the edit changed would fail their binding first; the edit judges the witness alone.
    unended.evidence.pair_reads.clear();
    assert_eq!(
        hosts::expected(&unended),
        Verdict::Unrun("witness attach-reclaimed missing")
    );
}

/// The attach-closed witness reads the committed history of s2's volume and the loop's log, both bound to the host
/// of the third attach, H1: the run's history ends H1's live attach in place and the loop logs its `End` of H1. The
/// same versions with that entry detached, force-detached or gone instead, with it removed, or with H1's ended entry
/// at another sequence number end none; an owner or standby attach the loss ends later is no third attach; the
/// report altered to that history up to the version before the one that ends it reads the witness `Unrun`, though
/// the loop's log still holds its `End` step; and the report whose loop logs s2's `End` steps under the owner H0,
/// whose own reclaim the history and the log hold whole, reads it `Unrun` too.
#[test]
fn the_attach_closed_witness_needs_a_committed_version_that_ends_the_third_attach() {
    use super::reconcile::Reclaim;
    use crate::failover::records::{EventKind, Host, VolumeRecord};
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
    let at = (closed.evidence.volume_histories.iter()).position(|(of, _)| *of == volume);
    let at = at.expect("s2's volume history");
    let history = &closed.evidence.volume_histories[at].1;
    let (_, records) = &closed.evidence.histories[hosts::ATTACH_CELL];
    let h1 = Host::new(1002).expect("a host");
    assert_eq!(oracles::third_attach(history, &records[0]), Some(h1));
    let ending_of = |versions: &[(u64, VolumeRecord)], host| {
        (1..=versions.len()).find(|&len| oracles::attach_ended(&versions[..len], host))
    };
    let h1_ends = ending_of(history, h1).expect("the version that ends H1's attach");
    let others: Vec<Host> = (history[0].1.live_hosts())
        .filter(|&host| host != h1)
        .collect();
    assert_eq!(others.len(), 2, "the owner's and the standby's attaches");
    for host in others {
        let other = ending_of(&history[..h1_ends], host);
        assert_eq!(other, None, "{host:?} ends no attach up to H1's end");
    }
    let mut unended = closed.clone();
    let versions = &mut unended.evidence.volume_histories[at].1;
    let ending = h1_ends - 1;
    // The ending version with H1's entry detached, force-detached or gone in place of ended ends no attach of H1.
    for kind in [EventKind::Detach, EventKind::Force, EventKind::Gone] {
        let mut other = versions[..=ending].to_vec();
        let ended = (other[ending].1.events.iter_mut())
            .filter(|event| event.kind == EventKind::Ended && event.host == h1);
        ended.for_each(|event| event.kind = kind);
        assert!(!oracles::attach_ended(&other, h1), "{kind:?}");
    }
    let ended = |event: &crate::failover::records::AttachmentEvent| {
        event.kind == EventKind::Ended && event.host == h1
    };
    // The ending version with H1's entry removed ends no attach of H1.
    let mut removed = versions[..=ending].to_vec();
    removed[ending].1.events.retain(|event| !ended(event));
    assert!(!oracles::attach_ended(&removed, h1), "a removed entry");
    // The ending version with H1's ended entry and its pair at the record's next sequence number, the live entry's
    // number retired, ends no attach of H1.
    let mut renumbered = versions[..=ending].to_vec();
    let last = &mut renumbered[ending].1;
    let own = last.events.iter().position(ended);
    let mut entry = last.events.remove(own.expect("H1's ended entry"));
    let pinned = last.pairs.iter_mut();
    (pinned.filter(|pair| pair.host == h1 && pair.attach == entry.seq))
        .for_each(|pair| pair.attach = last.next);
    entry.seq = last.next;
    last.events.push(entry);
    last.next += 1;
    assert!(
        !oracles::attach_ended(&renumbered, h1),
        "another sequence number"
    );
    versions.truncate(ending);
    assert!(!oracles::attach_ended(versions, h1));
    // The reads of the versions the edit removed would fail their binding first; the edit judges the witness alone.
    unended.evidence.pair_reads.clear();
    let unrun = Verdict::Unrun("witness attach-reclaimed missing");
    assert_eq!(hosts::expected(&unended), unrun);
    // With every `End` step of s2 logged under the owner H0, the steps under H1 are its `Detach` and its
    // `ReleaseAttach` alone. The history and the log hold H0's whole reclaim: its attach ended in place, its pair
    // dropped, its entry `Gone`, and its `Detach` and `ReleaseAttach` after the `End` steps. The third attach's host
    // stays H1, so the witness reads `Unrun`.
    let h0 = records[0].owner;
    assert!(oracles::attach_ended(history, h0));
    assert!(oracles::ended_pair_dropped(history, h0));
    assert!(oracles::ended_entry_gone(history, h0));
    let mut misnamed = closed.clone();
    for entry in &mut misnamed.recon.reclaims {
        if (entry.0, entry.1) == (3, Reclaim::End) {
            entry.2 = h0.get();
        }
    }
    let steps = |host: Host| -> Vec<Reclaim> {
        (misnamed.recon.reclaims.iter())
            .filter(|&&(shard, _, by)| (shard, by) == (3, host.get()))
            .map(|&(_, phase, _)| phase)
            .collect()
    };
    let (end, detach, release) = (Reclaim::End, Reclaim::Detach, Reclaim::Release);
    assert_eq!(steps(h0), [end, end, end, detach, release]);
    assert_eq!(steps(h1), [detach, release]);
    assert_eq!(hosts::expected(&misnamed), unrun);
}

/// The attach-closed witness needs the whole reclaim of the third attach's host H1 after the loop's `End`: the run
/// commits a version that drops H1's ended pair and a later one that marks H1's entry `Gone`, and the loop logs its
/// `Detach` and its `ReleaseAttach` of H1 after the `End`. The report altered to keep H1's pair in every version from
/// the drop on, to hold H1's pair in no version, to end the history before the `Gone` mark, to log no `Detach` or no
/// `ReleaseAttach` of H1, or to log the release ahead of the detach, reads the witness `Unrun`. A version that marks
/// a pinned ended entry `Gone` drops no pair by the drop rule and releases no entry by the release rule.
#[test]
fn the_attach_closed_witness_needs_the_drop_the_detach_the_release_and_gone_of_the_third_attach() {
    use super::reconcile::Reclaim;
    use crate::failover::records::{EventKind, Host};
    let closed = passing(&Config::attach_closed(1));
    assert_eq!(hosts::expected(&closed), Verdict::Pass);
    let volume = closed.shards[hosts::ATTACH_CELL].placement.volume;
    let at = (closed.evidence.volume_histories.iter()).position(|(of, _)| *of == volume);
    let at = at.expect("s2's volume history");
    let history = &closed.evidence.volume_histories[at].1;
    let h1 = Host::new(1002).expect("a host");
    assert!(oracles::ended_pair_dropped(history, h1));
    assert!(oracles::ended_entry_gone(history, h1));
    let phases: Vec<Reclaim> = (closed.recon.reclaims.iter())
        .filter(|&&(shard, _, host)| (shard, host) == (3, h1.get()))
        .map(|&(_, phase, _)| phase)
        .collect();
    assert_eq!(phases, [Reclaim::End, Reclaim::Detach, Reclaim::Release]);
    let unrun = Verdict::Unrun("witness attach-reclaimed missing");
    // A `Detach` that advances over a listing the instance already left sends no detach request and logs no detach,
    // though the double's log holds the earlier request that emptied the listing.
    let unlisted = super::repair_tests::planted(Config::attach_closed(1), Plant::DetachUnlisted, 0);
    let h1_detached = (unlisted.recon.reclaims.iter())
        .any(|&(shard, phase, host)| (shard, phase, host) == (3, Reclaim::Detach, h1.get()));
    assert!(!h1_detached, "{:?}", unlisted.recon.reclaims);
    assert_eq!(hosts::expected(&unlisted), unrun);
    let altered = |edit: &dyn Fn(&mut Report)| {
        let mut report = closed.clone();
        edit(&mut report);
        // The reads of the versions an edit changed would fail their binding first; the edit judges the witness.
        report.evidence.pair_reads.clear();
        hosts::expected(&report)
    };
    let dropping = |versions: &[(u64, VolumeRecord)]| {
        (1..=versions.len()).find(|&len| oracles::ended_pair_dropped(&versions[..len], h1))
    };
    let dropped = dropping(history).expect("the version that drops H1's pair") - 1;
    let pair = (history[dropped - 1].1.pairs.iter()).find(|recorded| recorded.host == h1);
    let pair = *pair.expect("H1's pinned pair");
    let kept = |report: &mut Report| {
        let versions = &mut report.evidence.volume_histories[at].1;
        for (_, record) in &mut versions[dropped..] {
            record.pairs.push(pair);
        }
        assert!(!oracles::ended_pair_dropped(versions, h1));
    };
    assert_eq!(altered(&kept), unrun);
    // With H1's pair in no version, the entry was never pinned: the release rule holds and only the drop is missing.
    let unpinned = |report: &mut Report| {
        let versions = &mut report.evidence.volume_histories[at].1;
        for (_, record) in versions.iter_mut() {
            record.pairs.retain(|recorded| recorded.host != h1);
        }
        assert!(oracles::ended_entry_gone(versions, h1));
        assert!(!oracles::ended_pair_dropped(versions, h1));
    };
    assert_eq!(altered(&unpinned), unrun);
    let ungone = |report: &mut Report| {
        let versions = &mut report.evidence.volume_histories[at].1;
        let gone =
            (1..=versions.len()).find(|&len| oracles::ended_entry_gone(&versions[..len], h1));
        versions.truncate(gone.expect("the version that marks H1 gone") - 1);
        assert!(oracles::ended_pair_dropped(versions, h1));
    };
    assert_eq!(altered(&ungone), unrun);
    for missing in [Reclaim::Detach, Reclaim::Release] {
        let unlogged = |report: &mut Report| {
            let logged = &mut report.recon.reclaims;
            logged.retain(|&entry| entry != (3, missing, h1.get()));
        };
        assert_eq!(altered(&unlogged), unrun, "{missing:?}");
    }
    let reordered = |report: &mut Report| {
        for entry in &mut report.recon.reclaims {
            if (entry.0, entry.2) == (3, h1.get()) {
                entry.1 = match entry.1 {
                    Reclaim::Detach => Reclaim::Release,
                    Reclaim::Release => Reclaim::Detach,
                    phase => phase,
                };
            }
        }
    };
    assert_eq!(altered(&reordered), unrun);
    let mut direct = history[..dropped].to_vec();
    let mut marked = direct[dropped - 1].clone();
    let entry = (marked.1.events.iter_mut())
        .find(|event| event.host == h1 && event.kind == EventKind::Ended);
    entry.expect("H1's ended entry").kind = EventKind::Gone;
    direct.push(marked);
    assert!(!oracles::ended_pair_dropped(&direct, h1));
    assert!(!oracles::ended_entry_gone(&direct, h1));
}

/// Control: a second writer that ends H1's entry on s2's volume once a survey plans the loop's `End` of it
/// (`Plant::EndedElsewhere`) leaves that step advancing with no write of its own. The committed history ends H1's
/// attach, the reclaim log holds no `End` of H1 from s2, and the attach-closed witness reads missing.
#[test]
fn control_an_end_another_writer_committed_logs_no_end_of_the_loop() {
    use super::reconcile::Reclaim;
    let h1 = crate::failover::records::Host::new(1002).expect("a host");
    let report = super::repair_tests::planted(Config::attach_closed(1), Plant::EndedElsewhere, 0);
    let volume = report.shards[hosts::ATTACH_CELL].placement.volume;
    let versions = oracles::versions_of(&report.evidence.volume_histories, volume);
    assert!(
        oracles::attach_ended(versions, h1),
        "the plant ended H1's attach"
    );
    let logged = (report.recon.reclaims.iter()).any(|&entry| entry == (3, Reclaim::End, h1.get()));
    assert!(!logged, "{:?}", report.recon.reclaims);
    let missing = Verdict::Unrun("witness attach-reclaimed missing");
    assert_eq!(hosts::expected(&report), missing);
}

/// The reclaim log reads an `End` on the volume its survey read active. Loop 0's `End` of H1 commits on s2's
/// surveyed volume, and at that step's closing shard read a second writer moves the shard record to another active
/// volume, which a `Replace` step's flip does after the reclaim steps of its plan. The log holds the `End` with the
/// move and without it.
#[test]
fn an_end_on_the_surveyed_volume_is_logged_after_the_shard_s_active_volume_moved() {
    use super::reconcile::Reclaim;
    use crate::failover::records::{EventKind, ShardRecord, VolumeId};
    use crate::failover::zone_loop::plan::Step;
    use crate::storage::store::{Key, Outcome, Store, Write};
    let ended = |moved: bool| {
        let config = Config::attach_closed(1);
        let mut fleet = after_a_loss(&config);
        let h1 = fleet.topology.members[1].host;
        let placement = fleet.cells[hosts::ATTACH_CELL].placement;
        let shard = placement.shard;
        let mut survey = fleet.survey_turn(0);
        survey.edit().plan.steps.push(Step::End {
            shard,
            host: h1,
            fenced: false,
        });
        let other = VolumeId::new("vol-0f00000000000000f").expect("a volume ID");
        let mut store = fleet.store.clone();
        let flip = move || {
            let key = Key::Shard(shard);
            let item = store.0.borrow().current(&key).cloned();
            let item = item.expect("a stored shard record");
            let record = ShardRecord::decode(&item.value).expect("a shard record");
            let flipped = ShardRecord {
                active: other,
                ..record
            };
            let write = Write::Exact {
                expect: item.version,
                value: flipped.encode(),
            };
            let outcome = Store::write(&mut store, &key, &write);
            assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
        };
        if moved {
            let mut effects = fleet.reconcilers[0].effects.borrow_mut();
            effects.before = Some((Key::Shard(shard), Box::new(flip)));
        }
        fleet.actuate_turn(0, survey);
        let active = fleet.record_now(hosts::ATTACH_CELL).active;
        assert_eq!(active == other, moved, "the shard's active volume");
        let entry = fleet.volume_now(hosts::ATTACH_CELL);
        let entry = entry.latest(h1).map(|(_, event)| event.kind);
        assert_eq!(entry, Some(EventKind::Ended), "the loop ended H1's entry");
        (fleet.recon.reclaims.clone(), (shard.get(), h1.get()))
    };
    for moved in [false, true] {
        let (reclaims, (shard, h1)) = ended(moved);
        assert_eq!(reclaims, [(shard, Reclaim::End, h1)], "moved: {moved}");
    }
}

/// The reclaim log takes an `End` from the loop's committed write, whatever the step's verdict. Loop 0's `End` of H1
/// writes s2's volume under a timeout: the step returns a refusal in place of `Advance` both times, the log holds the
/// `End` when the write committed with an unknown reply, and holds none when the write was lost.
#[test]
fn an_end_that_commits_with_an_unknown_reply_is_logged_and_a_lost_one_is_not() {
    use super::reconcile::{Aim, Reclaim, Refused};
    use crate::failover::records::EventKind;
    use crate::failover::zone_loop::plan::Step;
    use crate::storage::store::Key;
    use crate::storage::store::sim::Arm;
    let ended = |commit: bool| {
        let config = Config::attach_closed(1);
        let mut fleet = after_a_loss(&config);
        let h1 = fleet.topology.members[1].host;
        let placement = fleet.cells[hosts::ATTACH_CELL].placement;
        let end = Step::End {
            shard: placement.shard,
            host: h1,
            fenced: false,
        };
        let mut survey = fleet.survey_turn(0);
        survey.edit().plan.steps.push(end);
        let aim = Aim::Write(Key::Volume(placement.volume), 0);
        fleet.reconcilers[0].effects.borrow_mut().aim = Some((aim, Arm::Timeout { commit }));
        fleet.actuate_turn(0, survey);
        let entry = fleet.volume_now(hosts::ATTACH_CELL);
        let entry = entry.latest(h1).map(|(_, event)| event.kind);
        let kind = match commit {
            true => EventKind::Ended,
            false => EventKind::Attach,
        };
        assert_eq!(entry, Some(kind), "commit: {commit}");
        let refused = |(_, _, refused): &(u64, u32, Refused)| matches!(refused, Refused::Step(step, _) if *step == end);
        assert!(
            fleet.recon.refusals.iter().any(refused),
            "the step did not advance: {:?}",
            fleet.recon.refusals
        );
        (
            fleet.recon.reclaims.clone(),
            (placement.shard.get(), h1.get()),
        )
    };
    let (reclaims, (shard, h1)) = ended(true);
    assert_eq!(reclaims, [(shard, Reclaim::End, h1)]);
    let (reclaims, _) = ended(false);
    assert_eq!(reclaims, []);
}

/// A crash boundary over a store of its own, beside the record of s2's volume as the attach-closed fleet seeds it,
/// which holds H1's live entry.
struct Boundary {
    shared: crate::storage::store::sim::Shared,
    crashing: super::reconcile::Crashing,
    attached: crate::failover::records::VolumeRecord,
    h1: crate::failover::records::Host,
}

impl Boundary {
    fn new() -> Self {
        use super::reconcile::{Counted, Crashing};
        let config = Config::attach_closed(1);
        let fleet = seeded(&config);
        let shared = crate::storage::store::sim::Shared::new();
        let crashing = Crashing {
            store: Counted {
                inner: shared.clone(),
                counts: std::rc::Rc::default(),
            },
            effects: std::rc::Rc::default(),
        };
        Self {
            shared,
            crashing,
            attached: fleet.volume_now(hosts::ATTACH_CELL),
            h1: fleet.topology.members[1].host,
        }
    }

    fn key(&self) -> crate::storage::store::Key {
        crate::storage::store::Key::Volume(self.attached.volume)
    }

    /// The record with H1's entry of `kind`. It keeps H1's pair while the entry reads `Attach` and holds none from
    /// `Ended` on, as after the owner's drop, so each value decodes.
    fn moved(&self, kind: crate::failover::records::EventKind) -> Vec<u8> {
        use crate::failover::records::EventKind;
        let mut record = self.attached.clone();
        let entry = (record.events.iter_mut()).rfind(|event| event.host == self.h1);
        entry.expect("H1's entry").kind = kind;
        record
            .pairs
            .retain(|pair| pair.host != self.h1 || kind == EventKind::Attach);
        record.encode()
    }

    /// A write of [`Boundary::moved`] at the record's stored version.
    fn exact(&self, kind: crate::failover::records::EventKind) -> crate::storage::store::Write {
        let store = self.shared.0.borrow();
        crate::storage::store::Write::Exact {
            expect: store.current(&self.key()).expect("the record").version,
            value: self.moved(kind),
        }
    }

    /// The entries the boundary lists under `ended` and under `gone`.
    fn listed(
        &self,
    ) -> [Vec<(
        crate::failover::records::VolumeId,
        crate::failover::records::Host,
    )>; 2] {
        let effects = self.crashing.effects.borrow();
        [effects.ended.clone(), effects.gone.clone()]
    }
}

/// The crash boundary lists an attach entry under `ended` or `gone` once a write of its incarnation that moved the
/// entry there committed: an acknowledged write and one that committed with an unknown reply each list it, and a
/// lost write, a create and a write that keeps the entry's kind list none.
#[test]
fn the_crash_boundary_lists_an_entry_ended_or_gone_only_on_a_committed_write_that_moved_it() {
    use crate::failover::records::EventKind;
    use crate::storage::store::sim::{Arm, Armed};
    use crate::storage::store::{Outcome, Store, Write};
    let mut boundary = Boundary::new();
    let (key, entry) = (boundary.key(), (boundary.attached.volume, boundary.h1));
    let armed = |boundary: &mut Boundary, commit: bool| {
        let write = boundary.exact(EventKind::Ended);
        let held = Armed::arm_next(&mut boundary.crashing, Arm::Timeout { commit });
        let outcome = boundary.crashing.write(&key, &write);
        Armed::disarm(&mut boundary.crashing, held);
        outcome
    };
    let create = Write::Create(boundary.moved(EventKind::Attach));
    let created = boundary.crashing.write(&key, &create);
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    assert_eq!(boundary.listed(), [vec![], vec![]], "a create");
    assert_eq!(armed(&mut boundary, false), Outcome::Unknown);
    assert_eq!(boundary.listed(), [vec![], vec![]], "a lost write");
    assert_eq!(armed(&mut boundary, true), Outcome::Unknown);
    let ended = [vec![entry], vec![]];
    assert_eq!(boundary.listed(), ended, "an unknown-reply commit");
    let write = boundary.exact(EventKind::Ended);
    let same = boundary.crashing.write(&key, &write);
    assert!(matches!(same, Outcome::Committed(_)), "{same:?}");
    assert_eq!(boundary.listed(), ended, "an unchanged kind");
    let write = boundary.exact(EventKind::Gone);
    let gone = boundary.crashing.write(&key, &write);
    assert!(matches!(gone, Outcome::Committed(_)), "{gone:?}");
    let both = [vec![entry], vec![entry]];
    assert_eq!(boundary.listed(), both, "an acknowledged write");
}

/// The crash boundary credits its incarnation with its own commits alone. Another client's write that ends H1's
/// entry is held under a delay, and the store applies it at the incarnation's next request, its identical write of
/// the same version: that write is refused on its condition, and the boundary lists nothing, although the key gained
/// a commit of the written value. The incarnation's next write commits in a request that also applies another
/// client's held write of another key, and the boundary lists its entry.
#[test]
fn a_held_write_of_another_client_that_commits_at_the_incarnation_s_write_lists_nothing() {
    use crate::failover::records::EventKind;
    use crate::failover::standbys::{Census, Zone};
    use crate::storage::store::sim::{Arm, Armed};
    use crate::storage::store::{Key, Outcome, Refusal, Store, Write};
    let mut boundary = Boundary::new();
    let (key, entry) = (boundary.key(), (boundary.attached.volume, boundary.h1));
    let create = Write::Create(boundary.moved(EventKind::Attach));
    let created = boundary.crashing.write(&key, &create);
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let mut other = boundary.shared.clone();
    let mut delayed = |at: &Key, write: &Write| {
        let held = Armed::arm_next(&mut other, Arm::Delay);
        assert_eq!(other.write(at, write), Outcome::Unknown);
        Armed::disarm(&mut other, held);
    };
    let end = boundary.exact(EventKind::Ended);
    delayed(&key, &end);
    let commits = |boundary: &Boundary| boundary.shared.0.borrow().commit_count(&key);
    assert_eq!(commits(&boundary), 1, "the other client's write is held");
    let refused = boundary.crashing.write(&key, &end);
    assert_eq!(refused, Outcome::NotCommitted(Refusal::Condition));
    assert_eq!(commits(&boundary), 2, "the held write committed");
    assert_eq!(boundary.listed(), [vec![], vec![]], "another client's end");
    let census = Key::Standbys(Zone(1));
    delayed(&census, &Write::Create(Census::empty(Zone(1)).encode()));
    let write = boundary.exact(EventKind::Gone);
    let gone = boundary.crashing.write(&key, &write);
    assert!(matches!(gone, Outcome::Committed(_)), "{gone:?}");
    let held = boundary.shared.0.borrow().commit_count(&census);
    assert_eq!(held, 1, "the held census write committed");
    assert_eq!(boundary.listed(), [vec![], vec![entry]], "its own write");
}

/// The crash boundary reads what a write of its incarnation moved against the version that write replaced. Another
/// client's write that ends H1's entry is held under a delay, and the incarnation's identical write takes the
/// store's double-win arm: the store applies the held write and then commits the incarnation's write over it. That
/// commit replaces an `Ended` entry with an `Ended` entry, and the boundary lists nothing.
#[test]
fn a_write_the_store_forces_over_another_client_s_end_lists_nothing() {
    use crate::failover::records::EventKind;
    use crate::storage::store::sim::{Arm, Armed};
    use crate::storage::store::{Outcome, Store, Write};
    let mut boundary = Boundary::new();
    let key = boundary.key();
    let create = Write::Create(boundary.moved(EventKind::Attach));
    let created = boundary.crashing.write(&key, &create);
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let end = boundary.exact(EventKind::Ended);
    let mut other = boundary.shared.clone();
    let held = Armed::arm_next(&mut other, Arm::Delay);
    assert_eq!(other.write(&key, &end), Outcome::Unknown);
    Armed::disarm(&mut other, held);
    let armed = Armed::arm_next(&mut boundary.crashing, Arm::DoubleWin);
    let forced = boundary.crashing.write(&key, &end);
    Armed::disarm(&mut boundary.crashing, armed);
    assert!(matches!(forced, Outcome::Committed(_)), "{forced:?}");
    let commits = boundary.shared.0.borrow().commit_count(&key);
    assert_eq!(commits, 3, "the create, the held end and the forced end");
    assert_eq!(boundary.listed(), [vec![], vec![]]);
}

/// The rounds after the hosts' start past which the `Unlisted` control reads a stall: above the round at which the
/// unplanted attach-closed run ends on root 1, above the settle bound counted from the planted run's settle phase,
/// and below the host loop's horizon.
const UNLISTED_HORIZON: u64 = 900;

/// Control: with s2's serving duties built with no control plane (`Plant::Unlisted`), the owner's polls stay
/// unobserved. The takeover fence detaches H1 while preserving its recorded pair. Every shard settles while the
/// reclaim of H1 stays due, so the run does not end: past the settle bound it stalls at the host scenario's settle
/// under a horizon of [`UNLISTED_HORIZON`] rounds, inside which the unplanted run ends. The control reads the stalled
/// fleet: the plant fired, every shard settled inside the bound and the phase ran past it, a reclaim is due, a
/// committed version ends H1's attach and none drops its pair, and the loop logged its `End` and then its `Detach`
/// of H1.
#[test]
fn control_s2_s_duties_without_a_control_plane_leave_the_third_attach_unreclaimed() {
    use super::reconcile::{REPAIR_SETTLE_ROUNDS, Reclaim};
    let closed = passing(&Config::attach_closed(1));
    assert!(closed.rounds < UNLISTED_HORIZON, "{} rounds", closed.rounds);
    let config = Config::attach_closed(1).hostile(Plant::Unlisted, hosts::ATTACH_CELL as u32);
    let h1 = crate::failover::records::Host::new(1002).expect("a host");
    let mut stalled = None;
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.horizon = UNLISTED_HORIZON;
        let ran = fleet.run_hosts(live, slots);
        let volume = fleet.cells[hosts::ATTACH_CELL].placement.volume;
        let histories = fleet.volume_histories();
        let versions = oracles::versions_of(&histories, volume);
        let phases: Vec<Reclaim> = (fleet.recon.reclaims.iter())
            .filter(|&&(shard, _, host)| (shard, host) == (3, h1.get()))
            .map(|&(_, phase, _)| phase)
            .collect();
        stalled = Some((
            fleet.planted,
            fleet.recon.settle,
            fleet.round - fleet.host_start,
            fleet.unwinding(),
            oracles::attach_ended(versions, h1),
            oracles::ended_pair_dropped(versions, h1),
            phases,
        ));
        ran
    });
    match ran {
        Err(Stopped::Stalled(stall)) => {
            assert_eq!(stall.waited, "the host scenario's settle", "{stall:?}")
        }
        other => panic!("{:?}", other.map(|report| hosts::expected(&report))),
    }
    let (planted, phase, since, unwinding, ended, dropped, phases) = stalled.expect("the fleet");
    assert!(planted, "the plant fired");
    let phase = phase.expect("the settle phase");
    let first = phase.turns.expect("every shard settled");
    assert!(first <= REPAIR_SETTLE_ROUNDS, "{phase:?}");
    assert!(since - phase.started > REPAIR_SETTLE_ROUNDS, "{phase:?}");
    assert!(unwinding, "the reclaim of H1 is due");
    assert!(ended && !dropped, "H1's attach ended and its pair stayed");
    assert_eq!(phases, [Reclaim::End, Reclaim::Detach]);
}

/// A tenure's control plane lists what the fleet published last: a listed volume's attachments, `Unlisted` for a
/// volume no zone double lists and for a zone double whose listing fails, and `Unlisted` for every volume while its
/// holder member is inside an outage window, whatever another member's plane reads. Each call counts by volume, as
/// answered or failed. A later publication replaces the listings and keeps the counts: a volume the earlier one
/// listed and the later one omits reads `Unlisted`.
#[test]
fn a_tenure_s_plane_lists_the_published_attachments_and_fails_inside_its_holder_s_outage() {
    use crate::failover::attachments::{ControlPlane, Unlisted};
    use crate::failover::records::VolumeId;
    let (listed, failed, unknown, dropped) = (
        VolumeId::new("vol-0f000000000000aa1").unwrap(),
        VolumeId::new("vol-0f000000000000aa2").unwrap(),
        VolumeId::new("vol-0f000000000000aa3").unwrap(),
        VolumeId::new("vol-0f000000000000aa4").unwrap(),
    );
    let listings = plane::Listings::default();
    let attached = vec!["i-00000001".to_owned(), "i-00000002".to_owned()];
    let volumes = [
        (listed, Ok(attached.clone())),
        (failed, Err(Unlisted)),
        (dropped, Ok(attached.clone())),
    ];
    listings.publish(volumes.into_iter(), BTreeSet::from([1]));
    let (mut held, mut out, mut unscoped) = (
        listings.plane(Some(0)),
        listings.plane(Some(1)),
        listings.plane(None),
    );
    assert_eq!(held.attachments(&listed), Ok(attached.clone()));
    assert_eq!(unscoped.attachments(&listed), Ok(attached.clone()));
    assert_eq!(held.attachments(&failed), Err(Unlisted));
    assert_eq!(held.attachments(&unknown), Err(Unlisted));
    assert_eq!(held.attachments(&dropped), Ok(attached.clone()));
    assert_eq!(out.attachments(&listed), Err(Unlisted));
    listings.publish([(listed, Ok(Vec::new()))].into_iter(), BTreeSet::new());
    assert_eq!(out.attachments(&listed), Ok(Vec::new()));
    assert_eq!(held.attachments(&failed), Err(Unlisted));
    assert_eq!(held.attachments(&dropped), Err(Unlisted));
    let calls = listings.calls();
    let counted = [
        (listed, (3, 1)),
        (failed, (0, 2)),
        (unknown, (0, 1)),
        (dropped, (1, 1)),
    ];
    assert_eq!(calls, counted);
}

/// The members a fleet publishes out are those of its topology, so a tenure's plane fails wherever its duties' store
/// requests fail ([`HostOut`]), on a fleet whose hosts have not started as on one whose hosts run. On the host-loss
/// fleet before its hosts start, every member's plane lists s0's volume. Inside an outage window of s0's holder that
/// member's plane reads `Unlisted` and every other member's lists; inside a window of every actor each member's plane
/// reads `Unlisted`. In each state a member's plane fails exactly when its duties' store is out.
#[test]
fn a_fleet_whose_hosts_have_not_started_publishes_the_members_inside_an_outage_window() {
    use crate::failover::attachments::{ControlPlane, Unlisted};
    let config = Config::host_loss(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    assert!(fleet.hosts.is_empty(), "no host has started");
    let members = fleet.topology.members.len() as u32;
    let (holder, volume) = (
        fleet.cells[0].holder as u32,
        fleet.cells[0].placement.volume,
    );
    assert!(holder < members && members > 1);
    // Each member's plane and its duties' store, read at the listings the fleet publishes now: the members whose
    // plane fails, after the assertion that the two agree for every member.
    let unlisted = || -> Vec<u32> {
        fleet.publish_listings();
        let failed = |member: &u32| {
            let mut plane = fleet.listings.plane(Some(*member));
            let listed = plane.attachments(&volume);
            let store = HostOut {
                holder: Some(*member),
                faults: fleet.faults.store.clone(),
                inner: (),
            };
            assert_eq!(listed.is_err(), store.out(), "member {member}");
            listed == Err(Unlisted)
        };
        (0..members).filter(failed).collect()
    };
    let none: [u32; 0] = [];
    assert_eq!(unlisted(), none, "no window in force");
    (fleet.faults.store.borrow_mut()).outage(Some(holder), 0, 1);
    assert_eq!(unlisted(), [holder], "a window of s0's holder");
    fleet.faults.store.borrow_mut().outage(None, 0, 1);
    let every: Vec<u32> = (0..members).collect();
    assert_eq!(unlisted(), every, "a window of every actor");
}
