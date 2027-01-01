use super::hosts::{self, FAULTED};
use super::oracles::Judged;
use super::*;
use crate::failover::report::FellBack;
use crate::host::fallback::tests::accounting;
use crate::storage::store::sim::Arm;

const ROOTS: [u64; 3] = [1, 2, 3];

/// The load that a start refuses over a damaged certified suffix block.
const DAMAGED: FellBack = FellBack {
    refusal: crate::storage::LoadRefusal::StaleWrite,
    cause: crate::storage::LoadCause::Saved,
};

fn versions(report: &Report) -> &[ShardRecord] {
    &report.evidence.histories[FAULTED].1
}

fn activations_of(report: &mut Report, at: usize) -> Vec<&mut Activation> {
    let id = report.shards[at].placement.shard;
    let entries = report.evidence.activations.iter_mut();
    entries.filter(|(of, ..)| *of == id).collect()
}

fn activate(report: &mut Report, at: usize, (tenure, host): (Tenure, Host)) {
    let id = report.shards[at].placement.shard;
    let entry = (id, tenure, host, BringUp::Refused);
    report.evidence.activations.push(entry);
}

fn emptied_of(named: &ShardRecord) -> ShardRecord {
    hosts::emptied(named, DAMAGED)
}

/// Gives each record of the faulted shard's history that holds an account `account` in its place, so the history stays a
/// clear's and the recorded drop alone still names the load that the attempt refused.
fn re_accounted(report: &mut Report, account: FellBack) {
    let held = crate::failover::records::Ancestry::accounting(account);
    for record in &mut report.evidence.histories[FAULTED].1 {
        if record.ancestry.account().is_some() {
            record.ancestry = held.expect("a cause that drops");
        }
    }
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
        let judged = report.shards[FAULTED].judged;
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
        assert_eq!(report.duties.plain, [FAULTED as u32 + 1], "root {root}");
        let certified = bump.ancestry.as_slice()[0];
        assert!(certified.certified > certified.start, "root {root}");
        let cleared = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: accounting("LoadRefusal::StaleWrite cause=Saved"),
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
            refusal: DAMAGED.refusal,
            cause: crate::oracle::LoadCause::Saved,
        };
        assert_eq!(report.evidence.drops, [recorded], "root {root}");
        let owner = shard.owner;
        assert_eq!(
            report.activated(shard.placement.shard),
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
            assert_eq!(report.shards[at].judged, Judged::Passed);
        }
    }
}

fn published_cold(root: u64) -> Report {
    let config = Config::fallback(root, hosts::Fallback::Publishing);
    run_shared(&config).expect("a run that ends")
}

fn named_behind_the_drop(report: &Report) -> usize {
    let versions = versions(report);
    let clear = versions.iter().position(|v| v.checkpoint.is_none());
    let clear = clear.expect("a cleared version");
    let named = versions[clear..]
        .iter()
        .position(|v| v.checkpoint.is_some());
    clear + named.expect("a version behind the clear that names a checkpoint")
}

#[test]
fn a_cold_tenure_that_publishes_behind_a_drop_earns_its_credit_and_replays() {
    for root in ROOTS {
        let config = Config::fallback(root, hosts::Fallback::Publishing);
        let report = published_cold(root);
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
        assert_eq!(report.duties.plain, [0; 0], "root {root}");
        let shard = &report.shards[FAULTED];
        let [recovered] = &shard.recoveries[..] else {
            panic!("root {root}: {:?}", shard.recoveries);
        };
        assert_eq!(recovered.sweep, Some((0, 0)), "root {root}");
        let [drop] = report.evidence.drops[..] else {
            panic!("root {root}: {:?}", report.evidence.drops);
        };
        let at = named_behind_the_drop(&report);
        let publishing = versions(&report)[at];
        assert_eq!(tenure_of(&publishing), recovered.tenure, "root {root}");
        let named = publishing.checkpoint.expect("the published checkpoint");
        assert_eq!(named.session, degraded::fence_of(recovered.tenure));
        assert!(named.session > drop.checkpoint.session, "root {root}");
        let captured = report.evidence.captures[FAULTED].iter();
        let captured: Vec<_> = captured.map(|(of, ..)| *of).collect();
        assert_eq!(captured, [drop.checkpoint, named], "root {root}");
    }
}

fn judged_beside(edit: &dyn Fn(&mut Report)) -> Option<Verdict> {
    let legal = published_cold(1);
    assert_eq!(hosts::checkpoint_outcome(&legal), None);
    let mut report = legal;
    edit(&mut report);
    hosts::checkpoint_outcome(&report)
}

fn dropped_or_replaced() -> Option<Verdict> {
    let checkpoint = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(checkpoint, hosts::CHECKPOINT);
    Some(Verdict::Fail(checkpoint, format!("shard {}", FAULTED + 1)))
}

#[test]
fn a_version_behind_a_drop_names_a_checkpoint_only_where_its_tenure_published_it() {
    let uncaptured = judged_beside(&|report| {
        report.evidence.captures[FAULTED].pop();
    });
    assert_eq!(uncaptured, dropped_or_replaced());
}

#[test]
fn a_cold_publication_of_a_shard_the_report_holds_no_row_of_fails_the_checkpoint_rule() {
    let unlisted = judged_beside(&|report| {
        let seventh = crate::net::ownership::Shard::new(7).expect("a shard id");
        report.shards[FAULTED].placement.shard = seventh;
    });
    assert_eq!(unlisted, dropped_or_replaced());
}

#[test]
fn a_damaged_fallback_that_published_nothing_reaches_no_cold_publication() {
    let published = "witness cold-published missing";
    assert_eq!(published, hosts::COLD_PUBLISHED);
    let reached = |report: &Report| {
        let situations = hosts::situations(report);
        let of = situations.iter().find(|(_, name)| *name == published);
        of.map(|(reached, _)| *reached)
    };
    assert_eq!(reached(&published_cold(1)), Some(true));
    let damaged = Config::fallback(1, hosts::Fallback::Damaged);
    let mut report = run_shared(&damaged).expect("a run that ends");
    report.config = Config::fallback(1, hosts::Fallback::Publishing);
    assert_eq!(reached(&report), Some(false));
}

#[test]
fn a_second_drop_receipt_beside_a_cold_publication_fails_the_checkpoint_rule() {
    let doubled = judged_beside(&|report| {
        let [first] = report.evidence.drops[..] else {
            panic!("one recorded drop: {:?}", report.evidence.drops);
        };
        let second = Dropped {
            tenure: Tenure {
                a: first.tenure.a + 4,
                ..first.tenure
            },
            version: first.version + 100,
            ..first
        };
        report.evidence.drops.push(second);
    });
    assert_eq!(doubled, dropped_or_replaced());
}

#[test]
fn a_clear_whose_recorded_cause_does_not_count_is_no_drop_ahead_of_a_cold_publication() {
    let clocked = judged_beside(&|report| {
        report.evidence.drops[0].cause = crate::oracle::LoadCause::Clock;
    });
    assert_eq!(clocked, dropped_or_replaced());
}

#[test]
fn a_version_of_an_earlier_attempt_that_keeps_a_later_session_s_checkpoint_fails_the_checkpoint_rule()
 {
    let rewound = judged_beside(&|report| {
        let (_, versions) = &mut report.evidence.histories[FAULTED];
        let last = *versions.last().expect("a version");
        assert!(last.checkpoint.is_some());
        versions.push(ShardRecord {
            attempts: last.attempts - 1,
            ..last
        });
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let version = *stored.last().expect("a stored version");
        stored.push(version + 1);
    });
    assert_eq!(rewound, dropped_or_replaced());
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
        assert_eq!(report.shards[FAULTED].judged, Judged::Passed);
    }
}

#[test]
fn a_damaged_fallback_earns_its_credit_through_every_shards_retained_set() {
    let legal = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(legal.verdicts.retained, Verdict::Pass);
    assert_eq!(legal.credit(), Verdict::Pass);
    let [recorded] = legal.evidence.drops[..] else {
        panic!("one recorded drop: {:?}", legal.evidence.drops);
    };
    let other = (FAULTED + 1) % legal.shards.len();
    let third = (FAULTED + 2) % legal.shards.len();
    assert!(
        other != FAULTED && third != FAULTED && third != other,
        "three shards"
    );
    let [id, next] = [other, third].map(|at| legal.shards[at].placement.shard);
    let unserved = legal.evidence.activations.iter();
    let unserved: Vec<_> = unserved
        .filter(|(.., ended)| *ended != BringUp::Served)
        .map(|&(shard, tenure, _, ended)| (shard, tenure, ended))
        .collect();
    assert_eq!(
        unserved,
        [(recorded.shard, recorded.tenure, BringUp::Refused)]
    );
    let neighbours = legal.activated_at(other);
    assert!(
        neighbours
            .iter()
            .any(|(tenure, _)| *tenure == recorded.tenure),
        "a neighbour's activation at the dropped tenure stays owed"
    );
    let altered = |edit: &dyn Fn(&mut Report)| {
        let mut report = legal.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    let undecided = altered(&|report| report.shards[other].judged = Judged::Undecided);
    assert_eq!(hosts::expected(&undecided), Verdict::Pass);
    assert_eq!(
        undecided.credit(),
        Verdict::Inconclusive(oracles::INCONCLUSIVE),
        "another shard's history is undecided"
    );
    let unswept = altered(&|report| {
        report.shards[other].recoveries.clear();
        activations_of(report, other)[0].3 = BringUp::Opened;
        report.shards[other].judged = Judged::Unserved(NEVER_SERVED);
    });
    assert_eq!(hosts::expected(&unswept), Verdict::Pass);
    assert_eq!(
        unswept.credit(),
        Verdict::Unrun(oracles::UNSWEPT),
        "another shard's boot tenure never swept and its retained entry went unserved"
    );
    let undropped = altered(&|report| report.evidence.drops.clear());
    assert_eq!(
        undropped.verdicts.retained,
        Verdict::Unrun(oracles::UNSWEPT),
        "a refused load with no recorded drop owes its sweep"
    );
    let roster = "a report's shard rows are not one for each shard of its shape in shard order, or the settled rows of a run whose reconcilers run are not one for each shard row, or an unknown-reply run that faulted the duty shard holds no row of it";
    assert_eq!(roster, oracles::SHARD_ROWS);
    let judgment = |report: &Report| (report.verdicts.retained.clone(), report.credit());
    let unlisted = |report: &Report| {
        let rows = report.shards.iter().map(|row| row.placement.shard.get());
        let rows: Vec<u32> = rows.collect();
        let shards = report.config.shape.shards;
        let failed = Verdict::Fail(roster, format!("shard rows {rows:?} of {shards} shards"));
        (failed.clone(), failed)
    };
    let planned = run_shared(&Config::planned_handoff(1)).expect("a run that ends");
    assert!(!planned.config.scenario.judges("retained set"));
    assert_eq!(judgment(&planned), (Verdict::Pass, Verdict::Pass));
    let replanned = |edit: &dyn Fn(&mut Report)| {
        let mut report = planned.clone();
        report.shards[0].judged = Judged::Violated(NEVER_SERVED);
        edit(&mut report);
        report.verdicts = report.judged();
        report
    };
    let kept = replanned(&|_| ());
    assert_eq!(kept.verdicts.retained.rule(), Some(NEVER_SERVED));
    assert_eq!(kept.credit().rule(), Some(NEVER_SERVED));
    let misrostered = [
        (
            "a planned run's failing shard row removed",
            replanned(&|report| {
                report.shards.remove(0);
            }),
        ),
        (
            "a planned run's failing shard row replaced by a copy of the next shard's row",
            replanned(&|report| report.shards[0] = report.shards[1].clone()),
        ),
        (
            "no row of another shard",
            altered(&|report| {
                report.shards.remove(other);
            }),
        ),
        (
            "a copy of a third shard's row in another shard's place",
            altered(&|report| report.shards[other] = report.shards[third].clone()),
        ),
        (
            "another shard's row under an id above the shape's shards",
            altered(&|report| {
                let beyond = report.config.shape.shards + 1;
                let id = crate::net::ownership::Shard::new(beyond).expect("a shard id");
                report.shards[other].placement.shard = id;
            }),
        ),
        (
            "no row of another shard beside a third shard's undecided history",
            altered(&|report| {
                report.shards[third].judged = Judged::Undecided;
                report.shards.remove(other);
            }),
        ),
    ];
    let mut credited = Vec::new();
    for (name, report) in &misrostered {
        let judged = judgment(report);
        credited.extend(Some((name, judged)).filter(|(_, judged)| *judged != unlisted(report)));
    }
    assert!(credited.is_empty(), "{credited:#?}");
    let violated = altered(&|report| {
        report.shards[FAULTED].judged = Judged::Violated(NEVER_SERVED);
        report.shards.remove(other);
    });
    assert_eq!(
        violated.credit().rule(),
        Some(NEVER_SERVED),
        "a present row's violated history beside a missing row"
    );
    let [backing] = legal.shards[other].recoveries[..] else {
        panic!("one recovery: {:?}", legal.shards[other].recoveries);
    };
    let logged = &legal.evidence.activations;
    assert!(logged.contains(&(id, backing.tenure, backing.host, BringUp::Served)));
    let never = Tenure {
        a: backing.tenure.a + 2,
        ..backing.tenure
    };
    let elsewhere = legal.shards[third].recoveries[0].host;
    assert_ne!(elsewhere, backing.host);
    assert!(
        logged.contains(&(next, backing.tenure, elsewhere, BringUp::Served)),
        "the third shard activated that tenure on its own host"
    );
    assert!(!logged.contains(&(id, backing.tenure, elsewhere, BringUp::Served)));
    assert!(
        !logged
            .iter()
            .any(|(shard, tenure, ..)| *shard == id && *tenure == never)
    );
    let unserved_at = |shard: crate::net::ownership::Shard| {
        let failed = Verdict::Fail(oracles::UNSERVED_RECOVERY, format!("shard {}", shard.get()));
        (failed.clone(), failed)
    };
    let unbacked = [
        (
            "a shard that holds no recovery beside its served activation",
            altered(&|report| report.shards[other].recoveries.clear()),
        ),
        (
            "a recovery of a tenure its shard did not activate",
            altered(&|report| report.shards[other].recoveries[0].tenure = never),
        ),
        (
            "a recovery on another shard's host, where that shard activated the tenure",
            altered(&|report| report.shards[other].recoveries[0].host = elsewhere),
        ),
    ];
    let mut credited = Vec::new();
    for (name, report) in &unbacked {
        assert_eq!(hosts::expected(report), Verdict::Pass, "{name}");
        let judged = judgment(report);
        credited.extend(Some((name, judged)).filter(|(_, judged)| *judged != unserved_at(id)));
    }
    assert!(credited.is_empty(), "{credited:#?}");
    let restarts = run_shared(&Config::six(1)).expect("a run that ends");
    assert_eq!(restarts.credit(), Verdict::Pass);
    let [boot, again] = restarts.shards[2].recoveries[..] else {
        panic!("two recoveries: {:?}", restarts.shards[2].recoveries);
    };
    let restarted = restarts.shards[2].placement.shard;
    let entries = &restarts.evidence.activations;
    assert!(entries.contains(&(restarted, boot.tenure, boot.host, BringUp::Served)));
    let unlogged = Tenure {
        a: again.tenure.a + 2,
        ..again.tenure
    };
    assert!(
        !entries
            .iter()
            .any(|(shard, tenure, ..)| *shard == restarted && *tenure == unlogged)
    );
    let mut second = restarts.clone();
    second.shards[2].recoveries[1].tenure = unlogged;
    second.verdicts = second.judged();
    assert_eq!(
        judgment(&second),
        unserved_at(restarted),
        "a restart's second recovery under a tenure its shard did not activate, beside its activated boot recovery"
    );
}

#[test]
fn a_recording_of_the_damaged_fallback_under_the_earlier_tag_is_refused_and_its_own_replays() {
    let config = Config::cold_fallback(1, true);
    let report = run_shared(&config).expect("a run that ends");
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    let recording = report.recording();
    assert_eq!(recording.identity, config.identity());
    let earlier =
        config.identity_tagged(b"fleet-v105-recorded-drops-and-captures-ahead-of-their-publish");
    for tape in [recording.tape.clone(), vec![0xff; 3]] {
        let recorded = Recording {
            identity: earlier.clone(),
            tape,
        };
        assert_eq!(
            replay(&config, &recorded),
            Err(Stopped::Identity {
                recorded: earlier.clone(),
                replayed: config.identity(),
            })
        );
    }
    let before = replays();
    assert_eq!(replay(&config, &recording), Ok(report));
    assert_eq!(replays(), before + 1, "the tape ran once");
}

/// A recording made under the tag the fleet's reports carried ahead of the supervised runs is refused. Those
/// reports hold each shard's supervision log and statuses that carry the run a supervisor core gave, and a host's
/// agent receives the statuses an incarnation publishes, so a legal run's report under the earlier tag is not
/// this build's. The damaged fallback's configuration is older than that change. Its recording under the
/// earlier tag is refused by its identity ahead of the tape: with the tape the run recorded and with a tape no
/// run could read, and no replay ran a tape for either. The run's own recording replays to an equal report,
/// once.
#[test]
fn a_recording_under_the_tag_ahead_of_the_supervised_runs_is_refused_ahead_of_its_tape() {
    let config = Config::cold_fallback(1, true);
    let report = run_shared(&config).expect("a run that ends");
    let recording = report.recording();
    assert_eq!(recording.identity, config.identity());
    let earlier = config.identity_tagged(
        b"fleet-v107-a-transfer-s-row-holds-the-directory-state-of-its-target-and-a-tenure-with-a-recorded-drop-owes-no-sweep",
    );
    assert_ne!(earlier, config.identity());
    let before = replays();
    for tape in [recording.tape.clone(), vec![0xff; 3]] {
        let recorded = Recording {
            identity: earlier.clone(),
            tape,
        };
        assert_eq!(
            replay(&config, &recorded),
            Err(Stopped::Identity {
                recorded: earlier.clone(),
                replayed: config.identity(),
            })
        );
    }
    assert_eq!(replays(), before, "a refused recording runs no tape");
    assert_eq!(replay(&config, &recording), Ok(report));
    assert_eq!(replays(), before + 1, "the tape ran once");
}

/// A recording made under the tag the fleet's reports carried ahead of the carried `Held` label is refused. A
/// successor of a hold now carries that label into its statuses, a scenario may state a reread of its zone's
/// records, and the drawn cycles' slot ledger charges a stall the takeover of each shard its host holds, so a
/// legal report of a hold and a drawn cycle's rounds under the earlier tag are not this build's. The damaged
/// fallback's configuration is older than that change. Its recording under the earlier tag is refused by its
/// identity ahead of the tape: with the tape the run recorded and with a tape no run could read, and no replay
/// ran a tape for either. The run's own recording replays to an equal report, once.
#[test]
fn a_recording_under_the_tag_ahead_of_the_carried_held_label_is_refused_ahead_of_its_tape() {
    let config = Config::cold_fallback(1, true);
    let report = run_shared(&config).expect("a run that ends");
    let recording = report.recording();
    assert_eq!(recording.identity, config.identity());
    let earlier = config.identity_tagged(
        b"fleet-v108-a-supervisor-core-numbers-each-run-and-a-host-s-agent-receives-the-statuses-its-incarnations-publish",
    );
    assert_ne!(earlier, config.identity());
    let before = replays();
    for tape in [recording.tape.clone(), vec![0xff; 3]] {
        let recorded = Recording {
            identity: earlier.clone(),
            tape,
        };
        assert_eq!(
            replay(&config, &recorded),
            Err(Stopped::Identity {
                recorded: earlier.clone(),
                replayed: config.identity(),
            })
        );
    }
    assert_eq!(replays(), before, "a refused recording runs no tape");
    assert_eq!(replay(&config, &recording), Ok(report));
    assert_eq!(replays(), before + 1, "the tape ran once");
}

#[test]
fn a_recording_under_either_tag_ahead_of_the_joined_changes_is_refused_ahead_of_its_tape() {
    let config = Config::cold_fallback(1, true);
    let report = run_shared(&config).expect("a run that ends");
    let recording = report.recording();
    assert_eq!(recording.identity, config.identity());
    let before = replays();
    for tag in [
        &b"fleet-v109-a-recovery-s-rounds-count-the-second-read-of-its-suffix-s-tail"[..],
        b"fleet-v109-a-successor-of-a-hold-carries-the-held-label-and-a-drawn-stall-charges-a-takeover-of-each-shard-its-host-holds",
    ] {
        let earlier = config.identity_tagged(tag);
        assert_ne!(earlier, config.identity());
        for tape in [recording.tape.clone(), vec![0xff; 3]] {
            let recorded = Recording {
                identity: earlier.clone(),
                tape,
            };
            assert_eq!(
                replay(&config, &recorded),
                Err(Stopped::Identity {
                    recorded: earlier.clone(),
                    replayed: config.identity(),
                })
            );
        }
    }
    assert_eq!(replays(), before, "a refused recording runs no tape");
    assert_eq!(replay(&config, &recording), Ok(report));
    assert_eq!(replays(), before + 1, "the tape ran once");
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
    let kept_suffix: Edit<'_> = &|report| {
        record(report, 2, &|dropped| {
            let kept = dropped.ancestry.with_suffixes(ancestry.as_slice());
            dropped.ancestry = kept.expect("the recorded suffixes");
        });
    };
    let no_account: Edit<'_> =
        &|report| record(report, 2, &|dropped| dropped.ancestry = Default::default());
    let other_refusal: Edit<'_> = &|report| {
        let refusal = crate::storage::LoadRefusal::Bounds;
        re_accounted(report, FellBack { refusal, ..DAMAGED });
    };
    let other_cause: Edit<'_> = &|report| {
        let cause = crate::storage::LoadCause::Limit;
        re_accounted(report, FellBack { cause, ..DAMAGED });
    };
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
        let standby = report.shards[FAULTED].standby;
        activations_of(report, FAULTED)[0].2 = standby;
    };
    let unactivated: Edit<'_> = &|report| {
        let id = report.shards[FAULTED].placement.shard;
        let entries = &mut report.evidence.activations;
        let first = entries.iter().position(|(of, ..)| *of == id);
        entries.remove(first.expect("an activation"));
    };
    let (refusing, _) = legal.activated_at(FAULTED)[0];
    assert_eq!(refusing, legal.evidence.drops[0].tenure);
    let standby = legal.shards[FAULTED].standby;
    assert_ne!(standby, legal.shards[FAULTED].owner);
    let twice_activated: Edit<'_> = &|report| {
        activate(report, FAULTED, (refusing, standby));
    };
    let reactivated: Edit<'_> = &|report| {
        let owner = report.shards[FAULTED].owner;
        activate(report, FAULTED, (refusing, owner));
    };
    let checkpoint = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(checkpoint, hosts::CHECKPOINT);
    assert!(
        !legal.config.scenario.plans(),
        "no tenure publishes a checkpoint"
    );
    let behind = 3..versions(&legal).len();
    for at in behind {
        for capture in [0, -1, 1] {
            let named = seeded.map(|mut named| {
                named.capture = named.capture.wrapping_add_signed(capture);
                named
            });
            let renamed = altered(&|report| record(report, at, &|cold| cold.checkpoint = named));
            let rule = hosts::expected(&renamed).rule();
            assert_eq!(
                rule,
                Some(checkpoint),
                "version {at}, capture {capture:+}, names an unpublished checkpoint"
            );
        }
    }
    let last = versions(&legal).len() - 1;
    let cold = versions(&legal)[last];
    let session = (cold.generation.get() << 32) | (u64::from(cold.attempts) * 2);
    let seed = seeded.expect("a seeded checkpoint");
    let later = crate::failover::records::NamedCheckpoint { session, ..seed };
    assert!(later.session > seed.session);
    let shard = FAULTED as u32 + 1;
    assert_eq!(legal.duties.plain, [shard]);
    let activated = legal.activated_at(FAULTED);
    assert!(
        activated
            .iter()
            .any(|(tenure, _)| *tenure == tenure_of(&cold))
    );
    let published = legal.evidence.shard_versions[FAULTED].1[last];
    // The cold tenure's last version names a checkpoint of its own session in a report whose faulted cell holds a
    // capture policy. `landed` is the landing of the capture row the copy records of it.
    let named = |landed: Option<Option<u64>>| {
        altered(&|report| {
            report.duties.plain.clear();
            record(report, last, &|cold| cold.checkpoint = Some(later));
            if let Some(landed) = landed {
                report.evidence.captures[FAULTED].push((later, 0, landed));
            }
        })
    };
    let unpublished = Some(Verdict::Fail(checkpoint, format!("shard {shard}")));
    assert_eq!(
        hosts::checkpoint_outcome(&named(Some(Some(published - 1)))),
        None,
        "a capture that landed ahead of its Publish"
    );
    let beside = (FAULTED + 1) % legal.shards.len();
    let (neighbour, faulted) = (
        legal.shards[beside].placement.shard,
        legal.shards[FAULTED].placement.shard,
    );
    let at = legal.evidence.histories[beside].1.len() - 1;
    let kept = legal.evidence.histories[beside].1[at];
    let republished = crate::failover::records::NamedCheckpoint {
        session: (kept.generation.get() << 32) | (u64::from(kept.attempts) * 2),
        ..seed
    };
    assert!(republished.session > seed.session);
    assert!(!legal.duties.plain.contains(&neighbour.get()));
    let serving = legal.activated_at(beside);
    assert!(
        serving
            .iter()
            .any(|(tenure, _)| *tenure == tenure_of(&kept))
    );
    let landed = legal.evidence.shard_versions[beside].1[at] - 1;
    let beside_the_drop = |misfiled: bool| {
        let mut report = legal.clone();
        report.evidence.histories[beside].1[at].checkpoint = Some(republished);
        report.evidence.captures[beside].push((republished, 0, Some(landed)));
        if misfiled {
            for record in &mut report.evidence.histories[beside].1 {
                record.shard = faulted;
            }
        }
        report
    };
    assert_eq!(
        hosts::checkpoint_outcome(&beside_the_drop(false)),
        None,
        "the next shard's capture that landed ahead of its Publish, beside the admitted drop"
    );
    assert_eq!(
        hosts::checkpoint_outcome(&beside_the_drop(true)),
        Some(Verdict::Fail(
            checkpoint,
            format!("shard {}", neighbour.get())
        )),
        "a capture read through a history row whose records are another shard's, beside the admitted drop"
    );
    let other = neighbour;
    let mut misfiled = legal.clone();
    misfiled.evidence.histories[FAULTED].1[0].shard = other;
    assert_eq!(
        hosts::checkpoint_outcome(&misfiled),
        unpublished,
        "a drop read through a history row that holds another shard's record"
    );
    let mut misfiled_behind = legal.clone();
    misfiled_behind.evidence.histories[FAULTED].1[last].shard = other;
    assert_eq!(
        hosts::checkpoint_outcome(&misfiled_behind),
        unpublished,
        "a drop read through a history row whose last record is another shard's"
    );
    for (name, landed) in [
        ("no capture row", None),
        ("a capture row with no landing", Some(None)),
        (
            "a capture that landed at its Publish",
            Some(Some(published)),
        ),
    ] {
        assert_eq!(
            hosts::checkpoint_outcome(&named(landed)),
            unpublished,
            "{name}"
        );
    }
    // The record moves to a higher generation behind the clear and then back to the seeded one, where it names the
    // dropped checkpoint again.
    let returned = altered(&|report| {
        let (named, cleared) = (versions(report)[1], versions(report)[2]);
        let next = crate::net::ownership::ShardGeneration::new(cleared.generation.get() + 1);
        let flipped = ShardRecord {
            generation: next.expect("a next generation"),
            attempts: 0,
            ..cleared
        };
        let history = &mut report.evidence.histories[FAULTED].1;
        history.truncate(3);
        history.extend([flipped, named]);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        stored.truncate(3);
        let last = *stored.last().expect("the clear's store version");
        stored.extend([last + 1, last + 2]);
    });
    let back = format!("shard {}", FAULTED + 1);
    assert_eq!(
        hosts::checkpoint_outcome(&returned),
        Some(Verdict::Fail(checkpoint, back))
    );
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
    let first = legal.evidence.shard_versions[FAULTED].1[0];
    assert_eq!(first, crate::storage::store::Version::FIRST.get());
    let from_zero: Edit<'_> = &|report| {
        for version in &mut report.evidence.shard_versions[FAULTED].1 {
            *version -= first;
        }
        report.evidence.drops[0].version -= first;
    };
    let edits = [
        (
            "stored versions that begin below the first version",
            from_zero,
        ),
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
        (
            "a second recorded clear behind the first, whose record names the dropped checkpoint again",
            twice_cleared,
        ),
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
        ("a drop that stores no account", no_account),
        ("a drop that stores another refusal", other_refusal),
        ("a drop that stores another cause", other_cause),
        ("a drop that changes the page cap", other_cap),
        ("a drop that clears the standby", unnamed_standby),
        ("a dropping tenure that recovered", served),
        ("a dropping tenure that never activated", unactivated),
        (
            "a dropping tenure activated on another host",
            elsewhere_activated,
        ),
        (
            "a dropping tenure activated on its owner and on the standby",
            twice_activated,
        ),
        (
            "a dropping tenure activated twice on its owner",
            reactivated,
        ),
    ];
    for (name, edit) in edits {
        let rule = hosts::expected(&altered(edit)).rule();
        assert_eq!(rule, Some(checkpoint), "{name}");
    }
    let clearing = versions(&legal)[2];
    let (g, epoch) = (clearing.generation.get(), u64::from(clearing.attempts) * 2);
    assert_eq!((seed.session >> 32, seed.session as u32 % 2), (g, 0));
    assert!(u64::from(seed.session as u32) < epoch);
    let resessioned = |session: u64| {
        altered(&|report| {
            let renamed = crate::failover::records::NamedCheckpoint { session, ..seed };
            for at in [0, 1] {
                record(report, at, &|named| named.checkpoint = Some(renamed));
            }
            drop(report, &|drop| drop.checkpoint = renamed);
        })
    };
    let both = |reached: bool| {
        [
            (reached, hosts::CHECKPOINT_DROPPED),
            (reached, hosts::COLD_REOPENED),
        ]
    };
    assert_eq!(hosts::situations(&legal), both(true));
    assert_eq!(hosts::fallback_witnesses(&legal, true), both(true));
    let uncounted = altered(&|report| {
        let mut second = report.evidence.drops[0];
        second.version += 1;
        second.cause = crate::oracle::LoadCause::Clock;
        report.evidence.drops.push(second);
    });
    assert_eq!(
        hosts::fallback_witnesses(&uncounted, true),
        both(false),
        "a second recorded drop of the clearing tenure, at another store version, whose cause does not count"
    );
    let next_shard = legal.shards[(FAULTED + 1) % legal.shards.len()]
        .placement
        .shard;
    assert!(next_shard.get() > shard, "the next shard's history follows");
    let neighbouring = altered(&|report| {
        let mut second = report.evidence.drops[0];
        second.shard = next_shard;
        report.evidence.drops.push(second);
    });
    assert_eq!(
        hosts::fallback_witnesses(&neighbouring, true),
        both(true),
        "a recorded drop of the next shard that names a tenure of the clearing tenure's number"
    );
    assert_eq!(
        hosts::checkpoint_outcome(&neighbouring),
        Some(Verdict::Fail(
            checkpoint,
            format!("shard {}", next_shard.get())
        )),
        "the next shard's receipt stands behind no clear of that shard, and the faulted shard's drop stays admitted"
    );
    let preceded = |generation: crate::net::ownership::ShardGeneration| {
        altered(&|report| {
            let ahead = ShardRecord {
                generation,
                ..versions(report)[0]
            };
            report.evidence.histories[FAULTED].1.insert(1, ahead);
            let stored = &mut report.evidence.shard_versions[FAULTED].1;
            let last = *stored.last().expect("a stored version");
            stored.push(last + 1);
            drop(report, &|drop| drop.version += 1);
        })
    };
    let seeded_generation = versions(&legal)[0].generation;
    let higher = crate::net::ownership::ShardGeneration::new(seeded_generation.get() + 1);
    assert_eq!(
        hosts::fallback_witnesses(&preceded(seeded_generation), true),
        both(true),
        "a second version of the seeded generation between the seed and the drop"
    );
    assert_eq!(
        hosts::fallback_witnesses(&preceded(higher.expect("a next generation")), true),
        both(false),
        "a version of a higher generation between the seed and the drop"
    );
    let earlier = seed.session - 2;
    assert!(earlier as u32 > 0);
    let admitted = resessioned(earlier);
    assert_eq!(hosts::expected(&admitted), Verdict::Pass);
    assert_eq!(hosts::fallback_witnesses(&admitted, true), both(true));
    for (name, session) in [
        ("the clearing attempt's own session", (g << 32) | epoch),
        ("a session of a later attempt", (g << 32) | (epoch + 2)),
        (
            "a session of another generation",
            ((g + 1) << 32) | u64::from(seed.session as u32),
        ),
        ("a value no session activates", seed.session + 1),
    ] {
        let refused = resessioned(session);
        let rule = hosts::expected(&refused).rule();
        assert_eq!(rule, Some(checkpoint), "a cleared checkpoint of {name}");
        assert_eq!(
            hosts::fallback_witnesses(&refused, true),
            both(false),
            "a cleared checkpoint of {name}"
        );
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
    assert_eq!(
        hosts::fallback_witnesses(&intact, false),
        [(true, hosts::SUFFIX_RESTORED)]
    );
    let mut unserved = intact.clone();
    unserved.shards[FAULTED].recoveries[0].sweep = Some((0, 0));
    unserved.verdicts = unserved.judged();
    assert_eq!(
        hosts::situations(&unserved),
        [(false, hosts::SUFFIX_RESTORED)],
        "a warm recovery that served nothing"
    );
    let warm_recovery = intact.shards[FAULTED].recoveries.last().copied();
    let warm_recovery = warm_recovery.expect("the warm recovery");
    let bump = (versions(&intact).iter()).find(|record| tenure_of(record) == warm_recovery.tenure);
    let bump = bump.expect("the restart's bump");
    assert_eq!(bump.owner, warm_recovery.host);
    let standby = bump.standby.expect("the bump's standby");
    let mut elsewhere_bumped = intact.clone();
    let id = elsewhere_bumped.shards[FAULTED].placement.shard;
    for record in &mut elsewhere_bumped.evidence.histories[FAULTED].1 {
        if tenure_of(record) == warm_recovery.tenure {
            record.owner = standby;
        }
    }
    for (shard, tenure, host, _) in &mut elsewhere_bumped.evidence.activations {
        if (*shard, *tenure) == (id, warm_recovery.tenure) {
            *host = standby;
        }
    }
    elsewhere_bumped.verdicts = elsewhere_bumped.judged();
    assert_eq!(
        hosts::expected(&elsewhere_bumped),
        Verdict::Unrun(hosts::SUFFIX_RESTORED),
        "a warm recovery whose bump names another owner"
    );
    let reopened = Verdict::Unrun(hosts::COLD_REOPENED);
    let unrecovered: Edit<'_> = &|report| report.shards[FAULTED].recoveries.clear();
    let warm: Edit<'_> = &|report| report.shards[FAULTED].recoveries[0].sweep = Some((0, 1));
    let elsewhere: Edit<'_> = &|report| {
        report.shards[FAULTED].recoveries[0].host = report.shards[FAULTED].standby;
    };
    let limit: Edit<'_> = &|report| {
        drop(report, &|drop| drop.cause = crate::oracle::LoadCause::Limit);
        other_cause(report);
    };
    assert_eq!(
        hosts::situations(&altered(limit)),
        [
            (false, hosts::CHECKPOINT_DROPPED),
            (false, hosts::COLD_REOPENED)
        ],
        "a drop recorded with another cause"
    );
    let cleared = versions(&legal)[2];
    let (dropping, moved_to) = (tenure_of(&cleared), cleared.standby);
    let moved_to = moved_to.expect("the clearing record's standby");
    assert_ne!(moved_to, cleared.owner);
    let cold = Tenure {
        g: dropping.g,
        a: dropping.a + 2,
    };
    let moved: Edit<'_> = &|report| {
        let id = report.shards[FAULTED].placement.shard;
        for record in &mut report.evidence.histories[FAULTED].1[3..] {
            assert_eq!(tenure_of(record), cold);
            record.owner = moved_to;
        }
        for (shard, tenure, host, _) in &mut report.evidence.activations {
            if (*shard, *tenure) == (id, cold) {
                *host = moved_to;
            }
        }
    };
    let last = legal.shards[FAULTED].recoveries.last().copied();
    let last = last.expect("the cold recovery");
    assert_eq!((last.tenure, last.host), (cold, cleared.owner));
    let id = legal.shards[FAULTED].placement.shard;
    assert_eq!(legal.evidence.settle[FAULTED].shard, id);
    let unserving: Edit<'_> = &|report| report.evidence.settle[FAULTED].serving = false;
    let unsettled: Edit<'_> = &|report| {
        report.evidence.settle.remove(FAULTED);
    };
    let twice_settled: Edit<'_> = &|report| {
        let row = report.evidence.settle[FAULTED].clone();
        report.evidence.settle.push(row);
    };
    let superseded: Edit<'_> = &|report| {
        let records = &mut report.evidence.histories[FAULTED].1;
        let last = *records.last().expect("a record");
        assert_eq!(tenure_of(&last), cold);
        records.push(ShardRecord {
            attempts: last.attempts + 1,
            ..last
        });
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let version = *stored.last().expect("a stored version") + 1;
        stored.push(version);
    };
    for (name, edit) in [
        ("no recovery", unrecovered),
        ("a sweep that served an object", warm),
        ("a recovery on another host", elsewhere),
        ("cold records and an activation of another owner", moved),
        (
            "a cold tenure that serves nothing when the run ends",
            unserving,
        ),
        ("no settle row of the faulted shard", unsettled),
        ("two settle rows of the faulted shard", twice_settled),
        ("a last record of a later tenure", superseded),
    ] {
        assert_eq!(hosts::expected(&altered(edit)), reopened, "{name}");
    }
    let rehosted = altered(&|report| {
        let records = &mut report.evidence.histories[FAULTED].1;
        let last = *records.last().expect("a record");
        assert_eq!((tenure_of(&last), last.owner), (cold, cleared.owner));
        records.push(ShardRecord {
            owner: moved_to,
            ..last
        });
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let version = *stored.last().expect("a stored version") + 1;
        stored.push(version);
    });
    assert_eq!(
        hosts::fallback_witnesses(&rehosted, true),
        [
            (true, hosts::CHECKPOINT_DROPPED),
            (false, hosts::COLD_REOPENED)
        ],
        "a last record of the cold tenure on another host"
    );
    let lost = "a retained entry outside every damage set was lost on host loss";
    let violated = altered(&|report| {
        report.shards[FAULTED].judged = Judged::Violated(lost);
    });
    assert_eq!(hosts::expected(&violated), reopened);
    assert_eq!(violated.credit().rule(), Some(lost));
    let bump = (versions(&legal).iter()).position(|record| tenure_of(record) == cold);
    let bump = bump.expect("the cold restart's bump");
    assert_eq!(bump, 3, "the bump directly follows the clear");
    let bump_cut: Edit<'_> = &|report| record(report, bump, &|bumped| bumped.cut = 1);
    let bump_suffix: Edit<'_> =
        &|report| record(report, bump, &|bumped| bumped.ancestry = ancestry);
    let bump_cap: Edit<'_> = &|report| {
        record(report, bump, &|bumped| {
            bumped.page_cap = bumped.page_cap.saturating_add(1)
        });
    };
    let bumps = [
        ("a restart bump that keeps a nonzero cut", bump_cut),
        ("a restart bump that keeps a suffix", bump_suffix),
        ("a restart bump that changes the page cap", bump_cap),
    ];
    let judged: Vec<(&str, Verdict)> = (bumps.iter())
        .map(|(name, edit)| {
            let edited = altered(*edit);
            assert_eq!(hosts::checkpoint_outcome(&edited), None, "{name}");
            (*name, hosts::expected(&edited))
        })
        .collect();
    let unreached: Vec<(&str, Verdict)> = (bumps.iter())
        .map(|(name, _)| (*name, reopened.clone()))
        .collect();
    assert_eq!(judged, unreached);
    let skipped: Edit<'_> = &|report| {
        let cleared = versions(report)[bump - 1];
        let jumped = ShardRecord {
            attempts: cleared.attempts + 2,
            ..cleared
        };
        report.evidence.histories[FAULTED].1.insert(bump, jumped);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let last = *stored.last().expect("a stored version");
        stored.push(last + 1);
    };
    let bump_attempt: Edit<'_> = &|report| record(report, bump, &|bumped| bumped.attempts += 1);
    let dropped_alone = [
        (true, hosts::CHECKPOINT_DROPPED),
        (false, hosts::COLD_REOPENED),
    ];
    for (name, edit) in [
        (
            "a version of a later attempt between the clear and the bump",
            skipped,
        ),
        ("a bump two attempts above the clear", bump_attempt),
    ] {
        let edited = altered(edit);
        assert_eq!(hosts::checkpoint_outcome(&edited), None, "{name}");
        assert_eq!(
            hosts::fallback_witnesses(&edited, true),
            dropped_alone,
            "{name}"
        );
    }
}

#[test]
fn a_restart_witness_reads_the_bump_of_the_version_directly_ahead_of_it() {
    let inserted = |of: &Report, at: usize, ahead: ShardRecord| {
        let mut report = of.clone();
        report.evidence.histories[FAULTED].1.insert(at, ahead);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let last = *stored.last().expect("a stored version");
        stored.push(last + 1);
        report.verdicts = report.judged();
        report
    };
    let damaged = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    let [_, _, cleared, bump, ..] = *versions(&damaged) else {
        panic!("{:?}", versions(&damaged));
    };
    assert_eq!(crate::failover::flip::bumped(&cleared), Ok(bump));
    assert!(cleared.standby.is_some());
    // The clearing tenure writes `between`, and every version behind it keeps the field `between` changed.
    let rewritten = |edit: &dyn Fn(&mut ShardRecord)| {
        let mut between = cleared;
        edit(&mut between);
        assert_ne!(between, cleared);
        let mut report = inserted(&damaged, 3, between);
        report.evidence.histories[FAULTED].1[4..]
            .iter_mut()
            .for_each(edit);
        report
    };
    let cold = |reopened: bool| {
        [
            (true, hosts::CHECKPOINT_DROPPED),
            (reopened, hosts::COLD_REOPENED),
        ]
    };
    let undesignated = rewritten(&|record| record.standby = None);
    let recapped = rewritten(&|record| record.page_cap = record.page_cap.saturating_add(1));
    assert_eq!(
        hosts::situations(&undesignated),
        cold(true),
        "a write of the clearing tenure that changes the standby alone"
    );
    assert_eq!(
        hosts::situations(&recapped),
        cold(false),
        "a write of the clearing tenure that changes the page cap"
    );
    let intact = run_shared(&Config::cold_fallback(1, false)).expect("a run that ends");
    let [seed, bump, ..] = *versions(&intact) else {
        panic!("{:?}", versions(&intact));
    };
    assert_eq!(crate::failover::flip::bumped(&seed), Ok(bump));
    assert_eq!(hosts::situations(&intact), [(true, hosts::SUFFIX_RESTORED)]);
    let later = ShardRecord {
        attempts: bump.attempts + 1,
        ..seed
    };
    assert_eq!(
        hosts::situations(&inserted(&intact, 1, later)),
        [(false, hosts::SUFFIX_RESTORED)],
        "a version of a later attempt between the seed and the bump"
    );
}

#[test]
fn a_conforming_drop_of_any_generation_passes_the_checkpoint_rule_and_an_altered_one_fails() {
    type Edit<'e> = &'e dyn Fn(&mut Report);
    let legal = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(hosts::checkpoint_outcome(&legal), None);
    let seed = versions(&legal)[0].checkpoint.expect("a seeded checkpoint");
    let cold = *versions(&legal).last().expect("a record");
    assert_eq!(cold.checkpoint, None);
    let next = crate::net::ownership::ShardGeneration::new(cold.generation.get() + 1);
    let next = next.expect("a next generation");
    let append = |report: &mut Report, records: &[ShardRecord]| {
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let before = *stored.last().expect("a stored version");
        stored.extend((1..=records.len() as u64).map(|at| before + at));
        report.evidence.histories[FAULTED].1.extend(records);
        before
    };
    let flip_to = |report: &mut Report, generation| {
        let flipped = ShardRecord {
            generation,
            attempts: 0,
            ..cold
        };
        append(report, &[flipped]);
        flipped
    };
    let flip = |report: &mut Report| {
        flip_to(report, next);
    };
    let publish_behind = |report: &mut Report, last: ShardRecord| {
        report.duties.plain.clear();
        let publisher = ShardRecord {
            attempts: last.attempts + 1,
            ..last
        };
        let session = (publisher.generation.get() << 32) | (u64::from(publisher.attempts) * 2);
        let published = crate::failover::records::NamedCheckpoint { session, ..seed };
        let named = ShardRecord {
            checkpoint: Some(published),
            ..publisher
        };
        let before = append(report, &[publisher, named]);
        report.evidence.captures[FAULTED].push((published, 0, Some(before + 1)));
        activate(report, FAULTED, (tenure_of(&named), named.owner));
        named
    };
    let drop_behind = |report: &mut Report, last: ShardRecord, cause: crate::oracle::LoadCause| {
        let named = publish_behind(report, last);
        let bumped = ShardRecord {
            attempts: named.attempts + 1,
            ..named
        };
        let cleared = emptied_of(&bumped);
        let before = append(report, &[bumped, cleared]);
        let clearing = tenure_of(&cleared);
        activate(report, FAULTED, (clearing, cleared.owner));
        report.evidence.drops.push(Dropped {
            shard: cleared.shard,
            tenure: clearing,
            checkpoint: named.checkpoint.expect("the published checkpoint"),
            version: before + 2,
            refusal: DAMAGED.refusal,
            cause,
        });
    };
    let drop_again = |report: &mut Report, cause: crate::oracle::LoadCause| {
        let last = *versions(report).last().expect("a record");
        drop_behind(report, last, cause);
    };
    let saved = crate::oracle::LoadCause::Saved;
    let rule = |edit: &dyn Fn(&mut Report)| {
        let mut report = legal.clone();
        edit(&mut report);
        hosts::checkpoint_outcome(&report)
    };
    let failed = Some(Verdict::Fail(
        hosts::CHECKPOINT,
        format!("shard {}", FAULTED + 1),
    ));
    assert_eq!(
        rule(&|report| drop_again(report, saved)),
        None,
        "a second conforming drop of the seeded generation"
    );
    let clearing = versions(&legal)[2];
    let (g, epoch) = (clearing.generation.get(), u64::from(clearing.attempts) * 2);
    assert_eq!((seed.session >> 32, seed.session as u32 % 2), (g, 0));
    assert!((2..epoch).contains(&u64::from(seed.session as u32)));
    let resessioned = |session: u64| {
        rule(&|report| {
            let renamed = crate::failover::records::NamedCheckpoint { session, ..seed };
            for named in &mut report.evidence.histories[FAULTED].1[..2] {
                named.checkpoint = Some(renamed);
            }
            report.evidence.drops[0].checkpoint = renamed;
        })
    };
    assert_eq!(
        resessioned(seed.session - 2),
        None,
        "a cleared checkpoint of an earlier activated epoch of the clearing generation"
    );
    let sessions = [
        ("the clearing attempt's own session", (g << 32) | epoch),
        ("a session of a later attempt", (g << 32) | (epoch + 2)),
        (
            "a session of another generation",
            ((g + 1) << 32) | u64::from(seed.session as u32),
        ),
        ("a value no session activates", seed.session + 1),
    ];
    let mut admitted = Vec::new();
    for (name, session) in sessions {
        let judged = resessioned(session);
        admitted.extend(Some((name, judged)).filter(|(_, judged)| *judged != failed));
    }
    assert!(admitted.is_empty(), "a cleared checkpoint of {admitted:#?}");
    let replaced = |report: &mut Report| {
        flip(report);
        drop_again(report, saved);
    };
    assert_eq!(
        rule(&replaced),
        None,
        "a conforming drop of a replacement generation"
    );
    let replaced_twice = |report: &mut Report| {
        replaced(report);
        drop_again(report, saved);
    };
    assert_eq!(
        rule(&replaced_twice),
        None,
        "two conforming drops of a replacement generation"
    );
    let third = crate::net::ownership::ShardGeneration::new(next.get() + 1);
    let third = third.expect("a generation above the replacement's");
    let flipped_after = |report: &mut Report| {
        replaced(report);
        flip_to(report, third);
    };
    assert_eq!(
        rule(&flipped_after),
        None,
        "a conforming drop of a replacement generation ahead of a later flip"
    );
    let published_behind_a_flip = |report: &mut Report| {
        let replacement = flip_to(report, next);
        publish_behind(report, replacement)
    };
    let flipped_over = |report: &mut Report| {
        published_behind_a_flip(report);
        flip_to(report, third);
    };
    assert_eq!(
        rule(&flipped_over),
        None,
        "a replacement's published checkpoint ahead of a flip's record, which names none"
    );
    let fallen = |report: &mut Report| {
        published_behind_a_flip(report);
        append(report, &[cold]);
    };
    let fallen_and_published_again = |report: &mut Report| {
        let named = published_behind_a_flip(report);
        let unnamed = ShardRecord {
            checkpoint: None,
            ..named
        };
        append(report, &[cold, unnamed, named]);
    };
    let fallen_with_the_name = |report: &mut Report| {
        let named = published_behind_a_flip(report);
        let copy = ShardRecord {
            checkpoint: named.checkpoint,
            ..cold
        };
        append(report, &[copy]);
    };
    let fallen_to_a_generation_that_held_the_name = |report: &mut Report| {
        report.evidence.histories[FAULTED].1.truncate(2);
        report.evidence.shard_versions[FAULTED].1.truncate(2);
        report.evidence.drops.clear();
        let held = versions(report)[1];
        let named = published_behind_a_flip(report);
        let captures = &mut report.evidence.captures[FAULTED];
        captures.last_mut().expect("the publication's capture").2 = Some(0);
        for record in &mut report.evidence.histories[FAULTED].1[..2] {
            record.checkpoint = named.checkpoint;
        }
        let copy = ShardRecord {
            checkpoint: named.checkpoint,
            ..held
        };
        append(report, &[copy]);
    };
    let fallen_to_the_name_its_generation_held = |report: &mut Report| {
        report.evidence.histories[FAULTED].1.truncate(2);
        report.evidence.shard_versions[FAULTED].1.truncate(2);
        report.evidence.drops.clear();
        let held = versions(report)[1];
        let named = published_behind_a_flip(report);
        assert!(held.checkpoint.is_some() && named.checkpoint.is_some());
        assert_ne!(held.checkpoint, named.checkpoint);
        append(report, &[held]);
    };
    let held_through_a_flip = |report: &mut Report| {
        report.evidence.histories[FAULTED].1.truncate(2);
        report.evidence.shard_versions[FAULTED].1.truncate(2);
        report.evidence.drops.clear();
        let held = versions(report)[1];
        flip_to(report, next);
        append(report, &[held]);
    };
    assert_eq!(
        rule(&held_through_a_flip),
        None,
        "a flip's record, which names none, ahead of a record that keeps the name its generation last held"
    );
    let boundaries: [(&str, Edit<'_>); 5] = [
        (
            "a replacement's published checkpoint ahead of a record of the seeded generation that keeps the other name its generation last held",
            &fallen_to_the_name_its_generation_held,
        ),
        (
            "a replacement's published checkpoint ahead of an unnamed record of the seeded generation",
            &fallen,
        ),
        (
            "the same fall to the seeded generation ahead of the replacement's publication again",
            &fallen_and_published_again,
        ),
        (
            "a replacement's published checkpoint ahead of a record of the seeded generation that names it too",
            &fallen_with_the_name,
        ),
        (
            "the same equal copy where the seeded generation's own last record held that name",
            &fallen_to_a_generation_that_held_the_name,
        ),
    ];
    let mut unfailed = Vec::new();
    for (name, edit) in boundaries {
        unfailed.extend(Some((name, rule(edit))).filter(|(_, judged)| *judged != failed));
    }
    assert!(unfailed.is_empty(), "{unfailed:#?}");
    let other = legal.shards[FAULTED + 1].placement.shard;
    let elsewhere = |report: &mut Report| {
        replaced_twice(report);
        let records = versions(report);
        let named = records[records.len() - 3];
        let published = named.checkpoint.expect("the second publisher's checkpoint");
        report.evidence.drops.push(Dropped {
            shard: other,
            tenure: tenure_of(&named),
            checkpoint: published,
            version: 0,
            refusal: DAMAGED.refusal,
            cause: saved,
        });
    };
    assert_eq!(
        rule(&elsewhere),
        Some(Verdict::Fail(
            hosts::CHECKPOINT,
            format!("shard {}", other.get())
        )),
        "a later shard's receipt of the publisher's tenure fails that shard and no publication of this one"
    );
    let returned = |report: &mut Report| {
        let replacement = flip_to(report, next);
        flip_to(report, third);
        drop_behind(report, replacement, saved);
    };
    let returned_unpublished = |report: &mut Report| {
        let replacement = flip_to(report, next);
        flip_to(report, third);
        let session = (next.get() << 32) | 2;
        let unpublished = crate::failover::records::NamedCheckpoint { session, ..seed };
        let named = ShardRecord {
            attempts: 1,
            checkpoint: Some(unpublished),
            ..replacement
        };
        let bumped = ShardRecord {
            attempts: 2,
            ..named
        };
        let cleared = emptied_of(&bumped);
        let before = append(report, &[named, bumped, cleared]);
        let clearing = tenure_of(&cleared);
        activate(report, FAULTED, (clearing, cleared.owner));
        report.evidence.drops.push(Dropped {
            shard: cleared.shard,
            tenure: clearing,
            checkpoint: unpublished,
            version: before + 3,
            refusal: DAMAGED.refusal,
            cause: saved,
        });
    };
    let behind_an_earlier_run = |report: &mut Report| {
        flip_to(report, third);
        append(report, &[cold]);
        replaced(report);
    };
    let republished = |report: &mut Report| {
        replaced(report);
        let cleared = *versions(report).last().expect("the clear");
        let session = (cleared.generation.get() << 32) | (u64::from(cleared.attempts) * 2);
        let again = crate::failover::records::NamedCheckpoint { session, ..seed };
        let named = ShardRecord {
            checkpoint: Some(again),
            ..cleared
        };
        let bumped = ShardRecord {
            attempts: named.attempts + 1,
            ..named
        };
        let emptied = emptied_of(&bumped);
        let before = append(report, &[named, bumped, emptied]);
        report.evidence.captures[FAULTED].push((again, 0, Some(before)));
        let clearing = tenure_of(&emptied);
        let activated = report.activated_at(FAULTED);
        assert!(activated.contains(&(tenure_of(&named), named.owner)));
        activate(report, FAULTED, (clearing, emptied.owner));
        report.evidence.drops.push(Dropped {
            shard: emptied.shard,
            tenure: clearing,
            checkpoint: again,
            version: before + 3,
            refusal: DAMAGED.refusal,
            cause: saved,
        });
    };
    let clocked = |report: &mut Report| {
        flip(report);
        drop_again(report, crate::oracle::LoadCause::Clock);
    };
    let unrecorded = |report: &mut Report| {
        replaced(report);
        report.evidence.drops.pop();
    };
    let other_tenure = |report: &mut Report| {
        replaced(report);
        report.evidence.drops.last_mut().expect("a drop").tenure.a += 2;
    };
    let kept_cut = |report: &mut Report| {
        replaced(report);
        let records = &mut report.evidence.histories[FAULTED].1;
        records.last_mut().expect("the clear").cut = 1;
    };
    let recovered = |report: &mut Report| {
        replaced(report);
        let mut refusing = report.shards[FAULTED].recoveries[0];
        refusing.tenure = tenure_of(versions(report).last().expect("the clear"));
        report.shards[FAULTED].recoveries.push(refusing);
    };
    let renamed = |report: &mut Report| {
        replaced(report);
        let records = &report.evidence.histories[FAULTED].1;
        let (named, cleared) = (records[records.len() - 2], records[records.len() - 1]);
        append(
            report,
            &[ShardRecord {
                checkpoint: named.checkpoint,
                ..cleared
            }],
        );
    };
    let second_unrecorded = |report: &mut Report| {
        replaced_twice(report);
        report.evidence.drops.pop();
    };
    let renamed_twice = |report: &mut Report| {
        replaced_twice(report);
        let records = &report.evidence.histories[FAULTED].1;
        let named = records[records.len() - 3];
        append(report, &[named]);
    };
    let renamed_first = |report: &mut Report| {
        replaced_twice(report);
        let records = &report.evidence.histories[FAULTED].1;
        let (first, second) = (records[records.len() - 7], records[records.len() - 3]);
        let published = |named: ShardRecord| named.checkpoint.map(|named| named.session);
        assert!(published(first).is_some() && published(first) < published(second));
        append(report, &[first]);
    };
    let renamed_behind_a_flip = |report: &mut Report| {
        replaced_twice(report);
        let records = &report.evidence.histories[FAULTED].1;
        let named = records[records.len() - 3];
        flip_to(report, third);
        append(report, &[named]);
    };
    let fallen_back = |report: &mut Report, named: &dyn Fn(ShardRecord) -> Option<u64>| {
        let replacement = flip_to(report, next);
        let above = flip_to(report, third);
        drop_behind(report, above, saved);
        let cleared = *versions(report)
            .last()
            .expect("the third generation's clear");
        let back = ShardRecord {
            attempts: replacement.attempts + 1,
            ..replacement
        };
        let session = named(cleared);
        let checkpoint = session.map(|session| {
            let own = (back.generation.get() << 32) | (u64::from(back.attempts) * 2);
            let named = crate::failover::records::NamedCheckpoint { session, ..seed };
            let stored = &report.evidence.shard_versions[FAULTED].1;
            let before = *stored.last().expect("a stored version");
            if session == own {
                report.evidence.captures[FAULTED].push((named, 0, Some(before)));
                activate(report, FAULTED, (tenure_of(&back), back.owner));
            }
            named
        });
        append(report, &[ShardRecord { checkpoint, ..back }]);
    };
    let session_of = |record: ShardRecord| {
        Some((record.generation.get() << 32) | (u64::from(record.attempts) * 2))
    };
    let back_unnamed = |report: &mut Report| fallen_back(report, &|_| None);
    let back_published = |report: &mut Report| {
        fallen_back(report, &|cleared| {
            let replacement = (next.get() << 32) | 2;
            assert!(Some(replacement) < session_of(cleared));
            Some(replacement)
        });
    };
    let back_under_the_clearing_tenure = |report: &mut Report| fallen_back(report, &session_of);
    let back_uncaptured = |report: &mut Report| {
        fallen_back(report, &|_| Some((next.get() << 32) | 2));
        report.evidence.captures[FAULTED].pop();
    };
    let two_captures_behind_a_flip = |report: &mut Report| {
        let named = published_behind_a_flip(report);
        let published = named.checkpoint.expect("the replacement's checkpoint");
        let later = crate::failover::records::NamedCheckpoint {
            capture: published.capture + 1,
            ..published
        };
        let renamed = ShardRecord {
            checkpoint: Some(later),
            ..named
        };
        let before = append(report, &[renamed]);
        report.evidence.captures[FAULTED].push((later, 0, Some(before)));
        flip_to(report, third);
        (named, renamed)
    };
    let back_retained = |report: &mut Report| {
        let (_, latest) = two_captures_behind_a_flip(report);
        append(report, &[latest]);
    };
    let back_to_an_earlier_capture = |report: &mut Report| {
        let (earlier, _) = two_captures_behind_a_flip(report);
        append(report, &[earlier]);
    };
    let back_under_the_publishers_session = |report: &mut Report| {
        let (_, latest) = two_captures_behind_a_flip(report);
        let last = latest.checkpoint.expect("the latest capture");
        let next_capture = crate::failover::records::NamedCheckpoint {
            capture: last.capture + 1,
            ..last
        };
        let stored = &report.evidence.shard_versions[FAULTED].1;
        let before = *stored.last().expect("a stored version");
        report.evidence.captures[FAULTED].push((next_capture, 0, Some(before)));
        let back = ShardRecord {
            attempts: latest.attempts + 1,
            checkpoint: Some(next_capture),
            ..latest
        };
        append(report, &[back]);
    };
    let resumed: [(&str, Edit<'_>); 3] = [
        (
            "a version of the replacement generation behind a third generation's clear, naming no checkpoint",
            &back_unnamed,
        ),
        (
            "the same version naming a checkpoint its own tenure published",
            &back_published,
        ),
        (
            "a version of the replacement generation behind a third generation's flip, naming the checkpoint its generation last named",
            &back_retained,
        ),
    ];
    let mut refused = Vec::new();
    for (name, edit) in resumed {
        refused.extend(Some((name, rule(edit))).filter(|(_, judged)| judged.is_some()));
    }
    assert!(refused.is_empty(), "{refused:#?}");
    let edits: [(&str, Edit<'_>); 18] = [
        (
            "a clear in a run behind a higher generation, its checkpoint published",
            &returned,
        ),
        (
            "a clear in a run behind a higher generation, its seed unpublished",
            &returned_unpublished,
        ),
        (
            "a clear in a run that follows a lower generation behind a higher one",
            &behind_an_earlier_run,
        ),
        (
            "a publication under the session of the tenure a recorded drop names",
            &republished,
        ),
        ("a replacement's clear behind a clock refusal", &clocked),
        ("a replacement's clear with no recorded drop", &unrecorded),
        (
            "a replacement's clear recorded for another tenure",
            &other_tenure,
        ),
        ("a replacement's clear that keeps the cut", &kept_cut),
        ("a replacement's clearing tenure that recovered", &recovered),
        (
            "a version behind the replacement's clear that names the cleared checkpoint",
            &renamed,
        ),
        (
            "a replacement's second clear with no recorded drop",
            &second_unrecorded,
        ),
        (
            "a version behind the second clear that names, under its publisher's tenure, the checkpoint that clear removed",
            &renamed_twice,
        ),
        (
            "a version behind the second clear that names, under its publisher's tenure, the checkpoint the first clear removed",
            &renamed_first,
        ),
        (
            "a version behind a later flip that names, under its publisher's tenure, the checkpoint its generation's second clear removed",
            &renamed_behind_a_flip,
        ),
        (
            "a version of the replacement generation behind a third generation's clear, naming a checkpoint under the session of the clearing tenure",
            &back_under_the_clearing_tenure,
        ),
        (
            "the same version naming a checkpoint of its own session that the history recorded no capture of",
            &back_uncaptured,
        ),
        (
            "a version of the replacement generation behind a third generation's flip, naming a published capture of its session earlier than the one its generation last named",
            &back_to_an_earlier_capture,
        ),
        (
            "a version of a later attempt behind a third generation's flip, naming a later published capture under the session of the replacement's publisher",
            &back_under_the_publishers_session,
        ),
    ];
    let mut passed = Vec::new();
    for (name, edit) in edits {
        passed.extend(Some((name, rule(edit))).filter(|(_, judged)| *judged != failed));
    }
    assert!(passed.is_empty(), "{passed:#?}");
    let cleared_twice_by_one_tenure = |report: &mut Report| {
        replaced(report);
        let records = versions(report);
        let (named, cleared) = (records[records.len() - 3], records[records.len() - 1]);
        let published = named.checkpoint.expect("the publisher's checkpoint");
        let later = crate::failover::records::NamedCheckpoint {
            capture: published.capture + 1,
            ..published
        };
        let renamed = ShardRecord {
            checkpoint: Some(later),
            ..named
        };
        let bumped = ShardRecord {
            attempts: cleared.attempts,
            ..renamed
        };
        let emptied = emptied_of(&bumped);
        assert_eq!(emptied, cleared);
        let before = append(report, &[renamed, bumped, emptied]);
        report.evidence.captures[FAULTED].push((later, 0, Some(before)));
        let clearing = tenure_of(&emptied);
        let activations = report.activated_at(FAULTED);
        assert_eq!(
            activations
                .iter()
                .filter(|(tenure, _)| *tenure == clearing)
                .count(),
            1
        );
        report.evidence.drops.push(Dropped {
            shard: emptied.shard,
            tenure: clearing,
            checkpoint: later,
            version: before + 3,
            refusal: DAMAGED.refusal,
            cause: saved,
        });
    };
    assert_eq!(
        rule(&cleared_twice_by_one_tenure),
        failed,
        "two clears at two store versions under one tenure, each with its receipt"
    );
}

#[test]
fn a_doubled_history_row_credits_its_drop_receipt_once() {
    let legal = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(hosts::checkpoint_outcome(&legal), None);
    assert_eq!(legal.evidence.drops.len(), 1);
    let failed = Some(Verdict::Fail(
        hosts::CHECKPOINT,
        format!("shard {}", FAULTED + 1),
    ));
    let mut doubled = legal.clone();
    let again = doubled.evidence.histories[FAULTED].clone();
    doubled.evidence.histories.push(again);
    let receipt = legal.evidence.drops[0];
    let mut twice = doubled.clone();
    twice.evidence.drops.push(receipt);
    let stored = &legal.evidence.shard_versions[FAULTED].1;
    assert_eq!(stored[2], receipt.version, "the clear's store version");
    assert_eq!(
        versions(&legal)[3].checkpoint,
        versions(&legal)[2].checkpoint
    );
    let mut strayed = doubled.clone();
    strayed.evidence.drops.push(Dropped {
        version: stored[3],
        ..receipt
    });
    let mut seeded = legal.clone();
    let (id, seed) = (legal.evidence.histories[FAULTED].0, versions(&legal)[0]);
    seeded.evidence.histories.push((id, vec![seed]));
    let reports = [
        (
            "two history rows of one shard beside one recorded drop",
            &doubled,
        ),
        (
            "two history rows of one shard beside the same drop recorded twice",
            &twice,
        ),
        (
            "two history rows of one shard beside its drop and a receipt at a version that cleared nothing",
            &strayed,
        ),
        (
            "a second history row of the shard that holds its seed alone, beside one recorded drop",
            &seeded,
        ),
    ];
    let mut passed = Vec::new();
    for (name, report) in reports {
        let judged = hosts::checkpoint_outcome(report);
        passed.extend(Some((name, judged)).filter(|(_, judged)| *judged != failed));
    }
    assert!(passed.is_empty(), "{passed:#?}");
    let beside = FAULTED + 1;
    let (next, records) = &legal.evidence.histories[beside];
    let named = *records.last().expect("a record");
    assert!(named.checkpoint.is_some());
    let cleared = emptied_of(&named);
    let stored = &legal.evidence.shard_versions[beside].1;
    let version = *stored.last().expect("a stored version") + 1;
    let mut appended = legal.clone();
    appended.evidence.histories[beside].1.push(cleared);
    appended.evidence.shard_versions[beside].1.push(version);
    let mut split = legal.clone();
    split.evidence.histories.push((*next, vec![cleared]));
    let mut split_and_stored = split.clone();
    split_and_stored.evidence.shard_versions[beside]
        .1
        .push(version);
    let mut cut = legal.clone();
    assert!(records.len() > 1);
    cut.evidence.histories[beside].1 = vec![cleared];
    assert_eq!(
        cut.evidence.shard_versions[beside].1.len(),
        records.len(),
        "the row of store versions keeps every version the store committed"
    );
    let faulted = legal.evidence.histories[FAULTED].0;
    assert_ne!(faulted, *next);
    let mut misfiled = legal.clone();
    let foreign = ShardRecord {
        shard: faulted,
        ..named
    };
    misfiled.evidence.histories[beside].1.push(foreign);
    misfiled.evidence.shard_versions[beside].1.push(version);
    let mut repeated = legal.clone();
    repeated.evidence.histories[beside].1.push(named);
    repeated.evidence.shard_versions[beside].1.push(version);
    assert_eq!(
        hosts::checkpoint_outcome(&repeated),
        None,
        "the next shard's last record again under its own id, with its store version"
    );
    let mut misfiled_first = repeated.clone();
    assert!(misfiled_first.evidence.histories[beside].1.len() >= 3);
    misfiled_first.evidence.histories[beside].1[0].shard = faulted;
    let mut recapped = records.clone();
    let last = recapped.last_mut().expect("a record");
    last.page_cap = last.page_cap.saturating_add(1);
    assert_eq!(recapped.len(), records.len());
    let mut twin_but_one = legal.clone();
    twin_but_one.evidence.histories.push((*next, recapped));
    let reports = [
        (
            "the next shard's history row filed twice, the second with its last record under another page cap",
            &twin_but_one,
        ),
        (
            "the next shard's last record again under the faulted shard's id, in the next shard's history row with its store version",
            &misfiled,
        ),
        (
            "the next shard's history row of three records or more with its first record under the faulted shard's id",
            &misfiled_first,
        ),
        (
            "the next shard's unrecorded clear, appended to its history row",
            &appended,
        ),
        (
            "the next shard's unrecorded clear, filed as a second history row",
            &split,
        ),
        (
            "the next shard's unrecorded clear, filed as a second history row with its store version",
            &split_and_stored,
        ),
    ];
    let failed = Verdict::Fail(hosts::CHECKPOINT, format!("shard {}", next.get()));
    let mut passed = Vec::new();
    for (name, report) in reports {
        let judged = (
            hosts::checkpoint_outcome(report),
            hosts::expected(report),
            report.credit(),
        );
        let required = (Some(failed.clone()), failed.clone(), failed.clone());
        passed.extend(Some((name, judged)).filter(|(_, judged)| *judged != required));
    }
    assert!(passed.is_empty(), "{passed:#?}");
    let mut twin = legal.clone();
    twin.evidence.histories.push((*next, records.clone()));
    assert_eq!(
        hosts::checkpoint_outcome(&twin),
        None,
        "the next shard's history row filed twice with equal records and no recorded drop"
    );
    let unpaired = Verdict::Fail(hosts::HISTORY_ROWS, format!("shard {}", next.get()));
    let mut foreign = legal.clone();
    for record in &mut foreign.evidence.histories[beside].1 {
        record.shard = faulted;
    }
    let mut unversioned = legal.clone();
    unversioned.evidence.shard_versions.remove(beside);
    let mut misnumbered = legal.clone();
    for version in &mut misnumbered.evidence.shard_versions[beside].1 {
        *version += 1;
    }
    let refused = [
        (
            "every record of the next shard's row under the faulted shard's id",
            &foreign,
        ),
        ("no row of store versions of the next shard", &unversioned),
        (
            "the next shard's store versions each one above the store's",
            &misnumbered,
        ),
        (
            "the next shard's history row filed twice with equal records",
            &twin,
        ),
        (
            "the next shard's history row replaced by its cleared last record, beside its longer row of store versions",
            &cut,
        ),
    ];
    let mut credited = Vec::new();
    for (name, report) in refused {
        let judged = (
            hosts::checkpoint_outcome(report),
            hosts::expected(report),
            report.credit(),
        );
        let required = (None, Verdict::Pass, unpaired.clone());
        credited.extend(Some((name, judged)).filter(|(_, judged)| *judged != required));
    }
    assert!(credited.is_empty(), "{credited:#?}");
}

/// The checkpoint rule and the fallback's witnesses read one version row that starts at the store's first version.
/// The rule pairs a clear with the record directly before it in the shard's whole history.
#[test]
fn an_incomplete_or_interleaved_store_history_earns_no_fallback_witness() {
    let damaged = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(hosts::expected(&damaged), Verdict::Pass);
    let intact = run_shared(&Config::cold_fallback(1, false)).expect("a run that ends");
    assert_eq!(hosts::expected(&intact), Verdict::Pass);
    let judged = |report: &Report, edit: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        report.verdicts = report.judged();
        hosts::expected(&report)
    };
    let unrowed = |report: &mut Report| {
        report.evidence.shard_versions.remove(FAULTED);
    };
    let unseeded = |report: &mut Report| {
        report.evidence.histories[FAULTED].1.remove(0);
        report.evidence.shard_versions[FAULTED].1.remove(0);
    };
    let restored = Verdict::Unrun(hosts::SUFFIX_RESTORED);
    assert_eq!(judged(&intact, &unrowed), restored, "no version row");
    assert_eq!(judged(&intact, &unseeded), restored, "no seed");
    let checkpoint = Some(hosts::CHECKPOINT);
    assert_eq!(
        judged(&damaged, &unrowed).rule(),
        checkpoint,
        "no version row"
    );
    assert_eq!(judged(&damaged, &unseeded).rule(), checkpoint, "no seed");
    let unversioned = |report: &mut Report| report.evidence.histories[FAULTED].1.clear();
    assert_eq!(
        judged(&damaged, &unversioned).rule(),
        checkpoint,
        "a recorded drop of a shard whose history holds no version"
    );
    let at = (versions(&damaged).iter())
        .position(|record| record.checkpoint.is_none())
        .expect("a cleared version");
    assert!(
        versions(&damaged).len() > at + 1,
        "a version behind the clear"
    );
    let ended = |report: &mut Report| {
        report.evidence.histories[FAULTED].1.truncate(at + 1);
        report.evidence.shard_versions[FAULTED].1.truncate(at + 1);
    };
    assert_eq!(
        judged(&damaged, &ended),
        Verdict::Unrun(hosts::COLD_REOPENED),
        "a history that ends at the clear"
    );
    let interleaved = |report: &mut Report| {
        let records = &mut report.evidence.histories[FAULTED].1;
        let named = records[at - 1];
        let next = crate::net::ownership::ShardGeneration::new(named.generation.get() + 1);
        let flipped = emptied_of(&ShardRecord {
            generation: next.expect("a generation"),
            ..named
        });
        records.insert(at, flipped);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let last = *stored.last().expect("a stored version");
        stored.push(last + 1);
        report.evidence.drops[0].version += 1;
    };
    assert_eq!(
        judged(&damaged, &interleaved).rule(),
        checkpoint,
        "a flip's record between the named record and the clear"
    );
    // The same flip's record behind the history's last version leaves the named record and the clear adjacent.
    let appended = |report: &mut Report| {
        let records = &mut report.evidence.histories[FAULTED].1;
        let named = records[at - 1];
        let next = crate::net::ownership::ShardGeneration::new(named.generation.get() + 1);
        let flipped = emptied_of(&ShardRecord {
            generation: next.expect("a generation"),
            ..named
        });
        records.push(flipped);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let last = *stored.last().expect("a stored version");
        stored.push(last + 1);
    };
    let rule = |edit: &dyn Fn(&mut Report)| {
        let mut report = damaged.clone();
        edit(&mut report);
        hosts::checkpoint_outcome(&report)
    };
    assert_eq!(rule(&appended), None);
    let apart = Verdict::Fail(hosts::CHECKPOINT, format!("shard {}", FAULTED + 1));
    assert_eq!(rule(&interleaved), Some(apart));
    // The warm run's report gains a later tenure that the checkpoint rule admits as a drop: a bump, its clear, the
    // tenure's activation with no recovery and one receipt.
    let cleared = |report: &mut Report| {
        let records = &mut report.evidence.histories[FAULTED].1;
        let last = *records.last().expect("a record");
        let bumped = ShardRecord {
            attempts: last.attempts + 1,
            ..last
        };
        let emptied = emptied_of(&bumped);
        records.extend([bumped, emptied]);
        let stored = &mut report.evidence.shard_versions[FAULTED].1;
        let version = *stored.last().expect("a stored version") + 2;
        stored.extend([version - 1, version]);
        let tenure = tenure_of(&emptied);
        activate(report, FAULTED, (tenure, emptied.owner));
        report.evidence.drops.push(Dropped {
            shard: emptied.shard,
            tenure,
            checkpoint: bumped.checkpoint.expect("a named checkpoint"),
            version,
            refusal: DAMAGED.refusal,
            cause: crate::oracle::LoadCause::Saved,
        });
    };
    assert_eq!(
        judged(&intact, &cleared),
        restored,
        "a warm recovery whose shard record a later tenure cleared"
    );
}

#[test]
fn a_witness_of_another_scenario_reads_its_shards_history_by_id_and_fails_without_one() {
    let quorum = run_shared(&Config::quorum_loss(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&quorum), Verdict::Pass);
    let other = (hosts::QUORUM_CELL + 1) % quorum.shards.len();
    let mut reordered = quorum.clone();
    reordered.evidence.histories.swap(hosts::QUORUM_CELL, other);
    assert_eq!(hosts::expected(&reordered), Verdict::Pass);
    let mut foreign = quorum.clone();
    let named = foreign.evidence.histories[other].0;
    let cell = foreign.evidence.histories[hosts::QUORUM_CELL].0.get();
    for record in &mut foreign.evidence.histories[hosts::QUORUM_CELL].1 {
        record.shard = named;
    }
    assert_eq!(
        hosts::expected(&foreign),
        Verdict::Fail(hosts::CHECKPOINT, format!("shard {cell}")),
        "a row whose records name another shard pairs its takeover's Publish with no store version"
    );
    let published = hosts::publishers(&quorum, cell);
    assert_eq!(
        published.len(),
        1,
        "the cell's takeover publishes at its open"
    );
    let mut unpublished = quorum.clone();
    hosts::carry_publish(&mut unpublished, cell, published[0], None);
    assert_eq!(
        hosts::expected(&unpublished),
        Verdict::Pass,
        "the Publish taken out alone keeps the takeover witness"
    );
    hosts::carry_publish(&mut foreign, cell, published[0], None);
    assert_eq!(
        hosts::expected(&foreign),
        Verdict::Unrun(hosts::TAKEOVERS),
        "a row whose records name another shard and hold no Publish"
    );
    let brief = run_shared(&Config::impaired_brief(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&brief), Verdict::Pass);
    let stalled = brief.volumes.stalled[0];
    let id = brief.shards[stalled as usize - 1].placement.shard;
    let mut cut = brief.clone();
    cut.evidence.histories.retain(|(shard, _)| *shard != id);
    let failed = hosts::expected(&cut);
    assert!(
        matches!(&failed, Verdict::Fail(rule, _) if *rule == hosts::MOVED_TWICE),
        "{failed:?}"
    );
    let healthy = (1..=brief.shards.len() as u32)
        .find(|shard| !brief.volumes.stalled.contains(shard))
        .expect("a shard whose volume is healthy");
    let id = brief.shards[healthy as usize - 1].placement.shard;
    let mut cut = brief.clone();
    cut.evidence.histories.retain(|(shard, _)| *shard != id);
    let failed = hosts::expected(&cut);
    assert!(
        matches!(&failed, Verdict::Fail(rule, _) if *rule == hosts::HEALTHY_MOVED),
        "{failed:?}"
    );
    let mut doubled = brief.clone();
    let again = (doubled.evidence.histories.iter())
        .find(|(shard, _)| *shard == id)
        .cloned()
        .expect("the healthy shard's history");
    doubled.evidence.histories.push(again);
    let failed = hosts::expected(&doubled);
    assert!(
        matches!(&failed, Verdict::Fail(rule, _) if *rule == hosts::HEALTHY_MOVED),
        "{failed:?}"
    );
    let attach = run_shared(&Config::attach_closed(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&attach), Verdict::Pass);
    let id = attach.shards[hosts::ATTACH_CELL].placement.shard;
    let mut cut = attach.clone();
    cut.evidence.histories.retain(|(shard, _)| *shard != id);
    assert_eq!(
        hosts::expected(&cut),
        Verdict::Unrun(hosts::ATTACH_CLOSED),
        "the attach rule's shard with no history"
    );
    // A history of a shard that no row names changes its standby behind the rows the rules walk.
    let unrowed = |report: &Report| {
        let mut unrowed = report.clone();
        let foreign = crate::net::ownership::Shard::new(u32::MAX).expect("a shard id");
        let mut versions = unrowed.evidence.histories[0].1.clone();
        let seed = *versions.first().expect("a seeded record");
        versions.push(ShardRecord {
            standby: None,
            ..seed
        });
        for record in &mut versions {
            record.shard = foreign;
        }
        unrowed.evidence.histories.push((foreign, versions));
        hosts::expected(&unrowed)
    };
    let failed = unrowed(&brief);
    assert!(
        matches!(&failed, Verdict::Fail(rule, _) if *rule == hosts::HEALTHY_MOVED),
        "{failed:?}"
    );
    let silent = run_shared(&Config::standby_silent(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&silent), Verdict::Pass);
    let failed = unrowed(&silent);
    assert!(
        matches!(&failed, Verdict::Fail(rule, _) if *rule == hosts::SILENT_MOVED),
        "{failed:?}"
    );
    let zone = run_shared(&Config::zone_loss(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&zone), Verdict::Pass);
    let returned = zone.zones.restarts[0].0;
    let id = zone.shards[returned as usize - 1].placement.shard;
    let mut cut = zone.clone();
    cut.evidence.histories.retain(|(shard, _)| *shard != id);
    let swept = (zone.shards[returned as usize - 1].recoveries.iter())
        .rfind(|recovered| recovered.tenure == zone.zones.restarts[0].2)
        .and_then(|recovered| recovered.sweep);
    assert!(
        swept.is_some_and(|(eligible, served)| eligible > 0 && served == eligible),
        "{swept:?}"
    );
    let host = zone.zones.restarts[0].1;
    let unbumped = format!("shard {returned} host {host}");
    assert_eq!(
        hosts::expected(&cut),
        Verdict::Fail(hosts::NO_BUMP, unbumped)
    );
    let mut doubled = zone.clone();
    let again = (doubled.evidence.histories.iter())
        .find(|(shard, _)| *shard == id)
        .cloned()
        .expect("the returning shard's history");
    doubled.evidence.histories.push(again);
    assert_eq!(
        hosts::expected(&doubled),
        Verdict::Fail(hosts::CHECKPOINT, format!("shard {returned}")),
        "a shard of two history rows pairs its restart's Publish with no store version"
    );
    let published = hosts::publishers(&zone, returned);
    assert_eq!(published, [zone.zones.restarts[0].2]);
    let mut unpublished = zone.clone();
    hosts::carry_publish(&mut unpublished, returned, published[0], None);
    assert_eq!(
        hosts::expected(&unpublished),
        Verdict::Pass,
        "the Publish taken out alone keeps the warm return"
    );
    hosts::carry_publish(&mut doubled, returned, published[0], None);
    let unfiled = format!("shard {returned} holds no single history");
    assert_eq!(
        hosts::expected(&doubled),
        Verdict::Fail(hosts::COLD_RETURN, unfiled),
        "a shard of two history rows that hold no Publish"
    );
}

/// Each rule that reads a shard's history requires at least one version, and the stall rule requires a window
/// that closes inside the history.
#[test]
fn an_empty_history_earns_no_witness_and_fails_each_rule_that_reads_it() {
    let emptied = |report: &Report, shard: u32| {
        let id = report.shards[shard as usize - 1].placement.shard;
        let mut emptied = report.clone();
        let mut rows = emptied.evidence.histories.iter_mut();
        let row = rows.find(|(of, _)| *of == id);
        row.expect("the shard's history").1.clear();
        hosts::expected(&emptied)
    };
    let failed = |rule: &'static str, shard: u32| {
        Verdict::Fail(rule, format!("shard {shard} holds no single history"))
    };
    let brief = run_shared(&Config::impaired_brief(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&brief), Verdict::Pass);
    let stalled = brief.volumes.stalled[0];
    assert_eq!(brief.volumes.stall_versions[0].0, stalled);
    // An open-ended stall window starting at version 0 fits an empty history.
    let mut fitted = brief.clone();
    fitted.evidence.histories[stalled as usize - 1].1.clear();
    fitted.volumes.stall_versions[0] = (stalled, 0, None);
    assert_eq!(
        hosts::expected(&fitted),
        failed(hosts::MOVED_TWICE, stalled)
    );
    assert_eq!(
        emptied(&brief, stalled),
        failed(hosts::MOVED_TWICE, stalled)
    );
    let mut past = brief.clone();
    let recorded = past.evidence.histories[stalled as usize - 1].1.len();
    past.volumes.stall_versions[0].2 = Some(recorded + 1);
    let outside = format!("shard {stalled} holds a stall window outside its history");
    assert_eq!(
        hosts::expected(&past),
        Verdict::Fail(hosts::MOVED_TWICE, outside)
    );
    let mut unnumbered = brief.clone();
    unnumbered.volumes.stall_versions[0].0 = 0;
    let unrowed = Verdict::Fail(hosts::UNROWED, "a stall window of shard 0".to_string());
    assert_eq!(hosts::expected(&unnumbered), unrowed);
    let healthy = (1..=brief.shards.len() as u32)
        .find(|shard| !brief.volumes.stalled.contains(shard))
        .expect("a shard whose volume is healthy");
    assert_eq!(
        emptied(&brief, healthy),
        failed(hosts::HEALTHY_MOVED, healthy)
    );
    let zone = run_shared(&Config::zone_loss(1)).expect("a run that ends");
    let returned = zone.zones.restarts[0].0;
    let host = zone.zones.restarts[0].1;
    assert_eq!(
        emptied(&zone, returned),
        Verdict::Fail(hosts::NO_BUMP, format!("shard {returned} host {host}"))
    );
}

#[test]
fn a_stall_window_of_a_shard_that_did_not_stall_fails_the_stalled_volume_rule() {
    let brief = run_shared(&Config::impaired_brief(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&brief), Verdict::Pass);
    let stalled = brief.volumes.stalled[0];
    let [(of, ..)] = brief.volumes.stall_versions[..] else {
        panic!("one stall window: {:?}", brief.volumes.stall_versions);
    };
    assert_eq!((of, brief.volumes.stalled.len()), (stalled, 1));
    let healthy = (1..=brief.shards.len() as u32)
        .find(|shard| *shard != stalled)
        .expect("a shard whose volume is healthy");
    let window = (healthy, 0, None);
    assert_eq!(hosts::moved_in_stall(&brief, window), Some(0));
    let mut elsewhere = brief.clone();
    elsewhere.volumes.stall_versions[0] = window;
    let mut twice = brief.clone();
    twice.volumes.stall_versions.push(window);
    let mut unwindowed = brief.clone();
    unwindowed.volumes.stall_versions.clear();
    for (name, report) in [
        ("the window on a healthy shard", &elsewhere),
        ("a second window, on a healthy shard", &twice),
        ("no window", &unwindowed),
    ] {
        assert_eq!(
            hosts::expected(report),
            Verdict::Unrun(hosts::VOLUME_STALLED),
            "{name}"
        );
    }
}

#[test]
fn a_stall_window_that_leaves_its_shards_history_counts_no_move_and_fails_the_move_rule() {
    let brief = run_shared(&Config::impaired_brief(1)).expect("a run that ends");
    assert_eq!(hosts::expected(&brief), Verdict::Pass);
    let [(stalled, from, until)] = brief.volumes.stall_versions[..] else {
        panic!("one stall window: {:?}", brief.volumes.stall_versions);
    };
    let history = hosts::history_at(&brief, stalled as usize - 1);
    let len = history.expect("the stalled shard's history").len();
    assert!(len >= 2, "a history of two versions or more");
    assert!(from <= until.unwrap_or(len) && until.unwrap_or(len) <= len);
    let moved = |window| hosts::moved_in_stall(&brief, window);
    assert!(moved((stalled, from, until)).is_some());
    let whole = moved((stalled, 0, Some(len)));
    assert_eq!(whole, moved((stalled, 0, None)));
    assert!(whole.is_some(), "a window that ends at the history's end");
    assert_eq!(
        moved((stalled, len, Some(len))),
        Some(0),
        "a window that opens at its end"
    );
    let outside = [
        ("a window of shard zero", (0, from, until)),
        (
            "a window that ends past the history",
            (stalled, from, Some(len + 1)),
        ),
        (
            "a window that opens past its end",
            (stalled, len, Some(len - 1)),
        ),
        (
            "an open window that opens past the history",
            (stalled, len + 1, None),
        ),
    ];
    for (name, window) in outside {
        assert_eq!(moved(window), None, "{name}");
        if window.0 == 0 {
            continue;
        }
        let mut report = brief.clone();
        report.volumes.stall_versions[0] = window;
        let at = format!("shard {stalled} holds a stall window outside its history");
        assert_eq!(
            hosts::expected(&report),
            Verdict::Fail(hosts::MOVED_TWICE, at),
            "{name}"
        );
    }
}

/// `WAIT_EXIT` requires exactly one history row for the shard.
#[test]
fn a_doubled_history_whose_first_row_holds_the_transfer_scripts_no_wait_exit() {
    const H0: u64 = 1001;
    const H5: u64 = 1006;
    const HANDED: usize = hosts::HANDED;
    let planned = run_shared(&Config::planned_handoff(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&planned), Verdict::Pass);
    let [wait] = &planned.shards[HANDED].wait_exits[..] else {
        panic!("one ended period: {:?}", planned.shards[HANDED].wait_exits);
    };
    assert_eq!(wait.host, H5);
    let place = format!(
        "shard {} host {H5} round {} exit {:?}",
        HANDED + 1,
        wait.round,
        wait.exit
    );
    let unscripted = Verdict::Fail(hosts::WAIT_EXIT, place);
    let transferred = planned.evidence.histories[HANDED].clone();
    let mut rewritten = planned.clone();
    let (_, versions) = &mut rewritten.evidence.histories[HANDED];
    let target = versions.iter_mut().filter(|v| v.owner.get() == H5);
    target.for_each(|v| v.owner = crate::failover::sim::host(H0));
    assert_eq!(hosts::expected(&rewritten), unscripted);
    let mut doubled = rewritten.clone();
    doubled.evidence.histories.insert(0, transferred);
    assert_eq!(hosts::unscripted_wait(&doubled), Some(unscripted));
    let unpublished = Verdict::Fail(hosts::CHECKPOINT, format!("shard {}", HANDED + 1));
    assert_eq!(hosts::expected(&doubled), unpublished);
}

#[test]
fn the_end_faults_name_a_cells_shard_by_its_row_under_reordered_histories() {
    const BESIDE: u32 = 9;
    const LOST: u32 = 10;
    let config = super::degraded_tests::volume_cycles(3);
    let report = run_shared(&config).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let standing = oracles::EndFaults {
        impaired: BTreeSet::from([BESIDE]),
        held: BTreeSet::new(),
        plane_down: BTreeSet::new(),
    };
    assert_eq!(report.end_faults(), standing);
    let (beside, lost) = (BESIDE as usize - 1, LOST as usize - 1);
    let mut reordered = report.clone();
    reordered.evidence.histories.swap(beside, lost);
    assert_eq!(hosts::expected(&reordered), Verdict::Pass);
    assert_eq!(reordered.end_faults(), standing);
    let mut cut = report.clone();
    let settled = &mut cut.evidence.settled[beside];
    assert_eq!(settled.shard.get(), BESIDE);
    let impaired = crate::failover::zone_loop::status::Blocker::VolumeImpaired;
    (settled.served, settled.blocker) = (false, Some(impaired));
    assert_eq!(oracles::unexcused(&cut), None);
    cut.evidence.histories.remove(beside);
    assert_eq!(cut.end_faults(), oracles::EndFaults::default());
    let lapsed = format!("shard {BESIDE} VolumeImpaired");
    assert_eq!(
        oracles::unexcused(&cut),
        Some(Verdict::Fail(oracles::UNEXCUSED, lapsed))
    );
}

#[test]
fn a_report_whose_lists_are_reordered_or_cut_credits_no_witness_from_another_shards_row() {
    let legal = run_shared(&Config::cold_fallback(1, true)).expect("a run that ends");
    assert_eq!(hosts::expected(&legal), Verdict::Pass);
    let other = (FAULTED + 1) % legal.shards.len();
    let lost = "a retained entry outside every damage set was lost on host loss";
    let mut swapped = legal.clone();
    swapped.shards[FAULTED].judged = Judged::Violated(lost);
    assert_eq!(
        hosts::expected(&swapped),
        Verdict::Unrun(hosts::COLD_REOPENED)
    );
    let mut reordered = legal.clone();
    reordered.evidence.histories.swap(FAULTED, other);
    assert_eq!(hosts::situations(&reordered), hosts::situations(&legal));
    let mut moved = legal.clone();
    let standby = moved.shards[FAULTED].standby;
    let last = moved.evidence.histories[FAULTED].1.last_mut();
    last.expect("a version").owner = standby;
    let stall = (FAULTED as u32 + 1, 0, None);
    assert_eq!(hosts::moved_in_stall(&moved, stall), Some(1));
    moved.evidence.histories.swap(FAULTED, other);
    assert_eq!(hosts::moved_in_stall(&moved, stall), Some(1));
    moved.evidence.histories.remove(other);
    assert_eq!(hosts::moved_in_stall(&moved, stall), None);
    let mut unlisted = legal.clone();
    unlisted.evidence.histories.remove(FAULTED);
    assert_eq!(
        hosts::fallback_witnesses(&unlisted, true),
        [
            (false, hosts::CHECKPOINT_DROPPED),
            (false, hosts::COLD_REOPENED)
        ]
    );
}

thread_local! {
    static ACCOUNTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

type Script = for<'w> fn(&mut Fleet<'_>, &mut Live<'w>, &mut Slots<'w>) -> Result<(), Stopped>;

const TWIN: u32 = (FAULTED as u32 + 1) % 6;

/// `drop_steps` asserts that the faulted cell's ownership steps hold one `Dropped` step for each recorded drop, in
/// the drops' order, and returns their count.
fn drop_steps(fleet: &Fleet<'_>) -> usize {
    use crate::oracle::ownership::Step;
    let world = &fleet.cells[FAULTED].world;
    let recorded: Vec<Step> = (fleet.drops.iter())
        .map(|drop| Step::Dropped {
            tenure: drop.tenure,
            cut: world.cut_of(drop.checkpoint),
            cause: drop.cause,
        })
        .collect();
    let steps: Vec<Step> = (world.steps.borrow().list.iter())
        .filter(|step| matches!(step, Step::Dropped { .. }))
        .cloned()
        .collect();
    assert_eq!(steps, recorded);
    steps.len()
}

fn assert_pending(fleet: &Fleet<'_>) {
    assert_eq!((fleet.attempts.len(), fleet.drops.len()), (1, 0));
}

fn hosted_drop(arm: Arm, passes: u32, script: Script) -> Report {
    hosted_drop_of(&Config::cold_fallback(1, false), (arm, passes), script)
}

fn hosted_drop_of(config: &Config, (arm, passes): (Arm, u32), script: Script) -> Report {
    use crate::storage::warm_sim::{block_unit, region};
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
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
        script(fleet, live, slots)
    });
    ran.expect("a run that ends")
}

fn twinned() -> Config {
    Config::cold_fallback(1, false).hostile(Plant::TwinTenure, TWIN)
}

fn ended(fleet: &mut Fleet<'_>, _: &mut Live<'_>, _: &mut Slots<'_>) -> Result<(), Stopped> {
    use crate::storage::warm_sim::{block_unit, region};
    drop_steps(fleet);
    let cell = &fleet.cells[FAULTED];
    if cell.blockers == [STALE] {
        let mut warm = cell
            .world
            .events
            .iter()
            .rev()
            .filter_map(|event| match event {
                super::super::Event::Activate { tenure, cut } => cut.map(|cut| (*tenure, cut)),
                _ => None,
            });
        let (tenure, cut) = warm.next().expect("the refused load's activation");
        let rows = super::super::refusal_rows(&cell.world);
        assert_eq!(rows, [(tenure, cut, block_unit(region()))]);
    }
    Ok(())
}

fn released_last(
    fleet: &mut Fleet<'_>,
    _: &mut Live<'_>,
    _: &mut Slots<'_>,
) -> Result<(), Stopped> {
    assert_pending(fleet);
    assert_eq!(fleet.store.release().len(), 1, "the parked drop");
    Ok(())
}

fn delayed_last(fleet: &mut Fleet<'_>, _: &mut Live<'_>, _: &mut Slots<'_>) -> Result<(), Stopped> {
    assert_pending(fleet);
    assert_eq!(fleet.store.0.borrow().parked().len(), 1, "the parked drop");
    // The store applies the held drop write on the next request that holds nothing.
    fleet.store.0.borrow_mut().delay_parked();
    assert!(fleet.store.0.borrow().parked().is_empty());
    fleet.settle_attempts();
    assert_pending(fleet);
    Ok(())
}

fn copied_last(fleet: &mut Fleet<'_>, _: &mut Live<'_>, _: &mut Slots<'_>) -> Result<(), Stopped> {
    assert_pending(fleet);
    let parked: Vec<_> = fleet.store.0.borrow().parked().iter().cloned().collect();
    let [(key, write)] = &parked[..] else {
        panic!("one parked write: {parked:?}");
    };
    fleet.store.schedule(Arm::Delay);
    let mut raw = fleet.store.clone();
    let delayed = crate::storage::store::Store::write(&mut raw, key, write);
    assert!(matches!(delayed, crate::storage::store::Outcome::Unknown));
    fleet.settle_attempts();
    assert_pending(fleet);
    Ok(())
}

fn outrun(fleet: &mut Fleet<'_>, _: &mut Live<'_>, _: &mut Slots<'_>) -> Result<(), Stopped> {
    assert_pending(fleet);
    let mut client = crate::storage::store_tests::client(&fleet.store);
    let shard = fleet.cells[FAULTED].placement.shard;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    let bumped = client.bump(&read.expect("the shard record"));
    assert!(bumped.is_ok(), "the next restart's bump");
    assert_eq!(fleet.store.release().len(), 1, "the parked drop");
    fleet.settle_attempts();
    assert_eq!((fleet.attempts.len(), fleet.drops.len()), (0, 0));
    assert!(!fleet.cells[FAULTED].dropped, "no drop stands");
    Ok(())
}

fn altered_ahead(
    fleet: &mut Fleet<'_>,
    _: &mut Live<'_>,
    _: &mut Slots<'_>,
) -> Result<(), Stopped> {
    assert_pending(fleet);
    let key = Key::Shard(fleet.cells[FAULTED].placement.shard);
    let item = fleet.store.0.borrow().current(&key).cloned();
    let item = item.expect("the shard record");
    let named = ShardRecord::decode(&item.value).expect("a shard record");
    assert!(named.checkpoint.is_some() && named.standby.is_some());
    let altered = ShardRecord {
        standby: None,
        ..emptied_of(&named)
    };
    let write = crate::storage::store::Write::Exact {
        expect: item.version,
        value: altered.encode(),
    };
    let mut raw = fleet.store.clone();
    let wrote = crate::storage::store::Store::write(&mut raw, &key, &write);
    assert!(matches!(
        wrote,
        crate::storage::store::Outcome::Committed(_)
    ));
    assert_eq!(fleet.store.release().len(), 1, "the parked drop");
    fleet.settle_attempts();
    assert_eq!((fleet.attempts.len(), fleet.drops.len()), (0, 0));
    assert!(!fleet.cells[FAULTED].dropped, "no drop stands");
    Ok(())
}

fn rivalled<'w>(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'w>,
    slots: &mut Slots<'w>,
) -> Result<(), Stopped> {
    use crate::storage::store::{Outcome, Refusal, Store, Write};
    assert_pending(fleet);
    let key = Key::Shard(fleet.cells[FAULTED].placement.shard);
    let item = fleet.store.0.borrow().current(&key).cloned();
    let item = item.expect("the shard record");
    let named = ShardRecord::decode(&item.value).expect("a shard record");
    assert!(named.checkpoint.is_some());
    let write = Write::Exact {
        expect: item.version,
        value: emptied_of(&named).encode(),
    };
    let parked: Vec<_> = fleet.store.0.borrow().parked().iter().cloned().collect();
    assert_eq!(parked, [(key, write.clone())], "the parked drop");
    let mut raw = fleet.store.clone();
    let wrote = Store::write(&mut raw, &key, &write);
    assert!(matches!(wrote, Outcome::Committed(_)), "{wrote:?}");
    assert_eq!(
        fleet.store.release(),
        [Outcome::NotCommitted(Refusal::Condition)],
        "the parked drop"
    );
    fleet.settle_attempts();
    assert_eq!((fleet.attempts.len(), fleet.drops.len()), (0, 0));
    assert!(!fleet.cells[FAULTED].dropped, "no drop stands");
    assert_eq!(drop_steps(fleet), 0, "no drop step");
    assert!(fleet.refused.is_empty(), "no next incarnation is queued");
    fleet.run_hosts(live, slots)?;
    assert!(live[FAULTED].is_none(), "no incarnation follows");
    assert_eq!((fleet.attempts.len(), fleet.drops.len()), (0, 0));
    Ok(())
}

fn drained<'w>(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'w>,
    slots: &mut Slots<'w>,
) -> Result<(), Stopped> {
    assert_pending(fleet);
    assert!(
        live[FAULTED].is_none(),
        "no incarnation follows a pending drop"
    );
    // The loop aligns the sweep GET so the drain reaches a multiple of `VIEW_ROUNDS`, when the store can take a request.
    while !(fleet.round + 1).is_multiple_of(oracles::VIEW_ROUNDS) {
        fleet.turn(live);
    }
    fleet.store.0.borrow_mut().delay_parked();
    let neighbour = (FAULTED + 1) % fleet.cells.len();
    fleet.send(live, neighbour, 1, Purpose::Sweep);
    assert_eq!(fleet.flights.len(), 1, "a GET in flight at the loop's exit");
    let key = Key::Shard(fleet.cells[FAULTED].placement.shard);
    let committed = fleet.store.0.borrow().versions(&key).len();
    fleet.run_hosts(live, slots)?;
    let history = fleet.cells[FAULTED].history(&fleet.store);
    assert!(
        history.len() > committed,
        "premise: the store took a request inside the drain's rounds"
    );
    assert_eq!(
        history[committed],
        emptied_of(&history[committed - 1]),
        "the held drop committed inside the host loop"
    );
    let bump = crate::failover::flip::bumped(&history[committed]);
    assert_eq!(
        history.get(committed + 1).copied(),
        Some(bump.expect("an attempt below the bound")),
        "the cold restart's bump"
    );
    assert_eq!(drop_steps(fleet), 1, "the held drop's step");
    assert!(live[FAULTED].is_some(), "the cold incarnation serves");
    Ok(())
}

fn released<'w>(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'w>,
    slots: &mut Slots<'w>,
) -> Result<(), Stopped> {
    assert_pending(fleet);
    assert!(
        live[FAULTED].is_none(),
        "no incarnation follows a pending drop"
    );
    assert_eq!(fleet.store.release().len(), 1, "the parked drop");
    fleet.run_hosts(live, slots)?;
    assert_eq!(drop_steps(fleet), 1, "the released drop's step");
    Ok(())
}

fn fall_back_beside_an_arm(
    fleet: &mut Fleet<'_>,
    live: &mut Live<'_>,
    unwind: Option<crate::storage::device::sim::Unwind>,
) {
    assert_eq!(drop_steps(fleet), 1, "the drop's step");
    let member = fleet.cells[FAULTED].holder;
    fleet.faults.restart_arms.insert(member, UNCOMMITTED);
    let kept = crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn);
    let key = Key::Shard(fleet.cells[FAULTED].placement.shard);
    let requests = fleet.store.0.borrow().requests(&key);
    let serving = live[FAULTED].take().expect("the cold tenure");
    if let Some(unwind) = unwind {
        serving.control.unwind_next(Some(unwind));
    }
    fleet.fall_back(FAULTED, serving, kept);
    assert_eq!(fleet.store.0.borrow().requests(&key), requests);
    let pending = fleet.faults.restart_arms.remove(&member);
    assert!(pending.is_some(), "the next incarnation's restart arm");
}

fn sweep_again(fleet: &mut Fleet<'_>, live: &mut Live<'_>) -> Result<(), Stopped> {
    assert_eq!(drop_steps(fleet), 1, "the drop's step");
    let tenure = live[FAULTED].as_ref().expect("the cold tenure").tenure;
    let swept = fleet.recovered(live, FAULTED, tenure, 0, (false, false));
    let accounted = fleet.cells[FAULTED].warm();
    ACCOUNTED.with(|tenures| tenures.set(accounted.iter().any(|r| r.tenure == tenure)));
    swept
}

fn refill(fleet: &mut Fleet<'_>, live: &mut Live<'_>, n: u8) {
    let serving = live[FAULTED].as_mut().expect("the cold tenure");
    let world = &mut fleet.cells[FAULTED].world;
    assert!(filled(world, serving, n, &mut actors::duties_alone));
}

fn activate_a_later_cut(fleet: &mut Fleet<'_>, live: &Live<'_>, captured: Option<u8>) {
    let tenure = live[FAULTED].as_ref().expect("the cold tenure").tenure;
    let dropped = fleet.drops[0].checkpoint;
    let world = &mut fleet.cells[FAULTED].world;
    let later = crate::failover::records::NamedCheckpoint {
        capture: dropped.capture + 1,
        ..dropped
    };
    let cut = world.cut_of(later);
    world.record_cut(later, cut);
    if let Some(n) = captured {
        let (label, units) = (first(n), (1 << 20, 1 << 21));
        world.events.push(super::super::Event::Captured {
            n,
            label,
            units,
            cut,
            version: 0,
        });
    }
    let cut = Some(cut);
    world
        .events
        .push(super::super::Event::Activate { tenure, cut });
}

const UNCOMMITTED: Arm = Arm::Timeout { commit: false };
const COMMITTED: Arm = Arm::Timeout { commit: true };

/// `drop_write` returns the drop's position among the owner's actor's writes and the report from the run that left
/// the write uncommitted. A hosted run is a function of its configuration and its arms, so one sweep of the
/// positions serves every test of the process. `drop_write` rejects armed controls on the calling thread even when
/// `FOUND` already holds the result.
fn drop_write() -> (u32, &'static Report) {
    static FOUND: std::sync::OnceLock<(u32, Report)> = std::sync::OnceLock::new();
    refuse_armed_controls();
    let (passes, report) = FOUND.get_or_init(|| {
        let uncommitted: Vec<(u32, Report)> = (0..8)
            .map(|passes| (passes, hosted_drop(UNCOMMITTED, passes, ended)))
            .filter(|(_, report)| {
                let last = versions(report).last().expect("a seeded record");
                last.checkpoint.is_some() && report.shards[FAULTED].blockers == [STALE]
            })
            .collect();
        let [found] = &uncommitted[..] else {
            panic!("one write of the owner's actor is the drop: {uncommitted:?}");
        };
        found.clone()
    });
    (*passes, report)
}

pub(super) fn committed_drop() -> &'static Report {
    static RUN: std::sync::OnceLock<Report> = std::sync::OnceLock::new();
    let (passes, _) = drop_write();
    RUN.get_or_init(|| hosted_drop(COMMITTED, passes, ended))
}

/// The account of the faulted shard's refused load, the last activation of its history that names a cut. The boot
/// tenure loaded the seeded cut, so the account is of a later tenure.
fn refused_account(report: &Report) -> &Preserved {
    let accounts = &report.evidence.accounts[FAULTED];
    let refused = accounts.last().expect("a passing history's accounts");
    let boot = report.shards[FAULTED].recoveries[0].tenure;
    assert!(refused.tenure > boot, "{accounts:?}");
    assert_eq!(refused.served, 0, "{refused:?}");
    refused
}

/// The refused load of the faulted shard dropped nothing, and the shard's history passes: the recorded fault of the
/// certified block that the load read excuses each member of the cut. The seeded cut captured every object of the
/// shard's shape, and the shard's acknowledged INVALIDATEs and its suffix's removal took the others out.
fn assert_excused_with_no_drop(report: &Report) {
    assert_eq!(report.evidence.drops, []);
    let judged = report.shards[FAULTED].judged;
    assert_eq!(judged, Judged::Passed);
    let removed = &report.shards[FAULTED].invalidated;
    let mut members: BTreeSet<u8> = (1..=report.config.shape.objects).collect();
    members.retain(|n| !removed.contains(n));
    assert!(!members.is_empty(), "{removed:?}");
    let refused = refused_account(report);
    let excused: BTreeSet<u8> = refused.excused.iter().map(|(key, _)| key.0).collect();
    assert_eq!(excused, members);
    let counts = (refused.members as usize, refused.excused.len());
    assert_eq!(
        (counts, refused.dropped),
        ((members.len(), members.len()), 0)
    );
}

/// The oracle counted the refused load's drop, of each entry that the seeded cut captured, so the drop and no recorded
/// fault releases the cut.
fn assert_dropped(report: &Report) {
    let refused = refused_account(report);
    let counts = (refused.members, refused.excused.len(), refused.dropped);
    assert_eq!(counts, (0, 0, u32::from(report.config.shape.objects)));
}

#[test]
fn a_hosted_drop_that_commits_behind_an_unknown_reply_is_recorded_and_the_next_incarnation_serves_cold()
 {
    let (passes, unanswered) = drop_write();
    let boot = unanswered.shards[FAULTED].recoveries[0];
    assert_excused_with_no_drop(unanswered);
    assert_eq!(unanswered.shards[FAULTED].recoveries, [boot]);
    for (arm, report) in [
        (COMMITTED, committed_drop()),
        (Arm::Hold, &hosted_drop(Arm::Hold, passes, released)),
        (Arm::Delay, &hosted_drop(Arm::Delay, passes, ended)),
    ] {
        let shard = &report.shards[FAULTED];
        let records = versions(report);
        let stored = &report.evidence.shard_versions[FAULTED].1;
        let at = (records.iter())
            .position(|record| record.checkpoint.is_none())
            .expect("a cleared version");
        let (named, cleared) = (&records[at - 1], &records[at]);
        let emptied = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: accounting("LoadRefusal::StaleWrite cause=Saved"),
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
            refusal: DAMAGED.refusal,
            cause: crate::oracle::LoadCause::Saved,
        };
        assert_eq!(report.evidence.drops, [recorded], "{arm:?}");
        assert_eq!(shard.blockers, [STALE], "{arm:?}");
        let judged = report.shards[FAULTED].judged;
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
fn a_held_drop_that_commits_at_the_host_loops_exit_is_settled_behind_the_drain_and_reopens_cold() {
    let (passes, unanswered) = drop_write();
    let boot = unanswered.shards[FAULTED].recoveries[0];
    let report = hosted_drop(Arm::Hold, passes, drained);
    let shard = &report.shards[FAULTED];
    let records = versions(&report);
    let at = (records.iter())
        .position(|record| record.checkpoint.is_none())
        .expect("a cleared version");
    let (named, cleared) = (&records[at - 1], &records[at]);
    assert_eq!(*cleared, emptied_of(named));
    let refusing = tenure_of(cleared);
    assert!(refusing.a > boot.tenure.a, "the hosts ran at the drop");
    let recorded = Dropped {
        shard: shard.placement.shard,
        tenure: refusing,
        checkpoint: named.checkpoint.expect("the seeded checkpoint"),
        version: report.evidence.shard_versions[FAULTED].1[at],
        refusal: DAMAGED.refusal,
        cause: crate::oracle::LoadCause::Saved,
    };
    assert_eq!(report.evidence.drops, [recorded]);
    assert_eq!(shard.blockers, [STALE]);
    let judged = report.shards[FAULTED].judged;
    assert_eq!(judged, Judged::Passed);
    let [warm, cold] = &shard.recoveries[..] else {
        panic!("{:?}", shard.recoveries);
    };
    assert_eq!(*warm, boot);
    let serving = Tenure {
        g: refusing.g,
        a: refusing.a + 2,
    };
    assert_eq!(
        (cold.tenure, cold.host, cold.sweep),
        (serving, shard.owner, Some((0, 0)))
    );
}

/// The final release commits the parked drop, and the script returns immediately.
#[test]
fn a_parked_drop_released_as_the_script_ends_is_recorded_in_the_report() {
    let (passes, unanswered) = drop_write();
    let boot = unanswered.shards[FAULTED].recoveries[0];
    let report = hosted_drop(Arm::Hold, passes, released_last);
    let records = versions(&report);
    let stored = &report.evidence.shard_versions[FAULTED].1;
    let at = (records.iter())
        .position(|record| record.checkpoint.is_none())
        .expect("a cleared version");
    let (named, cleared) = (&records[at - 1], &records[at]);
    assert_eq!(*cleared, emptied_of(named));
    let recorded = Dropped {
        shard: report.shards[FAULTED].placement.shard,
        tenure: tenure_of(cleared),
        checkpoint: named.checkpoint.expect("the seeded checkpoint"),
        version: stored[at],
        refusal: DAMAGED.refusal,
        cause: crate::oracle::LoadCause::Saved,
    };
    assert_eq!(report.evidence.drops, [recorded]);
    assert_eq!(report.shards[FAULTED].recoveries, [boot]);
    let judged = report.shards[FAULTED].judged;
    assert_eq!(judged, Judged::Passed);
    assert_dropped(&report);
}

#[test]
fn a_drop_that_a_plants_write_commits_behind_the_scripts_end_is_recorded_in_the_report() {
    let (passes, unanswered) = drop_write();
    let boot = unanswered.shards[FAULTED].recoveries[0];
    let report = hosted_drop_of(&twinned(), (Arm::Hold, passes), delayed_last);
    assert!(report.planted, "the plant's write committed");
    let twin = &report.evidence.histories[TWIN as usize].1;
    let [.., before, planted] = &twin[..] else {
        panic!("{twin:?}");
    };
    assert_ne!(before.owner, planted.owner);
    let records = versions(&report);
    let stored = &report.evidence.shard_versions[FAULTED].1;
    let at = (records.iter())
        .position(|record| record.checkpoint.is_none())
        .expect("a cleared version");
    let (named, cleared) = (&records[at - 1], &records[at]);
    assert_eq!(*cleared, emptied_of(named));
    let recorded = Dropped {
        shard: report.shards[FAULTED].placement.shard,
        tenure: tenure_of(cleared),
        checkpoint: named.checkpoint.expect("the seeded checkpoint"),
        version: stored[at],
        refusal: DAMAGED.refusal,
        cause: crate::oracle::LoadCause::Saved,
    };
    assert_eq!(report.evidence.drops, [recorded]);
    assert_eq!(report.shards[FAULTED].recoveries, [boot]);
    assert_dropped(&report);
}

/// The report of a booted fleet whose faulted shard `edit` changed.
fn edited(edit: impl FnOnce(&mut Fleet<'_>, Dropped)) -> Report {
    let config = Config::cold_fallback(1, false);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let fleet = seeded.expect("a recorded topology");
    let _inline = Inline::set();
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        let cell = &fleet.cells[FAULTED];
        let named = cell.world.checkpoint_named();
        let drop = Dropped {
            shard: cell.placement.shard,
            tenure: live[FAULTED].as_ref().expect("the boot tenure").tenure,
            checkpoint: named.expect("the seeded checkpoint"),
            version: 0,
            refusal: DAMAGED.refusal,
            cause: crate::oracle::LoadCause::Saved,
        };
        edit(fleet, drop);
        Ok(())
    });
    ran.expect("a run that ends")
}

#[test]
#[should_panic(expected = "the drop rows of shard")]
fn a_drop_row_that_no_recorded_drop_matches_stops_the_report() {
    let _ = edited(|fleet, drop| {
        let world = &mut fleet.cells[FAULTED].world;
        let (tenure, cause) = (drop.tenure, drop.cause);
        let cut = world.cut_of(drop.checkpoint);
        let row = super::super::Event::Dropped { tenure, cut, cause };
        world.events.push(row);
    });
}

#[test]
#[should_panic(expected = "the drop rows of shard")]
fn a_recorded_drop_with_no_drop_row_stops_the_report() {
    let _ = edited(|fleet, drop| fleet.drops.push(drop));
}

#[test]
fn a_second_copy_of_a_parked_drop_that_a_plants_write_commits_is_no_drop_of_the_attempt() {
    let (passes, unanswered) = drop_write();
    let boot = unanswered.shards[FAULTED].recoveries[0];
    let report = hosted_drop_of(&twinned(), (Arm::Hold, passes), copied_last);
    assert!(report.planted, "the plant's write committed");
    assert_excused_with_no_drop(&report);
    let records = versions(&report);
    let [.., named, last] = records else {
        panic!("{records:?}");
    };
    assert!(named.checkpoint.is_some());
    assert_eq!(*last, emptied_of(named));
    assert_eq!(report.shards[FAULTED].recoveries, [boot]);
    assert_eq!(hosts::expected(&report).rule(), Some(hosts::CHECKPOINT));
}

#[test]
fn a_fallback_that_keeps_the_checkpoint_leaves_the_members_restart_arm_pending() {
    let (passes, _) = drop_write();
    let report = hosted_drop(COMMITTED, passes, |fleet, live, _| {
        fall_back_beside_an_arm(fleet, live, None);
        Ok(())
    });
    assert_eq!(report.evidence.drops.len(), 1);
}

/// A bring-up short of `Live` whose release does not reach the driver fails its run. The cold tenure's device
/// unwinds the next pick, which the release's drain makes inside `settle`: `settle` contains the unwind and
/// returns a custody short of the driver, or the exit `Rerun(Unwound)`, with the fallback's result. The fleet
/// reads the settled exit and custody and fails the settlement, where reading the fallback's result alone passed
/// it and left the supervisor the bring-up's own exit.
#[test]
#[should_panic(expected = "the settlement of a bring-up short of `Live`")]
fn a_settlement_whose_release_unwinds_fails_the_run() {
    let (passes, _) = drop_write();
    let _ = hosted_drop(COMMITTED, passes, |fleet, live, _| {
        let pick = crate::storage::device::sim::Unwind::Pick;
        fall_back_beside_an_arm(fleet, live, Some(pick));
        Ok(())
    });
}

#[test]
fn a_parked_drop_released_behind_the_next_restarts_bump_leaves_no_drop() {
    let (passes, _) = drop_write();
    let report = hosted_drop(Arm::Hold, passes, outrun);
    assert_excused_with_no_drop(&report);
    let records = versions(&report);
    let last = records.last().expect("the bumped record");
    assert!(records.iter().all(|record| record.checkpoint.is_some()));
    assert_eq!(last.attempts, records[records.len() - 2].attempts + 1);
}

#[test]
fn a_parked_drop_behind_another_writers_unnamed_record_leaves_no_drop_and_fails_the_checkpoint_rule()
 {
    let (passes, unanswered) = drop_write();
    let report = hosted_drop(Arm::Hold, passes, altered_ahead);
    assert_excused_with_no_drop(&report);
    let records = versions(&report);
    let [.., named, last] = records else {
        panic!("{records:?}");
    };
    assert_eq!(
        *last,
        ShardRecord {
            standby: None,
            ..emptied_of(named)
        }
    );
    assert_eq!(hosts::expected(&report).rule(), Some(hosts::CHECKPOINT));
    let boot = unanswered.shards[FAULTED].recoveries[0];
    let report = hosted_drop(Arm::Hold, passes, rivalled);
    assert_excused_with_no_drop(&report);
    let records = versions(&report);
    let [.., named, last] = records else {
        panic!("{records:?}");
    };
    assert_eq!(*last, emptied_of(named));
    assert_eq!(report.shards[FAULTED].recoveries, [boot]);
    assert_eq!(report.shards[FAULTED].blockers, [STALE]);
    assert_eq!(hosts::expected(&report).rule(), Some(hosts::CHECKPOINT));
}

#[test]
fn a_cold_sweep_of_a_dropped_cell_counts_an_object_the_cold_tenure_served() {
    let (passes, _) = drop_write();
    const FRESH: u8 = 10;
    assert_eq!(FRESH, Config::cold_fallback(1, false).shape.objects + 2);
    let again = |script: Script| {
        let report = hosted_drop(COMMITTED, passes, script);
        let [.., cold, again] = &report.shards[FAULTED].recoveries[..] else {
            panic!("{:?}", report.shards[FAULTED].recoveries);
        };
        assert_eq!((cold.tenure, cold.sweep), (again.tenure, Some((0, 0))));
        (again.sweep, ACCOUNTED.with(std::cell::Cell::get))
    };
    let refilled = again(|fleet, live, _| {
        refill(fleet, live, FRESH);
        sweep_again(fleet, live)
    });
    let one_served = (Some((0, 1)), false);
    assert_eq!(refilled, one_served, "the sweep counts the served object");
    let (refused, _) = again(|fleet, live, _| {
        fleet.refuse_sweep = Some(1);
        let swept = sweep_again(fleet, live);
        fleet.refuse_sweep = None;
        swept
    });
    assert_eq!(refused, None, "one refused GET among the misses");
    let captured = again(|fleet, live, _| {
        refill(fleet, live, FRESH);
        refill(fleet, live, FRESH + 1);
        activate_a_later_cut(fleet, live, Some(FRESH));
        sweep_again(fleet, live)
    });
    assert_eq!(
        captured,
        (Some((1, 1)), true),
        "the captured object, and no count of the object served beside it"
    );
    let recut = again(|fleet, live, _| {
        activate_a_later_cut(fleet, live, None);
        sweep_again(fleet, live)
    });
    assert_eq!(recut, (Some((0, 0)), true), "a cut that captured nothing");
}

type Judgment = Result<(), crate::oracle::Verdict>;

struct Cleared {
    report: Report,
    refusing: Tenure,
    serving: Tenure,
    steps: Vec<crate::oracle::ownership::Step>,
    ownership: Judgment,
    retention: Vec<(crate::oracle::LoadCause, Judgment)>,
}

fn clock_cleared() -> Cleared {
    use super::super::Event;
    use crate::oracle::LoadCause::{Clock, Limit, Saved};
    let config = Config::cold_fallback(1, false);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut judged = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let fill = fleet.config.shape.objects + 1;
        fleet.send(live, FAULTED, fill, Purpose::Sweep);
        fleet.drain(live)?;
        fleet.clock_clear = Some(FAULTED);
        let serving = live[FAULTED].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        fleet.run_hosts(live, slots)?;
        let world = &mut fleet.cells[FAULTED].world;
        let drops: Vec<usize> = (world.events.iter().enumerate())
            .filter(|(_, event)| matches!(event, Event::Dropped { .. }))
            .map(|(at, _)| at)
            .collect();
        let [at] = drops[..] else {
            panic!("one recorded drop event: {drops:?}");
        };
        let Event::Dropped {
            cause: original, ..
        } = world.events[at]
        else {
            panic!("a drop event at {at}");
        };
        assert_eq!(original, Clock, "the cause the run's own event holds");
        let untouched = world.judged_history().map(|_| ());
        let mut retention = Vec::new();
        for compared in [Saved, Limit, original] {
            if let Event::Dropped { cause, .. } = &mut world.events[at] {
                *cause = compared;
            }
            if compared != original {
                retention.push((compared, world.judged_history().map(|_| ())));
            }
        }
        retention.push((original, untouched));
        let steps = world.steps.borrow().list.clone();
        judged = Some((steps, world.ownership(), retention));
        Ok(())
    });
    let report = ran.expect("a run that ends");
    let (steps, ownership, retention) = judged.expect("a script that ran");
    let shard = &report.shards[FAULTED];
    assert_eq!(shard.blockers, ["Unloadable(Unrestorable)"]);
    let records = versions(&report);
    let stored = &report.evidence.shard_versions[FAULTED].1;
    let at = (records.iter())
        .position(|record| record.checkpoint.is_none())
        .expect("a cleared version");
    let (named, emptied) = (&records[at - 1], &records[at]);
    let clocked = FellBack {
        refusal: crate::storage::LoadRefusal::Unrestorable,
        ..DAMAGED
    };
    assert_eq!(*emptied, hosts::emptied(named, clocked));
    assert_eq!(stored[at], stored[at - 1] + 1);
    let certified = named.ancestry.as_slice()[0];
    assert!(certified.certified > certified.start);
    let refusing = tenure_of(emptied);
    assert_eq!(refusing, tenure_of(named));
    let recorded = Dropped {
        shard: shard.placement.shard,
        tenure: refusing,
        checkpoint: named.checkpoint.expect("the seeded checkpoint"),
        version: stored[at],
        refusal: clocked.refusal,
        cause: Clock,
    };
    assert_eq!(report.evidence.drops, [recorded]);
    let serving = Tenure {
        g: refusing.g,
        a: refusing.a + 2,
    };
    let [warm, cold] = &shard.recoveries[..] else {
        panic!("{:?}", shard.recoveries);
    };
    assert!(warm.tenure.a < refusing.a);
    assert!(
        warm.sweep
            .is_some_and(|(eligible, served)| eligible > 0 && served == eligible)
    );
    assert_eq!(
        (cold.tenure, cold.host, cold.sweep),
        (serving, shard.owner, Some((0, 0)))
    );
    let owner = shard.owner;
    assert!(
        report
            .activated(shard.placement.shard)
            .contains(&(refusing, owner))
    );
    assert!(
        report
            .activated(shard.placement.shard)
            .contains(&(serving, owner))
    );
    assert!(
        records[at..]
            .iter()
            .all(|record| record.checkpoint.is_none())
    );
    assert!(report.evidence.settle[FAULTED].serving);
    assert_eq!((report.takeovers, report.crashes), (0, 0));
    Cleared {
        report,
        refusing,
        serving,
        steps,
        ownership,
        retention,
    }
}

#[test]
fn control_a_clear_committed_behind_a_load_refused_for_the_clock_fails_the_checkpoint_rule() {
    use crate::oracle::LoadCause::{Limit, Saved};
    let checkpoint = "a shard record dropped or replaced its named checkpoint";
    assert_eq!(checkpoint, hosts::CHECKPOINT);
    let report = clock_cleared().report;
    let failed = hosts::expected(&report);
    assert!(
        matches!(&failed, Verdict::Fail(rule, _) if *rule == checkpoint),
        "{failed:?}"
    );
    for cause in [Saved, Limit] {
        let mut counted = report.clone();
        counted.evidence.drops[0].cause = cause;
        let account = counted.evidence.drops[0].account();
        re_accounted(&mut counted, account.expect("a cause that drops"));
        counted.verdicts = counted.judged();
        let admitted = hosts::expected(&counted);
        assert_eq!(
            admitted,
            Verdict::Unrun(hosts::SUFFIX_RESTORED),
            "{cause:?}"
        );
    }
}

#[test]
fn control_a_clear_committed_behind_a_load_refused_for_the_clock_loses_the_refusing_tenures_retained_set()
 {
    use crate::oracle::LoadCause::{Clock, Limit, Saved};
    let lost = "a retained entry outside every damage set was lost on host loss";
    let cleared = clock_cleared();
    let judged = cleared.report.shards[FAULTED].judged;
    assert_eq!(judged, Judged::Violated(lost));
    let retained = cleared.report.judged().retained;
    assert_eq!(retained.rule(), Some(lost));
    let rules: Vec<_> = (cleared.retention.iter())
        .map(|(cause, judged)| {
            let violated = judged.as_ref().err().and_then(|verdict| verdict.violated());
            (*cause, violated.map(|(_, rule)| rule))
        })
        .collect();
    assert_eq!(rules, [(Saved, None), (Limit, None), (Clock, Some(lost))]);
    assert!(
        cleared.retention[..2]
            .iter()
            .all(|(_, judged)| judged.is_ok())
    );
}

#[test]
fn control_a_clear_committed_behind_a_load_refused_for_the_clock_fails_the_monitor_at_the_cold_recovery()
 {
    use crate::oracle::LoadCause::{Clock, Limit, Saved};
    use crate::oracle::ownership::{O3, Step, judge};
    let recovered =
        "a successor recovered from a cut other than the one its volume last made durable";
    assert_eq!(recovered, O3);
    let cleared = clock_cleared();
    let (refusing, serving) = (cleared.refusing, cleared.serving);
    let drops = (cleared.steps.iter().enumerate()).filter_map(|(at, step)| match step {
        Step::Dropped { tenure, cut, cause } => Some((at, (*tenure, *cause), *cut)),
        _ => None,
    });
    let drops: Vec<_> = drops.collect();
    let [(drop_at, by, cut)] = drops[..] else {
        panic!("{:?}", cleared.steps);
    };
    assert_eq!(by, (refusing, Clock));
    let durable = Some(cut);
    let fenced = Step::Fenced {
        tenure: refusing,
        durable,
    };
    assert!(cleared.steps[..drop_at].contains(&fenced));
    let refused = Step::Recovered {
        tenure: refusing,
        cut: durable,
    };
    assert!(cleared.steps[..drop_at].contains(&refused));
    let cold = Step::Recovered {
        tenure: serving,
        cut: None,
    };
    let cold_at = (cleared.steps.iter()).position(|step| *step == cold);
    let cold_at = cold_at.expect("the cold recovery's step");
    assert!(drop_at < cold_at);
    let cutless = Step::Fenced {
        tenure: serving,
        durable: None,
    };
    assert!(cleared.steps[drop_at..cold_at].contains(&cutless));
    let Err(crate::oracle::Verdict::Violation(violation)) = &cleared.ownership else {
        panic!("{:?}", cleared.ownership);
    };
    assert_eq!(
        (violation.rule.text(), violation.op.0 as usize),
        (recovered, cold_at)
    );
    for cause in [Saved, Limit] {
        let mut counted = cleared.steps.clone();
        counted[drop_at] = Step::Dropped {
            tenure: refusing,
            cut,
            cause,
        };
        assert_eq!(judge(&counted), Ok(()), "{cause:?}");
    }
}

#[test]
fn the_agent_receives_a_starting_status_and_a_short_bring_up_s_held_final_status_in_their_volume_s_order()
 {
    use crate::failover::report::{Ended, Phase};
    use crate::host::link::Run;
    let config = Config::cold_fallback(1, false);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.alarms.scripted = true;
    let _inline = Inline::set();
    let mut watched = Vec::new();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let fill = fleet.config.shape.objects + 1;
        fleet.send(live, FAULTED, fill, Purpose::Sweep);
        fleet.drain(live)?;
        fleet.clock_clear = Some(FAULTED);
        let member = fleet.cells[FAULTED].holder;
        fleet.hosts[member].watch = Some(fleet.cells[FAULTED].placement.volume);
        let serving = live[FAULTED].as_mut().expect("the boot tenure");
        serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
        fleet.run_hosts(live, slots)?;
        watched.clone_from(&fleet.hosts[member].watched);
        Ok(())
    });
    let report = ran.expect("a run that ends");
    let shard = &report.shards[FAULTED];
    assert_eq!(shard.blockers, ["Unloadable(Unrestorable)"]);
    // Every status of the volume the agent's turns received, in order: its turn, its run and its phase.
    let received: Vec<(u64, Run, Phase)> = (watched.iter())
        .map(|(turn, status)| (*turn, status.run(), status.phase))
        .collect();
    let mut runs: Vec<Run> = Vec::new();
    for (_, run, _) in &received {
        if !runs.contains(run) {
            runs.push(*run);
        }
    }
    let [boot, rerun, cold] = runs[..] else {
        panic!("three runs of the volume: {received:?}");
    };
    assert!(boot.1 < rerun.1 && rerun.1 < cold.1, "{received:?}");
    let ordered = received.windows(2).all(|pair| pair[0].1.1 <= pair[1].1.1);
    assert!(
        ordered,
        "no status of an older run follows a newer run's: {received:?}"
    );
    let of = |run: Run| -> Vec<(u64, Phase)> {
        let own = received.iter().filter(|(_, of, _)| *of == run);
        own.map(|(turn, _, phase)| (*turn, *phase)).collect()
    };
    let serves = |(_, phase): &(u64, Phase)| *phase == Phase::Serving;
    let served = of(boot);
    let (stopped_at, _) = *served.last().expect("the boot run's statuses");
    assert!(served.iter().all(serves), "{received:?}");
    let own = of(rerun);
    let phases: Vec<Phase> = own.iter().map(|(_, phase)| *phase).collect();
    assert_eq!(phases, [Phase::Starting, Phase::Held], "{received:?}");
    assert_eq!(
        own[0].0,
        stopped_at + 1,
        "the rerun starts one turn behind the boot run's last status: {received:?}"
    );
    assert!(own[0].0 < own[1].0, "{own:?}");
    // The cold incarnation: one `Starting` status, then its service.
    let rank = |phase: Phase| match phase {
        Phase::Starting => 0,
        Phase::Serving => 1,
        phase => panic!("a status of the cold incarnation in {phase:?}: {received:?}"),
    };
    let ranks: Vec<u8> = of(cold).iter().map(|(_, phase)| rank(*phase)).collect();
    assert!(ranks.is_sorted(), "{received:?}");
    let count = |of: u8| ranks.iter().filter(|rank| **rank == of).count();
    assert_eq!(count(0), 1, "{received:?}");
    assert!(count(1) > 0, "{received:?}");
    let first = |run, phase: Phase| {
        let found =
            (watched.iter()).find(|(_, status)| (status.run(), status.phase) == (run, phase));
        *found.expect("a status the order holds")
    };
    // The `Starting` status is the one `begin` published: no tenure, no entry and the label of the run ahead.
    let (_, starting) = first(rerun, Phase::Starting);
    assert_eq!(
        (starting.tenure, starting.target, starting.entry),
        (None, None, None)
    );
    assert_eq!(starting.ended, Some(Ended::Rerun));
    // The held final status is the one the bring-up's end handed over, of the tenure the rerun acquired.
    let (held_at, held) = first(rerun, Phase::Held);
    let target = held.target.expect("a held final status names its target");
    let refusing = owners::tenure_at(target);
    assert!(
        report
            .activated(shard.placement.shard)
            .contains(&(refusing, shard.owner))
    );
    assert_eq!((held.tenure, held.ended), (None, Some(Ended::Held)));
    assert!(held.entry.is_some_and(|entry| entry.held_load()));
    assert!(own[0].0 < held_at);
    // What the agent made of the turn: it ends the turn of the held final status on that status, so its host
    // reads held, which the fleet lists for each shard the host holds. No report seals inside the turns the
    // latch stands in this run, where the cold incarnation starts inside one report period.
    let held_shard = shard.placement.shard.get();
    assert!(
        report.hosts.exempt.contains(&held_shard),
        "the host of the held bring-up never read held: {:?}",
        report.hosts.exempt
    );
}

/// The held final status that the settlement alone publishes reaches the host's agent through the volume's cell.
/// On the cold-fallback fleet the faulted cell's saved state is damaged on a trusted clock, so the rerun's
/// bring-up ends short of `Live` with the verdict to drop the checkpoint: `serve::ended_short` withholds the held
/// final status, and the settlement's fallback issues the clear. Where the clear is not sent, a definite
/// refusal, the fallback did not commit, and `settle` releases the withheld status to the volume's cell: the
/// agent of the owner's host receives it once, under the refusing run, with the held-load entry, the exit label
/// `held` and the target of the tenure that run acquired. Where the store acknowledges the clear, the bring-up
/// fell back and nothing was held: the agent receives no `Held` status of that run. The watch starts behind the
/// boot and ahead of the refusing rerun, which its `Starting` status names.
#[test]
fn the_agent_receives_the_held_final_status_a_refused_clear_releases_and_none_behind_an_acknowledged_clear()
 {
    use crate::failover::report::{Ended, Phase};
    use crate::storage::warm_sim::{block_unit, region};
    let (passes, _) = drop_write();
    for arm in [Arm::Unsent, Arm::Pass] {
        let config = Config::cold_fallback(1, false);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.alarms.scripted = true;
        let _inline = Inline::set();
        let mut watched = Vec::new();
        let mut activated = Vec::new();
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
            fleet.hosts[member].watch = Some(fleet.cells[FAULTED].placement.volume);
            let serving = live[FAULTED].as_mut().expect("the boot tenure");
            serving.duty_exit = Some(crate::host::Exit::Rerun(crate::host::Rerun::Withdrawn));
            let ran = fleet.run_hosts(live, slots);
            // The agents' next turn takes what the settlement left in the volume's cell, ahead of any start
            // the host loop would make behind it.
            fleet.turn(live);
            watched.clone_from(&fleet.hosts[member].watched);
            let own = fleet.activations.iter().filter(|(of, ..)| *of == FAULTED);
            activated = own.map(|&(_, tenure, _, _)| tenure).collect();
            ran
        });
        let report = ran.expect("a run that ends");
        let starting = (watched.iter()).find(|(_, status)| status.phase == Phase::Starting);
        let (_, starting) =
            starting.unwrap_or_else(|| panic!("{arm:?}: the rerun's Starting status"));
        assert_eq!(starting.ended, Some(Ended::Rerun), "{arm:?}");
        let rerun = starting.run();
        // The held final status carries the held-load entry, which no status the fleet builds for a hold does.
        let held: Vec<_> = (watched.iter())
            .filter(|(_, status)| status.run() == rerun && status.phase == Phase::Held)
            .filter(|(_, status)| status.entry.is_some_and(|entry| entry.held_load()))
            .collect();
        let seen: Vec<_> = (watched.iter())
            .map(|(turn, status)| (*turn, status.run(), status.phase))
            .collect();
        if arm == Arm::Pass {
            let [drop] = &report.evidence.drops[..] else {
                panic!("the acknowledged clear: {:?}", report.evidence.drops);
            };
            assert_eq!(drop.shard, report.shards[FAULTED].placement.shard);
            assert!(activated.contains(&drop.tenure), "{activated:?}");
            assert!(
                held.is_empty(),
                "an acknowledged clear holds nothing: {seen:?}"
            );
            continue;
        }
        let [(_, held)] = held[..] else {
            panic!("one held final status of the refusing run: {seen:?}");
        };
        let target = held.target.expect("a held final status names its target");
        let refusing = owners::tenure_at(target);
        assert!(activated.contains(&refusing), "{activated:?}");
        assert_eq!((held.tenure, held.ended), (None, Some(Ended::Held)));
        assert!(held.entry.is_some_and(|entry| entry.held_load()));
        assert_excused_with_no_drop(&report);
    }
}
