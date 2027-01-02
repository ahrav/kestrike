//! The dependency-fault scenarios of the fleet world: a control-plane outage across a host loss, and the
//! reconciler's store outage and latency across a standby loss, each judged by its contract, the requests its
//! faulted actors sent and its recovery after the heal, with the planted controls of the request bounds and of the
//! recovery judgment.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use super::degraded::{FAULT_ROUNDS, Kind, Plane, Tick};
use super::faults::{
    Action, Close, Effect, Episode, Faults, RECOVERY_ROUNDS, Reach, Trigger, Window,
};
use super::hosts;
use super::oracles;
use super::reconcile::{Edit, Repair, Stepped};
use super::repair_tests::{planted, taken};
use super::*;
use crate::failover::retire::Target;
use crate::failover::standbys::{Need, Zone};
use crate::failover::zone_loop::actuate::{self, Reason};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::Blocker;
use crate::failover::zone_loop::tests::world::Event;
use crate::net::ownership::Shard;
use crate::storage::store::sim::{Arm, Counts, Faulted, Sent, Shared};

const H0: u64 = 1001;
const H5: u64 = 1006;

/// The shared run of `config`, which passes with every named verdict passing.
fn passing(config: &Config) -> Report {
    let report = super::volume_tests::passing(config);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(*verdict, Verdict::Pass, "{name}");
    }
    report
}

fn plane(report: &Report) -> &Plane {
    match report.degraded.planes.as_slice() {
        [plane] => plane,
        planes => panic!("one control-plane window, not {planes:?}"),
    }
}

/// The rule of the dependency-fault judgment `report` fails.
pub(super) fn judged(report: &Report) -> Option<&'static str> {
    oracles::degraded(report).and_then(|verdict| verdict.rule())
}

/// The rule and the place of the dependency-fault judgment `report` fails.
#[track_caller]
pub(super) fn failed_at(report: &Report) -> (&'static str, String) {
    match oracles::degraded(report) {
        Some(Verdict::Fail(rule, at)) => (rule, at),
        other => panic!("a failed judgment: {other:?}"),
    }
}

/// The witness `report` lacks.
pub(super) fn unrun(report: &Report) -> Option<&'static str> {
    match hosts::expected(report) {
        Verdict::Unrun(witness) => Some(witness),
        _ => None,
    }
}

/// The actor id of the `small` layout's reconciler.
fn reconciler() -> u32 {
    Placing::SMALL_PARTITIONS.len() as u32
}

/// Adds `reads` reads and `writes` writes on `key` to tick `at` of `report` and to the counts of the store window's
/// span that holds the tick's round, so the tick's requests and the span's stay equal.
fn send(report: &mut Report, at: usize, key: Key, (reads, writes): (u64, u64)) {
    let add = |sent: &mut Sent| {
        sent.reads += reads;
        sent.writes += writes;
    };
    let tick = &mut report.degraded.ticks[at];
    match tick.sent.iter_mut().find(|(of, _)| *of == key) {
        Some((_, sent)) => add(sent),
        None => {
            tick.sent.push((key, Sent::default()));
            add(&mut tick.sent.last_mut().expect("the pushed entry").1);
        }
    }
    let (round, actor) = (tick.round, tick.actor);
    for window in &mut report.degraded.windows {
        if round < window.fired {
            continue;
        }
        match &mut window.close {
            Close::Open => {}
            Close::Ended { counts, .. } => add(counts.entry((actor, key)).or_default()),
            Close::Healed {
                round: healed,
                counts,
                after,
            } => {
                if round < *healed {
                    add(counts.entry((actor, key)).or_default());
                }
                if let Some(after) = after.as_mut()
                    && round < *healed + RECOVERY_ROUNDS
                {
                    add(after.entry((actor, key)).or_default());
                }
            }
        }
    }
}

/// Fits the reconcilers' log of `report` to its ticks after an alteration that removed ticks: the outcome rows of
/// the removed ticks leave the log, and its reservations and releases are the rows left that advanced.
fn relog(report: &mut Report) {
    let ticks = &report.degraded.ticks;
    let ticked = |row: &Stepped| {
        let mut ticks = ticks.iter();
        ticks.any(|tick| (tick.round, tick.actor) == (row.round, row.actor))
    };
    report.recon.outcomes.retain(ticked);
    let advanced = |report: &Report, kind: Kind| {
        let rows = report.recon.outcomes.iter();
        let rows = rows.filter(|row| row.advanced() && row.planned().0 == kind);
        rows.count() as u32
    };
    report.recon.reservations = advanced(report, Kind::Reserve);
    report.recon.releases = advanced(report, Kind::Release);
}

#[test]
fn an_overdue_line_that_moves_to_another_host_of_its_shard_fails_the_unplanned_rule() {
    use crate::failover::zone_loop::plan::Step;
    let mut report = passing(&Config::store_outage(1));
    let at = tick_at(&report, |tick| tick.actuated);
    let shard = report.shards[0].placement.shard;
    let line = |host: Host| Step::ReleaseAttach { shard, host };
    let owner = report.shards[0].owner;
    let mut others = report.shards.iter().map(|of| of.owner);
    let other = others.find(|&host| host != owner).expect("two owners");
    let [own, other] = [line(owner), line(other)];
    let (round, actor) = {
        let tick = &mut report.degraded.ticks[at];
        tick.overdue.push(own);
        (tick.round, tick.actor)
    };
    let fence = actuate::Verdict::Alarm(Reason::Fence);
    let row = |step: Step, verdict: actuate::Verdict| Stepped {
        round,
        actor,
        step,
        verdict,
        sent: false,
    };
    let judged = |row: Stepped| {
        let mut logged = report.clone();
        logged.recon.outcomes.push(row);
        match oracles::unplanned(&logged) {
            None => true,
            Some(Verdict::Fail(rule, _)) if rule == oracles::UNPLANNED => false,
            other => panic!("{other:?}"),
        }
    };
    let waits = actuate::Verdict::Wait(Reason::Settling);
    let rows = [row(own, fence), row(other, fence), row(own, waits)];
    assert_eq!(rows.map(judged), [true, false, false]);
}

/// What the unplanned rule names when the dependency-fault judgment of `report` fails by it.
fn unplanned(report: &Report) -> Option<String> {
    match oracles::degraded(report) {
        Some(Verdict::Fail(rule, at)) if rule == oracles::UNPLANNED => Some(at),
        _ => None,
    }
}

/// Tick `at` of `report` as the unplanned rule names it.
fn place(report: &Report, at: usize) -> String {
    let tick = &report.degraded.ticks[at];
    format!("round {} actor {}", tick.round, tick.actor)
}

/// The positions in the reconcilers' log of the outcome rows of tick `at` of `report`: those of its round and actor.
fn rows_of(report: &Report, at: usize) -> Vec<usize> {
    let tick = &report.degraded.ticks[at];
    let rows = report.recon.outcomes.iter().enumerate();
    let of_tick = rows.filter(|(_, row)| (row.round, row.actor) == (tick.round, tick.actor));
    of_tick.map(|(row, _)| row).collect()
}

/// A plan step of `kind` for shard `shard`. It names H5 as its host and as the owner of a target at generation 1:
/// a tick logs a step's kind and shard, and the judgments read no more of an outcome row's step.
fn step(kind: Kind, shard: u32) -> Step {
    let shard = Shard::new(shard).expect("a shard");
    let host = crate::failover::records::Host::new(H5).expect("a host");
    let generation = crate::net::ownership::ShardGeneration::new(1).expect("a generation");
    let target = Target {
        generation,
        owner: host,
        attempts: 0,
    };
    match kind {
        Kind::Reserve => Step::Reserve {
            shard,
            host,
            target,
        },
        Kind::RecordAttach => Step::RecordAttach {
            shard,
            host,
            target,
        },
        Kind::Attach => Step::Attach {
            shard,
            host,
            target,
        },
        Kind::Designate => Step::Designate {
            shard,
            host,
            target,
        },
        Kind::Release => Step::Release {
            shard,
            host,
            target,
        },
        Kind::End => Step::End {
            shard,
            host,
            fenced: false,
        },
        Kind::Detach => Step::Detach { shard, host },
        Kind::ReleaseAttach => Step::ReleaseAttach { shard, host },
        Kind::Replace => Step::Replace {
            shard,
            target,
            host: None,
        },
    }
}

/// Adds a step of `kind` for shard `shard` to tick `at` of `report`, with the outcome row of `verdict` that bears it
/// out, behind the tick's other rows.
fn plan(report: &mut Report, at: usize, (kind, shard): (Kind, u32), verdict: actuate::Verdict) {
    let tick = &mut report.degraded.ticks[at];
    tick.steps.push((kind, shard));
    report.recon.outcomes.push(Stepped {
        round: tick.round,
        actor: tick.actor,
        step: step(kind, shard),
        verdict,
        sent: false,
    });
}

/// Adds an `End` for shard `shard` that the plan of tick `at` of `report` refused, with the outcome row that bears
/// it out behind the tick's other rows: an `Alarm(Binding)`, the verdict `ZoneLoop::actuate` returns for one.
fn refuse(report: &mut Report, at: usize, shard: u32) {
    let tick = &mut report.degraded.ticks[at];
    tick.refused.push((Kind::End, shard));
    report.recon.outcomes.push(Stepped {
        round: tick.round,
        actor: tick.actor,
        step: step(Kind::End, shard),
        verdict: actuate::Verdict::Alarm(Reason::Binding),
        sent: false,
    });
}

/// Removes each step of `kind` for shard `shard` from the ticks of `report` that satisfy `of`, with the outcome rows
/// of those steps.
fn unplan(report: &mut Report, step: (Kind, u32), of: impl Fn(&Tick) -> bool) {
    for tick in report.degraded.ticks.iter_mut().filter(|tick| of(tick)) {
        tick.steps.retain(|held| *held != step);
        let at = (tick.round, tick.actor);
        let rows = &mut report.recon.outcomes;
        rows.retain(|row| (row.round, row.actor) != at || row.planned() != step);
    }
}

/// The index of the first tick of `report` that satisfies `found`.
fn tick_at(report: &Report, found: impl Fn(&Tick) -> bool) -> usize {
    let at = report.degraded.ticks.iter().position(found);
    at.expect("a tick of the run")
}

/// Asserts that each tick of `report` sent on each key exactly the reads and writes [`Tick::allowed`] gives it, and,
/// when its survey's census read passed its reach, on every key of its zone's census and of its shards' records,
/// volume records, receipts and coverage page 0, so the table of intended operations holds no request the production
/// loop does not send. A tick whose census read an outage stopped sends that read alone. A release of an attach
/// entry in a plan waits for its two settled listings, `detach_settle_us` apart, and sends its requests on the tick
/// that finds them settled: a tick whose plan holds releases sends the requests of its survey and of its other
/// steps, with those of the releases that ran.
fn exact(report: &Report) {
    for tick in &report.degraded.ticks {
        // The tick with each subset of its releases left waiting.
        let releases: Vec<usize> = (0..tick.steps.len())
            .filter(|at| tick.steps[*at].0 == Kind::ReleaseAttach)
            .collect();
        let waiting: Vec<Tick> = (0..1u32 << releases.len())
            .map(|held| {
                let mut some = tick.clone();
                let mut at = 0;
                some.steps.retain(|_| {
                    let place = releases.iter().position(|of| *of == at);
                    at += 1;
                    place.is_none_or(|place| held & (1 << place) == 0)
                });
                some
            })
            .collect();
        let marks: Vec<usize> = (0..tick.fenced.len())
            .filter(|at| tick.fenced[*at].0 == Kind::ReleaseAttach)
            .collect();
        let waiting: Vec<Tick> = (waiting.iter())
            .flat_map(|some| {
                (0..1u32 << marks.len()).map(|held| {
                    let mut some = some.clone();
                    let mut at = 0;
                    some.fenced.retain(|_| {
                        let place = marks.iter().position(|of| *of == at);
                        at += 1;
                        place.is_none_or(|place| held & (1 << place) == 0)
                    });
                    some
                })
            })
            .collect();
        let sent = |key: &Key| {
            let found = tick.sent.iter().find(|(of, _)| of == key);
            found.map_or((0, 0), |(_, sent)| (sent.reads, sent.writes))
        };
        let census = Key::Standbys(Zone(tick.zone));
        let stopped = (tick.sent.iter()).any(|(key, sent)| *key == census && sent.stopped > 0);
        if stopped {
            let only: Vec<Key> = tick.sent.iter().map(|(key, _)| *key).collect();
            assert_eq!(only, [census], "round {}", tick.round);
            assert_eq!(sent(&census), (1, 0), "round {}", tick.round);
            continue;
        }
        let shards = tick
            .shards
            .iter()
            .map(|shard| Shard::new(*shard).expect("a shard"));
        let records = shards.flat_map(|shard| {
            [
                Key::Shard(shard),
                Key::Replacement(shard),
                Key::Page(shard, 0),
            ]
        });
        let volumes = tick.volumes.iter().map(|(volume, _)| Key::Volume(*volume));
        let named = [census].into_iter().chain(records).chain(volumes);
        for key in named.chain(tick.sent.iter().map(|(key, _)| *key)) {
            let place = format!("round {} {key:?}: {:?}", tick.round, tick.steps);
            let sent = Some(sent(&key));
            assert!(
                waiting.iter().any(|some| some.allowed(&key) == sent),
                "{place}: {sent:?}"
            );
        }
    }
}

/// H5, standby of s2 and s4, crashes; once the loop reserved a replacement standby, zone 1's control plane goes
/// down, and H0 crashes inside the outage. While the plane is down at least one standby the volume
/// records enroll takes one of H0's shards over through the hosts' own detectors and the store, and neither lost
/// host takes a shard over. The zone loop ticks inside the outage, its status reads its instance and volume
/// listings incomplete on every tick, it names `LossUnconfirmed` for s2's need on a tick inside the outage, plans
/// no step but the release of a census slot whose host took its shard over, sends no call, designates no host, and
/// takes one instance listing and one volume listing a tick; no attach, detach or create reaches the zone double,
/// and the census keeps every entry except a slot whose host became the shard's owner. The first recovery window
/// holds the listings of one tick.
/// After the heal the loop attaches a fresh host for s2, which takes it over warm, designates a standby for each
/// other need, and every shard ends served with an enrolled standby within the settle bound. Every tick of the run
/// sends on each record exactly the requests of its survey and of its plan's steps, the reserve, record-attach,
/// attach, designate, release and end steps of the repair among them. Fleet oracles F1, F2, F4, F5 and F7 and every
/// other verdict pass.
#[test]
fn a_control_plane_outage_over_a_host_loss_takes_over_by_enrolled_standbys_and_repairs_after_the_heal()
 {
    a_control_plane_outage_over_a_host_loss_takes_over_by_enrolled_standbys_and_repairs_after_the_heal_on(1);
}

pub(super) fn a_control_plane_outage_over_a_host_loss_takes_over_by_enrolled_standbys_and_repairs_after_the_heal_on(
    root: u64,
) {
    let report = passing(&Config::plane_outage(root));
    let plane = plane(&report);
    let healed = plane.healed.expect("the outage healed");
    assert!(healed - plane.fired >= FAULT_ROUNDS);
    let close = plane.at_close.as_ref().expect("the heal's reading");
    assert_eq!(plane.at_fire.taken, 0);
    assert_eq!(
        close.taken, 0,
        "no takeover returned its session inside the outage: each takeover of H0's shards waits for the fence's \
         mark of H0's entry, which the loop writes once the heal completes its listings"
    );
    let end = plane.at_end.as_ref().expect("the run's final reading");
    assert!(
        end.taken > close.taken,
        "a takeover returned its session after the heal"
    );
    assert!(
        taken(&report)
            .iter()
            .all(|&(_, host)| host != H0 && host != H5)
    );
    let mutating = |event: &&Event| matches!(event, Event::Attach(..) | Event::Detach(..));
    assert_eq!(plane.during.iter().filter(mutating).count(), 0);
    assert_eq!((plane.at_fire.creates, close.creates), (0, 0));
    assert_eq!(plane.refused, 0, "the loop sent no call during the outage");
    let outage = plane.fired..healed;
    let inside = |tick: &&Tick| tick.zone == plane.zone && outage.contains(&tick.round);
    let planned = report.degraded.ticks.iter().filter(inside);
    assert_eq!(planned.clone().count(), plane.ticks as usize);
    let released: Vec<(Kind, u32)> = planned.flat_map(|tick| tick.steps.clone()).collect();
    assert!(
        released.iter().all(|(kind, _)| *kind == Kind::Release),
        "the loop planned census releases alone during the outage: {released:?}"
    );
    for (_, shard) in &released {
        let owner = close.owners.iter().find(|(of, _)| of == shard);
        let slot = plane.at_fire.census.iter().find(|(of, _)| of == shard);
        assert!(
            owner.is_some() && owner == slot,
            "the released slot's host owns shard {shard} at the heal"
        );
    }
    assert!(plane.ticks >= 1 && plane.complete.len() == plane.ticks as usize);
    assert!(
        plane
            .complete
            .iter()
            .all(|listed| *listed == (false, false)),
        "each status of the outage reads its instance and volume listings incomplete"
    );
    let listings = |events: &[Event], kind: Event| events.iter().filter(|of| **of == kind).count();
    assert_eq!(
        listings(&plane.during, Event::Instances),
        plane.ticks as usize
    );
    assert_eq!(
        listings(&plane.during, Event::Volumes),
        plane.ticks as usize
    );
    let deferred = oracles::named(&report, Blocker::LossUnconfirmed, outage);
    assert!(
        deferred.contains(&3),
        "s2's need waits: {:?}",
        report.recon.runs
    );
    let after_loss = || report.recon.designations.iter().filter(|d| d.after_loss);
    assert!(after_loss().count() >= 2);
    assert!(
        after_loss().all(|d| d.round >= healed),
        "no designation inside the outage"
    );
    let fresh: Vec<_> = after_loss()
        .filter(|d| d.repair == Repair::Need(Need::Fresh))
        .collect();
    assert_eq!(fresh.iter().map(|d| d.shard).collect::<Vec<_>>(), [3]);
    assert!(
        taken(&report).contains(&(3, fresh[0].host)),
        "the fresh host took s2 over"
    );
    let last = report.shards[2].recoveries.last().expect("s2's last load");
    assert_eq!(last.host.get(), fresh[0].host);
    assert!(
        last.sweep
            .is_some_and(|(of, served)| of > 0 && of == served)
    );
    assert!(!plane.at_fire.census.is_empty());
    let kept = |entry: &(u32, u64)| close.census.contains(entry) || close.owners.contains(entry);
    assert!(plane.at_fire.census.iter().all(kept));
    assert_eq!(report.evidence.volumes.volume_writes, 0);
    assert!(report.evidence.settled.iter().all(|settled| settled.served));
    assert!(report.recon.settle.and_then(|phase| phase.turns).is_some());
    let first = plane.first.as_ref().expect("the first recovery window");
    assert_eq!(
        listings(first, Event::Instances),
        1,
        "the first recovery window holds one tick and not the tick of the round it closes in"
    );
    let ticks = &report.degraded.ticks;
    assert!(ticks.iter().all(|tick| tick.over() == Ok(None)));
    exact(&report);
    let stepped: Vec<Kind> = (ticks.iter())
        .flat_map(|tick| tick.steps.iter().map(|(kind, _)| *kind))
        .collect();
    for kind in [
        Kind::Reserve,
        Kind::RecordAttach,
        Kind::Attach,
        Kind::Designate,
        Kind::End,
        Kind::Detach,
        Kind::ReleaseAttach,
    ] {
        assert!(stepped.contains(&kind), "{kind:?}");
    }
    assert!(
        !stepped.contains(&Kind::Release),
        "each takeover of H0's shards waits for the fence's mark, which the loop writes after the heal, so no \
         census slot's host owns its shard during the outage and the loop releases no census slot"
    );
}

/// The reconciler's store requests fail while H5, standby of s2 and s4, crashes. During the outage the reconciler
/// sends one request a tick, its survey's census read, which stops at its `Faulted` reach, and the loop names
/// `StoreUnavailable` for every shard on a tick inside the outage. After the heal the reconciler sends requests in
/// its first recovery window, the loop designates new standbys for s2 and s4 on running hosts, and every shard ends
/// served. Every tick of the run sends on each record exactly the requests of its survey and of its plan's steps.
/// The store's count of each census key equals the counts the actors' `Faulted` reaches passed on, plus the
/// harness's seed write.
#[test]
fn a_reconciler_store_outage_names_store_unavailable_and_repairs_after_the_heal() {
    a_reconciler_store_outage_names_store_unavailable_and_repairs_after_the_heal_on(1);
}

pub(super) fn a_reconciler_store_outage_names_store_unavailable_and_repairs_after_the_heal_on(
    root: u64,
) {
    let report = passing(&Config::store_outage(root));
    let [window] = report.degraded.windows.as_slice() else {
        panic!("one store window: {:?}", report.degraded.windows);
    };
    let healed = window.healed().expect("the outage healed");
    assert_eq!(healed, window.fired + FAULT_ROUNDS);
    let (outage, during) = window.during().expect("the outage's counts");
    assert_eq!(outage, window.fired..healed);
    let of_reconciler = (during.iter()).filter(|((actor, _), _)| *actor == reconciler());
    assert!(of_reconciler.clone().count() > 0);
    for (_, sent) in of_reconciler.clone() {
        assert_eq!((sent.writes, sent.passed()), (0, 0), "{sent:?}");
    }
    let ticks = report.degraded.ticks.iter();
    let ticked = ticks.filter(|tick| outage.contains(&tick.round)).count() as u64;
    let surveyed: Vec<(Key, u64)> = of_reconciler
        .map(|((_, key), sent)| (*key, sent.reads))
        .collect();
    assert_eq!(
        surveyed,
        [(Key::Standbys(Zone(1)), ticked)],
        "one census read a tick and no other request during the outage"
    );
    exact(&report);
    let blocked = oracles::named(&report, Blocker::StoreUnavailable, outage);
    assert_eq!(blocked.len(), report.shards.len());
    let repaired: BTreeSet<u32> = (report.recon.designations.iter())
        .filter(|d| d.after_loss && d.round >= healed)
        .map(|d| d.shard)
        .collect();
    assert_eq!(repaired, BTreeSet::from([3, 5]));
    for record in report
        .evidence
        .histories
        .iter()
        .map(|(_, v)| v.last().unwrap())
    {
        assert_ne!(record.standby.map(|host| host.get()), Some(H5));
    }
    let (recovery, first) = window.first().expect("the first recovery window closed");
    assert_eq!(recovery, healed..healed + RECOVERY_ROUNDS);
    assert!(first.iter().any(|((actor, _), _)| *actor == reconciler()));
    assert_eq!(oracles::degraded(&report), None);
    // The recovery judgment's final reading: a shard that ends unserved fails it with no blocker and with a blocker
    // other than the two volume-side ones F5 leaves carried. Under `VolumeImpaired` or `CorrelatedHold` it is F5's
    // to judge while the volume log and the run's script and receipts both hold the blocker's fault in force. This
    // run's script impairs no volume and its store holds no receipt, so the shard fails the unexcused rule
    // whatever the volume log is made to hold: no fault, an open span, a healed one, a loss alone and a loss the
    // release cleared.
    let ended = |blocker: Option<Blocker>, fault: &dyn Fn(&mut volumes::VolumeLog)| {
        let mut report = report.clone();
        let settled = &mut report.evidence.settled[0];
        (settled.served, settled.blocker) = (false, blocker);
        fault(&mut report.volumes);
        oracles::degraded(&report)
    };
    let unfaulted = |_: &mut volumes::VolumeLog| {};
    let unrecovered = Some(Verdict::Fail(oracles::UNRECOVERED, "shard 1".to_owned()));
    assert_eq!(ended(None, &unfaulted), unrecovered);
    assert_eq!(
        ended(Some(Blocker::StoreUnavailable), &unfaulted),
        unrecovered
    );
    let impaired = Some(Blocker::VolumeImpaired);
    let unexcused = |blocker: &str| {
        let at = format!("shard 1 {blocker}");
        Some(Verdict::Fail(oracles::UNEXCUSED, at))
    };
    assert_eq!(report.end_faults(), oracles::EndFaults::default());
    assert_eq!(ended(impaired, &unfaulted), unexcused("VolumeImpaired"));
    let unscripted = ended(impaired, &|log| log.impaired.push((1, 4, None)));
    assert_eq!(unscripted, unexcused("VolumeImpaired"));
    let healed = ended(impaired, &|log| log.impaired.push((1, 4, Some(9))));
    assert_eq!(healed, unexcused("VolumeImpaired"));
    // The store-unavailable reading stays unrecovered whatever the volume log holds.
    let faulted = |log: &mut volumes::VolumeLog| {
        log.impaired.push((1, 4, None));
        log.lost.push(1);
    };
    assert_eq!(
        ended(Some(Blocker::StoreUnavailable), &faulted),
        unrecovered
    );
    let held = Some(Blocker::CorrelatedHold);
    assert_eq!(ended(held, &unfaulted), unexcused("CorrelatedHold"));
    let unlatched = ended(held, &|log| log.lost.push(1));
    assert_eq!(unlatched, unexcused("CorrelatedHold"));
    let released = ended(held, &|log| {
        log.lost.push(1);
        log.cleared.push(1);
    });
    assert_eq!(released, unexcused("CorrelatedHold"));
    for &(zone, store, actors) in &report.degraded.census_requests {
        assert_eq!(store, actors + 1, "zone {zone}");
    }
}

/// Each store request of the reconciler is charged three rounds while H5 crashes, so each tick defers the next by
/// the rounds it was charged. The repair completes later than in the run with no latency, with the same hosts
/// designated for the same shards, and nothing else changes: no takeover, the same blockers named for the same shards,
/// and every shard served. The reconciler's first tick after the heal, which its last charge defers past the first
/// recovery window, sends requests within its bound.
#[test]
fn reconciler_store_latency_defers_its_ticks_and_the_repair_completes_later() {
    reconciler_store_latency_defers_its_ticks_and_the_repair_completes_later_on(1);
}

pub(super) fn reconciler_store_latency_defers_its_ticks_and_the_repair_completes_later_on(
    root: u64,
) {
    let slow = passing(&Config::store_latency(root));
    let quick = passing(&Config::standby_loss(root));
    assert!(slow.degraded.delayed >= 1 && slow.degraded.charged >= 1);
    let designated = |report: &Report| -> Vec<(u32, u64, u64)> {
        let after = report.recon.designations.iter().filter(|d| d.after_loss);
        after.map(|d| (d.shard, d.host, d.round)).collect()
    };
    let (slow_at, quick_at) = (designated(&slow), designated(&quick));
    let hosts = |at: &[(u32, u64, u64)]| -> BTreeSet<(u32, u64)> {
        at.iter().map(|&(shard, host, _)| (shard, host)).collect()
    };
    assert_eq!(hosts(&slow_at), hosts(&quick_at));
    assert!(!slow_at.is_empty());
    let last = |at: &[(u32, u64, u64)]| at.iter().map(|(.., round)| *round).max();
    assert!(last(&slow_at) > last(&quick_at), "{slow_at:?} {quick_at:?}");
    assert!(taken(&slow).is_empty() && taken(&quick).is_empty());
    let blockers = |report: &Report| -> BTreeSet<(u32, usize)> {
        let runs = report.recon.runs.iter();
        runs.map(|&(shard, blocker, ..)| (shard, blocker.position()))
            .collect()
    };
    assert_eq!(blockers(&slow), blockers(&quick));
    assert!(slow.evidence.settled.iter().all(|settled| settled.served));
    let [window] = slow.degraded.windows.as_slice() else {
        panic!("one store window: {:?}", slow.degraded.windows);
    };
    let healed = window.healed().expect("the latency healed");
    let resumed = &slow.degraded.ticks[tick_at(&slow, |tick| tick.round >= healed)];
    assert!(!resumed.sent.is_empty() && resumed.over() == Ok(None));
    exact(&slow);
}

/// Control of the control-plane request bound: two more instance listings a tick while zone 1's plane is down fail
/// by its rule text, the run without the plant passes the dependency-fault judgments with one instance listing a
/// tick, and one more instance listing in its outage fails the rule. A host's enrollment check of a volume allows
/// one more attachment listing of that volume and no other listing: with one check counted and logged, the attachment
/// listings of its volume pass up to one a tick and one more, a further one fails, and the check allows no further
/// instance listing and no attachment listing of another volume.
#[test]
fn extra_listings_during_a_control_plane_outage_fail_the_listing_bound() {
    let bound = "a zone double took more listings of one kind and volume than one per tick of its loop during its outage";
    let report = planted(Config::plane_outage(1), Plant::ListingStorm, 0);
    assert_eq!(bound, oracles::PLANE_BOUND);
    let legal = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert_eq!(oracles::degraded(&legal), None);
    assert_eq!(
        report.credit().rule(),
        Some(bound),
        "{}",
        report.lines().join("\n")
    );
    let mut one_more = legal.clone();
    one_more.degraded.planes[0].during.push(Event::Instances);
    assert_eq!(judged(&one_more), Some(bound));
    assert_eq!(one_more.credit().rule(), Some(bound));

    let ticks = legal.degraded.planes[0].ticks as usize;
    let (checked, other) = (
        legal.shards[0].placement.volume,
        legal.shards[1].placement.volume,
    );
    let listed = |volume, count: usize, instances: usize| {
        let mut altered = legal.clone();
        let plane = &mut altered.degraded.planes[0];
        let host = Host::new(1).expect("a host");
        plane.enrolls.push((host, checked));
        plane.checks.push((host, checked));
        let attachments = (0..count).map(|_| Event::Attachments(volume));
        let instances = (0..instances).map(|_| Event::Instances);
        plane.during.extend(attachments.chain(instances));
        judged(&altered)
    };
    assert_eq!(listed(checked, ticks + 1, 0), None);
    assert_eq!(listed(checked, ticks + 2, 0), Some(bound));
    assert_eq!(listed(other, ticks, 0), None);
    assert_eq!(listed(other, ticks + 1, 0), Some(bound));
    assert_eq!(listed(checked, 0, 1), Some(bound));
}

/// Controls of the store request bounds: two more census reads a tick by the faulted reconciler during its outage
/// fail the fault bound, and two more on its tick in the first recovery window after the heal fail the heal bound,
/// each by its rule text, and the run without a plant passes both. In the passing run one more request on one tick
/// fails its span's bound whatever the tick's other steps allow: a second survey read of a shard record that no
/// step of the tick names, a second write of a census that one step of the tick writes, a read of another zone's
/// census, and a read the reconciler sent outside any tick. The passing run's report cut at its heal, with the
/// outcome rows of the ticks cut out and the two counts they bore, whose window the run then ends in, passes over
/// the span to the end of the run, and one more census read on a tick of that span fails the fault bound. A window
/// that reaches no actor judges no reconciler and fails as unscripted, since its reach is not its episode's. Under
/// a window that reaches every actor the bounds judge the reconcilers alone, so a serving duty's read passes them,
/// and the report fails as unscripted.
#[test]
fn extra_reconciler_requests_during_a_store_outage_or_after_its_heal_fail_their_bounds() {
    let during = "a faulted reconciler sent more than one request of a record per intended operation during its fault";
    let first = "a faulted reconciler sent more than one request of a record per intended operation in the first recovery window";
    assert_eq!((during, first), (oracles::FAULT_BOUND, oracles::HEAL_BOUND));
    let legal = run_shared(&Config::store_outage(1)).expect("a run inside the limits");
    assert_eq!(oracles::degraded(&legal), None);
    let storm = planted(Config::store_outage(1), Plant::RequestStorm, 0);
    assert_eq!(
        storm.credit().rule(),
        Some(during),
        "{}",
        storm.lines().join("\n")
    );
    let burst = planted(Config::store_outage(1), Plant::HealBurst, 0);
    assert_eq!(
        burst.credit().rule(),
        Some(first),
        "{}",
        burst.lines().join("\n")
    );

    let healed = legal.degraded.windows[0].healed().expect("the heal");
    let recovery = healed..healed + RECOVERY_ROUNDS;
    let stepping = tick_at(&legal, |tick| {
        recovery.contains(&tick.round) && !tick.steps.is_empty()
    });
    let tick = legal.degraded.ticks[stepping].clone();
    let stepped: BTreeSet<u32> = tick.steps.iter().map(|(_, shard)| *shard).collect();
    let idle = (tick.shards.iter()).find(|shard| !stepped.contains(shard));
    let idle = Key::Shard(Shard::new(*idle.expect("a shard no step names")).expect("a shard"));
    let census = Key::Standbys(Zone(1));
    assert_eq!(tick.allowed(&idle), Some((1, 0)));
    let writes = tick.allowed(&census).expect("a tabled plan").1;
    assert!(
        writes >= 1,
        "a step of the tick writes the census: {tick:?}"
    );
    for (key, more) in [
        (idle, (1, 0)),
        (census, (0, 1)),
        (Key::Standbys(Zone(2)), (1, 0)),
    ] {
        let mut over = legal.clone();
        send(&mut over, stepping, key, more);
        assert_eq!(judged(&over), Some(first), "{key:?}");
    }
    let outage = tick_at(&legal, |tick| tick.round >= legal.degraded.windows[0].fired);
    let mut repeated = legal.clone();
    send(&mut repeated, outage, census, (1, 0));
    assert_eq!(judged(&repeated), Some(during));
    let mut stray = legal.clone();
    let Close::Healed { counts, after, .. } = &mut stray.degraded.windows[0].close else {
        panic!("a healed window");
    };
    for counts in [Some(counts), after.as_mut()].into_iter().flatten() {
        counts.entry((reconciler(), census)).or_default().reads += 1;
    }
    assert_eq!(judged(&stray), Some(during), "a read outside any tick");

    // A run that ends inside its store window: the report cut at the heal, its window closed with the heal's counts
    // as the counts at the end of the run. The span to the end of the run passes, and one more census read on a tick
    // of it fails the fault bound.
    let mut ended = legal.clone();
    let Close::Healed { round, counts, .. } = legal.degraded.windows[0].close.clone() else {
        panic!("a healed window");
    };
    ended.degraded.windows[0].close = Close::Ended { round, counts };
    ended.degraded.end = round;
    ended.degraded.ticks.retain(|tick| tick.round < round);
    relog(&mut ended);
    let window = &ended.degraded.windows[0];
    assert_eq!((window.healed(), window.first()), (None, None));
    assert_eq!(judged(&ended), None, "a window the run ends in");
    let inside = tick_at(&ended, |tick| tick.round >= window.fired);
    send(&mut ended, inside, census, (1, 0));
    assert_eq!(judged(&ended), Some(during), "a window the run ends in");

    // The window's reach is its episode's: one that reaches no actor judges no reconciler and fails as unscripted,
    // and one that reaches every actor judges the reconciler first.
    let mut unreached = storm.clone();
    unreached.degraded.windows[0].reach = Reach::Listed(Vec::new());
    assert_eq!(judged(&unreached), Some(oracles::UNSCRIPTED));
    unreached.degraded.windows[0].reach = Reach::Listed(vec![reconciler()]);
    assert_eq!(judged(&unreached), Some(during));
    unreached.degraded.windows[0].reach = Reach::Every;
    assert_eq!(judged(&unreached), Some(during));

    let mut served = legal.clone();
    served.degraded.windows[0].reach = Reach::Every;
    let Close::Healed { counts, after, .. } = &mut served.degraded.windows[0].close else {
        panic!("a healed window");
    };
    for counts in [Some(counts), after.as_mut()].into_iter().flatten() {
        counts.entry((duty_actor(0), idle)).or_default().reads += 1;
    }
    assert_eq!(
        judged(&served),
        Some(oracles::UNSCRIPTED),
        "a serving duty's read passes the reconcilers' bounds, and the reach is not the script's"
    );
}

/// Control of the bounds over a store outage that never heals: with the heal dropped the window closes with the
/// counts at the end of the run and has no first recovery window, the reconciler's requests of the whole span stop
/// at its reach, the run fails the recovery judgment, and one more census read on a tick of the span fails the fault
/// bound.
pub(super) fn a_store_outage_that_never_heals_is_bounded_to_the_end_of_the_run_on(
    root: u64,
    (during, unrecovered): (&str, &str),
) {
    assert_eq!(
        (during, unrecovered),
        (oracles::FAULT_BOUND, oracles::UNRECOVERED)
    );
    let report = planted(Config::store_outage(root), Plant::Unhealed, 0);
    let [window] = report.degraded.windows.as_slice() else {
        panic!("one store window: {:?}", report.degraded.windows);
    };
    assert!(matches!(window.close, Close::Ended { round, .. } if round == report.degraded.end));
    assert_eq!((window.healed(), window.first()), (None, None));
    let (span, sent) = window.during().expect("the counts at the end of the run");
    assert_eq!(span, window.fired..report.degraded.end);
    let stopped = (sent.iter()).filter(|((actor, _), _)| *actor == reconciler());
    assert!(stopped.clone().count() > 0);
    assert!(stopped.clone().all(|(_, sent)| sent.passed() == 0));
    assert_eq!(judged(&report), Some(unrecovered));
    let mut over = report.clone();
    let inside = tick_at(&report, |tick| span.contains(&tick.round));
    send(&mut over, inside, Key::Standbys(Zone(1)), (1, 0));
    assert_eq!(judged(&over), Some(during));
}

/// Control of the recovery judgment over an outage that never heals, on `root`: with the heal of the control-plane
/// outage dropped, the loss's needs stay unrepaired to the end of the run, and the recovery judgment fails by its
/// rule text. The open window is judged over the requests up to the end of the run, where its closing reading is
/// taken: its log holds no mutating call, and one attach added to it fails the plane-call rule, one provider call
/// the create half of that rule, listings past the ticks the listing bound, a census entry of the firing that the
/// run's end lacks with its host not owner the census rule, and a window with no closing reading the uncounted
/// rule.
pub(super) fn a_control_plane_outage_that_never_heals_fails_the_recovery_judgment_and_is_judged_to_the_end_of_the_run_on(
    root: u64,
) {
    let unrecovered =
        "a shard did not serve with an enrolled standby when a dependency-fault run ended";
    let call = "an attach, detach or create reached a control plane during its outage";
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(
        (unrecovered, call, uncounted),
        (
            oracles::UNRECOVERED,
            oracles::PLANE_CALL,
            oracles::UNCOUNTED
        )
    );
    let report = planted(Config::plane_outage(root), Plant::Unhealed, 0);
    let open = plane(&report).clone();
    assert!(open.healed.is_none() && !open.during.is_empty());
    let close = open
        .at_close
        .as_ref()
        .expect("the reading at the run's end");
    assert_eq!((open.at_fire.creates, close.creates), (0, 0));
    assert!(!open.at_fire.census.is_empty());
    assert_eq!(
        judged(&report),
        Some(unrecovered),
        "{}",
        report.lines().join("\n")
    );
    assert!(report.credit().rule().is_some());
    let altered = |alter: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        judged(&altered)
    };
    let placement = report.shards[0].placement;
    let instance = crate::failover::attachments::InstanceId::new("i-0123456789abcdef0");
    let attach = Event::Attach(placement.volume, instance.expect("an instance id"));
    assert_eq!(
        altered(&|report| report.degraded.planes[0].during.push(attach)),
        Some(call)
    );
    let created = |report: &mut Report| {
        let close = report.degraded.planes[0].at_close.as_mut();
        close.expect("the closing reading").creates = 1;
    };
    assert_eq!(altered(&created), Some(call));
    let listed = |report: &mut Report| {
        let storm = (0..=open.ticks).map(|_| Event::Volumes);
        report.degraded.planes[0].during.extend(storm);
    };
    assert_eq!(altered(&listed), Some(oracles::PLANE_BOUND));
    let dropped = |report: &mut Report| {
        let plane = &mut report.degraded.planes[0];
        let close = plane.at_close.as_mut().expect("the closing reading");
        let owner = |entry: &(u32, u64)| close.owners.contains(entry);
        let reserved = plane.at_fire.census.iter().find(|entry| !owner(entry));
        let reserved = *reserved.expect("a reserved entry whose host is not owner");
        close.census.retain(|entry| *entry != reserved);
    };
    assert_eq!(altered(&dropped), Some(oracles::CENSUS_DROPPED));
    assert_eq!(
        altered(&|report| report.degraded.planes[0].at_close = None),
        Some(uncounted)
    );
}

/// Controls of the control-plane outage's rules and of the recovery judgment on the run whose outage heals, which
/// passes. One shard that ends unserved fails the recovery judgment by its rule text. One attach added to the
/// outage's log or one provider call in its closing reading fails the plane-call rule, and a window with no closing
/// reading the uncounted rule. A call the outage failed or an attach step in the plan of a tick inside the outage
/// fails the plane-attempt rule, a reservation, a recorded attach, a designation or an attach end in such a plan
/// fails the plane-repair rule while one more census release that advanced, with its outcome row and its count,
/// passes, and so does an `End` the plan refused, logged apart from the tick's steps with its outcome row, for
/// which the loop ran nothing; and a status that read a listing complete or a tick with no status fails the
/// plane-status rule. The outage that never heals runs on the scheduled row
/// (`a_control_plane_outage_that_never_heals_fails_the_recovery_judgment_and_is_judged_to_the_end_of_the_run_on`).
#[test]
fn each_control_plane_outage_rule_and_the_recovery_judgment_fail_on_an_altered_report_of_the_healed_outage()
 {
    let unrecovered =
        "a shard did not serve with an enrolled standby when a dependency-fault run ended";
    let call = "an attach, detach or create reached a control plane during its outage";
    let attempt =
        "a zone loop planned or sent an attach, detach or create during its control-plane outage";
    let status = "a status of a control-plane outage read its instance or volume listing complete";
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    let repair =
        "a zone loop planned a step other than a census release during its control-plane outage";
    assert_eq!(
        (unrecovered, call, attempt, status, uncounted, repair),
        (
            oracles::UNRECOVERED,
            oracles::PLANE_CALL,
            oracles::PLANE_ATTEMPT,
            oracles::PLANE_STATUS,
            oracles::UNCOUNTED,
            oracles::PLANE_REPAIR
        )
    );
    let legal = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert_eq!(legal.credit(), Verdict::Pass);
    let credited = |alter: &dyn Fn(&mut Report)| {
        let mut altered = legal.clone();
        alter(&mut altered);
        altered.credit().rule()
    };
    for shard in 0..legal.evidence.settled.len() {
        let unserved = |report: &mut Report| report.evidence.settled[shard].served = false;
        assert_eq!(credited(&unserved), Some(unrecovered), "shard {shard}");
    }
    let placement = legal.shards[0].placement;
    let instance = crate::failover::attachments::InstanceId::new("i-0123456789abcdef0");
    let attach = Event::Attach(placement.volume, instance.expect("an instance id"));
    let detach = Event::Detach(placement.volume, instance.expect("an instance id"));
    for event in [attach, detach] {
        assert_eq!(
            credited(&|report| report.degraded.planes[0].during.push(event)),
            Some(call),
            "{event:?}"
        );
    }
    let created = |report: &mut Report| {
        let plane = &mut report.degraded.planes[0];
        let close = plane.at_close.as_mut().expect("the heal's reading");
        close.creates = plane.at_fire.creates + 1;
    };
    assert_eq!(credited(&created), Some(call));
    assert_eq!(
        credited(&|report| report.degraded.planes[0].at_close = None),
        Some(uncounted)
    );
    assert_eq!(
        credited(&|report| report.degraded.planes[0].refused = 1),
        Some(attempt)
    );
    let fired = legal.degraded.planes[0].fired;
    let outage = tick_at(&legal, |tick| tick.round >= fired);
    let planned = |report: &mut Report| {
        let steps = &mut report.degraded.ticks[outage].steps;
        steps.push((Kind::Attach, 1));
    };
    assert_eq!(credited(&planned), Some(attempt));
    for kind in [
        Kind::Reserve,
        Kind::RecordAttach,
        Kind::Designate,
        Kind::End,
        Kind::ReleaseAttach,
    ] {
        let repaired = |report: &mut Report| report.degraded.ticks[outage].steps.push((kind, 1));
        assert_eq!(credited(&repaired), Some(repair), "{kind:?}");
    }
    let released = |report: &mut Report| {
        plan(
            report,
            outage,
            (Kind::Release, 1),
            actuate::Verdict::Advance,
        );
        report.recon.releases += 1;
    };
    assert_eq!(
        oracles::degraded(&{
            let mut altered = legal.clone();
            released(&mut altered);
            altered
        }),
        None
    );
    // An `End` the plan refused is no step of the plan and ran nothing: the same tick with one logged apart from
    // its steps, and the row that bears it out, repaired nothing inside the outage.
    let mut refusing = legal.clone();
    refuse(&mut refusing, outage, 1);
    assert_eq!(refusing.degraded.ticks[outage].refused, [(Kind::End, 1)]);
    assert_eq!(oracles::degraded(&refusing), None, "a refused `End`");
    for complete in [(true, false), (false, true)] {
        assert_eq!(
            credited(&|report| report.degraded.planes[0].complete[0] = complete),
            Some(status)
        );
    }
    let unread = |report: &mut Report| {
        report.degraded.planes[0].complete.pop();
    };
    assert_eq!(credited(&unread), Some(status));
}

/// Control of the plane-attempt rule's sent half on `root`: with one attach call at the loop's effect boundary on
/// each tick the loop actuates while zone 1's plane is down, the outage fails each call unknown before the zone
/// double, the window counts one refused call a tick, and the run fails by `rule`, the plane-attempt rule's text.
pub(super) fn a_call_sent_during_a_control_plane_outage_fails_the_plane_attempt_rule_on(
    root: u64,
    rule: &str,
) {
    assert_eq!(rule, oracles::PLANE_ATTEMPT);
    let report = planted(Config::plane_outage(root), Plant::OutageCall, 0);
    let plane = plane(&report);
    assert!(plane.ticks >= 1);
    assert_eq!(plane.refused, plane.ticks, "one refused call a tick");
    let mutating = |event: &&Event| matches!(event, Event::Attach(..) | Event::Detach(..));
    assert_eq!(plane.during.iter().filter(mutating).count(), 0);
    assert_eq!(
        report.credit().rule(),
        Some(rule),
        "{}",
        report.lines().join("\n")
    );
}

/// Each witness of a dependency-fault scenario reads `Unrun` by its name when its event is removed from a passing
/// report, and a census entry the outage dropped whose host does not own the shard fails by its rule text. A blocker
/// row counts for an outage when a tick inside the outage named it, whichever round its run of rows started in, and
/// a run of rows that ended before the outage does not count. A designation before a store window's heal is no
/// repair after it. A store window with no closing counts fails by its rule text.
/// `judged-ticks-plan-no-replacement` marks the report `Unrun` if a fault-span tick or the first tick after the heal
/// plans a replacement step, whether or not the tick logged a request.
#[test]
fn each_dependency_fault_witness_reads_unrun_without_its_event_and_a_dropped_census_entry_fails() {
    let dropped = "a census entry reserved before a control-plane outage was dropped or moved during it with its host not owner";
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(
        (dropped, uncounted),
        (oracles::CENSUS_DROPPED, oracles::UNCOUNTED)
    );
    let plane = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&plane), Verdict::Pass);
    let (fired, healed) = {
        let plane = &plane.degraded.planes[0];
        (plane.fired, plane.healed.expect("the heal"))
    };
    let mut open = plane.clone();
    open.degraded.planes[0].first = None;
    assert_eq!(unrun(&open), Some(oracles::FAULT_HEALED));
    let mut none = plane.clone();
    none.degraded.planes.clear();
    assert_eq!(unrun(&none), Some(oracles::FAULT_HEALED));
    // The outage's ticks are those the log holds inside it: with them out of the log, of the row and of the
    // reconcilers' log, the witness reads unreached.
    let mut unticked = plane.clone();
    let row = &mut unticked.degraded.planes[0];
    let (zone, outage) = (row.zone, row.fired..row.healed.expect("a heal"));
    row.ticks = 0;
    row.complete.clear();
    row.during.clear();
    let ticks = &mut unticked.degraded.ticks;
    ticks.retain(|tick| !(tick.zone == zone && outage.contains(&tick.round)));
    relog(&mut unticked);
    assert_eq!(judged(&unticked), None);
    assert_eq!(unrun(&unticked), Some(oracles::PLANE_TICKED));
    let mut idle = plane.clone();
    let end = idle.degraded.planes[0].at_end.as_mut();
    end.expect("the run's final reading").taken = 0;
    assert_eq!(unrun(&idle), Some(oracles::PLANE_TAKEOVER));
    let mut unnamed = plane.clone();
    unnamed.recon.runs.clear();
    assert_eq!(unrun(&unnamed), Some(oracles::ATTACH_DEFERRED));
    let mut early = plane.clone();
    early
        .recon
        .designations
        .iter_mut()
        .for_each(|d| d.round = 0);
    assert_eq!(unrun(&early), Some(oracles::ATTACH_DEFERRED));
    let waiting = |report: &Report| oracles::named(report, Blocker::LossUnconfirmed, fired..healed);
    let mut carried = plane.clone();
    for run in &mut carried.recon.runs {
        if run.1 == Blocker::LossUnconfirmed && (fired..healed).contains(&run.2) {
            run.2 = 0;
        }
    }
    assert_eq!(waiting(&carried), waiting(&plane));
    assert_eq!(hosts::expected(&carried), Verdict::Pass);
    let mut before = carried.clone();
    for run in &mut before.recon.runs {
        if run.1 == Blocker::LossUnconfirmed {
            run.3 = Some(fired);
        }
    }
    assert_eq!(waiting(&before), BTreeSet::new());
    assert_eq!(unrun(&before), Some(oracles::ATTACH_DEFERRED));
    let mut other = plane.clone();
    for run in &mut other.recon.runs {
        if run.1 == Blocker::LossUnconfirmed {
            run.1 = Blocker::ControlPlaneUnavailable;
        }
    }
    assert_eq!(unrun(&other), Some(oracles::ATTACH_DEFERRED));
    let mut lost = plane.clone();
    lost.degraded.planes[0].at_fire.census.push((6, H5));
    assert_eq!(hosts::expected(&lost).rule(), Some(dropped));

    let store = run_shared(&Config::store_outage(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&store), Verdict::Pass);
    let mut unblocked = store.clone();
    unblocked.recon.runs.clear();
    assert_eq!(unrun(&unblocked), Some(oracles::STORE_BLOCKED));
    let mut unrepaired = store.clone();
    unrepaired.recon.designations.clear();
    assert_eq!(unrun(&unrepaired), Some(oracles::REPAIRED_AFTER_HEAL));
    let mut early = store.clone();
    let healed = early.degraded.windows[0].healed().expect("the heal");
    for designation in &mut early.recon.designations {
        designation.round = healed - 1;
    }
    assert_eq!(
        unrun(&early),
        Some(oracles::REPAIRED_AFTER_HEAL),
        "a designation before the heal is no repair after it"
    );
    let mut uncounted_window = store.clone();
    uncounted_window.degraded.windows[0].close = Close::Open;
    assert_eq!(hosts::expected(&uncounted_window).rule(), Some(uncounted));
    let replace = |report: &Report, at: usize| {
        let mut replacing = report.clone();
        let tick = &mut replacing.degraded.ticks[at];
        tick.steps.push((Kind::Replace, tick.shards[0]));
        replacing
    };
    let outage = store.degraded.windows[0].fired..healed;
    let faulted = tick_at(&store, |tick| outage.contains(&tick.round));
    assert_eq!(unrun(&replace(&store, faulted)), Some(oracles::UNTABLED));
    // A replacement step has no bound whatever its tick logged: the tick with no request row reads untabled too.
    let mut unsent = store.clone();
    unsent.degraded.ticks[faulted].sent.clear();
    assert_eq!(unrun(&replace(&unsent, faulted)), Some(oracles::UNTABLED));
    let mut prompt = run_shared(&Config::store_latency(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&prompt), Verdict::Pass);
    let healed = prompt.degraded.windows[0].healed().expect("the heal");
    let resumed = tick_at(&prompt, |tick| tick.round >= healed);
    let census = Key::Standbys(Zone(1));
    let tick = &prompt.degraded.ticks[resumed];
    let sent = tick.sent.iter().find(|(key, _)| *key == census);
    let (allowed, _) = tick.allowed(&census).expect("a tabled plan");
    let spare = allowed - sent.map_or(0, |(_, sent)| sent.reads);
    let mut over = prompt.clone();
    send(&mut over, resumed, census, (spare + 1, 0));
    assert_eq!(
        hosts::expected(&over).rule(),
        Some(oracles::HEAL_BOUND),
        "the first tick after the heal is judged past the first recovery window"
    );
    let mut silent = prompt.clone();
    silent.degraded.ticks[resumed].sent.clear();
    assert_eq!(unrun(&silent), Some(oracles::RECOVERY_REQUEST));
    let (recovery, _) = prompt.degraded.windows[0]
        .first()
        .expect("the first window");
    assert!(!recovery.contains(&prompt.degraded.ticks[resumed].round));
    assert_eq!(unrun(&replace(&prompt, resumed)), Some(oracles::UNTABLED));
    assert_eq!(unrun(&replace(&silent, resumed)), Some(oracles::UNTABLED));
    prompt.degraded.delayed = 0;
    assert_eq!(unrun(&prompt), Some(oracles::LATENCY_DEFERRED));
}

/// A store window stands under an episode that keeps one: a run opens a window for a store arm, a store outage, a
/// store latency and an unknown-reply window alone (`Action::counted`), so a window row under a crash or a
/// control-plane outage is a row no run writes, and it fails [`oracles::UNSCRIPTED`] at the row. Two reports hold
/// such a row that is its episode's by action, reach and firing and faults no reconciler, so that no bound and no
/// other clause of the judgment refuses it. The passing control-plane report with its control-plane row taken out
/// and a window row under the outage's episode, with the outage's firing and heal and a first recovery window that
/// holds the requests of its rounds' ticks: with no control-plane row, the scenario's witnesses would read the
/// row's heal and first recovery window as the fault's and nothing of the outage. And the passing store-outage
/// report with a second window row under its crash's episode, which fires in the outage's round, with the
/// outage's own counts.
#[test]
fn a_window_row_under_an_episode_that_keeps_no_window_fails_the_unscripted_rule() {
    let unscripted = "a dependency-fault run holds a store window or a control-plane outage that its script does not fire; or in the drawn cycles its logged rounds or its installed episodes are not its root's draw, or it holds no window for a store window or a control-plane outage its drawn rounds define";
    assert_eq!(unscripted, oracles::UNSCRIPTED);
    let plane_outage = passing(&Config::plane_outage(1));
    let (fired, healed) = {
        let row = plane(&plane_outage);
        (row.fired, row.healed.expect("the heal"))
    };
    let recovery = healed..healed + RECOVERY_ROUNDS;
    let mut after = Counts::new();
    let ticks = plane_outage.degraded.ticks.iter();
    for tick in ticks.filter(|tick| recovery.contains(&tick.round)) {
        for (key, sent) in &tick.sent {
            let sum = after.entry((tick.actor, *key)).or_default();
            sum.reads += sent.reads;
            sum.writes += sent.writes;
            sum.stopped += sent.stopped;
        }
    }
    assert!(!after.is_empty(), "a tick in the first recovery window");
    let (script, _) = plane_outage.config.script();
    let outage = Action::PlaneOutage(1);
    let mut episodes = script.iter();
    let episode = episodes.position(|episode| episode.action == outage);
    let episode = episode.expect("the outage's episode");
    assert_eq!(plane_outage.hosts.fired[episode], Some(fired));
    let mut swapped = plane_outage.clone();
    swapped.degraded.planes.clear();
    swapped.degraded.windows.push(Window {
        episode,
        action: outage.clone(),
        reach: Reach::of(&script[episode]),
        fired,
        at_fire: Counts::new(),
        close: Close::Healed {
            round: healed,
            counts: Counts::new(),
            after: Some(after),
        },
    });
    let under_outage = Verdict::Fail(unscripted, format!("{outage:?} fired {fired}"));

    let store_outage = passing(&Config::store_outage(1));
    let (script, _) = store_outage.config.script();
    let mut episodes = script.iter();
    let episode = episodes.position(|episode| episode.action == Action::Crash);
    let episode = episode.expect("the crash's episode");
    let own = store_outage.degraded.windows[0].clone();
    let fired = own.fired;
    assert_eq!(store_outage.hosts.fired[episode], Some(fired));
    let mut crashed = store_outage.clone();
    crashed.degraded.windows.push(Window {
        episode,
        action: Action::Crash,
        reach: Reach::of(&script[episode]),
        ..own
    });
    let under_crash = Verdict::Fail(unscripted, format!("Crash fired {fired}"));
    assert_eq!(
        [hosts::expected(&swapped), hosts::expected(&crashed)],
        [under_outage, under_crash]
    );
}

/// A tick's bound is its survey and its own steps: a designation reads its volume record twice beside the survey's
/// read and one more read of that record passes the bound, a volume no shard of the zone names allows no request,
/// and a plan with a replacement step has no bound, with or without a request row of the tick.
#[test]
fn a_tick_s_requests_are_bounded_by_its_survey_and_its_own_steps() {
    let report = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    // A designation that is its tick's one step on its shard.
    fn alone(tick: &Tick) -> Option<u32> {
        let mut designated = tick
            .steps
            .iter()
            .filter(|(kind, _)| *kind == Kind::Designate);
        let found = designated.find(|(_, shard)| {
            let on_shard = tick.steps.iter().filter(|(_, of)| of == shard);
            on_shard.count() == 1
        });
        found.map(|(_, shard)| *shard)
    }
    let designating = |tick: &Tick| alone(tick).is_some();
    let tick = report.degraded.ticks[tick_at(&report, designating)].clone();
    let shard = alone(&tick).expect("the designation");
    let named = tick.volumes.iter().find(|(_, of)| *of == shard);
    let volume = Key::Volume(named.expect("the designated shard's volume").0);
    assert_eq!(tick.allowed(&volume), Some((3, 0)));
    let sent = |tick: &Tick, key: Key| tick.sent.iter().find(|(of, _)| *of == key).map(|at| at.1);
    assert_eq!(sent(&tick, volume).map(|sent| sent.reads), Some(3));
    assert_eq!(tick.over(), Ok(None));
    let mut repeated = tick.clone();
    for (key, sent) in &mut repeated.sent {
        sent.reads += u64::from(*key == volume);
    }
    assert_eq!(
        repeated.over().map(|over| over.map(|at| at.0)),
        Ok(Some(volume))
    );
    let mut unplaced = tick.clone();
    unplaced.volumes.retain(|(_, of)| *of != shard);
    assert_eq!(unplaced.allowed(&volume), Some((0, 0)));
    assert_eq!(
        unplaced.over().map(|over| over.map(|at| at.0)),
        Ok(Some(volume))
    );
    let mut replacing = tick.clone();
    replacing.steps.push((Kind::Replace, shard));
    assert_eq!(
        (replacing.allowed(&volume), replacing.over()),
        (None, Err(()))
    );
    replacing.sent.clear();
    assert_eq!(replacing.over(), Err(()));
}

fn episode(at: u64, scope: Vec<usize>, action: Action, heal: Option<u64>) -> Episode {
    Episode {
        trigger: Trigger::AtTime(at),
        scope,
        action,
        heal,
    }
}

fn due(round: u64) -> impl Fn(&Trigger) -> bool {
    move |trigger: &Trigger| matches!(*trigger, Trigger::AtTime(at) if round >= at)
}

/// A store episode opens a window of every actor's counts at its firing. A store outage heals in the round the
/// store's clock ends it and its first recovery window closes `RECOVERY_ROUNDS` later, each at the start of its
/// round, whichever round the script's next step falls in, so `during` and `first` hold each actor's requests of
/// exactly those rounds. An unscoped outage stops every actor, a control-plane episode emits its zone's change and
/// opens no store window, and a crash opens no window.
#[test]
fn a_dependency_fault_window_counts_each_actor_s_requests_of_the_fault_and_of_the_first_recovery_window()
 {
    let heal = 3;
    let close = heal + RECOVERY_ROUNDS;
    let mut faults = Faults::new(
        vec![
            episode(1, Vec::new(), Action::Outage, Some(heal - 1)),
            episode(1, Vec::new(), Action::PlaneOutage(1), Some(close)),
            episode(2, vec![0], Action::Crash, None),
        ],
        2,
    );
    let store = Shared::new();
    let key = Key::Shard(crate::storage::store_tests::shard());
    let read = |faults: &Faults, actor: u32, now: u64| {
        faults.store.borrow_mut().set_now(now);
        let mut faulted = Faulted {
            inner: store.clone(),
            actor,
            faults: faults.store.clone(),
        };
        Store::read(&mut faulted, &key).is_ok()
    };
    assert_eq!(faults.step(0, due(0)), []);
    assert!(read(&faults, 7, 0));
    assert_eq!(faults.step(1, due(1)), [Effect::Plane(1, true)]);
    assert!(
        !read(&faults, 7, 1) && !read(&faults, 8, 2),
        "an unscoped outage stops every actor"
    );
    assert_eq!(faults.step(2, due(2)), [Effect::Crash(0)]);
    let [outage] = faults.windows.as_slice() else {
        panic!("one store window: {:?}", faults.windows);
    };
    assert_eq!((outage.fired, outage.healed()), (1, None));
    assert_eq!(outage.reach, Reach::Every);
    assert_eq!(outage.during(), None, "the fault is in force");

    // No step of the script falls between the heal and the close of the first recovery window.
    faults.round(heal);
    let sent = |reads, stopped| Sent {
        reads,
        writes: 0,
        stopped,
    };
    let stopped = vec![((7, key), sent(1, 1)), ((8, key), sent(1, 1))];
    assert_eq!(faults.windows[0].during(), Some((1..heal, stopped.clone())));
    assert_eq!(faults.windows[0].first(), None);
    assert!(
        read(&faults, 7, heal),
        "the outage ended on the store's clock"
    );
    for round in heal + 1..close {
        faults.round(round);
        assert_eq!(faults.windows[0].first(), None, "round {round}");
        assert!(read(&faults, 7, round));
    }
    faults.round(close);
    assert!(read(&faults, 7, close));
    let recovered = vec![((7, key), sent(RECOVERY_ROUNDS, 0))];
    assert_eq!(
        faults.windows[0].first(),
        Some((heal..close, recovered.clone()))
    );
    assert_eq!(
        faults.step(close + 1, due(close + 1)),
        [Effect::Plane(1, false)]
    );
    assert_eq!(faults.windows[0].during(), Some((1..heal, stopped)));
    assert_eq!(faults.windows[0].first(), Some((heal..close, recovered)));
    assert_eq!(faults.windows.len(), 1);
    assert_eq!(
        store.0.borrow().requests(&key),
        faults.store.borrow().passed(&key)
    );
}

/// A store arm with an empty scope queues no arm and faults no actor, and one that scopes an actor faults that actor
/// alone; its heal is the script step that withdraws the arm.
#[test]
fn a_store_arm_s_window_reaches_the_actors_its_scope_lists() {
    let arm = Action::Store(Arm::Unavailable);
    let mut faults = Faults::new(
        vec![
            episode(0, Vec::new(), arm.clone(), Some(2)),
            episode(0, vec![9], arm, Some(2)),
        ],
        2,
    );
    assert_eq!(faults.step(0, due(0)), []);
    let [none, one] = faults.windows.as_slice() else {
        panic!("two store windows: {:?}", faults.windows);
    };
    assert_eq!(none.reach, Reach::Listed(Vec::new()));
    assert!(!none.reach.holds(0) && !none.reach.holds(9));
    assert!(one.reach.holds(9) && !one.reach.holds(8));
    assert_eq!(
        (
            faults.store.borrow().queued(0),
            faults.store.borrow().queued(9)
        ),
        (0, 1)
    );
    faults.round(2);
    assert_eq!(
        faults.windows[1].healed(),
        None,
        "the script's step heals an arm"
    );
    assert_eq!(faults.step(3, due(3)), []);
    assert_eq!(faults.windows[1].healed(), Some(3));
    assert_eq!(faults.store.borrow().queued(9), 0);

    let write = Action::StoreWrite(Arm::Timeout { commit: true });
    let mut writes = Faults::new(vec![episode(0, vec![9], write, Some(2))], 2);
    assert_eq!(writes.step(0, due(0)), []);
    assert_eq!(writes.store.borrow().queued(9), 1);
    assert_eq!(writes.windows, []);
}

/// The preflight admits a control-plane outage of a zone with a zone double, one outage a zone, and refuses an
/// outage of a zone outside the fleet's, of any zone in a fleet with no zone double, and a second outage of one
/// zone.
#[test]
fn a_control_plane_outage_is_admitted_once_a_zone_and_only_for_a_zone_with_a_double() {
    let outage = |zone| episode(0, Vec::new(), Action::PlaneOutage(zone), Some(4));
    let refused = |episode| {
        let kind = super::faults::Kind::PlaneOutage;
        Err(super::faults::Inadmissible { episode, kind })
    };
    let two = Faults::new(vec![outage(1), outage(2)], 2);
    assert_eq!(two.admit_planes(2), Ok(()));
    assert_eq!(two.admit_planes(1), refused(1));
    assert_eq!(two.admit_planes(0), refused(0));
    let twice = Faults::new(
        vec![
            outage(1),
            episode(9, Vec::new(), Action::Outage, None),
            outage(1),
        ],
        2,
    );
    assert_eq!(twice.admit_planes(1), refused(2));
    assert_eq!(Faults::new(vec![outage(0)], 2).admit_planes(1), refused(0));
}

/// While a zone's control plane is down the loop's effect boundary fails each create, attach and detach unknown,
/// counts it as refused and as sent and hands none to the zone double, and an attach the crash arm aims at stays aimed
/// with the incarnation alive. With the plane up each call reaches the double and counts as sent under its own kind,
/// and the aimed attach then fires its arm once.
#[test]
fn the_effect_boundary_refuses_every_call_while_the_plane_is_down_and_keeps_the_crash_arm() {
    use super::reconcile::{Aim, Effected, Effects};
    use crate::failover::loss::{CreateError, Provider};
    use crate::failover::reconcile::Detachable;
    use crate::failover::sim::{host, instance};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
    use crate::failover::zone_loop::sources::{AttachReply, Attacher, DetachReply, Witness};
    use crate::failover::zone_loop::tests::world::World;
    let volume = crate::failover::records::VolumeId::new("vol-0a1").expect("a volume id");
    let layout = crate::failover::records::Layout {
        units: 8,
        slots: 4,
        slot_units: 2,
        entries: 4,
    };
    let condition = VolumeCondition {
        state: ListedVolumeState::InUse,
        status: VolumeStatus::Ok,
    };
    let mut double = World::new(Zone(1));
    double.volume(volume, condition);
    double.attach(volume, instance(1));
    let effects = Rc::new(RefCell::new(Effected {
        aim: Some((Aim::Attach(volume), Arm::Pass)),
        recorded: vec![(volume, instance(2))],
        ..Effected::default()
    }));
    let ended = Detachable::forged(Zone(1), volume, host(1), 1, instance(1));
    let mutating = |double: &World| {
        let events = double.events().into_iter();
        let calls = events.filter(|event| matches!(event, Event::Attach(..) | Event::Detach(..)));
        (
            calls.count(),
            double.provider.calls,
            double.volumes[0].attachments.clone(),
        )
    };
    let before = mutating(&double);
    let mut down = Effects {
        zone: &mut double,
        effects: effects.clone(),
        requests: None,
        down: true,
        refused: 0,
        sent: [0; 3],
    };
    assert_eq!(down.create("token", layout), Err(CreateError::Unknown));
    assert_eq!(down.attach(volume, instance(2)), AttachReply::Unknown);
    assert_eq!(down.detach(Witness::Ended(&ended)), DetachReply::Unknown);
    assert_eq!(down.refused, 3);
    assert_eq!(down.sent, [1, 1, 1], "a refused request counts as sent");
    assert_eq!(mutating(&double), before);
    {
        let held = effects.borrow();
        assert!(held.aim.is_some() && !held.dead && held.taken.is_none());
        assert_eq!(held.calls, 3);
    }
    let mut up = Effects {
        zone: &mut double,
        effects: effects.clone(),
        requests: None,
        down: false,
        refused: 0,
        sent: [0; 3],
    };
    assert_eq!(up.attach(volume, instance(2)), AttachReply::Accepted);
    assert_eq!((up.refused, up.sent), (0, [0, 1, 0]));
    {
        let held = effects.borrow();
        assert!(
            held.aim.is_none() && held.dead,
            "the aimed attach fired its arm"
        );
        assert_eq!(held.taken, Some((1, 2)));
    }
    effects.borrow_mut().dead = false;
    let mut up = Effects {
        zone: &mut double,
        effects,
        requests: None,
        down: false,
        refused: 0,
        sent: [0; 3],
    };
    assert!(up.create("token", layout).is_ok());
    assert_eq!(up.sent, [1, 0, 0], "a create counts as a create");
    assert_eq!(up.detach(Witness::Ended(&ended)), DetachReply::Accepted);
    assert_eq!((up.refused, up.sent), (0, [1, 0, 1]));
    let ids = vec![instance(2).as_str().to_owned()];
    assert_eq!(mutating(&double), (2, 1, ids));
}

/// `RaceCalls::attachments` reads the double's next listing reply from the acting incarnation's zone snapshot. The
/// read preserves the event log, the scripted reply queue and the call counts. The snapshot reflects attachments made
/// through the acting incarnation's effects. A dead racing incarnation reads `Unlisted`, and the race's create,
/// delivery, attach and detach each panic.
#[test]
fn the_race_lists_attachments_from_the_zone_snapshot_and_panics_at_every_other_call() {
    use super::reconcile::{Effected, Effects, Listings, RaceCalls};
    use crate::failover::attachments::{ControlPlane, Unlisted};
    use crate::failover::loss::Provider;
    use crate::failover::planned::REQUEST_LEN;
    use crate::failover::reconcile::Detachable;
    use crate::failover::sim::{host, instance};
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
    use crate::failover::zone_loop::sources::{AttachReply, Attacher, RequestSink, Witness};
    use crate::failover::zone_loop::tests::world::World;
    let volume = crate::failover::records::VolumeId::new("vol-0a1").expect("a volume id");
    let other = crate::failover::records::VolumeId::new("vol-0b2").expect("a volume id");
    let condition = VolumeCondition {
        state: ListedVolumeState::InUse,
        status: VolumeStatus::Ok,
    };
    let mut double = World::new(Zone(1));
    double.volume(volume, condition);
    double.attach(volume, instance(1));
    let ids = |of: &[u64]| -> Vec<String> {
        (of.iter())
            .map(|n| instance(*n).as_str().to_owned())
            .collect()
    };
    let zone = Rc::new(RefCell::new(Effected {
        listings: Some(Listings::of(&double)),
        ..Effected::default()
    }));
    let own = Rc::new(RefCell::new(Effected::default()));
    let mut race = RaceCalls {
        zone: zone.clone(),
        own: own.clone(),
    };
    let logged = double.events().len();
    assert_eq!(race.attachments(&volume), Ok(ids(&[1])));
    assert_eq!(race.attachments(&other), Err(Unlisted));
    assert_eq!(
        double.events().len(),
        logged,
        "the race's listing logs no event"
    );
    let mut calls = Effects {
        zone: &mut double,
        effects: zone.clone(),
        requests: None,
        down: false,
        refused: 0,
        sent: [0; 3],
    };
    assert_eq!(calls.attach(volume, instance(2)), AttachReply::Accepted);
    assert_eq!(race.attachments(&volume), Ok(ids(&[1, 2])));
    double.faults.listings.insert(volume, [ids(&[3])].into());
    let mut calls = Effects {
        zone: &mut double,
        effects: zone.clone(),
        requests: None,
        down: false,
        refused: 0,
        sent: [0; 3],
    };
    calls.relist();
    let logged = double.events().len();
    assert_eq!(race.attachments(&volume), Ok(ids(&[3])));
    assert_eq!(race.attachments(&volume), Ok(ids(&[3])));
    assert_eq!(
        double.events().len(),
        logged,
        "the race's listing logs no event"
    );
    assert_eq!((zone.borrow().calls, own.borrow().calls), (1, 0));
    let scripted = ControlPlane::attachments(&mut double, &volume);
    assert_eq!(scripted, Ok(ids(&[3])), "the scripted reply stays queued");
    assert_eq!(
        ControlPlane::attachments(&mut double, &volume),
        Ok(ids(&[1, 2]))
    );
    own.borrow_mut().dead = true;
    assert_eq!(race.attachments(&volume), Err(Unlisted));
    let layout = crate::failover::records::Layout {
        units: 8,
        slots: 4,
        slot_units: 2,
        entries: 4,
    };
    let ended = Detachable::forged(Zone(1), volume, host(1), 1, instance(1));
    let mut panicked = |call: &mut dyn FnMut(&mut RaceCalls)| {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(&mut race)));
        let payload = caught.expect_err("the race's call panics");
        payload
            .downcast_ref::<&str>()
            .map(|message| message.to_string())
    };
    let messages = [
        panicked(&mut |race| {
            let _ = race.create("token", layout);
        }),
        panicked(&mut |race| {
            let _ = race.deliver(host(1), &[0; REQUEST_LEN]);
        }),
        panicked(&mut |race| {
            let _ = race.attach(volume, instance(3));
        }),
        panicked(&mut |race| {
            let _ = race.detach(Witness::Ended(&ended));
        }),
    ];
    let expected = [
        "an unreached provider's create was called",
        "an unreached request sink's delivery was called",
        "an unreached attacher's attach was called",
        "an unreached attacher's detach was called",
    ];
    assert_eq!(messages, expected.map(|message| Some(message.to_owned())));
}

/// An actor's passed count holds the requests its `Faulted` reach handed on, and a wrapper below the reach can
/// refuse one of them before the shared store: a census read of a dead loop incarnation counts as sent and passed
/// by the reconciler and reaches neither the tally nor the store.
#[test]
fn a_request_a_dead_incarnation_refuses_counts_as_passed_and_does_not_reach_the_store() {
    use super::reconcile::{Counted, Crashing, Effected};
    use crate::storage::store::sim::{ActorFaults, AsReconciler};
    let store = Shared::new();
    let faults = Rc::new(RefCell::new(ActorFaults::default()));
    let effects = Rc::new(RefCell::new(Effected::default()));
    let counts = Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    let mut reach = Faulted {
        inner: AsReconciler(Crashing {
            store: Counted {
                inner: store.clone(),
                counts: counts.clone(),
            },
            effects: effects.clone(),
        }),
        actor: 6,
        faults: faults.clone(),
    };
    let key = Key::Standbys(Zone(1));
    assert_eq!(Store::read(&mut reach, &key), Ok(None));
    effects.borrow_mut().dead = true;
    assert!(Store::read(&mut reach, &key).is_err());
    let sent = faults.borrow().sent(6, &key);
    assert_eq!((sent.reads, sent.stopped, sent.passed()), (2, 0, 2));
    assert_eq!(faults.borrow().passed(&key), 2);
    assert_eq!(store.0.borrow().requests(&key), 1);
    assert_eq!(counts.borrow().get(&key), Some(&1));
}

/// Every tick sends on each record exactly the requests of its survey and of its steps other than a waiting
/// release, the detach and each release that runs among them. The tick that detaches allows the volume record one
/// read for the detach beside its survey's and its reservation's, and one more read of that record passes the
/// tick's bound by no row.
pub(super) fn a_store_outage_of_an_attached_host_holds_its_enrollment_and_the_loop_detaches_its_instance_on(
    root: u64,
    bound: &'static str,
) {
    use super::degraded::{
        STUCK_CELL, STUCK_ENROLL_ROUNDS, STUCK_HOST, STUCK_HOST_ID, STUCK_ROUNDS,
    };
    use super::reconcile::Reclaim;
    let report = passing(&Config::enroll_outage(root));
    let shard = report.shards[STUCK_CELL].placement.shard.get();
    let [window] = report.degraded.windows.as_slice() else {
        panic!("one store window: {:?}", report.degraded.windows);
    };
    assert_eq!(window.reach, Reach::Listed(vec![STUCK_HOST as u32]));
    let healed = window.healed().expect("the outage healed");
    assert_eq!(healed, window.fired + STUCK_ROUNDS);
    let (span, sent) = window.during().expect("the counts at the heal");
    let of_host: Vec<_> = (sent.iter())
        .filter(|((actor, _), _)| *actor == STUCK_HOST as u32)
        .collect();
    let volume = Key::Volume(report.shards[STUCK_CELL].placement.volume);
    let waits = of_host.iter().find(|((_, key), _)| *key == volume);
    let waits = waits.map(|(_, sent)| *sent).expect("the wait's role reads");
    assert!(waits.reads >= 1 && waits.passed() == 0, "{waits:?}");
    assert!(of_host.iter().all(|(_, sent)| sent.passed() == 0));
    let plans = |kind: Kind| move |tick: &Tick| tick.steps.contains(&(kind, shard));
    let attach = tick_at(&report, plans(Kind::Attach));
    let ended = tick_at(&report, plans(Kind::End));
    let detach = tick_at(&report, plans(Kind::Detach));
    let release = tick_at(&report, plans(Kind::ReleaseAttach));
    let round = |at: usize| report.degraded.ticks[at].round;
    assert!(span.contains(&round(attach)) && span.contains(&round(detach)));
    assert!(attach < ended && ended < detach && detach < release);
    // The enrollment timer starts at the first survey after the attach request. Its expiry ends the attach before
    // the request reaches `attach_stuck_us`.
    let listed = round(attach) + super::reconcile::TICK_ROUNDS;
    assert_eq!(round(ended), listed + STUCK_ENROLL_ROUNDS);
    let zone = report.shards[STUCK_CELL].placement.zone;
    let requested = super::reconcile::zone_config(zone, 1, 1).attach_stuck_us / ROUND_US;
    assert!(round(ended) - round(attach) < requested);
    // The period's first role read each tick from the attach to the end.
    let periods = (round(ended) - round(attach)) / super::reconcile::TICK_ROUNDS;
    assert_eq!(waits.reads, periods, "{waits:?}");
    // The stuck host's attach ends, is detached and is released once, in that order. The release waits for two
    // listings a settle time apart that read the attach gone, so two ticks or more plan it before it runs.
    let reclaims = &report.recon.reclaims;
    let of_stuck = reclaims
        .iter()
        .filter(|(of, _, host)| (*of, *host) == (shard, STUCK_HOST_ID));
    let of_stuck: Vec<Reclaim> = of_stuck.map(|(_, kind, _)| *kind).collect();
    assert_eq!(
        of_stuck,
        [Reclaim::End, Reclaim::Detach, Reclaim::Release],
        "{reclaims:?}"
    );
    assert_eq!(report.recon.unordered, 0);
    let releasing = report.degraded.ticks[release..].iter();
    assert!(
        releasing
            .take_while(|tick| plans(Kind::ReleaseAttach)(tick))
            .count()
            >= 2
    );
    let designated: Vec<(u64, u64)> = (report.recon.designations.iter())
        .filter(|d| d.shard == shard)
        .map(|d| (d.host, d.round))
        .collect();
    assert!(
        matches!(designated.as_slice(), [(host, at)] if *host != STUCK_HOST_ID && *at > round(detach))
    );
    assert!(report.evidence.settled.iter().all(|settled| settled.served));
    assert!(taken(&report).is_empty());
    exact(&report);
    // The detach tick's bound: its survey, its reservation and the detach each read the volume record once.
    let tick = report.degraded.ticks[detach].clone();
    assert_eq!(tick.steps, [(Kind::Detach, shard), (Kind::Reserve, shard)]);
    assert_eq!(tick.allowed(&volume), Some((3, 0)));
    let mut repeated = tick.clone();
    for (key, sent) in &mut repeated.sent {
        sent.reads += u64::from(*key == volume);
    }
    assert_eq!(
        repeated.over().map(|over| over.map(|at| at.0)),
        Ok(Some(volume))
    );
    let mut undetached = tick.clone();
    undetached.steps.retain(|(kind, _)| *kind != Kind::Detach);
    assert_eq!(
        undetached.over().map(|over| over.map(|at| at.0)),
        Ok(Some(volume))
    );
    enroll_outage_controls(&report, (detach, release), bound);
}

fn enroll_outage_controls(report: &Report, (detach, release): (usize, usize), bound: &'static str) {
    use super::degraded::{STUCK_CELL, STUCK_HOST, STUCK_HOST_ID};
    use super::reconcile::Reclaim;
    assert_eq!(bound, oracles::ENROLL_BOUND);
    let shard = report.shards[STUCK_CELL].placement.shard.get();
    let volume = Key::Volume(report.shards[STUCK_CELL].placement.volume);
    let actor = STUCK_HOST as u32;
    let edited = |change: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        change(&mut altered);
        altered
    };
    // The snapshots are cumulative, so a change of the fault's counts shows at the heal and after it.
    let counts = |report: &mut Report, change: &dyn Fn(&mut Sent)| {
        let Close::Healed { counts, after, .. } = &mut report.degraded.windows[0].close else {
            panic!("a healed window");
        };
        for snapshot in [Some(counts), after.as_mut()].into_iter().flatten() {
            let row = snapshot.get_mut(&(actor, volume));
            change(row.expect("the host's role reads"));
        }
    };
    let passed = edited(&|r| counts(r, &|sent| sent.stopped -= 1));
    assert_eq!(judged(&passed), Some(bound));
    let stormed = edited(&|r| {
        counts(r, &|sent| {
            (sent.reads, sent.stopped) = (sent.reads + 20, sent.stopped + 20)
        })
    });
    assert_eq!(judged(&stormed), Some(bound));
    let (fired, healed) = {
        let window = &report.degraded.windows[0];
        (window.fired, window.healed().expect("the outage healed"))
    };
    let enrolled = edited(&|r| {
        let mut early = r.recon.designations[0];
        (early.shard, early.host, early.round) = (shard, STUCK_HOST_ID, healed - 1);
        r.recon.designations.push(early);
    });
    assert_eq!(judged(&enrolled), Some(bound));
    let later = edited(&|r| {
        let mut late = r.recon.designations[0];
        (late.shard, late.host, late.round) = (shard, STUCK_HOST_ID, healed);
        r.recon.designations.push(late);
    });
    assert_eq!(judged(&later), None);
    let open = edited(&|r| r.degraded.windows[0].close = Close::Open);
    assert_eq!(judged(&open), Some(oracles::UNCOUNTED));
    assert!(fired < healed);
    let unhealed = edited(&|r| {
        if let Close::Healed { after, .. } = &mut r.degraded.windows[0].close {
            *after = None;
        }
    });
    assert_eq!(unrun(&unhealed), Some(oracles::FAULT_HEALED));
    // The host sent nothing inside its outage: its counts at the heal and after it are those at the firing.
    let unheld = edited(&|r| {
        let super::faults::Window { at_fire, close, .. } = &mut r.degraded.windows[0];
        let Close::Healed { counts, after, .. } = close else {
            panic!("a healed window");
        };
        for snapshot in [Some(counts), after.as_mut()].into_iter().flatten() {
            snapshot.retain(|(of, _), _| *of != actor);
            let fired = at_fire.iter().filter(|((of, _), _)| *of == actor);
            snapshot.extend(fired.map(|(key, sent)| (*key, *sent)));
        }
    });
    assert_eq!(unrun(&unheld), Some(oracles::ENROLL_HELD));
    let undetached = edited(&|r| unplan(r, (Kind::Detach, shard), |_| true));
    assert_eq!(judged(&undetached), None);
    assert_eq!(unrun(&undetached), Some(oracles::DETACH_REQUESTED));
    let unsent = edited(&|r| {
        r.recon
            .reclaims
            .retain(|(of, kind, _)| (*of, *kind) != (shard, Reclaim::Detach))
    });
    assert_eq!(unrun(&unsent), Some(oracles::DETACH_REQUESTED));
    let unreleased = edited(&|r| unplan(r, (Kind::ReleaseAttach, shard), |_| true));
    assert_eq!(judged(&unreleased), None);
    assert_eq!(unrun(&unreleased), Some(oracles::RELEASE_PLANNED));
    let early = edited(&|r| {
        let step = (Kind::ReleaseAttach, shard);
        let from = r.degraded.ticks[release].round;
        unplan(r, step, |tick| tick.round >= from);
        plan(
            r,
            detach - 1,
            step,
            actuate::Verdict::Wait(Reason::Settling),
        );
    });
    assert_eq!(judged(&early), None);
    assert_eq!(unrun(&early), Some(oracles::RELEASE_PLANNED));
}

/// The reconcilers' dependency-fault judgment reads a report against the run's script and the reconcilers' own
/// log. A control-plane window of a zone the script names no outage for, and a store window whose reach is not its
/// episode's, fail the unscripted rule. A control-plane outage's status rows and listing allowance are those of the
/// ticks the log holds inside it, so one more status row with one more listing fails the status rule. The tick
/// judged past the first recovery window is the first by round, wherever the log holds it. A reservation step in a
/// tick's plan that no outcome row of the reconcilers' log bears out fails the unplanned rule, with its census read
/// counted in the tick and the window. A count row with more stopped requests than reads and writes fails its
/// bound. The deferred witness reads the charged reconciler's tick rounds, the takeover witness of a control-plane
/// outage the zone's owners at its two readings with the shards' record histories, and the release witness of the
/// stuck enrollment the ticks' rounds.
#[test]
fn a_dependency_fault_report_is_bound_to_its_script_its_logged_ticks_and_the_reconcilers_log() {
    let texts = [
        (
            oracles::UNSCRIPTED,
            "a dependency-fault run holds a store window or a control-plane outage that its script does not fire; or in the drawn cycles its logged rounds or its installed episodes are not its root's draw, or it holds no window for a store window or a control-plane outage its drawn rounds define",
        ),
        (
            oracles::UNPLANNED,
            "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced",
        ),
        (
            oracles::PLANE_HEAL_BOUND,
            "a zone double took more instance listings or volume listings than one per tick of its loop in the first recovery window after its outage",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    let plane = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert_eq!(judged(&plane), None);
    let mut rezoned = plane.clone();
    rezoned.degraded.planes[0].zone = 2;
    assert_eq!(judged(&rezoned), Some(oracles::UNSCRIPTED));
    let mut ticked = plane.clone();
    let row = &mut ticked.degraded.planes[0];
    row.ticks += 1;
    row.complete.push((false, false));
    row.during.push(Event::Instances);
    assert_eq!(judged(&ticked), Some(oracles::PLANE_STATUS));

    let store = run_shared(&Config::store_outage(1)).expect("a run inside the limits");
    assert_eq!(judged(&store), None);
    let mut reached = store.clone();
    reached.degraded.windows[0].reach = Reach::Listed(vec![reconciler() + 1]);
    assert_eq!(judged(&reached), Some(oracles::UNSCRIPTED));
    let mut acted = store.clone();
    acted.degraded.windows[0].action = Action::Latency(1);
    assert_eq!(judged(&acted), Some(oracles::UNSCRIPTED));
    let mut twice = store.clone();
    let second = twice.degraded.windows[0].clone();
    twice.degraded.windows.push(second);
    assert_eq!(judged(&twice), Some(oracles::UNSCRIPTED));

    let slow = run_shared(&Config::store_latency(1)).expect("a run inside the limits");
    assert_eq!(judged(&slow), None);
    let healed = slow.degraded.windows[0].healed().expect("the heal");
    let resumed = tick_at(&slow, |tick| tick.round >= healed);
    let (recovery, _) = slow.degraded.windows[0].first().expect("the first window");
    let census = Key::Standbys(Zone(1));
    let mut earlier = slow.clone();
    let mut early = earlier.degraded.ticks[resumed].clone();
    early.round -= 1;
    assert!(early.round >= recovery.end, "{recovery:?}");
    let (allowed, _) = early.allowed(&census).expect("a tabled plan");
    early.sent = vec![(
        census,
        Sent {
            reads: allowed + 1,
            ..Sent::default()
        },
    )];
    earlier.degraded.ticks.push(early);
    assert_eq!(judged(&earlier), Some(oracles::HEAL_BOUND));

    let mut reserved = slow.clone();
    let inside = slow.degraded.windows[0].fired..healed;
    let at = tick_at(&slow, |tick| inside.contains(&tick.round));
    let tick = &mut reserved.degraded.ticks[at];
    tick.steps.push((Kind::Reserve, tick.shards[0]));
    send(&mut reserved, at, census, (1, 0));
    assert_eq!(judged(&reserved), Some(oracles::UNPLANNED));

    // A count row's stopped requests are among its reads and writes: the resumed tick logged with one stopped
    // request and no read or write fails the heal bound.
    let mut stopped = slow.clone();
    stopped.degraded.ticks[resumed].sent = vec![(
        census,
        Sent {
            stopped: 1,
            ..Sent::default()
        },
    )];
    assert_eq!(judged(&stopped), Some(oracles::HEAL_BOUND));
    // The deferred witness reads the charged reconciler's tick rounds: the fleet's count alone, on the outage
    // report whose ticks run a period apart, reaches none.
    let deferred = |report: &Report| {
        let witnesses = oracles::store_latency_witnesses(report);
        witnesses.contains(&(true, oracles::LATENCY_DEFERRED))
    };
    assert!(deferred(&slow));
    let mut counted = store.clone();
    counted.degraded.delayed = 1;
    assert!(!deferred(&counted));

    // The takeover witness of a control-plane outage reads the zone's owners at the outage's two readings and the
    // shards' record histories: one more takeover than shards that changed owner, and a count with no changed
    // owner, reach none.
    let took = |report: &Report| {
        let witnesses = oracles::plane_witnesses(report);
        witnesses.contains(&(true, oracles::PLANE_TAKEOVER))
    };
    assert!(took(&plane));
    let mut more = plane.clone();
    let end = more.degraded.planes[0].at_end.as_mut();
    end.expect("the run's final reading").taken += 1;
    assert!(!took(&more));
    let mut unmoved = plane.clone();
    let close = unmoved.degraded.planes[0].at_close.as_ref();
    let owners = close.expect("the heal's reading").owners.clone();
    let end = unmoved.degraded.planes[0].at_end.as_mut();
    end.expect("the run's final reading").owners = owners;
    assert!(!took(&unmoved));

    // The stuck enrollment's window is its script's outage over the stuck host, and its release is planned on a
    // tick later by round than the detach.
    let stuck = run_shared(&Config::enroll_outage(1)).expect("a run inside the limits");
    assert_eq!(judged(&stuck), None);
    let mut elsewhere = stuck.clone();
    elsewhere.degraded.windows[0].reach = Reach::Listed(vec![0]);
    assert_eq!(judged(&elsewhere), Some(oracles::UNSCRIPTED));
    let mut slowed = stuck.clone();
    slowed.degraded.windows[0].action = Action::Latency(3);
    assert_eq!(judged(&slowed), Some(oracles::UNSCRIPTED));
    let shard = stuck.shards[super::degraded::STUCK_CELL]
        .placement
        .shard
        .get();
    let planned = |kind: Kind| tick_at(&stuck, |tick| tick.steps.contains(&(kind, shard)));
    let (detach, release) = (planned(Kind::Detach), planned(Kind::ReleaseAttach));
    assert!(release > detach);
    let released = |report: &Report| {
        let witnesses = oracles::enroll_outage_witnesses(report);
        witnesses.contains(&(true, oracles::RELEASE_PLANNED))
    };
    assert!(released(&stuck));
    let mut reordered = stuck.clone();
    reordered.degraded.ticks[release].round = stuck.degraded.ticks[detach].round - 1;
    assert!(!released(&reordered));
    // The stuck host's requests inside its outage are stopped role reads: its volume-record reads counted as
    // writes, and counted on another shard's volume record, each fail the enrollment bound.
    let host = super::degraded::STUCK_HOST as u32;
    let waiting = Key::Volume(stuck.shards[super::degraded::STUCK_CELL].placement.volume);
    let other = Key::Volume(stuck.shards[0].placement.volume);
    assert_ne!(waiting, other);
    let rekeyed = |to: Key, written: bool| {
        let mut report = stuck.clone();
        let super::faults::Window { at_fire, close, .. } = &mut report.degraded.windows[0];
        let Close::Healed { counts, after, .. } = close else {
            panic!("a healed window");
        };
        for map in [Some(at_fire), Some(counts), after.as_mut()]
            .into_iter()
            .flatten()
        {
            let Some(read) = map.remove(&(host, waiting)) else {
                continue;
            };
            let moved = match written {
                true => Sent {
                    reads: 0,
                    writes: read.reads,
                    stopped: read.stopped,
                },
                false => read,
            };
            map.insert((host, to), moved);
        }
        report
    };
    assert_eq!(judged(&rekeyed(waiting, true)), Some(oracles::ENROLL_BOUND));
    assert_eq!(judged(&rekeyed(other, false)), Some(oracles::ENROLL_BOUND));
    // A window closes at or after the round it fired in: one whose heal precedes its firing has no span to judge.
    let mut reversed = stuck.clone();
    let fired = reversed.degraded.windows[0].fired;
    assert!(fired > 0);
    if let Close::Healed { round, .. } = &mut reversed.degraded.windows[0].close {
        *round = fired - 1;
    }
    assert_eq!(judged(&reversed), Some(oracles::UNCOUNTED));
    let mut unfired = plane.clone();
    let row = &mut unfired.degraded.planes[0];
    row.healed = Some(row.fired - 1);
    assert_eq!(judged(&unfired), Some(oracles::UNCOUNTED));
    // The first recovery window after a control-plane outage holds one instance listing and one volume listing for
    // each tick of the zone's loop in it.
    for listing in [Event::Instances, Event::Volumes] {
        let mut relisted = plane.clone();
        let first = relisted.degraded.planes[0].first.as_mut();
        first.expect("a first recovery window").push(listing);
        assert_eq!(
            judged(&relisted),
            Some(oracles::PLANE_HEAL_BOUND),
            "{listing:?}"
        );
    }
    // A store window that healed did so its episode's rounds after it fired.
    let mut early = slow.clone();
    let Close::Healed { round, .. } = &mut early.degraded.windows[0].close else {
        panic!("a healed window");
    };
    *round -= 1;
    assert_eq!(judged(&early), Some(oracles::UNSCRIPTED));
    // A window's snapshots are cumulative: a count at the heal below the firing's, and a key of the firing that the
    // heal's snapshot lacks, each fail the uncounted rule.
    let fired = &slow.degraded.windows[0].at_fire;
    let (row, before) = fired
        .iter()
        .find(|(_, sent)| sent.reads > 0)
        .expect("a count");
    let lowered = |remove: bool| {
        let mut report = slow.clone();
        let Close::Healed { counts, .. } = &mut report.degraded.windows[0].close else {
            panic!("a healed window");
        };
        match remove {
            true => drop(counts.remove(row)),
            false => counts.get_mut(row).expect("the count").reads = before.reads - 1,
        }
        report
    };
    assert_eq!(judged(&lowered(false)), Some(oracles::UNCOUNTED));
    assert_eq!(judged(&lowered(true)), Some(oracles::UNCOUNTED));
    // A tick surveys the shards the fleet places in its zone: a shard past them in the tick's scope, with one read
    // of its record in the tick and the window, fails the fault bound.
    let mut widened = slow.clone();
    let foreign = crate::net::ownership::Shard::new(60).expect("a shard number");
    assert!(
        slow.shards
            .iter()
            .all(|shard| shard.placement.shard != foreign)
    );
    widened.degraded.ticks[at].shards.push(foreign.get());
    send(&mut widened, at, Key::Shard(foreign), (1, 0));
    assert_eq!(judged(&widened), Some(oracles::FAULT_BOUND));
}

/// The report of the store-outage run with an entry that the zone's reconciler refuses to end, the entry's `End`
/// and its volume record's key. The run is seeded with a retained attach entry on s1's volume that binds no
/// instance, of a host the zone's directory does not list, and runs 60 rounds past its script's end, so the entry
/// is stuck inside the run. From then on the reconciler plans no `End` step for the entry and its actuation
/// returns `Alarm(Binding)` on an `End` of the entry's host (`Plan::refused`).
fn refusing() -> (Report, Step, Key) {
    let kind = crate::failover::records::EventKind::Attach;
    let (report, shard, host, key) = retaining(kind, None, |_, _| {});
    let end = Step::End {
        shard,
        host,
        fenced: false,
    };
    (report, end, key)
}

/// The report of the store-outage run on root 1, played 60 rounds past its script's end, whose first shard's volume
/// record gains one entry of `kind` for a host outside the directory, with the shard, the host and the volume
/// record's key. An entry with no `instance` enters ahead of the script. One with an instance enters behind it, and
/// the zone double lists that instance attached to the volume from then on. `ahead` runs ahead of each of the 60
/// rounds, with the round's number among them.
fn retaining(
    kind: crate::failover::records::EventKind,
    instance: Option<crate::failover::attachments::InstanceId>,
    mut ahead: impl FnMut(&mut Fleet<'_>, usize),
) -> (Report, Shard, crate::failover::records::Host, Key) {
    use crate::failover::records::{AttachmentEvent, ERA, Host, VolumeRecord};
    use crate::storage::store::{Outcome, Store, Write};
    const EXTRA_ROUNDS: usize = 60;
    let config = Config::store_outage(1);
    let mut draws = draws::Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let retained = Host::new(4000).expect("a host number");
    let members = &fleet.topology.members;
    assert!(members.iter().all(|member| member.host != retained));
    let (shard, zone) = (
        fleet.cells[0].placement.shard,
        fleet.cells[0].placement.zone,
    );
    let key = Key::Volume(fleet.cells[0].placement.volume);
    let enter = |fleet: &mut Fleet<'_>| {
        let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored volume record");
        let mut volume = VolumeRecord::decode(&item.value).expect("a volume record");
        volume.events.push(AttachmentEvent {
            seq: volume.next,
            kind,
            host: retained,
            era: ERA,
            instance,
        });
        volume.next += 1;
        let write = Write::Exact {
            expect: item.version,
            value: volume.encode(),
        };
        let outcome = Store::write(&mut fleet.store.clone(), &key, &write);
        assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
        if let Some(instance) = instance {
            let double = fleet.double(zone).expect("the zone's double");
            double.attach(volume.volume, instance);
        }
    };
    if instance.is_none() {
        enter(&mut fleet);
    }
    let _guards = super::guards(&config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        if instance.is_some() {
            enter(fleet);
        }
        for round in 0..EXTRA_ROUNDS {
            ahead(fleet, round);
            fleet.turn(live);
        }
        Ok(())
    });
    let report = played.expect("a run inside the limits");
    (report, shard, retained, key)
}

/// The instance the ended entry of [`inheriting`] binds.
fn inherited() -> crate::failover::attachments::InstanceId {
    crate::failover::sim::instance_of_host(crate::failover::sim::host(4000))
}

/// A tick whose plan ran or reported a detach of the inherited entry: whether each detach that found its end
/// unconfirmed wrote a confirmation, and the reads and writes the tick sent on the shard record.
#[derive(Debug)]
struct Detaching {
    wrote: Vec<bool>,
    sent: (u64, u64),
    tick: Tick,
}

/// [`retaining`] over an entry that no reconciler ended, bound to [`inherited`]: the ticks that detach it, with the
/// report and the shard record's key. Each of those ticks is inside its request bound, and the run passes the judgment
/// of its ticks.
fn inheriting(ahead: impl FnMut(&mut Fleet<'_>, usize)) -> (Vec<Detaching>, Report, Key) {
    use crate::failover::records::EventKind;
    let (report, shard, ..) = retaining(EventKind::Ended, Some(inherited()), ahead);
    let key = Key::Shard(shard);
    let ticks = report.degraded.ticks.iter();
    let detaching = ticks.filter(|tick| {
        let detach = (Kind::Detach, shard.get());
        tick.steps.contains(&detach) || tick.refused.contains(&detach)
    });
    let rows = detaching.map(|tick| {
        assert_eq!(tick.over(), Ok(None), "{tick:?}");
        let sent = tick.sent.iter().find(|(of, _)| *of == key);
        let sent = sent.map_or((0, 0), |(_, sent)| (sent.reads, sent.writes));
        let wrote = tick.unconfirmed.iter().map(|&(of, wrote)| {
            assert_eq!(of, shard.get());
            wrote
        });
        Detaching {
            wrote: wrote.collect(),
            sent,
            tick: tick.clone(),
        }
    });
    let rows = rows.collect();
    assert_eq!(oracles::degraded(&report), None);
    (rows, report, key)
}

/// Whether `tick` with one more write on `key` is over its request bound.
fn one_more_is_over(tick: &Tick, key: Key) -> bool {
    let mut again = tick.clone();
    for (of, sent) in &mut again.sent {
        sent.writes += u64::from(*of == key);
    }
    match again.over() {
        Ok(over) => over.is_some_and(|(of, _)| of == key),
        Err(()) => panic!("a tick with no bound: {tick:?}"),
    }
}

/// A loop that finds an entry ended knows of no write-back behind that end, as a loop that restarted between an
/// end's two writes does, so its first detach of the entry reads the shard record and writes it back ahead of the
/// request. That tick is inside its request bound, and one more write of the record is over it, as is the same
/// write in a tick whose detach finds the end confirmed.
#[test]
fn a_tick_s_request_bound_grants_the_first_detach_of_an_inherited_end_its_write_back_alone() {
    let (ticks, report, key) = inheriting(|_, _| {});
    let Detaching { wrote, sent, tick } = &ticks[0];
    assert_eq!((&wrote[..], *sent), (&[true][..], (2, 1)), "{tick:?}");
    assert!(one_more_is_over(tick, key));
    let over = |tick: &Tick| tick.over().map(|over| over.map(|(key, _)| key));
    let mut confirmed = tick.clone();
    confirmed.unconfirmed.clear();
    assert_eq!(over(&confirmed), Ok(Some(key)));
    let ticks = report.degraded.ticks.iter();
    let owed = ticks.filter(|tick| !tick.unconfirmed.is_empty()).count();
    assert_eq!(owed, 1, "the first detach alone");
}

/// The first tick of `report` on which the release of the inherited entry writes its gone mark on `volume`.
fn releasing(report: &Report, shard: Shard, volume: Key) -> Tick {
    let release = (Kind::ReleaseAttach, shard.get());
    let writes = |tick: &&Tick| {
        let wrote = tick
            .sent
            .iter()
            .any(|(key, sent)| *key == volume && sent.writes > 0);
        tick.steps.contains(&release) && wrote
    };
    let found = report.degraded.ticks.iter().find(writes);
    found.expect("the release's tick").clone()
}

/// `Reconciler::release_attach` reads the shard record where the volume record holds fewer than two other open hosts,
/// and [`Tick::allowed`] grants that read there alone. The same release runs over a record that holds the owner and a
/// standby beside the released entry, and over one that holds the owner alone: the first tick sends no second read of
/// the shard record and the second one does. Each is inside its bound, and one more read of the record is over it. A
/// bound that grants the read to every release passes the first tick with that read added.
#[test]
fn a_release_is_granted_the_shard_read_where_fewer_than_two_other_hosts_stand_open() {
    use crate::failover::records::{EventKind, VolumeRecord};
    use crate::storage::store::{Outcome, Store, Write};
    let reads = |tick: &Tick, key: Key| {
        let sent = tick.sent.iter().filter(|(of, _)| *of == key);
        sent.map(|(_, sent)| sent.reads).sum::<u64>()
    };
    let bounded = |tick: &Tick, key: Key| {
        assert_eq!(tick.over(), Ok(None), "{tick:?}");
        let mut again = tick.clone();
        again.sent.push((
            key,
            Sent {
                reads: 1,
                ..Sent::default()
            },
        ));
        let over = again.over().map(|over| over.map(|(key, _)| key));
        assert_eq!(over, Ok(Some(key)), "{tick:?}");
    };
    let (report, shard, retained, volume) =
        retaining(EventKind::Ended, Some(inherited()), |_, _| {});
    let key = Key::Shard(shard);
    let beside = releasing(&report, shard, volume);
    assert_eq!((&beside.reread[..], reads(&beside, key)), (&[][..], 1));
    bounded(&beside, key);

    let at = beside.round;
    let mut edited = false;
    let (report, ..) = retaining(EventKind::Ended, Some(inherited()), |fleet, _| {
        if edited || fleet.round - fleet.host_start + 1 < at {
            return;
        }
        edited = true;
        let item = (fleet.store.0.borrow().current(&volume).cloned()).expect("a volume record");
        let mut held = VolumeRecord::decode(&item.value).expect("a volume record");
        let owner = fleet.record_now(0).owner;
        held.events
            .retain(|event| event.host == owner || event.host == retained);
        held.pairs.retain(|pair| pair.host == owner);
        let write = Write::Exact {
            expect: item.version,
            value: held.encode(),
        };
        let outcome = Store::write(&mut fleet.store.clone(), &volume, &write);
        assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
    });
    let alone = releasing(&report, shard, volume);
    assert_eq!((alone.round, &alone.reread[..]), (at, &[shard.get()][..]));
    bounded(&alone, key);
}

/// The store actor of reconciler 0, whose zone holds the inherited entry.
fn first_reconciler(fleet: &Fleet<'_>) -> u32 {
    fleet.reconcilers[0].actor_id(fleet.topology.members.len())
}

/// A detach that stops ahead of its confirmation is granted no write of the shard record: while the volume's
/// attachments are unread, and on a tick whose plan only reports the detach. Once the listing answers, the detach
/// writes its confirmation inside the bound.
#[test]
fn a_detach_that_waits_or_only_reports_earns_no_write_of_the_shard_record() {
    const READ_AGAIN: usize = 12;
    let (ticks, _, key) = inheriting(|fleet, round| {
        let volume = fleet.cells[0].placement.volume;
        let zone = fleet.cells[0].placement.zone;
        if round == READ_AGAIN {
            let detach = |step: &Step| matches!(step, Step::Detach { .. });
            let reports: Edit = Box::new(move |survey| {
                let plan = survey.edit().plan;
                let (reported, kept) = plan.steps.iter().partition(|step| detach(step));
                plan.steps = kept;
                plan.refused.extend::<Vec<Step>>(reported);
            });
            fleet.reconcilers[0].effects.borrow_mut().edit = Some(reports);
        }
        let double = fleet.double(zone).expect("the zone's double");
        match round {
            0 => drop(double.faults.unlisted.insert(volume)),
            READ_AGAIN => drop(double.faults.unlisted.remove(&volume)),
            _ => {}
        }
    });
    let written = ticks.iter().position(|row| row.sent.1 > 0);
    let written = written.expect("the confirmation");
    let (waiting, rest) = ticks.split_at(written);
    let (reported, waiting) = waiting.split_last().expect("the tick that reports");
    assert!(waiting.len() > 1, "{}", waiting.len());
    for Detaching { wrote, sent, tick } in waiting {
        assert_eq!((&wrote[..], *sent), (&[false][..], (1, 0)), "{tick:?}");
        assert!(one_more_is_over(tick, key), "{tick:?}");
    }
    let Detaching { wrote, sent, tick } = reported;
    assert!(!tick.refused.is_empty() && wrote.is_empty(), "{tick:?}");
    assert_eq!(*sent, (1, 0));
    assert!(one_more_is_over(tick, key), "{tick:?}");
    let Detaching { wrote, sent, tick } = &rest[0];
    assert_eq!((&wrote[..], *sent), (&[true][..], (2, 1)), "{tick:?}");
}

/// A confirmation the store acknowledged counts once, also where the tick's clock overran ahead of the detach it
/// was written for: the next tick's detach is granted no write of the shard record and sends none. A confirmation
/// whose reply was lost is written again, and granted again, on the next tick.
#[test]
fn a_confirmation_is_granted_again_only_while_the_store_has_not_acknowledged_it() {
    for lost in [false, true] {
        let (ticks, _, key) = inheriting(|fleet, round| {
            if round > 0 {
                return;
            }
            if lost {
                let commits = Arm::Timeout { commit: true };
                let actor = first_reconciler(fleet);
                fleet.faults.store.borrow_mut().arm_write(actor, commits);
            } else {
                fleet.reconcilers[0].effects.borrow_mut().overruns = true;
            }
        });
        let [first, next, ..] = &ticks[..] else {
            panic!("two ticks that detach: {ticks:?}");
        };
        let of = |row: &Detaching| (row.wrote.clone(), row.sent);
        assert_eq!(of(first), (vec![true], (2, 1)), "{first:?}");
        match lost {
            true => assert_eq!(of(next), (vec![true], (2, 1)), "{next:?}"),
            false => assert_eq!(of(next), (vec![], (1, 0)), "{next:?}"),
        }
        assert!(one_more_is_over(&next.tick, key), "{next:?}");
    }
}

/// A loop forgets the ends of a shard that its survey omits, so its first detach behind the shard's return writes
/// the confirmation again, inside the bound. The zone double attaches the instance again behind each detach, so the
/// loop detaches it once more each time its settle time passes.
#[test]
fn a_detach_behind_its_shard_s_return_to_the_directory_confirms_the_end_again() {
    const OMITTED: usize = 10;
    let (ticks, ..) = inheriting(|fleet, round| {
        let placement = fleet.cells[0].placement;
        let double = fleet.double(placement.zone).expect("the zone's double");
        let shown = double
            .next_listing(placement.volume)
            .expect("a listed volume");
        if !shown.iter().any(|id| id == inherited().as_str()) {
            double.attach(placement.volume, inherited());
        }
        if round == OMITTED {
            let omits: Edit = Box::new(move |survey| {
                let parts = survey.edit();
                let view = parts.observation.zone.as_mut().expect("the zone's view");
                view.shards.retain(|held| held.shard != placement.shard);
                (parts.plan.steps).retain(|step| step.shard() != placement.shard);
            });
            fleet.reconcilers[0].effects.borrow_mut().edit = Some(omits);
        }
    });
    let confirmed = ticks.iter().filter(|row| row.wrote == [true]);
    let sent: Vec<(u64, u64)> = confirmed.map(|row| row.sent).collect();
    assert_eq!(sent, [(2, 1), (2, 1)]);
}

/// An end that found its entry ended and its host named by the shard record wrote the record back, as every end that
/// returned did, so the detach behind it finds the end confirmed though the step waited. An end that was refused
/// leaves it unconfirmed, but for one whose host the record names standby and whose second write-back the store
/// acknowledged. The outcome alone tells no acknowledged write from one that a peer refused. A release of the record's
/// own standby confirms its entry as a detach does, and one of any other host asks for nothing. The surveys are the
/// one whose plan detaches the inherited entry and copies of it that end or release the entry.
#[test]
fn an_end_that_returned_for_a_named_host_confirms_its_entry() {
    use super::degraded::Confirmed;
    use crate::failover::records::EventKind;
    use crate::failover::zone_loop::actuate::{Outcome, Reclaim, Verdict};
    use crate::failover::zone_loop::plan::Survey;
    let surveys: Rc<RefCell<Vec<Survey>>> = Rc::default();
    let seen = surveys.clone();
    let (_, report, _) = inheriting(|fleet, _| {
        let seen = seen.clone();
        let keeps: Edit = Box::new(move |survey| seen.borrow_mut().push(survey.clone()));
        fleet.reconcilers[0].effects.borrow_mut().edit = Some(keeps);
    });
    let (shard, host) = (
        report.shards[0].placement.shard,
        crate::failover::sim::host(4000),
    );
    let detach = Step::Detach { shard, host };
    let detaching = surveys.take().into_iter();
    let detaching = detaching.filter(|survey| survey.plan().steps.contains(&detach));
    let detaching = detaching.collect::<Vec<_>>().swap_remove(0);
    let mut ending = detaching.clone();
    let parts = ending.edit();
    parts.plan.steps = vec![Step::End {
        shard,
        host,
        fenced: false,
    }];
    let view = parts.observation.zone.as_mut().expect("the zone's view");
    let held = view.shards.iter_mut().find(|held| held.shard == shard);
    let held = held.and_then(|held| held.records.as_mut().ok()?.as_mut());
    let events = &mut held.expect("the shard's records").active.events;
    let entry = events.iter_mut().find(|event| event.host == host);
    entry.expect("the inherited entry").kind = EventKind::Attach;
    let made = |survey: &Survey, reclaim: Option<Reclaim>| -> Vec<Outcome> {
        let of = |&step: &Step| Outcome {
            step,
            verdict: Verdict::Wait(Reason::Moved),
            reply: None,
            reclaim,
            replaced: None,
        };
        survey.plan().steps.iter().map(of).collect()
    };
    let volume = report.shards[0].placement.volume;
    let back = |wrote: Option<bool>| {
        wrote
            .map(|known| (shard, volume, known))
            .into_iter()
            .collect()
    };
    let asks = |wrote| vec![(shard.get(), wrote)];
    for (reclaim, wrote, ends, behind) in [
        (Some(Reclaim::Ended), None, vec![], vec![]),
        (Some(Reclaim::EndedNamed), None, vec![], vec![]),
        (
            Some(Reclaim::RefusedStandby),
            Some(true),
            asks(true),
            vec![],
        ),
        (
            Some(Reclaim::RefusedStandby),
            Some(false),
            asks(true),
            asks(false),
        ),
        (Some(Reclaim::RefusedStandby), None, vec![], asks(false)),
        (None, None, vec![], asks(false)),
    ] {
        let mut confirmed = Confirmed::default();
        let ended = confirmed.owed(&ending, &made(&ending, reclaim), back(wrote));
        assert_eq!(ended.unconfirmed, ends, "{reclaim:?} {wrote:?}");
        let sent = made(&detaching, Some(Reclaim::DetachRequested));
        let detached = confirmed.owed(&detaching, &sent, Vec::new());
        assert_eq!(detached.unconfirmed, behind, "{reclaim:?} {wrote:?}");
    }
    for named in [true, false] {
        let mut releasing = detaching.clone();
        let parts = releasing.edit();
        parts.plan.steps = vec![Step::ReleaseAttach { shard, host }];
        let view = parts.observation.zone.as_mut().expect("the zone's view");
        let held = view.shards.iter_mut().find(|held| held.shard == shard);
        let held = held.and_then(|held| held.records.as_mut().ok()?.as_mut());
        let record = &mut held.expect("the shard's records").record;
        record.standby = if named { Some(host) } else { record.standby };
        for wrote in [None, Some(false), Some(true)] {
            let mut confirmed = Confirmed::default();
            let mut release = |wrote| {
                let made = made(&releasing, None);
                confirmed.owed(&releasing, &made, back(wrote)).unconfirmed
            };
            let (first, second) = (release(wrote), release(None));
            let open = |asked: Vec<_>| if named { asked } else { Vec::new() };
            assert_eq!(first, open(asks(wrote.is_some())), "{named} {wrote:?}");
            let again = if wrote == Some(true) {
                Vec::new()
            } else {
                asks(false)
            };
            assert_eq!(second, open(again), "{named} {wrote:?}");
        }
    }
}

/// The store-outage run on root 1, in which reconciler 0 names a new standby of shard 3 behind the loss of the host
/// that stood by, and then ends the lost host's attach. Ahead of that end's volume write a designation names the lost
/// host again. With `lost`, the store drops the end's second write-back. Played 60 rounds past its script's end.
fn crossed_end(lost: bool) -> Report {
    use crate::storage::store::Client;
    use crate::storage::store::sim::MemLog;
    const SHARD: u32 = 3;
    let config = Config::store_outage(1);
    let mut draws = draws::Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let _guards = super::guards(&config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        let cell = (fleet.cells.iter()).position(|cell| cell.placement.shard.get() == SHARD);
        let at = cell.expect("the shard's cell");
        let (tenure, volume) = (
            Key::Shard(fleet.cells[at].placement.shard),
            Key::Volume(fleet.cells[at].placement.volume),
        );
        let (actor, host) = (first_reconciler(fleet), fleet.record_now(at).standby);
        let (store, faults) = (fleet.store.clone(), fleet.faults.store.clone());
        let effects = fleet.reconcilers[0].effects.clone();
        let crosses = move || {
            let mut peer = Client::open(store, MemLog::default()).unwrap();
            let read = peer.read::<ShardRecord>(tenure).unwrap();
            let host = host.expect("the standby the run starts with");
            assert_ne!(read.value().standby, Some(host));
            (peer.designate(&read, Target::of(read.value()), host)).unwrap();
            let back = match lost {
                true => Arm::Timeout { commit: false },
                false => Arm::Pass,
            };
            // The end's own shard write, and behind it the second one.
            for arm in [Arm::Pass, back] {
                faults.borrow_mut().arm_write(actor, arm);
            }
        };
        // The loop's first write of the volume record is the new standby's attach record, and its second the end.
        let first = Rc::clone(&effects);
        let recorded = move || first.borrow_mut().before = Some((volume, Box::new(crosses)));
        effects.borrow_mut().before = Some((volume, Box::new(recorded)));
        fleet.run_hosts(live, slots)?;
        for _ in 0..60 {
            fleet.turn(live);
        }
        Ok(())
    });
    played.expect("a run inside the limits")
}

/// A designation crosses the end of its host's attach. The end is refused, rereads the shard record and the volume
/// record, and writes the shard record back: with the survey's reads, four reads and two writes of the one and three
/// reads and one write of the other. The tick is inside its bound, and one more read or write of either is over it.
/// Where the store acknowledged the second write the entry's detach is granted no write of the shard record and sends
/// none, and where that write was lost it is granted one.
#[test]
fn a_crossed_end_is_granted_what_its_own_outcome_sends() {
    for lost in [false, true] {
        let report = crossed_end(lost);
        let shard = report
            .shards
            .iter()
            .find(|of| of.placement.shard.get() == 3);
        let placement = shard.expect("the shard's report").placement;
        let (key, volume) = (Key::Shard(placement.shard), Key::Volume(placement.volume));
        let sent = |tick: &Tick, key: Key| {
            let rows = tick.sent.iter().filter(|(of, _)| *of == key);
            rows.fold((0, 0), |sum, (_, sent)| {
                (sum.0 + sent.reads, sum.1 + sent.writes)
            })
        };
        let named = |kind: Kind| {
            let ticks = report.degraded.ticks.iter();
            let mut ticks = ticks.filter(|tick| tick.steps.contains(&(kind, 3)));
            ticks.next().expect("the step's first tick")
        };
        let end = named(Kind::End);
        assert_eq!(
            (sent(end, key), sent(end, volume)),
            ((4, 2), (3, 1)),
            "{end:?}"
        );
        assert_eq!(end.unconfirmed, [(3, true)], "{end:?}");
        assert_eq!(end.over(), Ok(None), "{end:?}");
        for (key, reads, writes) in [(key, 1, 0), (key, 0, 1), (volume, 1, 0), (volume, 0, 1)] {
            let mut again = end.clone();
            again.sent.push((
                key,
                Sent {
                    reads,
                    writes,
                    ..Sent::default()
                },
            ));
            let over = again.over().map(|over| over.map(|(key, _)| key));
            assert_eq!(over, Ok(Some(key)), "{reads} {writes} {end:?}");
        }
        let detach = named(Kind::Detach);
        let wrote: Vec<(u32, bool)> = lost.then_some((3, true)).into_iter().collect();
        assert_eq!(detach.unconfirmed, wrote, "lost {lost}: {detach:?}");
        assert_eq!(detach.over(), Ok(None), "lost {lost}: {detach:?}");
    }
}

/// Where reconciler 1 actuates inside reconciler 0's actuation, its outcomes enter the log ahead of reconciler 0's.
/// Each tick is granted the confirmation its own loop wrote, and one more write of the shard record is over each.
#[test]
fn an_actuation_inside_another_s_is_granted_its_own_confirmation() {
    use super::degraded::Logged;
    use super::reconcile::{Effects, loop_now};
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::records::{ERA, EventKind, VolumeRecord};
    use crate::storage::store::{Outcome, Store, Write};
    let config = Config::racing(1);
    let mut draws = draws::Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let _guards = super::guards(&config);
    let placement = fleet.cells[0].placement;
    let (shard, volume) = (Key::Shard(placement.shard), Key::Volume(placement.volume));
    let mut logged = Vec::new();
    let played = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.run_hosts(live, slots)?;
        while fleet.round.is_multiple_of(super::reconcile::TICK_ROUNDS) {
            fleet.turn(live);
        }
        let item = (fleet.store.0.borrow().current(&volume).cloned()).expect("a volume record");
        let mut held = VolumeRecord::decode(&item.value).expect("a volume record");
        let host = crate::failover::sim::host(4000);
        held.push(EventKind::Ended, host, ERA).expect("an entry");
        held.events.last_mut().expect("the entry").instance = Some(inherited());
        let write = Write::Exact {
            expect: item.version,
            value: held.encode(),
        };
        let outcome = Store::write(&mut fleet.store.clone(), &volume, &write);
        assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
        let at = fleet.double_at(placement.zone);
        fleet.zones[at].attach(placement.volume, inherited());
        let before = [0, 1].map(|r: usize| {
            let actor = fleet.reconcilers[r].actor_id(fleet.topology.members.len());
            Some(fleet.faults.store.borrow().sent_by(actor))
        });
        let [own, inside] = [0, 1].map(|r| fleet.survey_turn(r));
        let mut other = fleet.reconcilers[1].zone_loop.take().expect("an open loop");
        let mut calls = Effects {
            zone: &mut fleet.zones[at],
            effects: fleet.reconcilers[1].effects.clone(),
            requests: None,
            down: false,
            refused: 0,
            sent: [0; 3],
        };
        let now = loop_now(fleet.round);
        let outcomes = other.actuate(&StandbyGate::qualified(), &inside, now, &mut calls);
        fleet.zones[at].attach(placement.volume, inherited());
        fleet.race_logged = Some(Logged::of(&inside));
        let outcomes = outcomes.expect("an actuation of the round's survey");
        *fleet.raced.borrow_mut() = Some((other, inside, outcomes));
        let [first, second] = before;
        fleet.turn_of(0, own, first);
        fleet.raced_tick(second);
        let ticks = fleet.degraded.ticks.iter().rev().take(2);
        logged.extend(ticks.cloned());
        Ok(())
    });
    assert!(played.is_ok());
    assert_eq!(logged.len(), 2);
    for tick in &logged {
        assert_eq!(
            tick.unconfirmed,
            [(placement.shard.get(), true)],
            "{tick:?}"
        );
        assert_eq!(tick.over(), Ok(None), "{tick:?}");
        assert!(one_more_is_over(tick, shard), "{tick:?}");
    }
    assert_ne!(logged[0].actor, logged[1].actor);
}

/// A refused `End` is a row of its tick and no step of it. Each tick of the run whose actuation returned
/// `Alarm(Binding)` on the stuck entry's `End` logs that `End` apart from its plan's steps, and the unplanned rule
/// reads a tick's steps followed by its refused `End`s as its outcome rows, so it passes the run. The first such
/// tick logged with its plan's steps alone holds a row nothing bears out, and the rule fails it by the steps and
/// the rows it read.
#[test]
fn a_tick_logs_a_refused_end_apart_from_its_plans_steps_and_the_unplanned_rule_reads_both() {
    let (report, end, _) = refusing();
    let alarm = actuate::Verdict::Alarm(Reason::Binding);
    let rows = report.recon.outcomes.iter();
    let refused: Vec<&Stepped> = rows.filter(|row| row.step == end).collect();
    assert!(!refused.is_empty(), "the entry is stuck inside the run");
    assert_eq!(oracles::degraded(&report), None);
    for row in &refused {
        assert_eq!(row.verdict, alarm, "{row:?}");
        let ticks = report.degraded.ticks.iter();
        let mut ticks = ticks.filter(|tick| (tick.round, tick.actor) == (row.round, row.actor));
        let tick = ticks.next().expect("the row's tick");
        assert_eq!(tick.refused, [row.planned()], "{tick:?}");
        assert!(!tick.steps.contains(&row.planned()), "{tick:?}");
    }

    let (round, actor) = (refused[0].round, refused[0].actor);
    let first = tick_at(&report, |tick| (tick.round, tick.actor) == (round, actor));
    let steps = report.degraded.ticks[first].steps.clone();
    let rows: Vec<(Kind, u32)> = (steps.iter().copied())
        .chain([refused[0].planned()])
        .collect();
    let mut unlogged = report.clone();
    unlogged.degraded.ticks[first].refused.clear();
    let unequal = format!(
        "{}: steps {steps:?}, outcomes {rows:?}",
        place(&report, first)
    );
    assert_eq!(
        unplanned(&unlogged),
        Some(unequal),
        "a row nothing bears out"
    );
}

/// A tick's request bound grants an `End` its plan refused no request: the actuation runs nothing for one. The
/// first tick of the run that logs the stuck entry's refused `End` is inside its bound as the run logged it, and
/// with one write of s1's volume record more, which an `End` step's row allows, it is over the bound on that key.
#[test]
fn a_tick_s_request_bound_grants_a_refused_end_no_request() {
    let (report, end, key) = refusing();
    let rows = report.recon.outcomes.iter();
    let refused: Vec<&Stepped> = rows.filter(|row| row.step == end).collect();
    assert!(!refused.is_empty(), "the entry is stuck inside the run");
    let (round, actor) = (refused[0].round, refused[0].actor);
    let first = tick_at(&report, |tick| (tick.round, tick.actor) == (round, actor));
    let mut tick = report.degraded.ticks[first].clone();
    assert_eq!(tick.refused, [(Kind::End, end.shard().get())]);
    assert_eq!(tick.over(), Ok(None), "the tick as the run logged it");
    let written = Sent {
        writes: 1,
        ..Sent::default()
    };
    tick.sent.push((key, written));
    let over = tick.over().expect("a tick of tabled steps");
    assert_eq!(over.map(|(key, _)| key), Some(key), "{tick:?}");
}

/// The judgment of a store window grants a refused `End` no request. The run's report passes, and so does a copy
/// whose tick of the outage's first recovery window logs a refused `End` of s1 with the row that bears it out,
/// since the tick sent nothing for it. With one read of s1's record, one read of its volume record or one write of
/// that record more, that copy fails the heal bound at that tick and key, while each of the three passes on the
/// same tick where its plan holds the `End` as a step, whose row allows two reads of the shard's record and one
/// read and one write of its volume record.
#[test]
fn a_store_window_s_heal_bound_grants_a_refused_end_no_request() {
    let (report, end, key) = refusing();
    let shard = end.shard();
    assert_eq!(oracles::degraded(&report), None);
    let window = &report.degraded.windows[0];
    let healed = window.healed().expect("the heal");
    let recovery = healed..healed + RECOVERY_ROUNDS;
    let stepping = tick_at(&report, |tick| recovery.contains(&tick.round));
    let logged = &report.degraded.ticks[stepping];
    assert!(logged.actuated && logged.refused.is_empty(), "{logged:?}");
    assert!(logged.steps.iter().all(|(_, of)| *of != shard.get()));
    let mut refusing = report.clone();
    refuse(&mut refusing, stepping, shard.get());
    assert_eq!(oracles::degraded(&refusing), None, "a refused `End`");
    let mut ending = report.clone();
    let advance = actuate::Verdict::Advance;
    plan(&mut ending, stepping, (Kind::End, shard.get()), advance);
    assert_eq!(oracles::degraded(&ending), None, "an `End` step");
    for (key, more) in [(Key::Shard(shard), (1, 0)), (key, (1, 0)), (key, (0, 1))] {
        let mut stepped = ending.clone();
        send(&mut stepped, stepping, key, more);
        assert_eq!(oracles::degraded(&stepped), None, "{key:?} {more:?}");
        let mut over = refusing.clone();
        send(&mut over, stepping, key, more);
        let (rule, at) = failed_at(&over);
        assert_eq!(rule, oracles::HEAL_BOUND, "{key:?} {more:?}: {at}");
        let mut sent = over.degraded.ticks[stepping].sent.iter();
        let (_, sent) = sent.find(|(of, _)| *of == key).expect("the key's row");
        let place = format!("round {} {key:?}: {sent:?}", logged.round);
        assert!(at.ends_with(&place), "{at}");
    }
}

/// The form a report's closing line hashes names a tick's refused `End`s only where the tick holds one. A tick with
/// none prints the text a derived `Debug` prints for a tick of its eight other fields, so the line of a run whose
/// plans refuse no `End` reads as it does with no such field. The same tick with a refused `End` of s2 prints that
/// text with `refused` and its entry between `steps` and `sent`, so two ticks that differ in the field alone print
/// two forms. The report's closing line hashes the `fenced` entries as part of the tick's `Debug` text.
#[test]
fn a_tick_s_debug_form_names_its_refused_ends_only_where_it_holds_one() {
    let volume = crate::failover::records::VolumeId::new("vol-0a1").expect("a volume id");
    let read = Sent {
        reads: 1,
        ..Sent::default()
    };
    let plain = Tick {
        round: 7,
        actor: 6,
        zone: 1,
        shards: vec![1, 2],
        volumes: vec![(volume, 1)],
        actuated: true,
        steps: vec![(Kind::Reserve, 1), (Kind::Designate, 2)],
        refused: Vec::new(),
        overdue: Vec::new(),
        fenced: Vec::new(),
        unconfirmed: Vec::new(),
        reread: Vec::new(),
        judged: Vec::new(),
        sent: vec![(Key::Standbys(Zone(1)), read)],
    };
    let head = format!(
        "Tick {{ round: 7, actor: 6, zone: 1, shards: [1, 2], volumes: [({volume:?}, 1)], actuated: true, \
         steps: [(Reserve, 1), (Designate, 2)]"
    );
    let tail = "sent: [(Standbys(Zone(1)), Sent { reads: 1, writes: 0, stopped: 0 })] }";
    assert_eq!(format!("{plain:?}"), format!("{head}, {tail}"));
    let refusing = Tick {
        refused: vec![(Kind::End, 2)],
        ..plain.clone()
    };
    let named = format!("{head}, refused: [(End, 2)], {tail}");
    assert_eq!(format!("{refusing:?}"), named);
    let late = step(Kind::Detach, 2);
    let waiting = Tick {
        overdue: vec![late],
        ..plain.clone()
    };
    let named = format!("{head}, overdue: [{late:?}], {tail}");
    assert_eq!(format!("{waiting:?}"), named);
    let fencing = Tick {
        fenced: vec![(Kind::End, 2)],
        ..plain.clone()
    };
    let named = format!("{head}, fenced: [(End, 2)], {tail}");
    assert_eq!(format!("{fencing:?}"), named);
    let confirming = Tick {
        unconfirmed: vec![(2, true)],
        ..plain.clone()
    };
    let named = format!("{head}, unconfirmed: [(2, true)], {tail}");
    assert_eq!(format!("{confirming:?}"), named);
    let rereading = Tick {
        reread: vec![2],
        judged: vec![2],
        ..plain
    };
    let named = format!("{head}, reread: [2], judged: [2], {tail}");
    assert_eq!(format!("{rereading:?}"), named);
}

/// The steps of a logged tick are the outcomes its actuation returned: the unplanned rule compares the steps of the
/// ticks of one round and actor, each tick's followed by its refused `End`s, in log order, with the kinds and
/// shards of the outcome rows of that round and actor. The reports of the store outage, the store latency and the
/// control-plane outage pass it. Each altered
/// copy fails by the rule's text at the altered tick, with the steps and the rows the rule read: a designation, or
/// two attaches, added to a tick inside the store outage, whose rows of the step table would allow the two more
/// census reads of the request-storm plant, on the passing run and on the planted one; the same on the heal-burst
/// plant's tick in the first recovery window; a step removed; a reservation step moved from its tick to the
/// reconciler's first tick after the heal of the latency window; a row removed with its reservation; a row that
/// names another shard; two rows in the other order; and a tick logged twice, whose second copy no row bears out.
/// A second tick with no step differs in no step and no row, and the rule passes it: each tick of the request-storm
/// plant's outage logged once for each census read it sent, whose copies each take a survey's read, fails the fault
/// bound as two ticks of a period, and so does one more census read on a tick a round after the outage's first.
#[test]
fn a_logged_tick_s_steps_are_the_outcome_rows_of_its_round_and_actor_in_plan_order() {
    let rule = "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced";
    assert_eq!(rule, oracles::UNPLANNED);
    let store = passing(&Config::store_outage(1));
    for config in [Config::store_latency(1), Config::plane_outage(1)] {
        assert_eq!(oracles::degraded(&passing(&config)), None);
    }
    assert_eq!(oracles::degraded(&store), None);
    let window = &store.degraded.windows[0];
    let healed = window.healed().expect("the heal");
    let (outage, recovery) = (window.fired..healed, healed..healed + RECOVERY_ROUNDS);
    let altered = |report: &Report, alter: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        unplanned(&altered)
    };
    let unequal = |report: &Report, at: usize, steps: &[(Kind, u32)], rows: &[(Kind, u32)]| {
        Some(format!(
            "{}: steps {steps:?}, outcomes {rows:?}",
            place(report, at)
        ))
    };

    // A step no outcome bears out, on a tick whose census read the outage stopped.
    let added = [
        vec![(Kind::Designate, 1)],
        vec![(Kind::Attach, 1), (Kind::Attach, 1)],
    ];
    let stormed = planted(Config::store_outage(1), Plant::RequestStorm, 0);
    assert_eq!(judged(&stormed), Some(oracles::FAULT_BOUND));
    for steps in &added {
        for report in [&store, &stormed] {
            let first = tick_at(report, |tick| outage.contains(&tick.round));
            assert!(report.degraded.ticks[first].steps.is_empty());
            let stepped = |report: &mut Report| {
                let ticks = report.degraded.ticks.iter_mut();
                for tick in ticks.filter(|tick| outage.contains(&tick.round)) {
                    tick.steps.extend(steps);
                }
            };
            assert_eq!(
                altered(report, &stepped),
                unequal(report, first, steps, &[]),
                "{steps:?}"
            );
        }
    }
    let reserved = [(Kind::Reserve, 3), (Kind::Reserve, 5)];
    let burst = planted(Config::store_outage(1), Plant::HealBurst, 0);
    assert_eq!(judged(&burst), Some(oracles::HEAL_BOUND));
    for report in [&store, &burst] {
        let stepping = tick_at(report, |tick| recovery.contains(&tick.round));
        assert_eq!(report.degraded.ticks[stepping].steps, reserved);
        let designated = [reserved[0], reserved[1], (Kind::Designate, 1)];
        assert_eq!(
            altered(report, &|r| r.degraded.ticks[stepping]
                .steps
                .push((Kind::Designate, 1))),
            unequal(report, stepping, &designated, &reserved)
        );
    }

    // The tick of the first recovery window plans two reservations, and both advance.
    let stepping = tick_at(&store, |tick| recovery.contains(&tick.round));
    let rows = rows_of(&store, stepping);
    assert_eq!(rows.len(), 2);
    let advanced = |row: &usize| store.recon.outcomes[*row].advanced();
    assert!(rows.iter().all(advanced));
    let unlogged = |report: &mut Report| {
        report.recon.outcomes.remove(rows[0]);
        report.recon.reservations -= 1;
    };
    assert_eq!(
        altered(&store, &unlogged),
        unequal(&store, stepping, &reserved, &reserved[1..]),
        "a row removed with its reservation"
    );
    let renamed = |report: &mut Report| {
        report.recon.outcomes[rows[0]].step = report.recon.outcomes[rows[1]].step;
    };
    assert_eq!(
        altered(&store, &renamed),
        unequal(&store, stepping, &reserved, &[reserved[1], reserved[1]]),
        "a row of another shard"
    );
    assert_eq!(
        altered(&store, &|r| r.recon.outcomes.swap(rows[0], rows[1])),
        unequal(&store, stepping, &reserved, &[reserved[1], reserved[0]]),
        "two rows in the other order"
    );

    // The request-storm plant's report with each tick of the outage logged once for each census read it sent, each
    // copy with one of the reads and no step. Every copy is granted its own survey's read, the copies' reads sum to
    // the span's, and no step or row differs, so no count of a tick and no row refuses it: the fault bound does,
    // which reads a reconciler's ticks a tick period apart.
    let split = |report: &mut Report| {
        for tick in std::mem::take(&mut report.degraded.ticks) {
            let mut copy = tick.clone();
            let mut copies = 1;
            if outage.contains(&tick.round) {
                let [(_, sent)] = copy.sent.as_mut_slice() else {
                    panic!("one count row, of the census: {tick:?}");
                };
                assert!(tick.steps.is_empty() && sent.reads == 1 + super::degraded::STORM);
                assert_eq!((sent.writes, sent.stopped), (0, sent.reads));
                copies = sent.reads;
                (sent.reads, sent.stopped) = (1, 1);
            }
            let ticks = &mut report.degraded.ticks;
            ticks.extend((0..copies).map(|_| copy.clone()));
        }
    };
    let mut spread = stormed.clone();
    split(&mut spread);
    assert_eq!(
        oracles::unplanned(&spread),
        None,
        "a stormed tick logged once a read"
    );
    crowded(&spread, oracles::FAULT_BOUND);
    // One more census read of the outage on a copy of the outage's first tick a round later, with no step: a tick
    // in a round the reconciler did not tick in differs in no step and no row either, and fails the fault bound the
    // same way.
    let first = tick_at(&store, |tick| outage.contains(&tick.round));
    let mut moved = store.clone();
    repeat(&mut moved, first).round += 1;
    send(&mut moved, first + 1, Key::Standbys(Zone(1)), (1, 0));
    assert_eq!(
        oracles::unplanned(&moved),
        None,
        "a read on a tick a round later"
    );
    crowded(&moved, oracles::FAULT_BOUND);

    // A tick past the first recovery window, which no bound judges, that plans no reservation and no census
    // release: with a step removed its rows outnumber its steps, and logged twice, the second copy with no request,
    // its steps stand once among the rows.
    let counted = |(kind, _): &(Kind, u32)| matches!(kind, Kind::Reserve | Kind::Release);
    let late = tick_at(&store, |tick| {
        tick.round >= recovery.end && !tick.steps.is_empty() && !tick.steps.iter().any(counted)
    });
    let steps = store.degraded.ticks[late].steps.clone();
    assert_eq!(
        altered(&store, &|r| r.degraded.ticks[late]
            .steps
            .truncate(steps.len() - 1)),
        unequal(&store, late, &steps[..steps.len() - 1], &steps),
        "a step removed"
    );
    let twice = |report: &mut Report| {
        let mut copy = report.degraded.ticks[late].clone();
        copy.sent.clear();
        report.degraded.ticks.push(copy);
    };
    let doubled: Vec<(Kind, u32)> = steps.iter().chain(&steps).copied().collect();
    assert_eq!(
        altered(&store, &twice),
        unequal(&store, late, &doubled, &steps),
        "a tick logged twice"
    );

    // The count of reservations carries no round: the latency run plans its two reservations on a tick far past
    // the window, and one of them moved to the reconciler's first tick after the heal, the tick the heal bound
    // judges, leaves every count as it was.
    let slow = passing(&Config::store_latency(1));
    let healed = slow.degraded.windows[0].healed().expect("the heal");
    let resumed = tick_at(&slow, |tick| tick.round >= healed);
    let source = tick_at(&slow, |tick| tick.steps == reserved);
    assert!(slow.degraded.ticks[resumed].steps.is_empty() && resumed < source);
    let moved = |report: &mut Report| {
        let step = report.degraded.ticks[source].steps.remove(0);
        report.degraded.ticks[resumed].steps.push(step);
    };
    assert_eq!(
        altered(&slow, &moved),
        unequal(&slow, resumed, &reserved[..1], &[]),
        "a reservation step moved between two ticks"
    );
}

/// A tick that did not actuate holds no step and no outcome row. A tick of the passing store-outage run past the
/// first recovery window, logged as not actuated with its steps and their rows as they were, fails the unplanned
/// rule by its text, and so does a tick inside the outage that gains a designation step and is logged as not
/// actuated; the same tick with its steps removed and its rows left fails it by the rows the rule read, since the
/// rule compares the steps and the rows of every tick, actuated or not. With those rows removed it passes, and
/// with an `End` its plan refused and that `End`'s row it fails by its text again, since a survey that is not
/// actuated returns no outcome of a refused `End` either.
#[test]
fn a_tick_that_did_not_actuate_holds_no_step_and_no_outcome_row() {
    let rule = "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced";
    assert_eq!(rule, oracles::UNPLANNED);
    let store = passing(&Config::store_outage(1));
    assert_eq!(oracles::degraded(&store), None);
    let window = &store.degraded.windows[0];
    let healed = window.healed().expect("the heal");
    let counted = |(kind, _): &(Kind, u32)| matches!(kind, Kind::Reserve | Kind::Release);
    let late = tick_at(&store, |tick| {
        let past = tick.round >= healed + RECOVERY_ROUNDS;
        past && !tick.steps.is_empty() && !tick.steps.iter().any(counted)
    });
    let steps = store.degraded.ticks[late].steps.clone();
    assert!(store.degraded.ticks[late].actuated);
    assert_eq!(rows_of(&store, late).len(), steps.len());
    let at = place(&store, late);

    let mut idle = store.clone();
    idle.degraded.ticks[late].actuated = false;
    let held = format!("{at}: did not actuate and holds {steps:?}");
    assert_eq!(unplanned(&idle), Some(held), "its steps and its rows");

    let mut unstepped = idle.clone();
    unstepped.degraded.ticks[late].steps.clear();
    let rows = format!("{at}: steps [], outcomes {steps:?}");
    assert_eq!(unplanned(&unstepped), Some(rows), "its rows alone");
    for row in rows_of(&store, late).into_iter().rev() {
        unstepped.recon.outcomes.remove(row);
    }
    assert_eq!(oracles::degraded(&unstepped), None, "no step and no row");
    // A survey that is not actuated returns no outcome, so its tick holds no refused `End` either: the tick with
    // one, and the row that bears it out, fails by the same clause.
    refuse(&mut unstepped, late, 1);
    let held = format!("{at}: did not actuate and holds [(End, 1)]");
    assert_eq!(
        unplanned(&unstepped),
        Some(held),
        "a refused `End` and its row"
    );

    // A step on a tick of the outage, whose survey read no census and planned nothing.
    let stopped = tick_at(&store, |tick| tick.round >= window.fired);
    let mut planned = store.clone();
    let tick = &mut planned.degraded.ticks[stopped];
    tick.steps.push((Kind::Designate, 1));
    tick.actuated = false;
    let held = format!(
        "{}: did not actuate and holds [(Designate, 1)]",
        place(&store, stopped)
    );
    assert_eq!(unplanned(&planned), Some(held), "a step alone");
}

/// No outcome row stands outside a tick: each row names the round and the actor of a logged tick. A copy of an
/// advanced designation's row of the passing store-outage run, added a round later, where its reconciler logged no
/// tick, or under a host's actor in its own round, fails the unplanned rule by its text and names the row, and so
/// does that row moved a round later. A report with no tick is read too: the restart cell under a store outage,
/// which runs no reconciler and logs no tick, fails by a row added to it, and by one reservation counted with no
/// row.
#[test]
fn an_outcome_row_names_the_round_and_the_actor_of_a_logged_tick() {
    let rule = "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced";
    assert_eq!(rule, oracles::UNPLANNED);
    let store = passing(&Config::store_outage(1));
    assert_eq!(oracles::degraded(&store), None);
    let rows = store.recon.outcomes.iter();
    let designated = |row: &Stepped| row.advanced() && row.planned().0 == Kind::Designate;
    let at = rows.clone().position(designated).expect("a designation");
    let row = store.recon.outcomes[at];
    let (step, later) = (row.planned(), row.round + 1);
    let ticked = |round: u64, actor: u32| {
        let mut ticks = store.degraded.ticks.iter();
        ticks.any(|tick| (tick.round, tick.actor) == (round, actor))
    };
    assert!(ticked(row.round, row.actor) && !ticked(later, row.actor) && !ticked(row.round, 0));
    let stray = |round: u64, actor: u32| {
        Some(format!(
            "round {round} actor {actor}: no tick holds {step:?}"
        ))
    };

    let mut added = store.clone();
    added.recon.outcomes.push(Stepped {
        round: later,
        ..row
    });
    assert_eq!(unplanned(&added), stray(later, row.actor), "a row added");
    let mut hosted = store.clone();
    hosted.recon.outcomes.push(Stepped { actor: 0, ..row });
    assert_eq!(unplanned(&hosted), stray(row.round, 0), "another actor");
    let mut moved = store.clone();
    moved.recon.outcomes[at].round = later;
    assert_eq!(unplanned(&moved), stray(later, row.actor), "a row moved");

    // The restart cell under a store outage runs no reconciler, so its report holds a store window and no tick.
    let restart = run_shared(&Config::restart(1, super::restarting::Cell::Outage));
    let restart = restart.expect("a run inside the limits");
    assert_eq!(restart.credit(), Verdict::Pass);
    assert!(restart.degraded.ticks.is_empty() && !restart.degraded.windows.is_empty());
    assert_eq!(oracles::degraded(&restart), None);
    let mut rowed = restart.clone();
    rowed.recon.outcomes.push(row);
    assert_eq!(unplanned(&rowed), stray(row.round, row.actor), "no tick");
    let mut counted = restart.clone();
    counted.recon.reservations = 1;
    let over = "Reserve: 0 advanced, 1 counted".to_string();
    assert_eq!(unplanned(&counted), Some(over), "no tick and no row");
}

/// The reconcilers' log counts a reservation and a census release where the step advanced, so its two counts are
/// its `Reserve` and `Release` outcome rows whose verdict is `Advance`, whatever the plans hold. A planned
/// reservation that waits is a legal step: a tick past the judged spans of the passing store-outage run that plans
/// one more reservation whose row reads a wait on a moved record passes, and the same row read as advanced fails
/// the unplanned rule by its text. One more reservation counted than rows advanced, and a reservation's row that
/// reads a wait, fail it on that run, and so do one more release counted and a release's row that reads a wait on
/// the passing control-plane run.
#[test]
fn the_reservation_and_release_counts_are_the_outcome_rows_that_advanced() {
    let rule = "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced";
    assert_eq!(rule, oracles::UNPLANNED);
    let waits = actuate::Verdict::Wait(Reason::Moved);
    let store = passing(&Config::store_outage(1));
    assert_eq!(oracles::degraded(&store), None);
    let healed = store.degraded.windows[0].healed().expect("the heal");
    let late = tick_at(&store, |tick| tick.round >= healed + RECOVERY_ROUNDS);
    let step = (Kind::Reserve, store.degraded.ticks[late].shards[0]);
    let mut waited = store.clone();
    plan(&mut waited, late, step, waits);
    assert_eq!(oracles::degraded(&waited), None, "a reservation that waits");
    let mut advanced = store.clone();
    plan(&mut advanced, late, step, actuate::Verdict::Advance);
    let reserved = store.recon.reservations;
    let over = format!("Reserve: {} advanced, {reserved} counted", reserved + 1);
    assert_eq!(unplanned(&advanced), Some(over), "the same row advanced");

    type Count = fn(&mut Report) -> &mut u32;
    let mut released = store.clone();
    plan(
        &mut released,
        late,
        (Kind::Release, step.1),
        actuate::Verdict::Advance,
    );
    released.recon.releases += 1;
    let cells: [(Report, Kind, Count); 2] = [
        (store.clone(), Kind::Reserve, |r| &mut r.recon.reservations),
        (released, Kind::Release, |r| &mut r.recon.releases),
    ];
    for (report, kind, count) in cells {
        assert_eq!(oracles::degraded(&report), None, "{kind:?}");
        let logged = *count(&mut report.clone()) as usize;
        let rows = report.recon.outcomes.iter();
        let of_kind = |row: &Stepped| row.advanced() && row.planned().0 == kind;
        assert_eq!(rows.clone().filter(|row| of_kind(row)).count(), logged);
        assert!(
            logged > 0,
            "{kind:?}: the store-outage run reserves a census entry, and its copy holds one release planned, \
             advanced and counted at a late tick"
        );

        let mut raised = report.clone();
        *count(&mut raised) += 1;
        let over = format!("{kind:?}: {logged} advanced, {} counted", logged + 1);
        assert_eq!(unplanned(&raised), Some(over), "one more counted");

        let mut waiting = report.clone();
        let at = rows.clone().position(of_kind).expect("an advanced row");
        waiting.recon.outcomes[at].verdict = waits;
        let under = format!("{kind:?}: {} advanced, {logged} counted", logged - 1);
        assert_eq!(unplanned(&waiting), Some(under), "a row that waits");
    }
}

/// A stuck-enrollment report that holds no row of the waiting shard gets a verdict from the host rules. The passing
/// report is cut to the rows ahead of the waiting shard's, with its record histories kept. The three witnesses
/// that read the waiting shard's volume, number and zone are unreached and the heal witness stands. The host rules
/// read no activation for a history whose shard has no row, and return the run's judgment: the report's shard
/// rows are fewer than its shape's shards, which fails the shard-row rule ahead of the stuck host's outage, fired
/// with no row to confirm its trigger by.
#[test]
fn a_stuck_enrollment_report_with_no_row_of_the_waiting_shard_is_judged_and_reaches_no_witness_of_it()
 {
    let stuck = run_shared(&Config::enroll_outage(1)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&stuck), Verdict::Pass);
    let mut short = stuck.clone();
    short.shards.truncate(super::degraded::STUCK_CELL);
    assert_eq!(short.evidence.histories.len(), stuck.shards.len());
    assert_eq!(
        oracles::enroll_outage_witnesses(&short),
        [
            (true, oracles::FAULT_HEALED),
            (false, oracles::ENROLL_HELD),
            (false, oracles::DETACH_REQUESTED),
            (false, oracles::RELEASE_PLANNED),
        ]
    );
    assert_eq!(hosts::expected(&short).rule(), Some(oracles::SHARD_ROWS));
}

/// The stuck-enrollment witnesses and bound bind their rows to the stuck host, its zone and the rounds: a detach
/// request the loop counted for another host reads `detach-requested` `Unrun`, a release planned in the round of the
/// detach reads `release-planned` `Unrun`, a detach or a release planned by ticks that name another zone reaches no
/// witness and fails the stray-tick rule, and a stopped read of a shard record the zone does not place fails the
/// enrollment bound.
#[test]
fn the_stuck_enrollment_rows_name_the_stuck_host_its_zone_and_a_later_round() {
    use super::degraded::{STUCK_CELL, STUCK_HOST};
    let enroll = passing(&Config::enroll_outage(1));
    let mut other = enroll.clone();
    other.recon.reclaims.iter_mut().for_each(|row| row.2 = H0);
    assert_eq!(judged(&other), None);
    assert_eq!(unrun(&other), Some(oracles::DETACH_REQUESTED));
    let shard = enroll.shards[STUCK_CELL].placement.shard.get();
    // The release in the round of the detach is a step of the detach's tick: that tick plans it, with its outcome
    // row, and no later tick does.
    let mut same = enroll.clone();
    let detach = tick_at(&same, |tick| tick.steps.contains(&(Kind::Detach, shard)));
    let release = (Kind::ReleaseAttach, shard);
    assert!(
        same.degraded
            .ticks
            .iter()
            .any(|tick| tick.steps.contains(&release))
    );
    unplan(&mut same, release, |_| true);
    plan(&mut same, detach, release, actuate::Verdict::Advance);
    assert_eq!(judged(&same), None);
    assert_eq!(unrun(&same), Some(oracles::RELEASE_PLANNED));
    // The detach and the release are plans of the loop of the stuck shard's zone: the same steps in ticks that name
    // a zone the fleet does not hold are neither, read with no judgment ahead of the witnesses, and those ticks
    // fail the stray-tick rule.
    let rezoned = |kind: Kind| {
        let mut elsewhere = enroll.clone();
        let ticks = elsewhere.degraded.ticks.iter_mut();
        for tick in ticks.filter(|tick| tick.steps.contains(&(kind, shard))) {
            tick.zone = 99;
        }
        assert_eq!(judged(&elsewhere), Some(oracles::STRAY_TICK), "{kind:?}");
        let witnesses = oracles::enroll_outage_witnesses(&elsewhere);
        let mut unreached = witnesses.into_iter().filter(|(reached, _)| !reached);
        unreached.next().map(|(_, missing)| missing)
    };
    assert_eq!(rezoned(Kind::Detach), Some(oracles::DETACH_REQUESTED));
    assert_eq!(rezoned(Kind::ReleaseAttach), Some(oracles::RELEASE_PLANNED));
    let mut foreign = enroll.clone();
    let unplaced = Key::Shard(Shard::new(99).expect("a shard"));
    let Close::Healed { counts, after, .. } = &mut foreign.degraded.windows[0].close else {
        panic!("a healed window");
    };
    for snapshot in [Some(counts), after.as_mut()].into_iter().flatten() {
        let row = snapshot.entry((STUCK_HOST as u32, unplaced)).or_default();
        (row.reads, row.stopped) = (row.reads + 1, row.stopped + 1);
    }
    assert_eq!(judged(&foreign), Some(oracles::ENROLL_BOUND));
}

/// The repair after the heal is a designation of a shard the scripted crash took a host of: designations of a
/// shard the run does not place read `repaired-after-heal` `Unrun`, and so do the run's own designations once the
/// rows of their shards seed another member than the crashed H5 as standby, so that the crash reaches no placed
/// shard.
#[test]
fn a_designation_of_a_shard_no_crash_reached_is_no_repair_after_the_heal() {
    let store = passing(&Config::store_outage(1));
    let mut unrelated = store.clone();
    unrelated
        .recon
        .designations
        .iter_mut()
        .for_each(|d| d.shard = 99);
    assert_eq!(unrun(&unrelated), Some(oracles::REPAIRED_AFTER_HEAL));
    let mut unreached = store.clone();
    let seeded = unreached
        .shards
        .iter_mut()
        .map(|shard| &mut shard.placement);
    let lost: Vec<_> = seeded.filter(|placement| placement.standby == 5).collect();
    assert!(!lost.is_empty());
    for placement in lost {
        placement.standby = 1;
    }
    assert_eq!(judged(&unreached), None);
    assert_eq!(unrun(&unreached), Some(oracles::REPAIRED_AFTER_HEAL));
}

/// A repair after a loss is a designation the run bears out: a tick of the loop of its shard's zone planned it in
/// its round, and the shard's record history holds a version that names its host standby after a version that
/// names another host or none. With every designation's host rewritten to a host the fleet does not hold, or to the
/// lost host H5, the store scenarios read `repaired-after-heal` `Unrun` and the control-plane scenario reads
/// `attach-deferred` `Unrun`; so does a designation moved to a round in which no tick planned it. A tick of that
/// round that plans it, with the outcome row that bears it out, under a host's actor, under the actor after the
/// shape's one reconciler or under the reconciler's actor and a zone the fleet does not hold bears the designation
/// out no more: the scenario's witnesses read the same witness unreached, and the report fails the stray-tick
/// rule, which stands ahead of them. Under the second reconciler of a shape of two a zone the tick of the actor
/// after the first is one of the zone's loops and bears the designation out.
#[test]
fn a_designation_the_ticks_and_the_record_history_do_not_bear_out_is_no_repair() {
    type Witnesses = fn(&Report) -> Vec<(bool, &'static str)>;
    let cells: [(Config, &str, Witnesses); 3] = [
        (
            Config::store_outage(1),
            oracles::REPAIRED_AFTER_HEAL,
            oracles::store_outage_witnesses,
        ),
        (
            Config::store_latency(1),
            oracles::REPAIRED_AFTER_HEAL,
            oracles::store_latency_witnesses,
        ),
        (
            Config::plane_outage(1),
            oracles::ATTACH_DEFERRED,
            oracles::plane_witnesses,
        ),
    ];
    for (config, witness, witnesses) in cells {
        let report = passing(&config);
        // The first witness of the scenario's own list that `of` did not reach, read with no judgment ahead of it.
        let missing = |of: &Report| {
            let mut unreached = witnesses(of).into_iter().filter(|(reached, _)| !reached);
            unreached.next().map(|(_, missing)| missing)
        };
        assert_eq!(missing(&report), None, "{witness}");
        let altered = |change: &dyn Fn(&mut super::reconcile::Designation)| {
            let mut altered = report.clone();
            altered.recon.designations.iter_mut().for_each(change);
            assert_eq!(judged(&altered), None, "{witness}");
            unrun(&altered)
        };
        assert_eq!(altered(&|d| d.host = 99), Some(witness));
        assert_eq!(altered(&|d| d.host = H5), Some(witness));
        assert_eq!(altered(&|d| d.round += 1), Some(witness));
        // The tick that planned a designation is one of the loop of its shard's zone: with each row moved a round
        // on, a tick of that round that plans it under a host's actor or under the actor after the shape's one
        // reconciler, or that names a zone the fleet does not hold, bears it out no more than no tick does. Each of
        // those ticks fails the stray-tick rule besides, ahead of the witnesses.
        let zone = report.shards[0].placement.zone.0;
        let shape = report.config.shape;
        assert_eq!((shape.zones, shape.reconcilers), (1, 1));
        let next = reconciler() + 1;
        for (actor, of_zone) in [(0, 99), (0, zone), (reconciler(), 99), (next, zone)] {
            let mut forged = report.clone();
            let logged = forged.degraded.ticks.len();
            for at in 0..forged.recon.designations.len() {
                forged.recon.designations[at].round += 1;
                let row = forged.recon.designations[at];
                // The designations of one round stand in one forged tick of that round.
                let mut forgeries = forged.degraded.ticks[logged..].iter();
                let pushed = match forgeries.position(|tick| tick.round == row.round) {
                    Some(forgery) => logged + forgery,
                    None => {
                        let mut tick = forged.degraded.ticks[0].clone();
                        (tick.round, tick.actor, tick.zone) = (row.round, actor, of_zone);
                        tick.steps.clear();
                        tick.sent.clear();
                        forged.degraded.ticks.push(tick);
                        forged.degraded.ticks.len() - 1
                    }
                };
                let step = (Kind::Designate, row.shard);
                plan(&mut forged, pushed, step, actuate::Verdict::Advance);
            }
            assert_eq!(missing(&forged), Some(witness), "{actor} {of_zone}");
            assert_ne!(
                oracles::loop_zone(&super::roster::Roster::shaped(&shape), actor),
                Some(of_zone)
            );
            let round = forged.degraded.ticks[logged].round;
            let stray = format!("round {round} actor {actor} zone {of_zone}");
            let stray = (oracles::STRAY_TICK, stray);
            assert_eq!(failed_at(&forged), stray, "{witness}");
            if actor == next {
                forged.config.shape.reconcilers = 2;
                assert_eq!(judged(&forged), None, "{witness}: the second reconciler");
                assert_eq!(unrun(&forged), None, "{witness}: the second reconciler");
            }
        }
    }
}

/// The deferred tick is one a charge of the log deferred: with no charge logged, the reconciler's gap between two
/// ticks reads `latency-deferred-tick` `Unrun`.
#[test]
fn a_tick_gap_with_no_logged_charge_reads_the_deferred_tick_witness_unrun() {
    let mut slow = passing(&Config::store_latency(1));
    slow.degraded.charges.clear();
    assert_eq!(judged(&slow), None);
    assert_eq!(unrun(&slow), Some(oracles::LATENCY_DEFERRED));
}

/// The reconciler witnesses read a tick's count rows without an unchecked sum, since they run before the judgment's
/// count ceiling: the first tick after the heal with a row of `u64::MAX` reads and writes, in the outage run and in
/// the latency run, and the latency run's charged tick with such a row, each read the run's count failure, with no
/// overflow.
#[test]
fn the_reconciler_witnesses_refuse_counts_past_their_range() {
    let maximal = |report: &Report, at: usize| {
        let mut altered = report.clone();
        let (_, sent) = &mut altered.degraded.ticks[at].sent[0];
        (sent.reads, sent.writes) = (u64::MAX, u64::MAX);
        hosts::expected(&altered).rule()
    };
    for config in [Config::store_outage(1), Config::store_latency(1)] {
        let report = passing(&config);
        let healed = report.degraded.windows[0].healed().expect("the heal");
        let resumed = tick_at(&report, |tick| {
            tick.actor == reconciler() && tick.round >= healed
        });
        assert_eq!(maximal(&report, resumed), Some(oracles::UNCOUNTED));
    }
    let slow = passing(&Config::store_latency(1));
    let (actor, at, _) = slow.degraded.charges[0];
    assert_eq!(actor, reconciler());
    let charged = tick_at(&slow, |tick| tick.actor == actor && tick.round == at);
    assert_eq!(maximal(&slow, charged), Some(oracles::UNCOUNTED));
}

/// The deferred tick's charge is the one its charged tick drew: the fleet took it from the faulted reconciler in
/// that tick's round, it is the window's rounds for each request the tick sent, and it ends inside the tick period
/// before the reconciler's next tick. A charge of one round in that round or after the heal reads
/// `latency-deferred-tick` `Unrun`, and so does the logged charge with one binding broken and the others kept:
/// under another reconciler's actor, taken one round later, one round longer, and with the reconciler's next tick
/// a tick period later than the charge's end allows.
#[test]
fn a_charge_that_does_not_explain_the_tick_gap_reads_the_deferred_tick_witness_unrun() {
    let slow = passing(&Config::store_latency(1));
    let [(actor, at, charge)] = slow.degraded.charges[..] else {
        panic!("one charge: {:?}", slow.degraded.charges);
    };
    let healed = slow.degraded.windows[0].healed().expect("the heal");
    let rounds = (slow.degraded.ticks.iter()).filter(|tick| tick.actor == actor);
    let rounds: Vec<u64> = rounds.map(|tick| tick.round).collect();
    let next = rounds
        .iter()
        .find(|round| **round > at)
        .expect("a next tick");
    assert!(rounds.contains(&at) && healed + 2 <= *next);
    // The charge ends one round before the next tick, so a charge taken one round later or one round longer ends
    // in that tick's round, inside the tick period before it.
    assert_eq!(at + charge + 1, *next);
    let lacks = |altered: &Report, case: &str| {
        assert_eq!(judged(altered), None, "{case}");
        assert_eq!(unrun(altered), Some(oracles::LATENCY_DEFERRED), "{case}");
    };
    let rows = [
        ((actor, at, 1), "one round"),
        ((actor, healed + 1, 1), "after the heal"),
        ((actor + 1, at, charge), "another actor"),
        ((actor, at + 1, charge), "another round"),
        ((actor, at, charge + 1), "another amount"),
    ];
    for (row, case) in rows {
        let mut altered = slow.clone();
        altered.degraded.charges = vec![row];
        altered.degraded.charged = row.2;
        lacks(&altered, case);
    }
    // With the reconciler's tick at the charge's end removed, its next tick runs a tick period later.
    let mut late = slow.clone();
    late.degraded
        .ticks
        .retain(|tick| (tick.actor, tick.round) != (actor, *next));
    assert!(late.degraded.ticks.len() < slow.degraded.ticks.len());
    lacks(&late, "a later next tick");
}

/// The deferred tick's charge is read at the top of the round range: the store latency report moved so that the
/// tick its charge deferred runs at `u64::MAX`, one round after the charge's end, still reads
/// `latency-deferred-tick` reached, with no sum past the last round a report can hold.
#[test]
fn the_deferred_tick_witness_holds_at_the_last_rounds_a_report_can_hold() {
    let mut slow = passing(&Config::store_latency(1));
    let [(actor, at, charge)] = slow.degraded.charges[..] else {
        panic!("one charge: {:?}", slow.degraded.charges);
    };
    let rounds = (slow.degraded.ticks.iter()).filter(|tick| tick.actor == actor);
    let next = rounds.map(|tick| tick.round).find(|round| *round > at);
    let next = next.expect("a next tick");
    assert_eq!(at + charge + 1, next);
    let shift = u64::MAX - next;
    let window = &mut slow.degraded.windows[0];
    window.fired += shift;
    let super::faults::Close::Healed { round, .. } = &mut window.close else {
        panic!("a healed window");
    };
    *round += shift;
    let ticks = slow.degraded.ticks.iter_mut();
    ticks.for_each(|tick| tick.round = tick.round.saturating_add(shift));
    slow.degraded.charges = vec![(actor, at + shift, charge)];
    let witnesses = oracles::store_latency_witnesses(&slow);
    assert!(witnesses.contains(&(true, oracles::LATENCY_DEFERRED)));
}

/// A control-plane window is its scripted episode's in length too, and its closing readings of provider calls and
/// of returned takeovers are no lower than the firing's: a heal one round later than the script's fails the
/// unscripted rule, and a firing reading of provider calls above the closing one fails the count rule, as does a
/// firing reading of returned takeovers one above the closing one.
#[test]
fn a_control_plane_window_of_another_length_or_a_regressed_create_or_takeover_count_fails() {
    let plane = passing(&Config::plane_outage(1));
    let mut longer = plane.clone();
    let healed = &mut longer.degraded.planes[0].healed;
    *healed = healed.map(|healed| healed + 1);
    assert_eq!(judged(&longer), Some(oracles::UNSCRIPTED));
    let mut regressed = plane.clone();
    regressed.degraded.planes[0].at_fire.creates += 1;
    assert_eq!(judged(&regressed), Some(oracles::UNCOUNTED));
    let mut untaken = plane.clone();
    let window = &mut untaken.degraded.planes[0];
    let closing = window.at_close.as_ref().expect("a closing reading").taken;
    assert!(window.at_fire.taken <= closing);
    window.at_fire.taken = closing + 1;
    assert_eq!(judged(&untaken), Some(oracles::UNCOUNTED));
}

/// A tick's bound reads each key's requests summed over its rows: a tick whose requests on one record stand in two
/// rows, each within the bound and together over it, fails the fault bound.
#[test]
fn a_tick_bound_sums_the_rows_of_one_key() {
    let mut slow = passing(&Config::store_latency(1));
    let (fired, healed) = (
        slow.degraded.windows[0].fired,
        slow.degraded.windows[0].healed(),
    );
    let healed = healed.expect("a heal");
    let at = tick_at(&slow, |tick| {
        (fired..healed).contains(&tick.round) && tick.sent.iter().any(|(_, sent)| sent.stopped == 0)
    });
    let tick = &slow.degraded.ticks[at];
    let (key, _) = *tick
        .sent
        .iter()
        .find(|(_, sent)| sent.stopped == 0)
        .expect("a row");
    let (reads, _) = tick.allowed(&key).expect("a tabled plan");
    let actor = tick.actor;
    slow.degraded.ticks[at].sent.push((
        key,
        Sent {
            reads,
            writes: 0,
            stopped: 0,
        },
    ));
    let Close::Healed { counts, after, .. } = &mut slow.degraded.windows[0].close else {
        panic!("a healed window");
    };
    for snapshot in [Some(counts), after.as_mut()].into_iter().flatten() {
        snapshot.entry((actor, key)).or_default().reads += reads;
    }
    assert_eq!(judged(&slow), Some(oracles::FAULT_BOUND));
}

/// The store windows of the drawn cycles are judged against the episodes that the kinds and targets the run's root
/// draws define, drawn anew from the report's configuration. On root 48, round 3 draws an outage of reconciler 1's
/// store and round 6 a duty-store outage of zone 1. Each alteration changes the installed episode and its window
/// alike, as a harness that installed another episode for the drawn round would record them: the reconciler outage
/// aimed at reconciler 2's actor, the duty outage healing one round late, and the duty outage reaching one duty actor
/// fewer each fail [`oracles::UNSCRIPTED`], and so does an installed script with one episode more than the drawn
/// rounds fire. A second window logged at round 1's episode, which opens no window, with that episode's installed
/// action and reach, fails the rule, and so does a report without the reconciler's window. A report with no window
/// at all fails it at round 3's episode, the first that lacks its window, and the same report with round 3
/// installed as a crash fails it at that episode as installed: the installed script is read ahead of the windows,
/// against the episodes the root draws. The volume impairment's episode, which opens no window, installed with
/// another heal fails the rule. A log whose round 3 names reconciler 2, with the installed episode and the window
/// aimed at that reconciler's actor, fails the rule as well, and so does a logged target of 0 or of `u64::MAX`.
/// Root 48 draws no control-plane outage: a run that draws one stands without it in
/// [`a_drawn_control_plane_outage_with_no_logged_outage_fails_the_unscripted_rule`], and the scheduled cycles sweep
/// removes one from each run that holds one (`cycles::discover`).
#[test]
fn drawn_store_windows_are_judged_against_their_drawn_kinds_and_targets() {
    use super::cycles::Kind;
    let report = run_shared(&Config::large(48)).expect("a run inside the limits");
    assert_eq!(judged(&report), None);
    assert_eq!(report.cycles.kinds[2], (Kind::ReconcilerOutage, 1));
    assert_eq!(report.cycles.kinds[5], (Kind::DutyOutage, 1));
    let at_episode = |episode: usize| {
        let mut windows = report.degraded.windows.iter();
        windows.position(|window| window.episode == episode)
    };
    let at = |episode: usize| at_episode(episode).expect("the drawn round's window");
    // Round 4's restart with an unknown reply fires two episodes and round 5's volume loss three, so round 6's
    // outage is episode 8.
    let (reconciler, duty) = (at(2), at(8));
    let installed = |window: usize, alter: &dyn Fn(&mut Reach, &mut Close)| {
        let mut altered = report.clone();
        let window = &mut altered.degraded.windows[window];
        alter(&mut window.reach, &mut window.close);
        let episode = &mut altered.cycles.script[window.episode];
        episode.1 = window.reach.clone();
        let fired = window.fired;
        episode.2 = window.healed().map(|healed| healed - fired);
        judged(&altered)
    };
    let members = report.config.shape.members();
    assert_eq!(
        report.degraded.windows[reconciler].reach,
        Reach::Listed(vec![members])
    );
    let other = installed(reconciler, &|reach, _| {
        *reach = Reach::Listed(vec![members + 1])
    });
    assert_eq!(other, Some(oracles::UNSCRIPTED));
    let late = installed(duty, &|_, close| {
        let Close::Healed { round, .. } = close else {
            panic!("a healed window");
        };
        *round += 1;
    });
    assert_eq!(late, Some(oracles::UNSCRIPTED));
    let fewer = installed(duty, &|reach, _| {
        let Reach::Listed(actors) = reach else {
            panic!("a listed reach");
        };
        actors.pop();
    });
    assert_eq!(fewer, Some(oracles::UNSCRIPTED));
    let mut extra = report.clone();
    let last = extra.cycles.script.last().expect("an episode").clone();
    extra.cycles.script.push(last);
    assert_eq!(judged(&extra), Some(oracles::UNSCRIPTED));
    let logged = |target: u64, reach: Option<Reach>| {
        let mut altered = report.clone();
        altered.cycles.kinds[2] = (Kind::ReconcilerOutage, target);
        if let Some(reach) = reach {
            let window = &mut altered.degraded.windows[reconciler];
            window.reach = reach.clone();
            altered.cycles.script[window.episode].1 = reach;
        }
        judged(&altered)
    };
    // A window logged at an episode the drawn rounds define as no window, with that episode's installed action and
    // reach: the installed script stands as the root draws it.
    assert_eq!(report.cycles.kinds[0].0.episodes(), 1);
    assert!(at_episode(0).is_none());
    let mut second = report.clone();
    let mut window = report.degraded.windows[reconciler].clone();
    window.episode = 0;
    let (action, reach, _) = report.cycles.script[0].clone();
    (window.action, window.reach) = (action, reach);
    second.degraded.windows.push(window);
    assert_eq!(judged(&second), Some(oracles::UNSCRIPTED));
    // A report that lacks the window of a drawn store-window round.
    let mut windowless = report.clone();
    windowless.degraded.windows.remove(reconciler);
    assert_eq!(judged(&windowless), Some(oracles::UNSCRIPTED));
    // An episode that opens no window is compared with the one its drawn round installs: the volume impairment
    // installed with a heal one round later.
    let mut rounds = report.cycles.kinds.iter();
    let impaired = rounds.position(|(kind, _)| *kind == Kind::VolumeImpair);
    let before = &report.cycles.kinds[..impaired.expect("a drawn volume impairment")];
    let episode: usize = before.iter().map(|(kind, _)| kind.episodes()).sum();
    let mut healed = report.clone();
    let heal = &mut healed.cycles.script[episode].2;
    *heal = heal.map(|heal| heal + 1);
    assert_ne!(healed.cycles.script, report.cycles.script);
    assert_eq!(judged(&healed), Some(oracles::UNSCRIPTED));
    // A report that holds no window at all is still read against the drawn rounds: with round 3's episode installed
    // as a crash, and with the installed script unchanged.
    let mut bare = report.clone();
    bare.degraded.windows.clear();
    bare.degraded.planes.clear();
    let unwindowed = (oracles::UNSCRIPTED, "episode 2: no window".to_owned());
    assert_eq!(failed_at(&bare), unwindowed);
    let down = Some(super::restarting::DOWN_ROUNDS);
    bare.cycles.script[2] = (Action::Crash, Reach::Listed(vec![0]), down);
    let crash = (oracles::UNSCRIPTED, "episode 2: Crash installed".to_owned());
    assert_eq!(failed_at(&bare), crash);
    let retargeted = logged(2, Some(Reach::Listed(vec![members + 1])));
    assert_eq!(retargeted, Some(oracles::UNSCRIPTED));
    for target in [0, u64::MAX] {
        assert_eq!(logged(target, None), Some(oracles::UNSCRIPTED), "{target}");
    }
}

/// The drawn cycles of the `large` layout with the restart under a store outage of the host's owner processes among
/// their kinds (`Kinds::DRAWN` with `Kind::RestartOutage`). Root 1 draws a restart under such an outage in round 5.
/// Root 53 draws a control-plane outage of zone 1 in round 10 and of zone 2 in round 14, and neither zone's loop
/// plans a step behind its outage.
fn restart_outage_cycles(root: u64) -> Config {
    use super::cycles::{Kind, Kinds};
    Config {
        drawn: Kinds::DRAWN.with(Kind::RestartOutage),
        ..Config::large(root)
    }
}

/// A control-plane outage the drawn rounds define has its window. Root 53 of [`restart_outage_cycles`] draws zone
/// 1's outage in round 10 and zone 2's in round 14, and its report holds one window for each. The report without zone
/// 1's window, and without both, fails [`oracles::UNSCRIPTED`] at zone 1 as a zone with no outage, and without zone
/// 2's window alone at zone 2.
#[test]
fn a_drawn_control_plane_outage_with_no_logged_outage_fails_the_unscripted_rule() {
    use super::cycles::Kind;
    let report = passing(&restart_outage_cycles(53));
    assert_eq!(report.cycles.kinds[9], (Kind::PlaneOutage, 1));
    assert_eq!(report.cycles.kinds[13], (Kind::PlaneOutage, 2));
    let zones = |report: &Report| -> Vec<u16> {
        let planes = report.degraded.planes.iter();
        planes.map(|plane| plane.zone).collect()
    };
    assert_eq!(zones(&report), [1, 2]);
    let without = |kept: &[u16]| {
        let mut altered = report.clone();
        let planes = &mut altered.degraded.planes;
        planes.retain(|plane| kept.contains(&plane.zone));
        assert_eq!(zones(&altered), kept);
        failed_at(&altered)
    };
    let missing = |zone: u16| (oracles::UNSCRIPTED, format!("zone {zone}: no outage"));
    assert_eq!(without(&[]), missing(1));
    assert_eq!(without(&[2]), missing(1));
    assert_eq!(without(&[1]), missing(2));
}

/// A drawn store window heals. Every store window the drawn rounds define heals [`FAULT_ROUNDS`] after it fires, and a
/// run's host loop ends only once the heal of each fired episode ran, so a drawn-cycles report holds no store window
/// that the run ended in. On root 1 the outage of reconciler 1's store of round 3 and the latency of that store of
/// round 10, each closed at its firing round with the counts of its firing, as a window the run ended in, leave
/// their request bounds no round and no request to read, and each fails [`oracles::UNSCRIPTED`] at its window.
#[test]
fn a_drawn_store_window_that_never_healed_fails_the_unscripted_rule() {
    let report = run_shared(&Config::large(1)).expect("a run inside the limits");
    assert_eq!(judged(&report), None);
    for episode in [2, 10] {
        let mut ended = report.clone();
        let mut windows = ended.degraded.windows.iter_mut();
        let window = windows.find(|window| window.episode == episode);
        let window = window.expect("the drawn round's window");
        assert_eq!(window.healed(), Some(window.fired + FAULT_ROUNDS));
        window.close = Close::Ended {
            round: window.fired,
            counts: window.at_fire.clone(),
        };
        let at = format!("{:?} fired {}", window.action, window.fired);
        assert_eq!(failed_at(&ended), (oracles::UNSCRIPTED, at), "{episode}");
    }
}

/// A drawn control-plane outage heals. Every outage the drawn rounds define heals [`FAULT_ROUNDS`] after it fires,
/// and a run's host loop ends only once the heal of each fired episode ran, so a drawn-cycles report holds no
/// outage that the run ended in. On root 53 of [`restart_outage_cycles`], zone 1's outage of round 10 and zone 2's
/// of round 14 are each held unhealed, as an outage the run ended in, with one status row of two incomplete
/// listings for each tick of the zone's loop from the firing to the end of the run. Neither zone's loop plans a
/// step but a census release after its outage fired, so the outage's contract and its listing bound refuse
/// nothing of that span, and each copy fails [`oracles::UNSCRIPTED`] at its outage. An outage of another scenario
/// that a report holds unhealed stays its episode's and is judged to the end of the run: the outage of
/// `Config::plane_outage`, held unhealed, fails [`oracles::PLANE_ATTEMPT`] on the repair its zone's loop plans
/// after the heal.
#[test]
fn a_drawn_control_plane_outage_that_never_healed_fails_the_unscripted_rule() {
    let unscripted = "a dependency-fault run holds a store window or a control-plane outage that its script does not fire; or in the drawn cycles its logged rounds or its installed episodes are not its root's draw, or it holds no window for a store window or a control-plane outage its drawn rounds define";
    assert_eq!(unscripted, oracles::UNSCRIPTED);
    let report = passing(&restart_outage_cycles(53));
    let end = report.degraded.end;
    for zone in [1, 2] {
        let mut ended = report.clone();
        let mut planes = ended.degraded.planes.iter_mut();
        let plane = planes.find(|plane| plane.zone == zone);
        let plane = plane.expect("the zone's outage");
        assert_eq!(plane.healed, Some(plane.fired + FAULT_ROUNDS));
        let outage = plane.fired..end;
        let ticks = report.degraded.ticks.iter().filter(|tick| {
            oracles::of_loop(&super::roster::Roster::of(&report.config), tick, zone)
                && outage.contains(&tick.round)
        });
        let mut steps = ticks.clone().flat_map(|tick| tick.steps.iter());
        assert!(steps.all(|(kind, _)| *kind == Kind::Release), "{zone}");
        plane.healed = None;
        plane.complete = vec![(false, false); ticks.count()];
        let at = format!("zone {zone} fired {}", plane.fired);
        assert_eq!(failed_at(&ended), (oracles::UNSCRIPTED, at), "{zone}");
    }
    let mut scripted = passing(&Config::plane_outage(1));
    let plane = &mut scripted.degraded.planes[0];
    plane.healed = None;
    let at = format!("zone {} fired {}", plane.zone, plane.fired);
    assert_eq!(failed_at(&scripted), (oracles::PLANE_ATTEMPT, at));
}

/// A drawn store window's first recovery window is closed. A run's host loop ends no sooner than
/// [`hosts::TAIL_ROUNDS`] rounds after the last firing or heal of its script, which is longer than a first recovery
/// window, so the fleet takes that window's counts in every drawn run. On root 1 the outage of reconciler 1's store
/// of round 3, the latency of that store of round 10 and the latency of reconciler 2's store of round 16, the last
/// drawn round, which heals [`hosts::TAIL_ROUNDS`] rounds before the run ends, each held with no counts past its
/// heal, leave the heal bound no first recovery span to read, and each fails [`oracles::UNCOUNTED`] at its window.
#[test]
fn a_drawn_store_window_with_no_first_recovery_window_fails_the_uncounted_rule() {
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(uncounted, oracles::UNCOUNTED);
    use super::cycles::Kind;
    let report = passing(&Config::large(1));
    assert_eq!(report.cycles.kinds[15], (Kind::ReconcilerLatency, 2));
    let last = (report.degraded.windows.iter()).find(|window| window.episode == 16);
    let healed = last.and_then(|window| window.healed());
    assert_eq!(healed, Some(report.degraded.end - hosts::TAIL_ROUNDS));
    for episode in [2, 10, 16] {
        let mut open = report.clone();
        let mut windows = open.degraded.windows.iter_mut();
        let window = windows.find(|window| window.episode == episode);
        let window = window.expect("the drawn round's window");
        assert!(window.first().is_some(), "{episode}");
        let Close::Healed { after, .. } = &mut window.close else {
            panic!("a healed window");
        };
        *after = None;
        let at = format!(
            "{:?} fired {}: no first recovery window",
            window.action, window.fired
        );
        assert_eq!(failed_at(&open), (oracles::UNCOUNTED, at), "{episode}");
    }
}

/// A drawn control-plane outage's first recovery window is closed, as a drawn store window's is. On root 53 of
/// [`restart_outage_cycles`], zone 1's outage of round 10 and zone 2's of round 14, each held without the zone
/// double's requests of its first recovery window, leave the heal's listing bound nothing to read, and each fails
/// [`oracles::UNCOUNTED`] at its outage.
#[test]
fn a_drawn_control_plane_outage_with_no_first_recovery_window_fails_the_uncounted_rule() {
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(uncounted, oracles::UNCOUNTED);
    let report = passing(&restart_outage_cycles(53));
    for zone in [1, 2] {
        let mut open = report.clone();
        let mut planes = open.degraded.planes.iter_mut();
        let plane = planes.find(|plane| plane.zone == zone);
        let plane = plane.expect("the zone's outage");
        assert!(plane.first.is_some(), "{zone}");
        plane.first = None;
        let at = format!(
            "zone {zone} fired {}: no first recovery window",
            plane.fired
        );
        assert_eq!(failed_at(&open), (oracles::UNCOUNTED, at), "{zone}");
    }
}

/// A control-plane outage's first recovery window holds the listings of its ticks. A tick of a zone's loop surveys
/// once, and a survey lists the zone's instances once and its volumes once, so the zone double's requests of the
/// window hold one listing of each kind for each tick the log holds in it. On root 53 of
/// [`restart_outage_cycles`] each zone's loop ticks once in the first recovery window of its outage, and the window
/// holds one instance listing and one volume listing. Each outage held with a window of no request, with the
/// window less its instance listing and with the window less its volume listing fails [`oracles::UNCOUNTED`] at
/// the outage, and so does the outage of `Config::plane_outage`, a scripted one, held with a window of no request.
#[test]
fn a_control_plane_outage_s_first_recovery_window_holds_the_listings_of_its_ticks() {
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(uncounted, oracles::UNCOUNTED);
    type Keep = fn(&Event) -> bool;
    let under = |report: &Report, zone: u16, listed: (usize, usize)| {
        let fired = plane_of(report, zone).fired;
        let (instances, volumes) = listed;
        format!(
            "zone {zone} fired {fired}: first recovery window: {instances} and {volumes} under 1"
        )
    };
    let report = passing(&restart_outage_cycles(53));
    for zone in [1, 2] {
        let held = |keep: Keep| {
            let mut held = report.clone();
            let mut planes = held.degraded.planes.iter_mut();
            let plane = planes.find(|plane| plane.zone == zone);
            let first = plane.and_then(|plane| plane.first.as_mut());
            let first = first.expect("the outage's first recovery window");
            let listings = |kind: Event| first.iter().filter(|event| **event == kind).count();
            assert_eq!(
                (listings(Event::Instances), listings(Event::Volumes)),
                (1, 1)
            );
            first.retain(keep);
            held
        };
        let healed = plane_of(&report, zone).healed.expect("a healed outage");
        let window = healed..healed + RECOVERY_ROUNDS;
        let ticks = report.degraded.ticks.iter().filter(|tick| {
            oracles::of_loop(&super::roster::Roster::of(&report.config), tick, zone)
                && window.contains(&tick.round)
        });
        assert_eq!(ticks.count(), 1, "{zone}");
        let cases: [(Keep, (usize, usize)); 3] = [
            (|_| false, (0, 0)),
            (|event| *event != Event::Instances, (0, 1)),
            (|event| *event != Event::Volumes, (1, 0)),
        ];
        for (keep, listed) in cases {
            let held = held(keep);
            let at = under(&held, zone, listed);
            assert_eq!(failed_at(&held), (oracles::UNCOUNTED, at), "{zone}");
        }
    }
    let mut scripted = passing(&Config::plane_outage(1));
    let zone = scripted.degraded.planes[0].zone;
    assert!(scripted.degraded.planes[0].first.is_some());
    scripted.degraded.planes[0].first = Some(Vec::new());
    let at = under(&scripted, zone, (0, 0));
    assert_eq!(failed_at(&scripted), (oracles::UNCOUNTED, at));
}

/// The control-plane outage of `zone` in `report`.
fn plane_of(report: &Report, zone: u16) -> &Plane {
    let mut planes = report.degraded.planes.iter();
    planes
        .find(|plane| plane.zone == zone)
        .expect("the zone's outage")
}

/// A store window's first recovery window holds the requests the reconcilers' ticks logged in its rounds. The
/// window's counts are every actor's, and the fleet logs each tick of each reconciler with the requests it sent, so
/// a first recovery window with a lower count of an actor and a key than the ticks of its rounds logged is no
/// count of that window. On root 1 the duty-store latencies of rounds 9 and 12 fault serving duties alone, so the
/// heal bound reads no reconciler's tick against them, and each of the two reconcilers ticks twice in the first
/// recovery window of each. Each window held with its later snapshot equal to its snapshot of the heal, a window of no request, and
/// each held with one read fewer on the first key of the first reconciler that ticked, fails
/// [`oracles::UNCOUNTED`] at that actor and key. The reconciler's own outage of round 3, held with a window of no
/// request, fails [`oracles::HEAL_BOUND`] as before: the heal bound reads its faulted reconciler's tick against
/// the window first.
#[test]
fn a_store_window_s_first_recovery_window_holds_the_requests_its_rounds_ticks_logged() {
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(uncounted, oracles::UNCOUNTED);
    let report = passing(&Config::large(1));
    let held = |episode: usize, one: bool| {
        let mut held = report.clone();
        let mut windows = held.degraded.windows.iter_mut();
        let window = windows.find(|window| window.episode == episode);
        let window = window.expect("the drawn round's window");
        let (rounds, _) = window.first().expect("a first recovery window");
        let ticks = report.degraded.ticks.iter();
        let ticks: Vec<_> = ticks.filter(|tick| rounds.contains(&tick.round)).collect();
        let mut logged: std::collections::BTreeMap<_, Sent> = Default::default();
        for tick in &ticks {
            for (key, sent) in &tick.sent {
                let sum = logged.entry((tick.actor, *key)).or_default();
                sum.reads += sent.reads;
                sum.writes += sent.writes;
                sum.stopped += sent.stopped;
            }
        }
        let (&first, &logged) = logged.iter().next().expect("a tick's request");
        let place = format!("{:?} fired {}", window.action, window.fired);
        let Close::Healed { counts, after, .. } = &mut window.close else {
            panic!("a healed window");
        };
        let counted = match (one, after.as_mut()) {
            (true, Some(after)) => {
                let row = after.get_mut(&first).expect("the tick's counted row");
                assert!(logged.reads > 0 && row.reads > 0);
                row.reads -= 1;
                Sent {
                    reads: logged.reads - 1,
                    ..logged
                }
            }
            _ => {
                *after = Some(counts.clone());
                Sent::default()
            }
        };
        let (actor, key) = first;
        let at = format!(
            "{place}: first recovery window: actor {actor} {key:?}: {counted:?} under the ticks' {logged:?}"
        );
        (held, at, ticks.len())
    };
    for episode in [9, 12] {
        // On root 1 script episode 9 is drawn round 9's and episode 12 is round 12's: the rounds ahead of each fire
        // that many episodes, one of them firing two. Each of the two rounds draws a duty-store latency.
        let (round, drawn) = (episode, &report.cycles.kinds);
        let latency = super::cycles::Kind::DutyLatency;
        assert_eq!(drawn[round - 1].0, latency, "round {round}");
        let ahead = drawn[..round - 1].iter().map(|(kind, _)| kind.episodes());
        assert_eq!(ahead.sum::<usize>(), episode, "round {round}");
        let mut windows = report.degraded.windows.iter();
        let window = windows.find(|window| window.episode == episode);
        let Some(Reach::Listed(actors)) = window.map(|window| &window.reach) else {
            panic!("a listed reach");
        };
        assert!(actors.iter().copied().all(faults::duty_scoped), "{episode}");
        // Each of the two windows is a latency: with its duty scope, a duty-store latency.
        let action = &window_of(&report, episode).action;
        assert!(
            matches!(action, Action::Latency(_)),
            "{episode}: {action:?}"
        );
        for one in [false, true] {
            let (held, at, ticks) = held(episode, one);
            assert_eq!(ticks, 4, "{episode}");
            assert_eq!(failed_at(&held), (oracles::UNCOUNTED, at), "{episode}");
        }
    }
    let (held, ..) = held(2, false);
    assert_eq!(judged(&held), Some(oracles::HEAL_BOUND));
}

/// The store window that episode `episode` of the script fired in `report`.
fn window_of(report: &Report, episode: usize) -> &faults::Window {
    let mut windows = report.degraded.windows.iter();
    let window = windows.find(|window| window.episode == episode);
    window.expect("the episode's window")
}

/// The first tick the log of `report` holds in the first recovery window of episode `episode`'s store window, as
/// its index in the log, with its row of its zone's census, as actor and key. The window faults serving duties
/// alone, so no bound of a faulted reconciler reads the tick. The tick lies in the first [`RECOVERY_ROUNDS`] rounds
/// past the heal, whose requests [`send`] counts into a first recovery window. No tick of the window's rounds logs
/// a write or a stopped request, so a case that lowers one adds it first.
fn recovering_tick(report: &Report, episode: usize) -> (usize, (u32, Key)) {
    let window = window_of(report, episode);
    let Reach::Listed(actors) = &window.reach else {
        panic!("a listed reach");
    };
    assert!(actors.iter().copied().all(faults::duty_scoped), "{episode}");
    let (rounds, _) = window.first().expect("a first recovery window");
    let recovering = |tick: &Tick| rounds.contains(&tick.round);
    let read = |(_, sent): &(Key, Sent)| sent.writes == 0 && sent.stopped == 0;
    let mut ticks = report.degraded.ticks.iter();
    let reads_alone = ticks.all(|tick| !recovering(tick) || tick.sent.iter().all(read));
    assert!(reads_alone, "{episode}");
    let at = tick_at(report, recovering);
    let tick = &report.degraded.ticks[at];
    assert!(tick.round < rounds.start + RECOVERY_ROUNDS, "{episode}");
    (at, (tick.actor, Key::Standbys(Zone(tick.zone))))
}

/// The count of `row` in the later snapshot of episode `episode`'s store window in `report`: with the snapshot of
/// the heal it gives the first recovery window's count of that actor and key.
fn later_count(report: &mut Report, episode: usize, row: (u32, Key)) -> &mut Sent {
    let mut windows = report.degraded.windows.iter_mut();
    let window = windows.find(|window| window.episode == episode);
    let Some(Close::Healed {
        after: Some(after), ..
    }) = window.map(|window| &mut window.close)
    else {
        panic!("a first recovery window");
    };
    after.get_mut(&row).expect("the tick's counted row")
}

/// Asserts that `counted` passes the dependency-fault judgment, and that it fails [`oracles::UNCOUNTED`] at `row`
/// once `lower` has changed the count of `row` in the later snapshot of episode `episode`'s store window. The
/// first recovery window of `counted` holds on `row` the requests its ticks logged and no other, so the failure
/// names the lowered count under the count `counted` holds.
#[track_caller]
fn fails_uncounted_once_lowered(
    counted: &Report,
    episode: usize,
    row: (u32, Key),
    lower: fn(&mut Sent),
) {
    assert_eq!(judged(counted), None, "{episode}");
    let held = |report: &Report| {
        let first = window_of(report, episode).first();
        let (_, sent) = first.expect("a first recovery window");
        let sent = sent.iter().find(|(of, _)| *of == row);
        sent.map(|(_, sent)| *sent).unwrap_or_default()
    };
    let mut short = counted.clone();
    lower(later_count(&mut short, episode, row));
    let window = window_of(counted, episode);
    let ((actor, key), lowered, logged) = (row, held(&short), held(counted));
    let at = format!(
        "{:?} fired {}: first recovery window: actor {actor} {key:?}: {lowered:?} under the ticks' {logged:?}",
        window.action, window.fired
    );
    assert_eq!(failed_at(&short), (oracles::UNCOUNTED, at), "{episode}");
}

/// A store window's first recovery window holds the writes the reconcilers' ticks logged in its rounds, as it holds
/// their reads. On root 1 the reconcilers' ticks in the first recovery windows of the duty-store latencies of rounds
/// 9 and 12 log reads alone, so each case adds a census write, the write a census release sends, to the first
/// tick of the window and to the window's count ([`send`]): that report passes. With the write then taken from
/// the window's later snapshot alone, the window counts one write fewer of that reconciler on its zone's census
/// than its tick logged, and the report fails [`oracles::UNCOUNTED`] at that actor and key.
#[test]
fn a_store_window_s_first_recovery_window_holds_the_writes_its_rounds_ticks_logged() {
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(uncounted, oracles::UNCOUNTED);
    let report = passing(&Config::large(1));
    for episode in [9, 12] {
        let (tick, row) = recovering_tick(&report, episode);
        let mut counted = report.clone();
        send(&mut counted, tick, row.1, (0, 1));
        fails_uncounted_once_lowered(&counted, episode, row, |sent| sent.writes -= 1);
    }
}

/// A store window's first recovery window holds the stopped requests the reconcilers' ticks logged in its rounds,
/// as it holds their reads and their writes. On root 1 the reconcilers' ticks in the first recovery windows of the
/// duty-store latencies of rounds 9 and 12 log no stopped request, so each case marks the census read of the first
/// tick of the window stopped, in the tick's row and in the window's later snapshot: that report passes. With the
/// stopped request then taken from the later snapshot alone, the window counts one stopped request fewer of that
/// reconciler on its zone's census than its tick logged, and the report fails [`oracles::UNCOUNTED`] at that actor
/// and key.
#[test]
fn a_store_window_s_first_recovery_window_holds_the_stopped_requests_its_rounds_ticks_logged() {
    let uncounted = "a dependency-fault window lacks the counts its judgment reads";
    assert_eq!(uncounted, oracles::UNCOUNTED);
    let report = passing(&Config::large(1));
    for episode in [9, 12] {
        let (tick, row) = recovering_tick(&report, episode);
        let mut counted = report.clone();
        let mut sent = counted.degraded.ticks[tick].sent.iter_mut();
        let read = sent.find(|(key, _)| *key == row.1);
        let (_, read) = read.expect("the survey's census read");
        assert_eq!((read.reads, read.stopped), (1, 0), "{episode}");
        read.stopped += 1;
        later_count(&mut counted, episode, row).stopped += 1;
        fails_uncounted_once_lowered(&counted, episode, row, |sent| sent.stopped -= 1);
    }
}

/// The drawn cycles under `Plant::Unhealed`, which drops the heal of each installed store window and control-plane
/// outage, so the fleet reports each such fault it fires as one the run ended in, at a drawn episode that holds a
/// heal. Root 21 of the `large` layout draws zone 1's duty-store latency in rounds 6 and 10 and zone 1's
/// control-plane outage in round 16. The planted run ends with all three faults unhealed and every named verdict
/// passing. The dependency-fault judgment assigns credit for the planted run:
/// [`oracles::UNSCRIPTED`] at the outage, which the judgment reads ahead of the store windows. With the unhealed
/// arm of the rule taken out, the outage matches its episode and fails [`oracles::UNCOUNTED`] instead, as an
/// outage with no first recovery window.
#[test]
fn the_drawn_cycles_under_dropped_heals_fail_the_unscripted_rule_at_the_outage_the_run_ended_in() {
    let unscripted = "a dependency-fault run holds a store window or a control-plane outage that its script does not fire; or in the drawn cycles its logged rounds or its installed episodes are not its root's draw, or it holds no window for a store window or a control-plane outage its drawn rounds define";
    assert_eq!(unscripted, oracles::UNSCRIPTED);
    use super::cycles::{FIRST_ROUND, Kind, SPAN_ROUNDS};
    let report = planted(Config::large(21), Plant::Unhealed, 0);
    assert_eq!(report.cycles.kinds[5], (Kind::DutyLatency, 1));
    assert_eq!(report.cycles.kinds[9], (Kind::DutyLatency, 1));
    assert_eq!(report.cycles.kinds[15], (Kind::PlaneOutage, 1));
    let drawn = |round: u64| FIRST_ROUND + (round - 1) * SPAN_ROUNDS;
    let [plane] = &report.degraded.planes[..] else {
        panic!("one outage: {:?}", report.degraded.planes);
    };
    let fired = drawn(16);
    assert_eq!((plane.zone, plane.fired, plane.healed), (1, fired, None));
    let windows: Vec<_> = (report.degraded.windows.iter())
        .map(|window| (window.fired, window.healed()))
        .collect();
    let unhealed = [drawn(6), drawn(10)].map(|fired| (fired, None));
    assert_eq!(windows, unhealed);
    let failed = Verdict::Fail(oracles::UNSCRIPTED, format!("zone 1 fired {fired}"));
    assert_eq!(oracles::degraded(&report), Some(failed.clone()));
    assert_eq!(hosts::expected(&report), failed);
    assert_eq!(report.credit(), failed);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(*verdict, Verdict::Pass, "{name}");
    }
}

#[test]
fn a_served_shard_s_loss_unconfirmed_passes_f5_only_while_its_zone_s_control_plane_stays_down() {
    let stale = "a shard that serves with an enrolled standby carries a blocker";
    assert_eq!(stale, oracles::STALE_BLOCKER);
    use super::cycles::{FIRST_ROUND, SPAN_ROUNDS};
    let report = planted(Config::large(21), Plant::Unhealed, 0);
    let f5 = |report: &Report| {
        let faults = (&report.volumes, &report.end_faults());
        oracles::settled(&report.evidence.settled, &report.recon, faults)
    };
    let fails = |shard: u32, blocker: Blocker| {
        let at = format!("shard {shard} {:?}", Some(blocker));
        Verdict::Fail(oracles::STALE_BLOCKER, at)
    };
    let zone_1: BTreeSet<u32> = (1..=8).collect();
    let [plane] = &report.degraded.planes[..] else {
        panic!("one outage: {:?}", report.degraded.planes);
    };
    assert_eq!(
        (plane.zone, plane.fired, plane.healed),
        (1, FIRST_ROUND + 15 * SPAN_ROUNDS, None),
        "F5 passes a served shard's `LossUnconfirmed` only while both the degraded log and the script leave its \
         zone's control plane down at the run's end. On the dropped-heals run of root 21 zone 1's plane stays down \
         from its firing to the end and shards 1 to 8 end served under `LossUnconfirmed`: the run passes F5. A copy \
         whose degraded log heals the outage, one whose script keeps the outage's heal, one that moves the blocker \
         to shard 10 of zone 2, and one that gives shard 1 another blocker each fail `STALE_BLOCKER` at that shard"
    );
    assert_eq!(
        report.end_faults().plane_down,
        zone_1,
        "`EndFaults::plane_down` holds each shard that the report's shard rows place in a zone whose control plane \
         is down at the run's end by both records: the degraded log holds the zone's outage with no heal, and the \
         script's outages of the zone fire at a bound round and keep their heal unless the run plants \
         `Plant::Unhealed`"
    );
    for row in &report.evidence.settled {
        let shard = row.shard.get();
        let carried = match zone_1.contains(&shard) {
            true => Some(Blocker::LossUnconfirmed),
            false => row.blocker,
        };
        assert_eq!((row.served, row.blocker), (true, carried), "shard {shard}");
        assert!(
            row.settled(),
            "the settle phase's reading of one shard: a served shard carries no blocker, `VolumeImpaired` or \
             `LossUnconfirmed`, and an unserved shard carries a blocker; F5 reads a served shard's \
             `LossUnconfirmed` at the run's end, where it holds only while `EndFaults::plane_down` names the \
             shard: {row:?}"
        );
    }
    assert_eq!(f5(&report), Verdict::Pass);
    let mut healed = report.clone();
    healed.degraded.planes[0].healed = Some(report.degraded.end);
    assert_eq!(healed.end_faults().plane_down, BTreeSet::new());
    assert_eq!(f5(&healed), fails(1, Blocker::LossUnconfirmed));
    let mut scripted = report.clone();
    scripted.config.profile = Profile::Legal;
    let firings_bound =
        "a copy whose profile keeps the scripted heals keeps the bound firings of its script";
    assert_eq!(
        scripted.end_faults().impaired,
        BTreeSet::from([1]),
        "{firings_bound}"
    );
    assert_eq!(scripted.end_faults().plane_down, BTreeSet::new());
    assert_eq!(f5(&scripted), fails(1, Blocker::LossUnconfirmed));
    let mut elsewhere = report.clone();
    let row = &mut elsewhere.evidence.settled[9];
    assert_eq!((row.shard.get(), row.blocker), (10, None));
    row.blocker = Some(Blocker::LossUnconfirmed);
    assert_eq!(f5(&elsewhere), fails(10, Blocker::LossUnconfirmed));
    let mut other = report.clone();
    let row = &mut other.evidence.settled[0];
    row.blocker = Some(Blocker::CensusFull);
    assert!(!row.settled(), "{row:?}");
    assert_eq!(f5(&other), fails(1, Blocker::CensusFull));
}

/// A dependency-fault window is bound to the firing the driver logged when its episode's trigger held. A
/// control-plane outage moved one round later with its heal and its zone's ticks, and a store outage moved one round
/// later with its heal, each still match their scripted episode's zone or reach, action and length, and fail the
/// unfired rule; so does each with its logged firing moved one round later too, since the hosts' log holds the
/// episode's own round, and so does a logged firing whose read is not the one its episode's trigger gives.
#[test]
fn a_dependency_fault_window_is_bound_to_the_logged_firing_of_its_trigger() {
    use super::faults::Read;
    assert_eq!(
        oracles::UNFIRED,
        "a dependency-fault window fired in another round than the driver logged its episode's trigger holding"
    );
    let plane = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert_eq!(judged(&plane), None);
    let (fired, healed, zone) = {
        let row = &plane.degraded.planes[0];
        (row.fired, row.healed.expect("a healed outage"), row.zone)
    };
    let firing = (plane.degraded.firings.iter())
        .position(|firing| firing.round == fired && firing.read == Read::Held)
        .expect("the outage's logged firing");
    let mut moved = plane.clone();
    let row = &mut moved.degraded.planes[0];
    (row.fired, row.healed) = (fired + 1, Some(healed + 1));
    for tick in &mut moved.degraded.ticks {
        if tick.zone == zone && (fired..healed + RECOVERY_ROUNDS).contains(&tick.round) {
            tick.round += 1;
        }
    }
    assert_eq!(judged(&moved), Some(oracles::UNFIRED));
    let mut relogged = moved.clone();
    relogged.degraded.firings[firing].round += 1;
    assert_eq!(judged(&relogged), Some(oracles::UNFIRED));
    let mut misread = plane.clone();
    misread.degraded.firings[firing].read = Read::At(fired);
    assert_eq!(judged(&misread), Some(oracles::UNFIRED));
    let mut unlogged = plane.clone();
    unlogged.degraded.firings.remove(firing);
    assert_eq!(judged(&unlogged), Some(oracles::UNFIRED));

    let store = run_shared(&Config::store_outage(1)).expect("a run inside the limits");
    assert_eq!(judged(&store), None);
    let mut moved = store.clone();
    let window = &mut moved.degraded.windows[0];
    window.fired += 1;
    let Close::Healed { round, .. } = &mut window.close else {
        panic!("a healed window");
    };
    *round += 1;
    assert_eq!(judged(&moved), Some(oracles::UNFIRED));
    let episode = store.degraded.windows[0].episode;
    let mut relogged = moved.clone();
    let logged = (relogged.degraded.firings.iter_mut()).find(|firing| firing.episode == episode);
    logged.expect("the window's logged firing").round += 1;
    assert_eq!(judged(&relogged), Some(oracles::UNFIRED));
}

/// A logged firing's read is the one its episode's trigger gives, for an `After` trigger and under the drawn cycles
/// too. The takeover-outage cell's window fires after the second takeover that returned a session: its firing
/// logged at a count below that occurrence, at a count above the report's returned takeovers, and as a count of
/// nominations each fail the unfired rule. A drawn store window's episode fires at the round its root draws for it:
/// its firing logged as a predicate's holding and as another round's each fail the unfired rule.
#[test]
fn a_logged_firing_holds_the_read_its_episodes_trigger_gives() {
    use super::faults::{Pattern, Read};
    let misread = |report: &Report, read: Read| {
        let episode = report.degraded.windows[0].episode;
        let mut altered = report.clone();
        let logged = (altered.degraded.firings.iter_mut()).find(|firing| firing.episode == episode);
        logged.expect("the window's logged firing").read = read;
        judged(&altered)
    };
    let logged = |report: &Report| {
        let episode = report.degraded.windows[0].episode;
        let mut firings = report.degraded.firings.iter();
        let firing = firings.find(|firing| firing.episode == episode);
        firing.expect("the window's logged firing").read
    };

    let cell = super::restarting::Takeover::Outage;
    let taken = run_shared(&Config::takeover(1, cell)).expect("a run inside the limits");
    assert_eq!(judged(&taken), None);
    let Read::Count(Pattern::TakeOver, count) = logged(&taken) else {
        panic!("a count of takeovers");
    };
    let returned = (taken.hosts.takeovers.iter()).filter(|attempt| attempt.refused.is_none());
    let returned = returned.count() as u32;
    assert!((2..=returned).contains(&count), "{count} of {returned}");
    for read in [
        Read::Count(Pattern::TakeOver, 1),
        Read::Count(Pattern::TakeOver, returned + 1),
        Read::Count(Pattern::Nominated, count),
    ] {
        assert_eq!(misread(&taken, read), Some(oracles::UNFIRED), "{read:?}");
    }

    let drawn = run_shared(&Config::large(1)).expect("a run inside the limits");
    assert_eq!(judged(&drawn), None);
    let Read::At(at) = logged(&drawn) else {
        panic!("a drawn round");
    };
    for read in [Read::Held, Read::At(at + 1)] {
        assert_eq!(misread(&drawn, read), Some(oracles::UNFIRED), "{read:?}");
    }
}

/// The unfired rule with the place of its failure at the store window of episode `episode` of `report`.
fn unfired_at(report: &Report, episode: usize) -> (&'static str, String) {
    let mut windows = report.degraded.windows.iter();
    let window = windows.find(|window| window.episode == episode);
    let window = window.expect("the episode's window");
    let at = format!(
        "{:?} fired {}: episode {episode}",
        window.action, window.fired
    );
    (oracles::UNFIRED, at)
}

/// The unfired rule with the place of its failure at zone `zone`'s control-plane window of `report`, whose outage is
/// the one episode the driver logged firing in the window's round with a read other than a count.
fn unfired_plane(report: &Report, zone: u16) -> (&'static str, String) {
    use super::faults::Read;
    let mut planes = report.degraded.planes.iter();
    let plane = planes.find(|plane| plane.zone == zone);
    let plane = plane.expect("the zone's window");
    let mut firings =
        report.degraded.firings.iter().filter(|firing| {
            firing.round == plane.fired && !matches!(firing.read, Read::Count(..))
        });
    let (Some(firing), None) = (firings.next(), firings.next()) else {
        panic!("one firing in round {}", plane.fired);
    };
    let at = format!(
        "zone {zone} fired {}: episode {}",
        plane.fired, firing.episode
    );
    (oracles::UNFIRED, at)
}

/// A window fires inside its run. The store outage's window, closed with its heal's round and counts as a window
/// the run ended in, passes; with the run's end then set to the round before the firing, the report states a run
/// that ended before its window fired, and fails the unfired rule.
#[test]
fn a_window_that_fired_past_the_end_of_its_run_fails_the_unfired_rule() {
    let report = passing(&Config::store_outage(1));
    let mut early = report.clone();
    let window = &mut early.degraded.windows[0];
    let (episode, fired) = (window.episode, window.fired);
    let Close::Healed { round, counts, .. } = window.close.clone() else {
        panic!("a healed window");
    };
    window.close = Close::Ended { round, counts };
    assert_eq!(judged(&early), None);
    early.degraded.end = fired - 1;
    assert_eq!(failed_at(&early), unfired_at(&early, episode));
}

/// A window heals inside its run. The store outage's report and the control-plane outage's, each with the run's
/// end set to the round before its window's heal, state a heal the run did not reach, and fail the unfired rule;
/// with the end at the heal's round each passes.
#[test]
fn a_window_that_healed_past_the_end_of_its_run_fails_the_unfired_rule() {
    let store = passing(&Config::store_outage(1));
    let window = &store.degraded.windows[0];
    let healed = window.healed().expect("a healed window");
    assert!(healed > window.fired);
    let mut ended = store.clone();
    ended.degraded.end = healed;
    assert_eq!(judged(&ended), None);
    ended.degraded.end = healed - 1;
    assert_eq!(failed_at(&ended), unfired_at(&store, window.episode));

    let outage = passing(&Config::plane_outage(1));
    let plane = plane(&outage);
    let healed = plane.healed.expect("a healed outage");
    assert!(healed > plane.fired);
    let mut ended = outage.clone();
    ended.degraded.end = healed;
    assert_eq!(judged(&ended), None);
    ended.degraded.end = healed - 1;
    assert_eq!(failed_at(&ended), unfired_plane(&outage, plane.zone));
}

/// A drawn episode fires in the round its span's boundary and background workload give it (`Fleet::bounded`): one
/// set at or before its span's work round fires at its drawn round or, where the boundary before its round was
/// sampled later, in the boundary's round, and one set after the work round fires as many rounds after the
/// workload ran as it is set after the work round. Root 1 draws round 9's duty-store latency of zone 1 at round
/// 3300, with its boundary sampled a round before. The window moved one round later with its heal, the driver's
/// logged firing and the hosts' round of the episode keeps the firing log in round order and its heal before the
/// next boundary, and fails the unfired rule; so does the report with that boundary's sample logged two rounds
/// later, which the work witness still passes, since the window then fired before its boundary. Root 1 of
/// [`restart_outage_cycles`] draws round 5's restart under a store outage four rounds into its span, two after the
/// work round: with that span's boundary and workload logged one round past the work round, the outage's window
/// fired a round before the workload allows, and fails the rule.
#[test]
fn a_drawn_window_fires_in_the_round_its_span_s_boundary_and_workload_give() {
    use super::cycles::{self, FIRST_ROUND, Kind, SPAN_ROUNDS, WORK_ROUND};
    let report = run_shared(&Config::large(1)).expect("a run inside the limits");
    assert_eq!(judged(&report), None);
    assert_eq!(report.cycles.kinds[8], (Kind::DutyLatency, 1));
    let (ran, start) = report.cycles.work.ran[8];
    let drawn = FIRST_ROUND + 8 * SPAN_ROUNDS;
    assert_eq!(report.cycles.work.bounded[8], start + drawn - 1);
    assert_eq!(ran, start + drawn + WORK_ROUND);
    assert_eq!(
        unfired_at(&report, 9).1,
        format!("Latency(3) fired {drawn}: episode 9")
    );

    let late = moved_window(&report, 9, 1);
    assert_eq!(failed_at(&late), unfired_at(&late, 9));

    let mut early = report.clone();
    early.cycles.work.bounded[8] += 2;
    assert!(cycles::worked(&early.cycles.work));
    assert_eq!(failed_at(&early), unfired_at(&report, 9));

    let composed = passing(&restart_outage_cycles(1));
    assert_eq!(composed.cycles.kinds[4], (Kind::RestartOutage, 10));
    let (ran, start) = composed.cycles.work.ran[4];
    let first = start + FIRST_ROUND + 4 * SPAN_ROUNDS;
    assert_eq!(ran, first + WORK_ROUND);
    let fired = FIRST_ROUND + 4 * SPAN_ROUNDS + WORK_ROUND + 2;
    assert_eq!(
        unfired_at(&composed, 8).1,
        format!("Outage fired {fired}: episode 8")
    );
    let mut waited = composed.clone();
    let work = &mut waited.cycles.work;
    (work.bounded[4], work.ran[4].0) = (ran + 1, ran + 1);
    assert!(cycles::worked(work));
    assert_eq!(failed_at(&waited), unfired_at(&composed, 8));
}

/// A drawn window heals before the boundary of the next span: the fleet samples a boundary only at rest, with
/// every fired episode healed. Root 1's latency of reconciler 1's store of round 10 heals 40 rounds after it fired.
/// With the next span's boundary logged at the heal's round the report passes, and with it logged a round before
/// the heal, which the work witness still passes, it fails the unfired rule. So does root 53 of
/// [`restart_outage_cycles`] with the boundary after zone 1's control-plane outage of round 10 logged a round
/// before that outage's heal.
#[test]
fn a_drawn_window_heals_before_the_boundary_of_the_next_span() {
    use super::cycles::{self, Kind};
    let report = run_shared(&Config::large(1)).expect("a run inside the limits");
    assert_eq!(report.cycles.kinds[9], (Kind::ReconcilerLatency, 1));
    let mut windows = report.degraded.windows.iter();
    let window = windows.find(|window| window.episode == 10);
    let healed = window.and_then(|window| window.healed());
    let healed = healed.expect("a healed window");
    let (_, start) = report.cycles.work.ran[9];
    let mut rested = report.clone();
    rested.cycles.work.bounded[10] = start + healed;
    assert!(cycles::worked(&rested.cycles.work));
    assert_eq!(judged(&rested), None);
    rested.cycles.work.bounded[10] = start + healed - 1;
    assert!(cycles::worked(&rested.cycles.work));
    assert_eq!(failed_at(&rested), unfired_at(&report, 10));

    let composed = passing(&restart_outage_cycles(53));
    assert_eq!(composed.cycles.kinds[9], (Kind::PlaneOutage, 1));
    let mut planes = composed.degraded.planes.iter();
    let plane = planes.find(|plane| plane.zone == 1);
    let healed = plane.and_then(|plane| plane.healed);
    let healed = healed.expect("a healed outage");
    let (_, start) = composed.cycles.work.ran[9];
    let mut rested = composed.clone();
    rested.cycles.work.bounded[10] = start + healed - 1;
    assert!(cycles::worked(&rested.cycles.work));
    assert_eq!(failed_at(&rested), unfired_plane(&composed, 1));
}

/// Control of the enrollment allowances of the control-plane listing bound. With zone 1's outage holding its
/// volume's attachment listings at one a tick, one more listing of that volume fails the bound. An added enrollment
/// row of a host and that volume with that listing fails [`oracles::UNCHECKED_ENROLLMENT`], since the zone double
/// logged no enrollment check of the volume by the host in the outage; so does the row with the double's logged
/// check of another host or another volume, or two rows on one logged check. The row with the double's logged
/// check of its host and volume passes. The failing row names the allowances counted for its host and volume over
/// the checks the double logged of them: one over none for the lone row, and two over one for the doubled row.
#[test]
fn an_enrollment_allowance_with_no_logged_enrollment_check_fails_the_listing_bound() {
    use crate::failover::records::VolumeId;
    let legal = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert_eq!(judged(&legal), None);
    let ticks = legal.degraded.planes[0].ticks as usize;
    let (volume, other) = (
        legal.shards[0].placement.volume,
        legal.shards[1].placement.volume,
    );
    let (host, another) = (Host::new(1).expect("a host"), Host::new(2).expect("a host"));
    let mut full = legal.clone();
    let plane = &mut full.degraded.planes[0];
    let listed = (plane.during.iter()).filter(|event| **event == Event::Attachments(volume));
    let missing = ticks - listed.count();
    plane
        .during
        .extend((0..missing).map(|_| Event::Attachments(volume)));
    assert_eq!(judged(&full), None);
    let mut one_more = full.clone();
    one_more.degraded.planes[0]
        .during
        .push(Event::Attachments(volume));
    assert_eq!(judged(&one_more), Some(oracles::PLANE_BOUND));
    let altered = |rows: &[(Host, VolumeId)], checks: &[(Host, VolumeId)]| {
        let mut altered = one_more.clone();
        let plane = &mut altered.degraded.planes[0];
        plane.enrolls.extend_from_slice(rows);
        plane.checks.extend_from_slice(checks);
        altered
    };
    let allowed = |rows: &[(Host, VolumeId)], checks: &[(Host, VolumeId)]| {
        let altered = altered(rows, checks);
        (judged(&altered), altered.credit().rule())
    };
    let rule = "a control-plane outage's listing bound allowed more enrollment checks of a host and a volume than the attachment listings the zone double logged of that volume under that host's enrollment check during the outage";
    assert_eq!(rule, oracles::UNCHECKED_ENROLLMENT);
    let unchecked = Some(rule);
    assert_eq!(allowed(&[(host, volume)], &[]), (unchecked, unchecked));
    assert_eq!(
        allowed(&[(host, volume)], &[(another, volume)]).0,
        unchecked
    );
    assert_eq!(allowed(&[(host, volume)], &[(host, other)]).0, unchecked);
    let twice = [(host, volume), (host, volume)];
    assert_eq!(allowed(&twice, &[(host, volume)]).0, unchecked);
    assert_eq!(allowed(&[(host, volume)], &[(host, volume)]), (None, None));
    let over = |rows: &[(Host, VolumeId)], checks: &[(Host, VolumeId)], counts: &str| {
        let (found, place) = failed_at(&altered(rows, checks));
        assert_eq!(found, rule);
        assert!(place.ends_with(counts), "{place}");
    };
    over(&[(host, volume)], &[], ": 1 over 0");
    over(&twice, &[(host, volume)], ": 2 over 1");
}

/// A control-plane window's enrollment checks are those the zone double logged between the window's firing and its
/// close. The fleet counts a host's check, and the window takes the double's listing of it, only while the zone's
/// plane is down: a check before the firing and one after the heal enter neither record, and a listing through
/// the double's own source trait enters the window's requests alone. A window that has not healed takes its
/// requests and its logged checks to the end of the run.
#[test]
fn a_control_plane_window_holds_the_enrollment_checks_the_zone_double_logged_inside_it() {
    use crate::failover::attachments::ControlPlane;
    let config = Config::plane_outage(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let zone = Zone(1);
    let volume = fleet.cells[fleet.zone_cells(zone)[0]].placement.volume;
    let host = |number| Host::new(number).expect("a host");
    let check = |fleet: &mut Fleet<'_>, host: Host| {
        let double = fleet.double(zone).expect("zone 1's double");
        let _ = double.enrollment_check(host).attachments(&volume);
        fleet.plane_enroll(zone, host, volume);
    };
    check(&mut fleet, host(1));
    fleet.plane(zone.0, true);
    check(&mut fleet, host(2));
    let double = fleet.double(zone).expect("zone 1's double");
    assert!(ControlPlane::attachments(double, &volume).is_err());
    let inside = [(host(2), volume)];
    let listed = [Event::Attachments(volume); 2];
    let held = |fleet: &Fleet<'_>| {
        let planes = fleet.planes();
        let [plane] = planes.as_slice() else {
            panic!("one control-plane window, not {planes:?}")
        };
        assert_eq!(plane.enrolls, inside);
        assert_eq!(plane.checks, inside);
        assert_eq!(plane.during, listed);
        plane.healed
    };
    assert_eq!(held(&fleet), None);
    fleet.plane(zone.0, false);
    check(&mut fleet, host(3));
    assert!(held(&fleet).is_some());
}

/// The fleet's own enrollment check inside a control-plane outage enters the window's two records. The first cell
/// of zone 1 holds its standby attached and running with the volume record's pair of it removed, so the host's
/// unnamed wait is due, and zone 1's plane is down. `Fleet::unnamed_waits` then lists the volume's attachments
/// through the standby's enrollment-check handle of the zone double and counts the check for the window: the
/// window holds that host and volume once as a counted check and once as a check the double logged, and the
/// refused listing as its one request. The listing failed, so no view period ran and the host stays unenrolled.
#[test]
fn an_unnamed_wait_inside_a_control_plane_outage_counts_the_check_its_host_s_handle_logged() {
    let config = Config::plane_outage(1);
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    let zone = Zone(1);
    let at = fleet.zone_cells(zone)[0];
    let standby = fleet.record_now(at).standby.expect("a standby");
    let mut record = fleet.volume_now(at);
    record.pairs.retain(|recorded| recorded.host != standby);
    super::host_tests::commit(&fleet, Key::Volume(record.volume), record.encode());
    assert_eq!(fleet.volume_now(at).enrolled(standby), None);
    fleet.plane(zone.0, true);
    fleet.unnamed_waits();
    let planes = fleet.planes();
    let [plane] = planes.as_slice() else {
        panic!("one control-plane window, not {planes:?}")
    };
    let checked = [(standby, record.volume)];
    assert_eq!(plane.enrolls, checked);
    assert_eq!(plane.checks, checked);
    assert_eq!(plane.during, [Event::Attachments(record.volume)]);
    assert_eq!(fleet.volume_now(at).enrolled(standby), None);
}

/// `report` with the store window of episode `episode` `by` rounds later: its firing and its heal, the driver's logged
/// firing of that episode and the hosts' round of that episode.
fn moved_window(report: &Report, episode: usize, by: u64) -> Report {
    let mut moved = report.clone();
    let mut windows = moved.degraded.windows.iter_mut();
    let window = windows.find(|window| window.episode == episode);
    let window = window.expect("the episode's window");
    window.fired += by;
    if let Close::Healed { round, .. } = &mut window.close {
        *round += by;
    }
    let mut firings = moved.degraded.firings.iter_mut();
    let firing = firings.find(|firing| firing.episode == episode);
    firing.expect("the episode's logged firing").round += by;
    let fired = moved.hosts.fired.get_mut(episode).and_then(Option::as_mut);
    *fired.expect("the hosts' round of the episode") += by;
    moved
}

/// Rewrites each store window's snapshots of the owner processes' actors it reaches to the requests of their
/// incarnations that began before them: before the firing, before the heal and before the end of the first recovery
/// window. A cell's request bounds read a window's spans against the incarnations inside them, so after an
/// alteration that moved a window or changed an incarnation's requests the alteration alone decides them. A
/// window fires inside a round, so the firing's snapshot is of the rounds before it only where the reached actors
/// sent nothing in that round ahead of the firing.
pub(super) fn respan(report: &mut Report) {
    use crate::storage::store::sim::Counts;
    let owners = super::restarting::OWNER_ACTORS;
    let incarnations = &report.degraded.restarts.incarnations;
    for window in &mut report.degraded.windows {
        let (reach, recovery) = (window.reach.clone(), window.recovery());
        let reached = |actor: u32| actor >= owners && reach.holds(actor);
        let snapshot = |counts: &mut Counts, round: u64| {
            counts.retain(|(actor, _), _| !reached(*actor));
            let earlier = incarnations.iter();
            for of in earlier.filter(|of| reached(of.actor) && of.round < round) {
                for (key, sent) in &of.sent {
                    let sum = counts.entry((of.actor, *key)).or_default();
                    sum.reads += sent.reads;
                    sum.writes += sent.writes;
                    sum.stopped += sent.stopped;
                }
            }
        };
        snapshot(&mut window.at_fire, window.fired);
        if let Close::Healed {
            round,
            counts,
            after,
        } = &mut window.close
        {
            snapshot(counts, *round);
            if let Some(after) = after {
                snapshot(after, *round + recovery);
            }
        }
    }
}

/// Moves incarnation `at` of `report` to `round`, and with a takeover the returned takeover the hosts logged for it
/// in its round, which the firing judgment binds to the incarnation (`oracles::counted_at`).
pub(super) fn rerun_at(report: &mut Report, at: usize, round: u64) {
    let run = &mut report.degraded.restarts.incarnations[at];
    let of = (run.round, run.shard, run.host);
    run.round = round;
    if run.takeover {
        let returned = (report.hosts.takeovers.iter_mut()).filter(|attempt| {
            attempt.refused.is_none() && (attempt.round, attempt.shard, attempt.host) == of
        });
        returned.for_each(|attempt| attempt.round = round);
    }
}

/// Whether every judgment of the hosts and of the dependency faults passes `report`.
fn passes(report: &Report) -> bool {
    judged(report).is_none() && hosts::expected(report) == Verdict::Pass
}

/// A store window whose episode's trigger is a `When` predicate fires in the round at whose start the records that
/// predicate reads first make it hold. A restart cell's and a serving-fault scenario's windows hold on every cell's
/// boot acknowledgement, which holds from the hosts' first round, and a store-fault scenario's window also on every
/// zone's booted loop (`DegradedLog::booted`). The restart-latency cell's and the two store-fault scenarios' windows
/// moved one round later with their logged firing and the hosts' round of their episode fail the unfired rule:
/// the restart-latency window since its predicate first held a round earlier, and the store-fault windows already
/// at the firing log's round order, since their scripts' crash fired in the window's round and its row stays
/// (`oracles::firings_logged`). So does each report whose duties' log counts one boot
/// acknowledgement fewer or one more than its shards, whose first shard's acknowledged INVALIDATEs lack the
/// workload's object, or whose hosts' boot list lacks a shard; and the store-fault report with its zone's booted row
/// removed, moved to the round of a later tick, or moved to a round with no tick of that zone, or with the zone
/// taken out of the loops' booted zones (`ReconLog::booted`), or with the row's tick logged as not actuated, under
/// a host's actor or
/// under the actor after the shape's one reconciler, which is a tick of the zone's loops on a shape of two a zone.
/// The row moved to the round with no tick fails it too where the window, the script's crash and both logged firings
/// move a round later with it: the row's round plus one is then the firing's round, and the row's round lacks its
/// tick.
#[test]
fn a_when_window_fires_in_the_round_its_predicates_rows_first_make_it_hold() {
    // A serving-fault window's rounds are bound to the serving phase's counts, which a moved window leaves.
    let reports = [
        (Config::restart(1, super::restarting::Cell::Latency), true),
        (Config::serving_outage(1), false),
        (Config::store_outage(1), true),
        (Config::store_latency(1), true),
    ];
    for (config, movable) in reports {
        let report = run_shared(&config).expect("a run inside the limits");
        let id = report.config.scenario;
        assert!(passes(&report), "{id:?}");
        let episode = report.degraded.windows[0].episode;
        if movable {
            let moved = moved_window(&report, episode, 1);
            assert_eq!(judged(&moved), Some(oracles::UNFIRED), "{id:?}");
        }
        let unfired = Some(oracles::UNFIRED);
        let altered = |alter: fn(&mut Report)| {
            let mut altered = report.clone();
            alter(&mut altered);
            judged(&altered)
        };
        assert_eq!(
            altered(|report| report.duties.acknowledged -= 1),
            unfired,
            "{id:?}"
        );
        assert_eq!(
            altered(|report| report.duties.acknowledged += 1),
            unfired,
            "{id:?}"
        );
        let unacknowledged = altered(|report| {
            report.shards[0].invalidated.remove(&BOOT_INVALIDATE);
        });
        assert_eq!(unacknowledged, unfired, "{id:?}");
        assert_eq!(
            altered(|report| report.hosts.boot.truncate(report.hosts.boot.len() - 1)),
            unfired,
            "{id:?}"
        );
    }

    let store = run_shared(&Config::store_outage(1)).expect("a run inside the limits");
    let [(zone, round)] = store.degraded.booted[..] else {
        panic!("one booted zone, not {:?}", store.degraded.booted);
    };
    let ticks = (store.degraded.ticks.iter()).filter(|tick| tick.zone == zone);
    let later = ticks.map(|tick| tick.round).find(|&at| at > round);
    let later = later.expect("a later tick of the zone");
    let unticked = (round + 1..later)
        .next()
        .expect("a round with no tick of the zone");
    let booted = |rows: Vec<(u16, u64)>| {
        let mut altered = store.clone();
        altered.degraded.booted = rows;
        judged(&altered)
    };
    assert_eq!(booted(vec![(zone, round)]), None);
    for rows in [Vec::new(), vec![(zone, later)], vec![(zone, unticked)]] {
        assert_eq!(booted(rows.clone()), Some(oracles::UNFIRED), "{rows:?}");
    }
    let first = tick_at(&store, |tick| (tick.zone, tick.round) == (zone, round));
    // The window moved a round later with the crash that fired in its round, so that the firing log keeps its
    // round order, and the booted row moved to the round with no tick: the row's round plus one is the firing's
    // round, and the report fails only for the tick the row's round lacks.
    let window = &store.degraded.windows[0];
    let (episode, fired) = (window.episode, window.fired);
    let mut moved = moved_window(&store, episode, 1);
    let mut crashes = 0;
    for firing in &mut moved.degraded.firings {
        if firing.episode != episode && firing.round == fired {
            firing.round += 1;
            moved.hosts.fired[firing.episode] = Some(firing.round);
            crashes += 1;
        }
    }
    assert_eq!(crashes, 1);
    moved.degraded.booted = vec![(zone, unticked)];
    assert_eq!(judged(&moved), Some(oracles::UNFIRED));
    // A copy of the zone's first tick in the row's round stands one round from the first tick of the moved fault:
    // the fault bound, read ahead of the unfired rule, fails the two as ticks of one period.
    repeat(&mut moved, first).round = unticked;
    assert_eq!(judged(&moved), Some(oracles::FAULT_BOUND));
    let mut unbooted = store.clone();
    assert!(unbooted.recon.booted.remove(&zone));
    assert_eq!(judged(&unbooted), Some(oracles::UNFIRED));
    let shape = store.config.shape;
    assert_eq!((shape.zones, shape.reconcilers), (1, 1));
    // The row's tick holds no step and no refused `End`, so the unplanned rule passes it logged as not actuated.
    let unstepped = &store.degraded.ticks[first];
    assert!(unstepped.steps.is_empty() && unstepped.refused.is_empty());
    let mut idle = store.clone();
    idle.degraded.ticks[first].actuated = false;
    assert_eq!(judged(&idle), Some(oracles::UNFIRED));
    let under = |actor: u32, reconcilers: u8| {
        let mut foreign = store.clone();
        foreign.degraded.ticks[first].actor = actor;
        foreign.config.shape.reconcilers = reconcilers;
        judged(&foreign)
    };
    assert_eq!(under(reconciler() + 1, 1), Some(oracles::UNFIRED));
    assert_eq!(under(0, 1), Some(oracles::UNFIRED));
    assert_eq!(under(reconciler() + 1, 2), None);
}

/// A store window whose episode's trigger counts takeovers fires at the episodes that first read the count at its
/// occurrence: the takeovers that returned a tenure and that the hosts logged before the firing number the
/// logged count, those of the rounds before the firing round number fewer than the occurrence, and each was
/// addressed a nomination witness and is the run of a takeover that began in its round and acquired a tenure
/// (`RestartLog::incarnations`), whether its bring-up then opened a session or none: the fleet logs the returned
/// takeover as the takeover returns its tenure, ahead of that bring-up. The returning successive
/// cell's window, moved one round later with its logged
/// firing, the hosts' round of its episode and the requests of its spans ([`respan`]), fails the unfired rule, and
/// so does that report with its second
/// returned takeover's round moved with them. In the takeover-latency cell the second and a third takeover returned
/// in the round the window fired, the third after the firing: the firing logged at the report's final count of
/// three fails the unfired rule, and fails it too with the crash episode's firing logged twice ahead of it; the
/// third takeover logged before the firing or the second after it each fail it,
/// and so does a returned takeover whose shard's witnesses reached its host after its round, one logged twice in
/// place of another, and one whose incarnation began in another round, ran as a restart or ended with no tenure;
/// one whose incarnation ended unopened or with its tenure dropped stays bound.
/// Each run of a takeover that acquired a tenure has a returned takeover of its round, shard and host in turn: with
/// the third takeover logged before the firing, so that two rows still read the logged count, the report with the
/// first returned takeover removed or logged as refused fails the unfired rule, with that takeover's run ended
/// served, unopened or with its tenure dropped, and so does the report that holds a second run of the first
/// takeover a round later or on the next host, or at the first's own round, shard and host, where one returned
/// row would answer for two runs. The returning cell's report passes with a restart that ended with a
/// tenure and with takeovers that ended refused, none of which has a returned row.
#[test]
fn an_after_window_fires_at_the_episodes_that_first_read_its_count() {
    use super::faults::{Pattern, Read};
    use super::restarting::Ending;
    let returning = Config::successive(1, super::successive::Cell::Returning);
    let returning = run_shared(&returning).expect("a run inside the limits");
    assert!(passes(&returning));
    // The passing report holds runs that take no returned row: a restart that ended with a tenure and a takeover that
    // acquired none.
    let rowless = |takeover: bool, tenure: bool| {
        let mut runs = returning.degraded.restarts.incarnations.iter();
        runs.any(|run| {
            let of = (run.round, run.shard, run.host);
            let mut rows = returning.hosts.takeovers.iter();
            let returned =
                rows.any(|row| row.refused.is_none() && (row.round, row.shard, row.host) == of);
            let ended = matches!(
                run.ending,
                Ending::Tenure { .. } | Ending::Unopened | Ending::Discarded
            );
            (run.takeover, ended, returned) == (takeover, tenure, false)
        })
    };
    assert!(rowless(false, true) && rowless(true, false));
    let episode = returning.degraded.windows[0].episode;
    // The moved window's spans hold the incarnations of its new rounds, so the cell's request bound passes it.
    let mut same = returning.clone();
    respan(&mut same);
    assert_eq!(same, returning);
    let mut moved = moved_window(&returning, episode, 1);
    respan(&mut moved);
    assert_eq!(judged(&moved), Some(oracles::UNFIRED));
    let returned = (returning.hosts.takeovers.iter()).filter(|attempt| attempt.refused.is_none());
    assert_eq!(returned.count(), 2);
    let mut carried = moved.clone();
    let mut returned = (carried.hosts.takeovers.iter_mut()).filter(|of| of.refused.is_none());
    returned.nth(1).expect("a second returned takeover").round += 1;
    assert_eq!(judged(&carried), Some(oracles::UNFIRED));

    let cell = super::restarting::Takeover::Latency;
    let latency = run_shared(&Config::takeover(1, cell)).expect("a run inside the limits");
    assert!(passes(&latency));
    let episode = latency.degraded.windows[0].episode;
    let mut firings = latency.degraded.firings.iter().enumerate();
    let firing = firings.find(|(_, firing)| firing.episode == episode);
    let (index, firing) = firing.expect("the window's logged firing");
    assert_eq!(firing.read, Read::Count(Pattern::TakeOver, 2));
    let returned: Vec<usize> = (latency.hosts.takeovers.iter().enumerate())
        .filter(|(_, attempt)| attempt.refused.is_none())
        .map(|(at, _)| at)
        .collect();
    let [_, second, third, ..] = returned[..] else {
        panic!("three returned takeovers, not {returned:?}");
    };
    let takeovers = &latency.hosts.takeovers;
    assert_eq!(takeovers[third].round, firing.round);
    assert!(takeovers[second].firings <= index && takeovers[third].firings > index);
    let altered = |at: usize, alter: &dyn Fn(&mut super::hosts::Attempt)| {
        let mut altered = latency.clone();
        alter(&mut altered.hosts.takeovers[at]);
        judged(&altered)
    };
    let unfired = Some(oracles::UNFIRED);
    let mut final_count = latency.clone();
    final_count.degraded.firings[index].read = Read::Count(Pattern::TakeOver, 3);
    assert_eq!(judged(&final_count), unfired);
    // The crash episode's firing logged twice ahead of the window's puts the third takeover before the window's row.
    let mut relogged = final_count.clone();
    let crash = relogged.degraded.firings[index - 1];
    relogged.degraded.firings.insert(index, crash);
    assert_eq!(judged(&relogged), unfired);
    assert_eq!(altered(third, &|attempt| attempt.firings = index), unfired);
    assert_eq!(
        altered(second, &|attempt| attempt.firings = index + 1),
        unfired
    );
    // The witnesses addressed for the first returned takeover moved past its round: the takeover keeps its round
    // and its incarnation.
    let taken = &latency.hosts.takeovers[returned[0]];
    let mut unwitnessed = latency.clone();
    let witnesses = unwitnessed.hosts.addressed_witnesses.iter_mut();
    let mut moved = 0;
    for (round, host, shard, _) in witnesses {
        if (*host, *shard) == (taken.host, taken.shard) {
            *round = taken.round + 1;
            moved += 1;
        }
    }
    assert!(moved > 0, "a witness addressed for the takeover");
    assert_eq!(judged(&unwitnessed), unfired);
    let run = |alter: &dyn Fn(&mut super::restarting::Incarnation)| {
        let mut altered = latency.clone();
        let of = &latency.hosts.takeovers[second];
        let mut runs = altered.degraded.restarts.incarnations.iter_mut();
        let run = runs.find(|run| run.takeover && (run.shard, run.host) == (of.shard, of.host));
        alter(run.expect("the takeover's incarnation"));
        judged(&altered)
    };
    // The first returned takeover's row replaced by a copy of the second's: one takeover backs both rows.
    let mut doubled = latency.clone();
    doubled.hosts.takeovers[returned[0]] = latency.hosts.takeovers[second].clone();
    assert_eq!(judged(&doubled), unfired);
    assert_eq!(run(&|run| run.round += 1), unfired);
    assert_eq!(run(&|run| run.takeover = false), unfired);
    let refused = Ending::Refused {
        check: None,
        store: None,
        held: None,
    };
    assert_eq!(run(&|run| run.ending = refused.clone()), unfired);
    // The fleet logs a takeover's returned row as the takeover returns its tenure, ahead of the bring-up that ends
    // its run with a session or with none: the row stays bound to a run that ended unopened, and to one logged
    // with its tenure dropped, the third ending that holds a tenure.
    for acquired in [Ending::Unopened, Ending::Discarded] {
        let ended = run(&|run| run.ending = acquired.clone());
        assert_eq!(ended, None, "{acquired:?}");
    }
    // With the third takeover logged before the firing, the two returned rows left once the first is removed, or
    // logged as refused, give the logged count of two with no row of an earlier round: each report fails only by the
    // first takeover's run, which acquired a tenure and has no returned row.
    let mut dropped = latency.clone();
    dropped.hosts.takeovers[third].firings = index;
    let mut stopped = dropped.clone();
    dropped.hosts.takeovers.remove(returned[0]);
    assert_eq!(judged(&dropped), unfired);
    stopped.hosts.takeovers[returned[0]].refused = Some("Stopped".to_owned());
    assert_eq!(judged(&stopped), unfired);
    // The run takes its row however its bring-up ended: the report without the row fails too where the first
    // takeover's run ended unopened, or with its tenure dropped.
    for acquired in [Ending::Unopened, Ending::Discarded] {
        let mut bare = dropped.clone();
        let of = (taken.round, taken.shard, taken.host);
        let mut runs = bare.degraded.restarts.incarnations.iter_mut();
        let first = runs.find(|run| run.takeover && (run.round, run.shard, run.host) == of);
        first.expect("the first takeover's run").ending = acquired.clone();
        assert_eq!(judged(&bare), unfired, "{acquired:?}");
    }
    // A second run of the first takeover, with no request and no command, a round later or on the next host under
    // that host's owner actor: a takeover that acquired a tenure, whose round or whose host no returned row of its
    // shard names. The same run at the first's own round, shard and host fails too: the first's returned row is
    // then the row of two runs, and a row is bound to one.
    let again = |alter: &dyn Fn(&mut super::restarting::Incarnation)| {
        let mut altered = latency.clone();
        let of = (taken.round, taken.shard, taken.host);
        let mut runs = latency.degraded.restarts.incarnations.iter();
        let run = runs.find(|run| run.takeover && (run.round, run.shard, run.host) == of);
        let mut copy = run.expect("the first takeover's run").clone();
        (copy.sent, copy.commands) = (Vec::new(), Vec::new());
        alter(&mut copy);
        altered.degraded.restarts.incarnations.push(copy);
        judged(&altered)
    };
    assert_eq!(again(&|_| ()), unfired);
    assert_eq!(again(&|run| run.round += 1), unfired);
    let next_host = |run: &mut super::restarting::Incarnation| {
        run.host += 1;
        run.actor += 1;
    };
    assert_eq!(again(&next_host), unfired);
}

/// A window held on a reconciler's plan fires in the round after the first logged tick whose plan holds the step
/// the predicate reads: the control-plane outage on the first reservation of a lost standby's replacement
/// (`degraded::replacement_reserved`), in the tick whose requests first wrote its zone's census, and the
/// stuck-enrollment outage on the first recorded attach of the stuck cell's shard (`degraded::attach_recorded`),
/// in the tick whose requests first wrote that cell's volume record. Each window moved one round later with its
/// logged firing and the hosts' round of its episode fails the unfired rule, and so does each report whose first
/// such step is dropped from its tick. Each report also fails it with the step moved to the loop's next tick and
/// the window moved after that tick, and with the write taken from the requests of the tick that planned the
/// step; the plane outage moved past its next tick fails already at the firing log's round order, since its row
/// then follows the row of the crash the outage triggers (`oracles::firings_logged`), and the stuck-enrollment
/// report reaches the step's binding. The stuck-enrollment report fails it too with the window moved after the shard's second recorded attach,
/// once with the first one dropped from its plan and once with every earlier write of the record taken from the
/// ticks' requests.
#[test]
fn a_window_held_on_a_plan_step_fires_in_the_round_after_its_first_tick() {
    use super::degraded::Kind;
    let unfired = Some(oracles::UNFIRED);
    let dropped = |report: &Report, kind: Kind, shard: Option<u32>| {
        let mut altered = report.clone();
        let mut ticks = altered.degraded.ticks.iter_mut();
        let of = |&(of, at): &(Kind, u32)| of == kind && shard.is_none_or(|shard| shard == at);
        let tick = ticks.find(|tick| tick.steps.iter().any(of));
        let tick = tick.expect("a tick with the step");
        tick.steps.retain(|step| !of(step));
        judged(&altered)
    };

    let plane = run_shared(&Config::plane_outage(1)).expect("a run inside the limits");
    assert!(passes(&plane));
    let (fired, healed, zone) = {
        let row = &plane.degraded.planes[0];
        (row.fired, row.healed.expect("a healed outage"), row.zone)
    };
    let episode = (plane.degraded.firings.iter()).find(|firing| firing.round == fired);
    let episode = episode.expect("the outage's logged firing").episode;
    // The outage `by` rounds later, with its loop's ticks from round `from` on, its firing and the hosts' round.
    let later = |by: u64, from: u64| {
        let mut moved = plane.clone();
        let row = &mut moved.degraded.planes[0];
        (row.fired, row.healed) = (fired + by, Some(healed + by));
        for tick in &mut moved.degraded.ticks {
            if tick.zone == zone && (from..healed + RECOVERY_ROUNDS).contains(&tick.round) {
                tick.round += by;
            }
        }
        let mut firings = moved.degraded.firings.iter_mut();
        let firing = firings.find(|firing| firing.episode == episode);
        firing.expect("the outage's logged firing").round += by;
        let hosts_fired = moved.hosts.fired.get_mut(episode).and_then(Option::as_mut);
        *hosts_fired.expect("the hosts' round of the outage") += by;
        moved
    };
    assert_eq!(judged(&later(1, fired)), unfired);
    assert_eq!(dropped(&plane, Kind::Reserve, None), unfired);
    let reserves = |step: &(Kind, u32)| step.0 == Kind::Reserve;
    let reserved = (plane.degraded.ticks.iter()).position(|tick| tick.steps.iter().any(reserves));
    let reserved = reserved.expect("the tick that reserved the replacement");
    let round = plane.degraded.ticks[reserved].round;
    let mut ticks = plane.degraded.ticks.iter().enumerate();
    let (next, by) = ticks
        .find(|(_, tick)| tick.zone == zone && tick.round > round)
        .map(|(at, tick)| (at, tick.round - round))
        .expect("a later tick of the zone");
    let mut carried = later(by, round + by + 1);
    let ticks = &mut carried.degraded.ticks;
    let steps: Vec<(Kind, u32)> = ticks[reserved]
        .steps
        .extract_if(.., |of| reserves(of))
        .collect();
    ticks[next].steps.extend(steps);
    assert_eq!(judged(&carried), unfired);
    let census = Key::Standbys(Zone(zone));
    let mut unsent = plane.clone();
    let mut sent = unsent.degraded.ticks[reserved].sent.iter_mut();
    let row = sent.find(|(key, _)| *key == census);
    row.expect("the tick's requests on the census").1.writes = 0;
    assert_eq!(judged(&unsent), unfired);

    let stuck = run_shared(&Config::enroll_outage(1)).expect("a run inside the limits");
    assert!(passes(&stuck));
    let episode = stuck.degraded.windows[0].episode;
    assert_eq!(judged(&moved_window(&stuck, episode, 1)), unfired);
    let shard = stuck.shards[super::degraded::STUCK_CELL]
        .placement
        .shard
        .get();
    assert_eq!(dropped(&stuck, Kind::RecordAttach, Some(shard)), unfired);
    let step = (Kind::RecordAttach, shard);
    let recorded = (stuck.degraded.ticks.iter()).position(|tick| tick.steps.contains(&step));
    let recorded = recorded.expect("the tick that recorded the attach");
    let (zone, round) = {
        let tick = &stuck.degraded.ticks[recorded];
        (tick.zone, tick.round)
    };
    let mut later = stuck.degraded.ticks.iter().enumerate();
    let (next, by) = later
        .find(|(_, tick)| tick.zone == zone && tick.round > round)
        .map(|(at, tick)| (at, tick.round - round))
        .expect("a later tick of the zone");
    let mut carried = moved_window(&stuck, episode, by);
    carried.degraded.ticks[recorded]
        .steps
        .retain(|of| *of != step);
    carried.degraded.ticks[next].steps.push(step);
    assert_eq!(judged(&carried), unfired);
    let volume = Key::Volume(stuck.shards[super::degraded::STUCK_CELL].placement.volume);
    let unwritten = |report: &mut Report, at: usize| {
        let mut sent = report.degraded.ticks[at].sent.iter_mut();
        if let Some((_, sent)) = sent.find(|(key, _)| *key == volume) {
            sent.writes = 0;
        }
    };
    let mut unsent = stuck.clone();
    unwritten(&mut unsent, recorded);
    assert_eq!(judged(&unsent), unfired);
    // The shard's second recorded attach, whose tick wrote the record too.
    let mut again = stuck.degraded.ticks.iter().enumerate().skip(recorded + 1);
    let (second, by) = again
        .find(|(_, tick)| tick.steps.contains(&step))
        .map(|(at, tick)| (at, tick.round - round))
        .expect("a second recorded attach of the shard");
    let mut unplanned = moved_window(&stuck, episode, by);
    unplanned.degraded.ticks[recorded]
        .steps
        .retain(|of| *of != step);
    assert_eq!(judged(&unplanned), unfired);
    let mut unsent = moved_window(&stuck, episode, by);
    (0..second).for_each(|at| unwritten(&mut unsent, at));
    assert_eq!(judged(&unsent), unfired);
}

/// The unserved shards of `report` when its run ended, each with the blocker it carried.
fn unserved(report: &Report) -> Vec<(u32, Option<Blocker>)> {
    let ended = report.evidence.settled.iter();
    let unserved = ended.filter(|settled| !settled.served);
    unserved
        .map(|settled| (settled.shard.get(), settled.blocker))
        .collect()
}

/// The recovery judgment and F5 over `report` after `edit` altered a copy of it.
fn excused(report: &Report, edit: impl FnOnce(&mut Report)) -> (Option<Verdict>, Verdict) {
    let mut report = report.clone();
    edit(&mut report);
    (oracles::degraded(&report), report.judged().settles)
}

#[test]
fn a_loop_that_names_volume_impaired_past_the_heal_withholds_the_fence_s_mark_so_the_owner_returns_to_serve_and_an_unserved_copy_is_unexcused()
 {
    use super::cycles::{FIRST_ROUND, Kind, SPAN_ROUNDS};
    use super::degraded::Kind as Planned;
    let unexcused = "a shard ended unserved under a volume blocker whose fault was not in force at the run's end";
    assert_eq!(unexcused, oracles::UNEXCUSED);
    const CELL: u32 = 13;
    const SHARD: u32 = CELL + 1;
    let withheld = "round 7 of the drawn cycles on root 4 impairs s14's volume, round 10 loses s14's owner and round \
                    15's loss of zone 2 loses it again; under BlockerKept at s14 the loop's rows name VolumeImpaired \
                    for s14 past the heal and its plans hold no step of s14, the fence's End, Detach and mark of the \
                    lost owner among them, so the standby's takeover periods end Stopped with no device command while \
                    they wait on the mark, past the round the unplanted run's takeover commits behind its mark; at \
                    each loss the owner's host returns, its restart bumps the record and serves s14, and s14 ends \
                    served under the kept blocker";
    let report = planted(volume_cycles(4), Plant::BlockerKept, CELL);
    let fenced = run_shared(&volume_cycles(4)).expect("a run inside the limits");
    assert_eq!(
        report.cycles.kinds[6],
        (Kind::VolumeImpair, u64::from(CELL))
    );
    let fired = FIRST_ROUND + 6 * SPAN_ROUNDS;
    let [(shard, from, Some(healed)), second] = report.volumes.impaired[..] else {
        panic!("two spans, the first healed: {:?}", report.volumes.impaired);
    };
    assert_eq!((shard, from), (SHARD, fired));
    assert_eq!(report.cycles.kinds[13], (Kind::VolumeImpair, 11));
    let later = FIRST_ROUND + 13 * SPAN_ROUNDS;
    assert_eq!(second, (12, later, Some(later + hosts::IMPAIRED_ROUNDS)));
    let after = fired + hosts::IMPAIRED_ROUNDS..report.degraded.end;
    assert!(after.contains(&healed), "healed at {healed}");
    let mut rows = (report.recon.runs.iter()).filter(|(of, ..)| *of == SHARD);
    let last = rows.next_back().expect("a run of the shard's rows");
    assert_eq!(*last, (SHARD, Blocker::VolumeImpaired, fired, None));
    let entered = super::volume_tests::entered(&report, SHARD);
    assert_eq!(entered.last(), Some(&Blocker::VolumeImpaired));
    let history = |report: &Report| -> Vec<(u64, u32, Option<u64>)> {
        let (_, versions) = (report.evidence.histories.iter())
            .find(|(of, _)| of.get() == SHARD)
            .expect("s14's history");
        (versions.iter())
            .map(|v| (v.owner.get(), v.attempts, v.standby.map(|host| host.get())))
            .collect()
    };
    let versions = history(&report);
    let (owner, booted, Some(standby)) = versions[1] else {
        panic!("{withheld}: s14's boot bump names its standby: {versions:?}");
    };
    let fence = |report: &Report| -> Vec<(Planned, u64)> {
        (report.recon.outcomes.iter())
            .filter(|row| row.advanced())
            .filter_map(|row| {
                let (kind, shard) = row.planned();
                let fence = matches!(
                    kind,
                    Planned::End | Planned::Detach | Planned::ReleaseAttach
                );
                (fence && shard == SHARD).then_some((kind, row.round))
            })
            .collect()
    };
    let attempts = |report: &Report| -> Vec<(Option<String>, bool, u64)> {
        (report.hosts.takeovers.iter())
            .filter(|attempt| (attempt.shard, attempt.host) == (SHARD, standby))
            .map(|attempt| {
                (
                    attempt.refused.clone(),
                    attempt.commands.is_empty(),
                    attempt.round,
                )
            })
            .collect()
    };
    let unplanted = fence(&fenced);
    let [
        (Planned::End, ended),
        (Planned::Detach, detached),
        (Planned::ReleaseAttach, marked),
        ..,
    ] = unplanted[..]
    else {
        panic!("{withheld}: the unplanted loop's fence of s14: {unplanted:?}");
    };
    let acquired = attempts(&fenced);
    let taken = (acquired.iter())
        .find(|(refused, ..)| refused.is_none())
        .map(|&(.., round)| round)
        .expect("the unplanted run's takeover of s14");
    assert!(
        ended < detached && detached < marked && marked < taken,
        "{withheld}: End at {ended}, Detach at {detached}, mark at {marked}, takeover at {taken}"
    );
    assert_eq!(fence(&report), [], "{withheld}");
    let waited = attempts(&report);
    let stopped = Some("Stopped".to_owned());
    assert!(
        !waited.is_empty()
            && (waited.iter()).all(|(refused, idle, _)| *refused == stopped && *idle)
            && (waited.iter()).any(|&(.., round)| round >= taken),
        "{withheld}: {waited:?} against the unplanted takeover at {taken}"
    );
    assert!(
        (versions.iter()).all(|&(of, ..)| of == owner)
            && versions.last().map(|v| v.1) == Some(booted + 2),
        "{withheld}: {versions:?}"
    );
    let recoveries = &report.shards[CELL as usize].recoveries[..];
    let [_, returns @ ..] = recoveries else {
        panic!("{withheld}: s14's recoveries: {recoveries:?}");
    };
    assert!(
        returns.len() == 2
            && (returns.iter()).all(|served| {
                served.host.get() == owner
                    && served.after_crash
                    && served
                        .sweep
                        .is_some_and(|(of, swept)| of > 0 && of == swept)
            }),
        "{withheld}: {returns:?}"
    );
    assert_eq!(unserved(&report), [], "{withheld}");
    let settled = (report.evidence.settled.iter()).find(|settled| settled.shard.get() == SHARD);
    let settled = *settled.expect("s14's settle state");
    assert_eq!(
        (settled.served, settled.blocker),
        (true, Some(Blocker::VolumeImpaired)),
        "{withheld}"
    );
    assert_eq!(oracles::degraded(&report), None);
    for (name, verdict) in report.verdicts.named() {
        assert_eq!(*verdict, Verdict::Pass, "{name}");
    }
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(report.credit(), Verdict::Unrun(super::HOSTILE));
    assert_eq!(report.end_faults(), oracles::EndFaults::default());
    let mut unserved_copy = report.clone();
    let copied = (unserved_copy.evidence.settled.iter_mut()).find(|of| of.shard.get() == SHARD);
    copied.expect("s14's settle state").served = false;
    assert_eq!(
        unserved(&unserved_copy),
        [(SHARD, Some(Blocker::VolumeImpaired))]
    );
    let lapsed = Verdict::Fail(unexcused, format!("shard {SHARD} VolumeImpaired"));
    let judged = excused(&unserved_copy, |_| ());
    assert_eq!(judged, (Some(lapsed.clone()), lapsed.clone()));
    let unhealed = excused(&unserved_copy, |r| r.volumes.impaired[0].2 = None);
    assert_eq!(unhealed, (Some(lapsed.clone()), lapsed.clone()));
    let (_, early) = excused(&unserved_copy, |r| {
        r.volumes.impaired[0].2 = None;
        r.degraded.end = fired + hosts::IMPAIRED_ROUNDS - 1;
    });
    assert_eq!(early, lapsed);
}

/// For `VolumeImpaired`, each fails by the rule's text at s9: s9's span closed by a heal; the open span moved to
/// another shard; and the firing of s9's impairment taken out of the hosts' log and of the driver's log of
/// firings, so the script's rounds impair nothing. A firing the three records do not agree on fails F5 the same:
/// its row taken out of the driver's log of firings alone, the round moved one late in the hosts' log alone, and
/// the round moved in the driver's log of firings as well, which leaves that log out of round order behind the
/// loss that fired with the impairment. A firing later than its trigger's round that both logs hold in order is
/// bound, as a boundary sampled late fires a drawn round's episodes: with the impairment and the loss both one
/// round late in both logs, the faults at the end still hold s9's impairment.
///
/// For `CorrelatedHold`, with s10 ended unserved under the hold its log entered: the hold the release cleared
/// fails at s10, and so does the same report with the release taken out of the volume log and s10's receipt
/// rewritten held and unreleased, because the script releases s10's hold.
#[test]
fn an_impairment_that_stands_to_the_end_excuses_a_shard_altered_to_end_unserved_and_each_clause_has_its_control()
 {
    use super::cycles::Kind;
    let unexcused = "a shard ended unserved under a volume blocker whose fault was not in force at the run's end";
    assert_eq!(unexcused, oracles::UNEXCUSED);
    const BESIDE: u32 = 9;
    const LOST: u32 = 10;
    let config = volume_cycles(3);
    let report = run(&config).expect("a run inside the limits");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(
        report.cycles.kinds[1],
        (Kind::VolumeLoss, u64::from(LOST) - 1)
    );
    let standing = (report.volumes.impaired.iter()).position(|&(of, ..)| of == BESIDE);
    let standing = standing.expect("the span of the volume impaired beside the loss");
    assert_eq!(report.volumes.impaired[standing].2, None);
    let volumes = &report.volumes;
    assert_eq!(
        (&volumes.lost, &volumes.cleared),
        (&vec![LOST], &vec![LOST])
    );
    assert_eq!(unserved(&report), []);
    let mut unserved_copy = report.clone();
    let settled = &mut unserved_copy.evidence.settled[BESIDE as usize - 1];
    assert_eq!(settled.shard.get(), BESIDE);
    (settled.served, settled.blocker) = (false, Some(Blocker::VolumeImpaired));
    let ended = [(BESIDE, Some(Blocker::VolumeImpaired))];
    assert_eq!(unserved(&unserved_copy), ended);
    assert_eq!(excused(&unserved_copy, |_| {}), (None, Verdict::Pass));

    let fails = |at: &str| {
        let lapsed = Verdict::Fail(unexcused, at.to_owned());
        (Some(lapsed.clone()), lapsed)
    };
    let end = report.degraded.end;
    let healed = excused(&unserved_copy, |r| {
        r.volumes.impaired[standing].2 = Some(end)
    });
    assert_eq!(healed, fails("shard 9 VolumeImpaired"));
    let elsewhere = excused(&unserved_copy, |r| r.volumes.impaired[standing].0 = LOST);
    assert_eq!(elsewhere, fails("shard 9 VolumeImpaired"));
    let beside = Action::Impair(BESIDE as usize - 1);
    let mut script = report.cycles.script.iter();
    let episode = script.position(|(action, ..)| *action == beside);
    let episode = episode.expect("the impairment beside the loss");
    assert_eq!(report.end_faults().impaired, BTreeSet::from([BESIDE]));
    let unfired = excused(&unserved_copy, |r| {
        r.hosts.fired[episode] = None;
        r.degraded
            .firings
            .retain(|firing| firing.episode != episode);
    });
    assert_eq!(unfired, fails("shard 9 VolumeImpaired"));
    // The firing's row taken out of the driver's log of firings alone.
    let (_, unwitnessed) = excused(&unserved_copy, |r| {
        r.degraded
            .firings
            .retain(|firing| firing.episode != episode);
    });
    assert_eq!(unwitnessed, fails("shard 9 VolumeImpaired").1);
    // The firing moved one round late in the hosts' log alone, then in the driver's log of firings as well.
    let late = report.hosts.fired[episode].expect("the impairment fired") + 1;
    let (_, unlogged) = excused(&unserved_copy, |r| r.hosts.fired[episode] = Some(late));
    assert_eq!(unlogged, fails("shard 9 VolumeImpaired").1);
    let unordered = excused(&unserved_copy, |r| {
        r.hosts.fired[episode] = Some(late);
        let mut firings = r.degraded.firings.iter_mut();
        let firing = firings.find(|firing| firing.episode == episode);
        firing.expect("the impairment's firing").round = late;
    });
    assert_eq!(unordered.1, fails("shard 9 VolumeImpaired").1);
    // The drawn round's two episodes, the impairment and the loss, one round late in both logs, as a boundary
    // sampled late fires them: the driver's log stays in round order and the trigger's round lies before it.
    let mut delayed = unserved_copy.clone();
    for of_round in [episode, episode + 1] {
        assert_eq!(delayed.hosts.fired[of_round], Some(late - 1));
        delayed.hosts.fired[of_round] = Some(late);
        let mut firings = delayed.degraded.firings.iter_mut();
        let firing = firings.find(|firing| firing.episode == of_round);
        firing.expect("the episode's firing").round = late;
    }
    assert_eq!(delayed.end_faults().impaired, BTreeSet::from([BESIDE]));

    let entered = super::volume_tests::entered(&report, LOST);
    assert!(entered.contains(&Blocker::CorrelatedHold), "{entered:?}");
    let held = |edit: &dyn Fn(&mut Report)| {
        excused(&report, |r| {
            let settled = &mut r.evidence.settled[LOST as usize - 1];
            assert_eq!(settled.shard.get(), LOST);
            (settled.served, settled.blocker) = (false, Some(Blocker::CorrelatedHold));
            edit(r);
        })
    };
    // s10's receipt as the run left it reads released with its hold cleared.
    let rewrite = |r: &mut Report| {
        let receipt = r.evidence.receipts[LOST as usize - 1].as_mut();
        let receipt = receipt.expect("the lost shard's receipt");
        assert_eq!(receipt.request.shard.get(), LOST);
        assert!(!receipt.held && receipt.released, "{receipt:?}");
        (receipt.held, receipt.released) = (true, false);
    };
    assert!(report.end_faults().held.is_empty());
    assert_eq!(held(&|_| {}), fails("shard 10 CorrelatedHold"));
    let rewritten = held(&|r| {
        r.volumes.cleared.clear();
        rewrite(r);
    });
    assert_eq!(rewritten, fails("shard 10 CorrelatedHold"));
}

/// The `large` drawn cycles of `root` over a set of kinds the two cases above name for themselves: the eleven of
/// `Kinds::ELEVEN`, the link drop, the timed impairment, the released volume loss, the reconciler crash and the
/// restart with an unknown bump reply. A kind that joins `Kinds::DRAWN` leaves the tapes of roots 3 and 4 as they
/// are.
pub(super) fn volume_cycles(root: u64) -> Config {
    use super::cycles::{Kind, Kinds};
    let drawn = Kinds::ELEVEN
        .with(Kind::LinkDrop)
        .with(Kind::VolumeImpair)
        .with(Kind::VolumeLoss)
        .with(Kind::ReconcilerCrash)
        .with(Kind::RestartUnknown);
    Config {
        drawn,
        ..Config::large(root)
    }
}

/// A drawn-cycles run is read by the unplanned rule and by the recovery judgment whatever its root drew. Root 3 of
/// the `large` layout draws its sixteen rounds from a set this case names for itself, which holds no kind that opens
/// a store or control-plane window: the eleven of `Kinds::ELEVEN` less the reconciler's and the serving duties'
/// store outage and latency and the control-plane outage, with the link drop, the timed impairment, the released
/// volume loss, the reconciler crash and the restart with an unknown bump reply. The report holds no window, logs
/// ticks whose steps their outcome rows bear out, ends with every shard served and earns credit. Each altered copy
/// keeps the verdicts the run stored, so the dependency-fault judgment alone fails it, and the copy's credit is
/// that failure: a reservation that no outcome row bears out, added to the first tick whose plan holds a step,
/// fails the unplanned rule at that tick; s2 ended unserved with no blocker fails the recovery rule; and s2 ended
/// unserved under `VolumeImpaired`, with no impairment of its volume in the volume log, fails the unexcused rule.
#[test]
fn a_drawn_cycles_run_that_opens_no_window_is_read_by_the_unplanned_rule_and_the_recovery_judgment()
{
    const SHARD: u32 = 2;
    let unplanned = "a reconciler tick's steps are not the outcome rows of its reconciler and round in plan order, a tick that did not actuate holds a step or a row, an outcome row stands outside a tick, or the reconcilers' log counts other reservations or census releases than its outcome rows that advanced";
    let unrecovered =
        "a shard did not serve with an enrolled standby when a dependency-fault run ended";
    let unexcused = "a shard ended unserved under a volume blocker whose fault was not in force at the run's end";
    let texts = [
        (unplanned, oracles::UNPLANNED),
        (unrecovered, oracles::UNRECOVERED),
        (unexcused, oracles::UNEXCUSED),
    ];
    for (text, rule) in texts {
        assert_eq!(text, rule);
    }
    let drawn = {
        use super::cycles::{Kind, Kinds};
        Kinds::ELEVEN
            .without(Kind::ReconcilerOutage)
            .without(Kind::ReconcilerLatency)
            .without(Kind::DutyOutage)
            .without(Kind::DutyLatency)
            .without(Kind::PlaneOutage)
            .with(Kind::LinkDrop)
            .with(Kind::VolumeImpair)
            .with(Kind::VolumeLoss)
            .with(Kind::ReconcilerCrash)
            .with(Kind::RestartUnknown)
    };
    let config = Config {
        drawn,
        ..Config::large(3)
    };
    let report = run(&config).expect("a run inside the limits");
    let log = &report.degraded;
    assert!(log.planes.is_empty() && log.windows.is_empty());
    assert_eq!(oracles::degraded(&report), None);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(unserved(&report), []);
    let judged = |altered: &Report| (oracles::degraded(altered), altered.credit());
    let fails = |rule: &'static str, at: String| {
        let failed = Verdict::Fail(rule, at);
        (Some(failed.clone()), failed)
    };

    let stepping = tick_at(&report, |tick| tick.actuated && !tick.steps.is_empty());
    let tick = &log.ticks[stepping];
    let mut stepped = report.clone();
    let steps = &mut stepped.degraded.ticks[stepping].steps;
    steps.push((Kind::Reserve, tick.shards[0]));
    let unborne = format!(
        "{}: steps {steps:?}, outcomes {:?}",
        place(&report, stepping),
        tick.steps
    );

    let row = SHARD as usize - 1;
    let settled = report.evidence.settled[row];
    assert_eq!(
        (settled.shard.get(), settled.served, settled.blocker),
        (SHARD, true, None)
    );
    let spans = report.volumes.impaired.iter();
    assert_eq!(spans.filter(|&&(of, ..)| of == SHARD).count(), 0);
    let ended = |blocker: Option<Blocker>| {
        let mut ended = report.clone();
        let settled = &mut ended.evidence.settled[row];
        (settled.served, settled.blocker) = (false, blocker);
        ended
    };
    let altered = [stepped, ended(None), ended(Some(Blocker::VolumeImpaired))];

    assert_eq!(
        altered.each_ref().map(judged),
        [
            fails(unplanned, unborne),
            fails(unrecovered, format!("shard {SHARD}")),
            fails(unexcused, format!("shard {SHARD} VolumeImpaired")),
        ]
    );
}

/// A run whose reconcilers run holds one settled row for each shard row, in the rows' order, so the recovery
/// judgment reads every shard. A store-outage report whose third shard ends unserved with no blocker fails the
/// recovery judgment; the same report with that shard's settled row cut, with no settled row, and with the row
/// before it in that row's place, fails the shard-rows rule. A restart cell runs no reconciler, holds no settled
/// row and passes.
#[test]
fn a_reconciler_run_s_settled_rows_are_one_for_each_shard_row() {
    let store = passing(&Config::store_outage(1));
    let rows = store.evidence.settled.iter().map(|settled| settled.shard);
    let shards = store.shards.iter().map(|shard| shard.placement.shard);
    assert!(rows.eq(shards));
    let at = 2;
    let mut unserved = store.clone();
    let row = &mut unserved.evidence.settled[at];
    (row.served, row.blocker) = (false, None);
    assert_eq!(judged(&unserved), Some(oracles::UNRECOVERED));
    let mut cut = unserved.clone();
    cut.evidence.settled.remove(at);
    assert_eq!(judged(&cut), Some(oracles::SHARD_ROWS));
    let mut none = unserved.clone();
    none.evidence.settled.clear();
    assert_eq!(judged(&none), Some(oracles::SHARD_ROWS));
    let mut repeated = unserved.clone();
    repeated.evidence.settled[at] = repeated.evidence.settled[at - 1];
    assert_eq!(judged(&repeated), Some(oracles::SHARD_ROWS));
    let cell = super::restarting::Cell::Outage;
    let restart = super::volume_tests::passing(&Config::restart(1, cell));
    assert!(!restart.config.scenario.repairs());
    assert!(restart.evidence.settled.is_empty());
    assert_eq!(judged(&restart), None);
}

/// Asserts that `report` fails the fault bound by a tick's survey scope.
#[track_caller]
fn unscoped(report: &Report) {
    let (rule, place) = failed_at(report);
    assert_eq!(rule, oracles::FAULT_BOUND);
    assert!(place.ends_with("a survey scope past its zone"), "{place}");
}

/// A tick names the zone the shape gives its reconciler, so its survey scope is that zone's. A store-outage tick
/// of zone 1's reconciler that names a second zone with no shard and no volume fails the fault bound by its scope,
/// before its census read is counted; the same tick with that read logged, and counted in the window, as a read of
/// the second zone's census, which the scope it names would allow, fails the fault bound by its scope as well. The
/// count of a census read is its own check: the tick as the run logged it, in scope, with one read of the second
/// zone's census in it and in the window fails the fault bound at that key. The shape runs `reconcilers` loops a
/// zone, zone by zone, under the actors that follow its members: with the window's reach widened to the actor after
/// the one reconciler, a tick of zone 1 under that actor fails the fault bound by its scope, as one that names a
/// second zone does, and is in scope on a shape of two reconcilers a zone, where the widened reach then fails as
/// unscripted.
#[test]
fn a_tick_s_survey_scope_is_the_zone_of_its_reconciler() {
    let store = passing(&Config::store_outage(1));
    assert_eq!(
        (store.config.shape.zones, store.config.shape.reconcilers),
        (1, 1)
    );
    let fired = store.degraded.windows[0].fired;
    let at = tick_at(&store, |tick| tick.round >= fired);
    let (own, other) = (Key::Standbys(Zone(1)), Key::Standbys(Zone(2)));
    let read = Sent {
        reads: 1,
        writes: 0,
        stopped: 1,
    };
    assert_eq!(store.degraded.ticks[at].sent, [(own, read)]);
    let mut rezoned = store.clone();
    let tick = &mut rezoned.degraded.ticks[at];
    (tick.zone, tick.shards, tick.volumes) = (2, Vec::new(), Vec::new());
    unscoped(&rezoned);
    rezoned.degraded.ticks[at].sent = vec![(other, read)];
    let actor = rezoned.degraded.ticks[at].actor;
    let Close::Healed { counts, after, .. } = &mut rezoned.degraded.windows[0].close else {
        panic!("a healed window");
    };
    for counts in [Some(counts), after.as_mut()].into_iter().flatten() {
        let sent = counts.get_mut(&(actor, own)).expect("the census reads");
        (sent.reads, sent.stopped) = (sent.reads - 1, sent.stopped - 1);
        let sent = counts.entry((actor, other)).or_default();
        (sent.reads, sent.stopped) = (sent.reads + 1, sent.stopped + 1);
    }
    unscoped(&rezoned);
    let mut foreign = store.clone();
    send(&mut foreign, at, other, (1, 0));
    let (rule, place) = failed_at(&foreign);
    assert_eq!(rule, oracles::FAULT_BOUND);
    assert!(place.contains(&format!("{other:?}")), "{place}");

    // One more tick of the fault with no request, under the actor after the shape's one reconciler, which the
    // window reaches too.
    let mut second = store.clone();
    let next = reconciler() + 1;
    second.degraded.windows[0].reach = Reach::Listed(vec![reconciler(), next]);
    let more = Tick {
        actor: next,
        steps: Vec::new(),
        sent: Vec::new(),
        ..store.degraded.ticks[at].clone()
    };
    second.degraded.ticks.push(more);
    unscoped(&second);
    let mut past = second.clone();
    let tick = past.degraded.ticks.last_mut().expect("the tick");
    (tick.zone, tick.shards, tick.volumes) = (2, Vec::new(), Vec::new());
    unscoped(&past);
    second.config.shape.reconcilers = 2;
    assert_eq!(judged(&second), Some(oracles::UNSCRIPTED));
}

/// Splits tick `at` of `report`, whose requests are reads of one key, into one tick a read, each in the tick's
/// round and place in the log, with the stopped requests on the first of them: the ticks' requests sum to the
/// tick's, so a store window's counts stay as they are.
fn split(report: &mut Report, at: usize) {
    let whole = report.degraded.ticks.remove(at);
    let [(key, sent)] = whole.sent[..] else {
        panic!("a tick with requests of one key: {whole:?}");
    };
    assert_eq!(sent.writes, 0, "{whole:?}");
    for read in (0..sent.reads).rev() {
        let stopped = u64::from(read < sent.stopped);
        let one = Sent {
            reads: 1,
            writes: 0,
            stopped,
        };
        let part = Tick {
            sent: vec![(key, one)],
            ..whole.clone()
        };
        report.degraded.ticks.insert(at, part);
    }
}

/// A copy of tick `at` of `report` with no step and no request, logged right after it.
fn repeat(report: &mut Report, at: usize) -> &mut Tick {
    let again = Tick {
        steps: Vec::new(),
        sent: Vec::new(),
        ..report.degraded.ticks[at].clone()
    };
    report.degraded.ticks.insert(at + 1, again);
    &mut report.degraded.ticks[at + 1]
}

/// The failure of a report that logs a second tick of the `small` layout's reconciler in `round`.
fn twice(round: u64) -> (&'static str, String) {
    let place = format!("round {round} actor {}: logged twice", reconciler());
    (oracles::TICKED_TWICE, place)
}

/// Asserts that `report` fails `bound` by two ticks of one reconciler inside a tick period.
#[track_caller]
fn crowded(report: &Report, bound: &'static str) {
    let (rule, place) = failed_at(report);
    assert_eq!(rule, bound);
    assert!(place.ends_with("two ticks of a period"), "{place}");
}

/// A reconciler ticks once a tick period, so the fault bound, which allows a tick one request of a record per
/// intended operation, reads the reconciler's ticks of the span a period apart: a store-outage tick with two more
/// census reads fails the fault bound by its count, and split into three ticks of its round, one read each, by two
/// ticks of a period.
#[test]
fn a_tick_over_its_fault_bound_split_into_ticks_of_one_round_fails_the_fault_bound() {
    let census = Key::Standbys(Zone(1));
    let store = passing(&Config::store_outage(1));
    let fired = store.degraded.windows[0].fired;
    let outage = tick_at(&store, |tick| tick.round >= fired);
    let mut stormed = store.clone();
    send(&mut stormed, outage, census, (2, 0));
    assert_eq!(judged(&stormed), Some(oracles::FAULT_BOUND));
    split(&mut stormed, outage);
    assert_eq!(stormed.degraded.ticks.len(), store.degraded.ticks.len() + 2);
    crowded(&stormed, oracles::FAULT_BOUND);
}

/// The tick the heal bound judges past the first recovery window is its reconciler's one tick of its period: the
/// tick a latency charge deferred, with two more census reads, fails the heal bound by its count, and by two ticks
/// of a period with one more tick of one read logged ahead of it in its round, or one round before it.
#[test]
fn a_second_tick_inside_the_period_of_the_tick_judged_after_the_heal_fails_the_heal_bound() {
    use super::reconcile::TICK_ROUNDS;
    let census = Key::Standbys(Zone(1));
    let slow = passing(&Config::store_latency(1));
    let healed = slow.degraded.windows[0].healed().expect("the heal");
    let (recovery, _) = slow.degraded.windows[0].first().expect("the first window");
    let resumed = tick_at(&slow, |tick| tick.round >= healed);
    let late = slow.degraded.ticks[resumed].round;
    assert!(late > recovery.end + TICK_ROUNDS);
    let mut burst = slow.clone();
    send(&mut burst, resumed, census, (2, 0));
    assert_eq!(judged(&burst), Some(oracles::HEAL_BOUND));
    let one = Sent {
        reads: 1,
        ..Sent::default()
    };
    for round in [late, late + 1 - TICK_ROUNDS] {
        let ahead = Tick {
            round,
            steps: Vec::new(),
            sent: vec![(census, one)],
            ..burst.degraded.ticks[resumed].clone()
        };
        let mut hidden = burst.clone();
        hidden.degraded.ticks.insert(resumed, ahead);
        crowded(&hidden, oracles::HEAL_BOUND);
    }
}

/// A control-plane outage's listings are bounded by the ticks of its zone's loops, a tick period apart: one more
/// instance listing in the outage fails the listing bound by its count, and by two ticks of a period with one more
/// tick of the outage and its status row.
#[test]
fn a_second_tick_of_a_period_allows_a_control_plane_outage_no_listing() {
    let plane = passing(&Config::plane_outage(1));
    let row = &plane.degraded.planes[0];
    let down = row.fired..row.healed.expect("the heal");
    let inside = tick_at(&plane, |tick| down.contains(&tick.round));
    let mut listed = plane.clone();
    listed.degraded.planes[0].during.push(Event::Instances);
    assert_eq!(judged(&listed), Some(oracles::PLANE_BOUND));
    repeat(&mut listed, inside);
    listed.degraded.planes[0].complete.push((false, false));
    crowded(&listed, oracles::PLANE_BOUND);
}

/// The first recovery window after a control-plane outage is bounded as the outage is: one more instance listing
/// in it fails the heal listing bound by its count, and by two ticks of a period with one more tick of the window.
#[test]
fn a_second_tick_of_a_period_allows_a_first_recovery_window_no_listing() {
    let plane = passing(&Config::plane_outage(1));
    let row = &plane.degraded.planes[0];
    let healed = row.healed.expect("the heal");
    let first = healed..healed + RECOVERY_ROUNDS;
    let after = tick_at(&plane, |tick| first.contains(&tick.round));
    let mut relisted = plane.clone();
    let events = relisted.degraded.planes[0].first.as_mut();
    events
        .expect("a first recovery window")
        .push(Event::Instances);
    assert_eq!(judged(&relisted), Some(oracles::PLANE_HEAL_BOUND));
    repeat(&mut relisted, after);
    crowded(&relisted, oracles::PLANE_HEAL_BOUND);
}

/// The ticks that allow a control-plane outage its listings are those of the reconcilers the shape runs in its
/// zone. In the outage report with one more instance listing than its ticks allow, one more tick of the outage
/// with its status row allows no listing under the actor after the shape's one reconciler, or under a host's
/// actor, so its status row is one more than the outage's ticks; under the second reconciler of a shape of two a
/// zone it is a tick of the zone's loops, and the report passes.
#[test]
fn a_control_plane_outage_counts_the_ticks_of_its_zone_s_reconcilers() {
    let plane = passing(&Config::plane_outage(1));
    assert_eq!(
        (plane.config.shape.zones, plane.config.shape.reconcilers),
        (1, 1)
    );
    let row = &plane.degraded.planes[0];
    let down = row.fired..row.healed.expect("the heal");
    let inside = tick_at(&plane, |tick| down.contains(&tick.round));
    assert_eq!(plane.degraded.ticks[inside].actor, reconciler());
    let mut listed = plane.clone();
    listed.degraded.planes[0].during.push(Event::Instances);
    listed.degraded.planes[0].complete.push((false, false));
    for actor in [reconciler() + 1, 0] {
        let mut another = listed.clone();
        repeat(&mut another, inside).actor = actor;
        assert_eq!(
            judged(&another),
            Some(oracles::PLANE_STATUS),
            "actor {actor}"
        );
    }
    let mut second = listed.clone();
    repeat(&mut second, inside).actor = reconciler() + 1;
    second.config.shape.reconcilers = 2;
    assert_eq!(judged(&second), None);
}

/// A bound reads its ticks against the reconciler's whole run, so a span's end parts no two ticks of a period. In the
/// store-outage report the reconciler ticks in the last round of the fault and in the last round of the first
/// recovery window: one more tick with no request in the round after that window fails the heal bound, which reads
/// the window's tick, and one in the round of the heal fails the fault bound, which reads the fault's last tick
/// ahead of it. The same tick a tick period after the window's tick is read by no bound: it is the second tick of its
/// round, and fails the one-tick rule.
#[test]
fn two_ticks_of_a_period_that_the_end_of_a_store_window_s_span_parts_fail_its_bound() {
    use super::reconcile::TICK_ROUNDS;
    let store = passing(&Config::store_outage(1));
    let healed = store.degraded.windows[0].healed().expect("the heal");
    let (recovery, _) = store.degraded.windows[0].first().expect("the first window");
    let last = tick_at(&store, |tick| tick.round == recovery.end - 1);
    let mut after = store.clone();
    repeat(&mut after, last).round = recovery.end;
    crowded(&after, oracles::HEAL_BOUND);
    let mut apart = store.clone();
    repeat(&mut apart, last).round = recovery.end - 1 + TICK_ROUNDS;
    assert_eq!(failed_at(&apart), twice(recovery.end - 1 + TICK_ROUNDS));
    let faulted = tick_at(&store, |tick| tick.round == healed - 1);
    let mut parted = store.clone();
    repeat(&mut parted, faulted).round = healed;
    crowded(&parted, oracles::FAULT_BOUND);
}

/// The heal parts no two ticks of a period where the first recovery window holds one tick alone. The store-latency
/// report's reconciler does not tick from the charged tick to the tick its charge deferred: one more tick with no
/// request in the fault's last round and one in the round of the heal are each the one tick of their span, and fail
/// the fault bound as two ticks of a period; a tick period apart they pass.
#[test]
fn two_ticks_of_a_period_that_the_heal_parts_fail_the_fault_bound() {
    use super::reconcile::TICK_ROUNDS;
    let slow = passing(&Config::store_latency(1));
    let healed = slow.degraded.windows[0].healed().expect("the heal");
    let (recovery, _) = slow.degraded.windows[0].first().expect("the first window");
    assert_eq!(recovery.start, healed);
    let charged = tick_at(&slow, |tick| tick.round + TICK_ROUNDS >= healed) - 1;
    let fired = slow.degraded.windows[0].fired;
    let silent = slow.degraded.ticks[charged].round + TICK_ROUNDS..healed + TICK_ROUNDS;
    assert!(fired <= slow.degraded.ticks[charged].round);
    assert!(
        slow.degraded
            .ticks
            .iter()
            .all(|tick| !silent.contains(&tick.round))
    );
    let pair = |before: u64| {
        let mut parted = slow.clone();
        repeat(&mut parted, charged).round = before;
        repeat(&mut parted, charged + 1).round = healed;
        parted
    };
    crowded(&pair(healed - 1), oracles::FAULT_BOUND);
    assert_eq!(judged(&pair(healed - TICK_ROUNDS)), None);
}

/// A control-plane outage and its first recovery window read their ticks as a store window's spans do. In the
/// outage report the zone's reconciler ticks in the last round of the outage and in the last round of the first
/// recovery window: one more tick in the round after that window fails the heal listing bound, and one in the round
/// of the heal fails the outage's listing bound, which reads the outage's last tick ahead of it. The same tick a
/// tick period after the window's tick is read by no listing bound, and fails the one-tick rule as the second tick
/// of its round.
#[test]
fn two_ticks_of_a_period_that_the_end_of_a_control_plane_span_parts_fail_its_listing_bound() {
    use super::reconcile::TICK_ROUNDS;
    let plane = passing(&Config::plane_outage(1));
    let healed = plane.degraded.planes[0].healed.expect("the heal");
    let first = healed..healed + RECOVERY_ROUNDS;
    let last = tick_at(&plane, |tick| tick.round == first.end - 1);
    let mut after = plane.clone();
    repeat(&mut after, last).round = first.end;
    crowded(&after, oracles::PLANE_HEAL_BOUND);
    let mut apart = plane.clone();
    repeat(&mut apart, last).round = first.end - 1 + TICK_ROUNDS;
    assert_eq!(failed_at(&apart), twice(first.end - 1 + TICK_ROUNDS));
    let down = tick_at(&plane, |tick| tick.round == healed - 1);
    let mut parted = plane.clone();
    repeat(&mut parted, down).round = healed;
    crowded(&parted, oracles::PLANE_BOUND);
}

/// A round and reconciler hold one logged tick. In the store-outage report a copy, with no step and no request, of a
/// tick two tick periods past the first recovery window, logged in that tick's round, is read by no request bound
/// and changes no count of the plans' steps: it fails the one-tick rule. The same copy a round later, where the
/// reconciler logged no tick, passes, and so does the copy in the tick's round under the second reconciler of a
/// shape of two a zone.
#[test]
fn a_second_tick_of_one_round_and_reconciler_past_the_first_recovery_window_fails_the_one_tick_rule()
 {
    use super::reconcile::TICK_ROUNDS;
    let store = passing(&Config::store_outage(1));
    let (recovery, _) = store.degraded.windows[0].first().expect("the first window");
    let past = tick_at(&store, |tick| tick.round >= recovery.end + 2 * TICK_ROUNDS);
    let round = store.degraded.ticks[past].round;
    assert_eq!(store.degraded.ticks[past].actor, reconciler());
    let mut again = store.clone();
    repeat(&mut again, past);
    assert_eq!(failed_at(&again), twice(round));
    let unticked = |tick: &Tick| tick.round != round + 1;
    assert!(store.degraded.ticks.iter().all(unticked));
    let mut later = store.clone();
    repeat(&mut later, past).round = round + 1;
    assert_eq!(judged(&later), None);
    let mut second = store.clone();
    repeat(&mut second, past).actor = reconciler() + 1;
    second.config.shape.reconcilers = 2;
    assert_eq!(judged(&second), None);
}

/// The one-tick rule reads a report that holds no window, which the judgments of the windows pass over. The
/// store-outage report with its store window removed reads no judgment, and with a copy of its last tick logged in
/// that tick's round it fails the one-tick rule.
#[test]
fn a_second_tick_of_one_round_and_reconciler_fails_the_one_tick_rule_in_a_report_with_no_window() {
    let store = passing(&Config::store_outage(1));
    let mut bare = store.clone();
    bare.degraded.windows.clear();
    assert!(bare.degraded.planes.is_empty());
    assert_eq!(judged(&bare), None);
    let last = bare.degraded.ticks.len() - 1;
    let round = bare.degraded.ticks[last].round;
    assert_eq!(bare.degraded.ticks[last].actor, reconciler());
    repeat(&mut bare, last);
    assert_eq!(failed_at(&bare), twice(round));
}

/// A logged tick names the actor of a reconciler the shape runs (`oracles::loop_zone`). In the store-outage report a
/// tick row with no step past the first recovery window under a host's actor, or under the actor after the shape's
/// one reconciler, fails the stray-tick rule at its round, actor and zone, and so do two such rows of one round,
/// ahead of the one-tick rule, and the one row in the report with its window removed. On a shape of two reconcilers a zone
/// the actor after the first is the second reconciler's: its one row reads no judgment, and its two rows of one
/// round fail the one-tick rule.
#[test]
fn a_tick_under_an_actor_of_no_reconciler_fails_the_stray_tick_rule_ahead_of_the_one_tick_rule() {
    use super::reconcile::TICK_ROUNDS;
    let store = passing(&Config::store_outage(1));
    let (recovery, _) = store.degraded.windows[0].first().expect("the first window");
    let past = tick_at(&store, |tick| tick.round >= recovery.end + 2 * TICK_ROUNDS);
    let (round, zone) = (
        store.degraded.ticks[past].round,
        store.degraded.ticks[past].zone,
    );
    let shape = store.config.shape;
    assert_eq!((shape.zones, shape.reconcilers), (1, 1));
    let texts = [
        (
            oracles::STRAY_TICK,
            "a logged tick names an actor that is no reconciler's of the report's shape, or another zone than that reconciler's",
        ),
        (
            oracles::TICKED_TWICE,
            "a reconciler logs two ticks in one round",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    for actor in [0, reconciler() + 1] {
        assert_eq!(
            oracles::loop_zone(&super::roster::Roster::shaped(&shape), actor),
            None
        );
        let stray = format!("round {round} actor {actor} zone {zone}");
        let stray = (oracles::STRAY_TICK, stray);
        let mut one = store.clone();
        repeat(&mut one, past).actor = actor;
        assert_eq!(failed_at(&one), stray, "one row");
        let mut two = one.clone();
        repeat(&mut two, past + 1);
        assert_eq!(two.degraded.ticks[past + 2].actor, actor);
        assert_eq!(failed_at(&two), stray, "two rows of one round");
        let mut bare = one.clone();
        bare.degraded.windows.clear();
        assert!(bare.degraded.planes.is_empty());
        assert_eq!(
            failed_at(&bare),
            stray,
            "one row in a report with no window"
        );
        if actor == reconciler() + 1 {
            one.config.shape.reconcilers = 2;
            assert_eq!(judged(&one), None);
            two.config.shape.reconcilers = 2;
            let place = format!("round {round} actor {actor}: logged twice");
            assert_eq!(failed_at(&two), (oracles::TICKED_TWICE, place));
        }
    }
}

/// A logged tick names the zone of its reconciler (`oracles::loop_zone`), as the fleet logs it under the actor and
/// the zone of the reconciler that surveyed. A control-plane outage's contract reads the steps of the ticks that
/// name its zone, so a tick of that zone's reconciler inside the outage that names another zone keeps its steps
/// from the plane-repair rule and the plane-attempt rule. In the control-plane report a tick of zone 1's
/// reconciler inside the outage that plans a designation, with its outcome row, fails the plane-repair rule, and
/// one that plans an attach the plane-attempt rule. The same tick under zone 99 leaves the outage one status row
/// more than its ticks, which fails the plane-status rule; with that row and one instance listing and one volume
/// listing taken from the outage, as a log of one tick fewer of the zone holds them, no judgment ahead of the
/// stray-tick rule fails the report, and it fails that rule at the tick's round, actor and zone, as the host
/// rules' verdict and as its credit.
#[test]
fn a_tick_that_names_another_zone_than_its_reconciler_s_fails_the_stray_tick_rule() {
    let rule = "a logged tick names an actor that is no reconciler's of the report's shape, or another zone than that reconciler's";
    assert_eq!(rule, oracles::STRAY_TICK);
    let legal = passing(&Config::plane_outage(1));
    let (zone, fired) = (plane(&legal).zone, plane(&legal).fired);
    let healed = plane(&legal).healed.expect("a healed outage");
    let shape = legal.config.shape;
    assert_eq!(
        oracles::loop_zone(&super::roster::Roster::shaped(&shape), reconciler()),
        Some(zone)
    );
    let at = tick_at(&legal, |tick| {
        let inside = (fired..healed).contains(&tick.round);
        tick.actor == reconciler() && inside && tick.steps.is_empty()
    });
    let round = legal.degraded.ticks[at].round;
    assert_eq!(legal.degraded.ticks[at].zone, zone);
    let forbidden = [
        (Kind::Designate, oracles::PLANE_REPAIR),
        (Kind::Attach, oracles::PLANE_ATTEMPT),
    ];
    for (kind, rule) in forbidden {
        let mut planned = legal.clone();
        plan(&mut planned, at, (kind, 3), actuate::Verdict::Advance);
        assert_eq!(judged(&planned), Some(rule), "{kind:?}");
        let mut rezoned = planned.clone();
        rezoned.degraded.ticks[at].zone = 99;
        assert_eq!(judged(&rezoned), Some(oracles::PLANE_STATUS), "{kind:?}");
        let outage = &mut rezoned.degraded.planes[0];
        let incomplete = |listed: &(bool, bool)| *listed == (false, false);
        let row = outage.complete.iter().position(incomplete);
        outage
            .complete
            .remove(row.expect("a status row of the outage"));
        for listing in [Event::Instances, Event::Volumes] {
            let logged = outage.during.iter().position(|event| *event == listing);
            outage
                .during
                .remove(logged.expect("a listing of the outage"));
        }
        let stray = format!("round {round} actor {} zone 99", reconciler());
        let stray = Verdict::Fail(oracles::STRAY_TICK, stray);
        assert_eq!(hosts::expected(&rezoned), stray, "{kind:?}");
        assert_eq!(oracles::degraded(&rezoned), Some(stray.clone()), "{kind:?}");
        assert_eq!(rezoned.credit(), stray, "{kind:?}");
    }
}

/// A copy of `report`, whose shape runs one reconciler in its one zone, with each of that reconciler's ticks that
/// `of` holds for logged under `actor`, its outcome rows with it, on a shape of `reconcilers` reconcilers a zone.
fn relogged(
    report: &Report,
    of: impl Fn(&Tick) -> bool,
    (actor, reconcilers): (u32, u8),
) -> Report {
    let shape = report.config.shape;
    assert_eq!((shape.zones, shape.reconcilers), (1, 1));
    let mut foreign = report.clone();
    let mut found = 0;
    for tick in foreign.degraded.ticks.iter_mut().filter(|tick| of(tick)) {
        assert_eq!(tick.actor, reconciler());
        let rows = foreign.recon.outcomes.iter_mut();
        for row in rows.filter(|row| (row.round, row.actor) == (tick.round, tick.actor)) {
            row.actor = actor;
        }
        tick.actor = actor;
        found += 1;
    }
    assert!(found > 0, "a tick to log under actor {actor}");
    foreign.config.shape.reconcilers = reconcilers;
    foreign
}

/// A tick credits a witness as a tick of its zone's loops: it names the zone under the actor of a reconciler the
/// shape runs in it. With the ticks inside a control-plane outage logged under the actor after the shape's one
/// reconciler, or under a host's actor, the outage holds no tick of the zone's loop; a status row of a
/// control-plane outage or of a store outage on an actuated tick under such an actor names no blocker for the
/// deferred attach or the blocked store; with the ticks whose plans
/// hold the stuck shard's detach, or its release, logged so, the stuck-enrollment report holds no such plan of the
/// zone's loop, and with the tick that recorded the shard's attach logged so, its window is unfired, as the
/// control-plane outage is with the ticks that reserved a replacement logged so; a write of the stuck shard's
/// volume record under such an actor ahead of the tick that plans its attach leaves the window unfired too. On a
/// shape of two reconcilers a zone the actor after the first is the zone's second loop, and each witness stands.
#[test]
fn a_tick_under_an_actor_of_no_reconciler_of_its_zone_credits_no_witness() {
    use super::degraded::STUCK_CELL;
    let strangers = [(reconciler() + 1, 1), (0, 1), (0, 2)];
    let second = (reconciler() + 1, 2);
    let plane = passing(&Config::plane_outage(1));
    let row = &plane.degraded.planes[0];
    let down = row.fired..row.healed.expect("the heal");
    let inside = |tick: &Tick| down.contains(&tick.round);
    let ticked = |report: &Report| {
        let witnesses = oracles::plane_witnesses(report);
        let mut ticked = witnesses
            .iter()
            .filter(|(_, of)| *of == oracles::PLANE_TICKED);
        let (Some((ticked, _)), None) = (ticked.next(), ticked.next()) else {
            panic!("one outage tick witness");
        };
        *ticked
    };
    assert!(ticked(&plane));
    for under in strangers {
        assert!(!ticked(&relogged(&plane, inside, under)), "{under:?}");
    }
    assert!(ticked(&relogged(&plane, inside, second)));

    // A status row is one of an actuated tick of its zone's loops. With the ticks of a fault unactuated, no row
    // names its blocker there; a copy of each of them, actuated, with no plan and no request, under a stranger
    // carries no row either, and under the zone's second loop it carries one.
    let rows = |report: &Report, rounds: &std::ops::Range<u64>, under: Option<(u32, u8)>| {
        let mut forged = report.clone();
        let faulted = |tick: &&mut Tick| rounds.contains(&tick.round);
        let mut copies = Vec::new();
        for tick in forged.degraded.ticks.iter_mut().filter(faulted) {
            assert_eq!(tick.actor, reconciler());
            tick.actuated = false;
            copies.push(Tick {
                actuated: true,
                steps: Vec::new(),
                sent: Vec::new(),
                ..tick.clone()
            });
        }
        assert!(!copies.is_empty());
        if let Some((actor, reconcilers)) = under {
            copies.iter_mut().for_each(|tick| tick.actor = actor);
            forged.degraded.ticks.extend(copies);
            forged.config.shape.reconcilers = reconcilers;
        }
        forged
    };
    let deferred = |report: &Report| {
        let witnesses = oracles::plane_witnesses(report);
        witnesses.contains(&(true, oracles::ATTACH_DEFERRED))
    };
    let store = passing(&Config::store_outage(1));
    let (outage, _) = store.degraded.windows[0].during().expect("a healed window");
    let blocked = |report: &Report| {
        let witnesses = oracles::store_outage_witnesses(report);
        witnesses.contains(&(true, oracles::STORE_BLOCKED))
    };
    type Credited<'a> = &'a dyn Fn(&Report) -> bool;
    let cells: [(&Report, &std::ops::Range<u64>, Credited); 2] =
        [(&plane, &down, &deferred), (&store, &outage, &blocked)];
    for (report, rounds, credited) in cells {
        let id = report.config.scenario;
        assert!(credited(report), "{id:?}");
        assert!(!credited(&rows(report, rounds, None)), "{id:?}");
        for under in strangers {
            let forged = rows(report, rounds, Some(under));
            assert!(!credited(&forged), "{id:?} {under:?}");
        }
        assert!(credited(&rows(report, rounds, Some(second))), "{id:?}");
    }

    let enroll = passing(&Config::enroll_outage(1));
    let shard = enroll.shards[STUCK_CELL].placement.shard.get();
    let cells = [
        (Kind::Detach, oracles::DETACH_REQUESTED),
        (Kind::ReleaseAttach, oracles::RELEASE_PLANNED),
    ];
    for (kind, witness) in cells {
        let plans = |tick: &Tick| tick.steps.contains(&(kind, shard));
        let credited = |report: &Report| {
            let witnesses = oracles::enroll_outage_witnesses(report);
            witnesses.contains(&(true, witness))
        };
        assert!(credited(&enroll), "{kind:?}");
        for under in strangers {
            let foreign = relogged(&enroll, plans, under);
            assert!(!credited(&foreign), "{kind:?} {under:?}");
        }
        assert!(credited(&relogged(&enroll, plans, second)), "{kind:?}");
    }
    let records = |tick: &Tick| tick.steps.contains(&(Kind::RecordAttach, shard));
    for under in strangers {
        let foreign = relogged(&enroll, records, under);
        assert_eq!(judged(&foreign), Some(oracles::UNFIRED), "{under:?}");
    }
    assert_eq!(judged(&relogged(&enroll, records, second)), None);
    // A write of the record ahead of the tick that plans its attach, under any actor, leaves the plan unbound.
    let planning = tick_at(&enroll, records);
    let record = Key::Volume(enroll.shards[STUCK_CELL].placement.volume);
    let write = Sent {
        writes: 1,
        ..Sent::default()
    };
    for actor in [reconciler() + 1, 0] {
        let mut early = enroll.clone();
        let ahead = Tick {
            actor,
            steps: Vec::new(),
            sent: vec![(record, write)],
            ..enroll.degraded.ticks[planning].clone()
        };
        early.degraded.ticks.insert(planning, ahead);
        assert_eq!(judged(&early), Some(oracles::UNFIRED), "actor {actor}");
    }
    // The control-plane outage's trigger is the reservation a tick of a zone's loop planned.
    let reserves = |tick: &Tick| tick.steps.iter().any(|(kind, _)| *kind == Kind::Reserve);
    for under in strangers {
        let foreign = relogged(&plane, reserves, under);
        assert_eq!(judged(&foreign), Some(oracles::UNFIRED), "{under:?}");
    }
    assert_eq!(judged(&relogged(&plane, reserves, second)), None);
}

/// An outage stops every request of an actor it reaches, so a faulted reconciler's fault span holds no request
/// that passed its reach. The store-outage report with the reconciler's census reads of the outage counted as
/// passed, in its ticks and in the window's counts alike, still holds one read a tick and the same requests in its
/// ticks as in its window, and fails the fault bound by the requests that passed; so does the report with one such
/// read passed. The check reads the rows of an outage's faulted reconcilers alone: the passing report holds other
/// actors' requests that passed inside the outage, and the store-latency report holds its reconciler's.
#[test]
fn a_faulted_reconciler_s_request_that_passed_its_store_outage_fails_the_fault_bound() {
    let store = passing(&Config::store_outage(1));
    let window = &store.degraded.windows[0];
    assert_eq!(
        (&window.action, &window.reach),
        (&Action::Outage, &Reach::Listed(vec![reconciler()]))
    );
    let (rounds, during) = window.during().expect("a healed window");
    let of_loop = |((actor, _), _): &&((u32, Key), Sent)| *actor == reconciler();
    let (own, others): (Vec<_>, Vec<_>) = during.iter().partition(of_loop);
    assert!(!own.is_empty());
    assert!(own.iter().all(|(_, sent)| sent.passed() == 0), "{own:?}");
    assert!(others.iter().any(|(_, sent)| sent.passed() > 0));
    assert_eq!(judged(&store), None);
    // The reconciler's first `passing` stopped reads of the outage, in tick order, counted as passed.
    let passed = |passing: u64| {
        let mut report = store.clone();
        let mut left = passing;
        let Close::Healed { counts, after, .. } = &mut report.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let ticks = report.degraded.ticks.iter_mut();
        let ticks = ticks.filter(|tick| tick.actor == reconciler() && rounds.contains(&tick.round));
        for (key, sent) in ticks.flat_map(|tick| tick.sent.iter_mut()) {
            let lowered = sent.stopped.min(left);
            (sent.stopped, left) = (sent.stopped - lowered, left - lowered);
            for counts in [Some(&mut *counts), after.as_mut()].into_iter().flatten() {
                let count = counts.get_mut(&(reconciler(), *key));
                count.expect("the tick's count").stopped -= lowered;
            }
        }
        assert_eq!(left, 0, "{passing} stopped reads of the outage");
        report
    };
    let stopped: u64 = own.iter().map(|(_, sent)| sent.stopped).sum();
    assert!(stopped >= 2);
    for passing in [stopped, 1] {
        let (rule, place) = failed_at(&passed(passing));
        assert_eq!(rule, oracles::FAULT_BOUND, "{passing} of {stopped}");
        assert!(place.ends_with("a request passed the outage"), "{place}");
    }
    let latency = passing(&Config::store_latency(1));
    let window = &latency.degraded.windows[0];
    assert!(matches!(window.action, Action::Latency(_)));
    let (_, during) = window.during().expect("a healed window");
    let mut charged = during.iter();
    assert!(charged.any(|((actor, _), sent)| *actor == reconciler() && sent.passed() > 0));
    assert_eq!(judged(&latency), None);
}

/// A stopped request is one of its row's reads and writes, and the judgments take a span's passed requests row by
/// row as the reads and writes less the stopped ones, which reads zero for a row with more stopped requests than
/// requests. On the stuck-enrollment report, whose judgment and whose held-enrollment witness read the stuck host's
/// rows of the outage, such a row in the fault span fails the uncounted rule, and so does one in the first recovery
/// window, which no judgment of that run reads; a row with as many stopped requests as requests passes.
#[test]
fn a_span_row_with_more_stopped_requests_than_reads_and_writes_fails_the_uncounted_rule() {
    let enroll = passing(&Config::enroll_outage(1));
    let actor = super::degraded::STUCK_HOST as u32;
    let window = &enroll.degraded.windows[0];
    assert_eq!(window.reach, Reach::Listed(vec![actor]));
    let (_, during) = window.during().expect("a healed window");
    let (_, first) = window.first().expect("a closed first recovery window");
    let mut stopped = during.iter().filter(|((of, _), _)| *of == actor);
    let ((_, key), sent) = *stopped.next().expect("a stopped request of the stuck host");
    assert_eq!(sent.stopped, sent.reads + sent.writes, "{sent:?}");
    assert_eq!(judged(&enroll), None);
    // `more` stopped requests added to the stuck host's count of the key at the close of the first recovery window,
    // which puts them in that window's row, or with `during` at the heal too, which puts them in the fault span's
    // row and leaves the first recovery window's as it was.
    let stop = |more: u64, during: bool| {
        let mut report = enroll.clone();
        let Close::Healed { counts, after, .. } = &mut report.degraded.windows[0].close else {
            panic!("a healed window");
        };
        let after = after.as_mut().expect("a closed first recovery window");
        let snapshots = [Some(after), during.then_some(counts)];
        for snapshot in snapshots.into_iter().flatten() {
            snapshot.entry((actor, key)).or_default().stopped += more;
        }
        report
    };
    let reason = "more stopped requests than reads and writes";
    let (rule, place) = failed_at(&stop(1, true));
    assert_eq!(rule, oracles::UNCOUNTED);
    assert!(place.ends_with(reason), "{place}");
    // The first recovery window's row of the key holds the requests the host sent there, none of them stopped.
    let sent = (first.iter()).find(|(at, _)| *at == (actor, key));
    let sent = sent.map_or(0, |(_, sent)| sent.reads + sent.writes);
    assert_eq!(judged(&stop(sent, false)), None);
    let (rule, place) = failed_at(&stop(sent + 1, false));
    assert_eq!(rule, oracles::UNCOUNTED);
    assert!(place.ends_with(reason), "{place}");
}

/// The fleet writes a blocker's run of status rows and its entry in the blocker log from one status row, so a run
/// counts for a witness only with an entry of its shard and blocker. The store-outage report with every
/// `StoreUnavailable` entry out of the blocker log, and the control-plane report with every `LossUnconfirmed`
/// entry out of it, each with the refusals behind those entries, keep their runs, pass the settle judgment and the
/// dependency-fault judgment, and read their witness unrun. With the entries of one shard back, each at its place
/// in the log, the runs name that shard alone, and with the first of them under another blocker they name none.
#[test]
fn a_blocker_s_run_with_no_entry_in_the_blocker_log_reads_its_witness_unrun() {
    let cases = [
        (
            Config::store_outage(1),
            Blocker::StoreUnavailable,
            oracles::STORE_BLOCKED,
        ),
        (
            Config::plane_outage(1),
            Blocker::LossUnconfirmed,
            oracles::ATTACH_DEFERRED,
        ),
    ];
    for (config, blocker, witness) in cases {
        let report = passing(&config);
        assert_eq!(hosts::expected(&report), Verdict::Pass);
        let named = |report: &Report| oracles::named(report, blocker, 0..u64::MAX);
        assert!(!named(&report).is_empty(), "{blocker:?}");
        let entries = report.recon.blockers.iter();
        let entries: Vec<_> = entries.filter(|entry| entry.2 == blocker).collect();
        let refusals: Vec<u64> = entries.iter().filter_map(|entry| entry.3).collect();
        assert!(!entries.is_empty() && refusals.len() == entries.len());
        let mut unlogged = report.clone();
        unlogged.recon.blockers.retain(|entry| entry.2 != blocker);
        let behind = |at: &u64| refusals.contains(at);
        unlogged.recon.refusals.retain(|(at, ..)| !behind(at));
        assert_eq!(unlogged.recon.runs, report.recon.runs);
        assert_eq!(unlogged.judged().settles, Verdict::Pass, "{blocker:?}");
        assert_eq!(judged(&unlogged), None, "{blocker:?}");
        assert_eq!(unrun(&unlogged), Some(witness));
        assert_eq!(named(&unlogged), BTreeSet::new(), "{blocker:?}");
        // The log with the blocker's entries of one shard alone, each at its place.
        let shard = entries[0].1;
        let mut one = report.clone();
        let kept =
            |entry: &(u64, u32, Blocker, Option<u64>)| entry.2 != blocker || entry.1 == shard;
        one.recon.blockers.retain(kept);
        assert_eq!(named(&one), BTreeSet::from([shard]), "{blocker:?}");
        let other = Blocker::CensusFull;
        assert_ne!(other, blocker);
        let mut entries = one.recon.blockers.iter_mut();
        let first = entries.find(|entry| (entry.1, entry.2) == (shard, blocker));
        first.expect("the shard's entry").2 = other;
        assert_eq!(named(&one), BTreeSet::new(), "{blocker:?}");
    }
}

/// A control-plane outage defers the attach of its own zone's shards, so the shard that stands for its
/// attach-deferred witness is one the report places in the outage's zone. The passing report places every shard
/// in zone 1, the outage's; the same report with its outage logged for zone 2, which places no shard, holds every
/// `LossUnconfirmed` run and designation it held and reads the witness unreached.
#[test]
fn a_plane_outage_s_deferred_attach_is_of_a_shard_its_zone_places() {
    let plane = passing(&Config::plane_outage(1));
    let deferred = |report: &Report| {
        let witnesses = oracles::plane_witnesses(report);
        let mut named = witnesses.iter().map(|(_, name)| *name);
        assert!(named.any(|name| name == oracles::ATTACH_DEFERRED));
        witnesses.contains(&(true, oracles::ATTACH_DEFERRED))
    };
    let zone = plane.degraded.planes[0].zone;
    let placed = plane.shards.iter().map(|shard| shard.placement.zone.0);
    assert!(placed.clone().all(|of| of == zone));
    assert!(deferred(&plane));
    let mut elsewhere = plane.clone();
    elsewhere.degraded.planes[0].zone = zone + 1;
    assert!(!deferred(&elsewhere));
}

/// The fleet writes a blocker's run and its entry in the blocker log from one status row, so a shard's entries
/// name the blockers of its runs, one entry a run, in the order of the runs. In the store-outage report and in the
/// control-plane report a shard the blocker's run names holds as many entries as runs, blocker by blocker. With a
/// second run of the blocker for that shard at the end of the run and its entry behind the shard's others, the
/// shard's first run still counts. The same report with the first run's entry out, which keeps the later entry of
/// the blocker, and the one with the second run's entry out, which holds a run more than entries, each name the
/// shard for no run. The entries hold no round: the second run alone, moved onto the first run's rounds with its
/// entry kept, names the shard as the first run did, which is the limit of what the two logs bind.
#[test]
fn a_blocker_s_run_counts_only_where_the_shard_s_entries_name_its_runs_one_entry_a_run() {
    let cases = [
        (Config::store_outage(1), Blocker::StoreUnavailable),
        (Config::plane_outage(1), Blocker::LossUnconfirmed),
    ];
    for (config, blocker) in cases {
        let report = passing(&config);
        let named = |report: &Report| oracles::named(report, blocker, 0..u64::MAX);
        let shard = *named(&report).first().expect("a shard the run names");
        let runs = |report: &Report| {
            let runs = report.recon.runs.iter().filter(|run| run.0 == shard);
            runs.map(|run| run.1).collect::<Vec<_>>()
        };
        let entries = |report: &Report| {
            let entries = report.recon.blockers.iter();
            let entries = entries.filter(|entry| entry.1 == shard);
            entries.map(|entry| entry.2).collect::<Vec<_>>()
        };
        assert_eq!(runs(&report), entries(&report), "{blocker:?}");
        let mut first = report.recon.blockers.iter();
        let first = first.position(|entry| (entry.1, entry.2) == (shard, blocker));
        let first = first.expect("the entry of the shard's first run of the blocker");
        // A second run of the blocker for the shard from the run's end on, behind the shard's last run, which
        // ends there when it stood open, and its entry under the log's next sequence.
        let mut again = report.clone();
        let end = again.degraded.end;
        let mut open = again.recon.runs.iter_mut();
        if let Some(run) = open.find(|run| run.0 == shard && run.3.is_none()) {
            run.3 = Some(end);
        }
        again.recon.runs.push((shard, blocker, end, None));
        let next = again.recon.blockers.iter().map(|entry| entry.0).max();
        let next = next.expect("an entry") + 1;
        again.recon.blockers.push((next, shard, blocker, None));
        assert_eq!(runs(&again), entries(&again), "{blocker:?}");
        assert!(named(&again).contains(&shard), "{blocker:?}");
        let mut retained = again.clone();
        retained.recon.blockers.remove(first);
        assert!(!named(&retained).contains(&shard), "{blocker:?}");
        let mut added = again.clone();
        added.recon.blockers.pop();
        assert!(!named(&added).contains(&shard), "{blocker:?}");
        // The two logs share no round and no sequence, so a run reads as it did wherever its rounds lie. With the
        // second run and its entry alone of the shard's runs and entries of the blocker, the run holds no tick and
        // names the shard for nothing; moved onto the rounds of the shard's first run of the blocker, with its
        // entry as it was, it names the shard as that run did.
        let of_blocker = |of: (u32, Blocker)| of == (shard, blocker);
        let mut first = report.recon.runs.iter();
        let first = first.find(|run| of_blocker((run.0, run.1)));
        let &(.., from, to) = first.expect("the shard's first run of the blocker");
        let mut late = again.clone();
        let second = late.recon.runs.pop().expect("the second run");
        let entry = late.recon.blockers.pop().expect("its entry");
        late.recon.runs.retain(|run| !of_blocker((run.0, run.1)));
        late.recon
            .blockers
            .retain(|entry| !of_blocker((entry.1, entry.2)));
        late.recon.runs.push(second);
        late.recon.blockers.push(entry);
        assert_eq!(runs(&late), entries(&late), "{blocker:?}");
        assert!(!named(&late).contains(&shard), "{blocker:?}");
        let mut moved = late.clone();
        let run = moved.recon.runs.last_mut().expect("the second run");
        (run.2, run.3) = (from, to);
        assert!(named(&moved).contains(&shard), "{blocker:?}");
    }
}

/// A status row of a shard is one of a tick of its own zone's loop. The control-plane report on a shape of two
/// zones, with its reconciler's ticks under zone 1's loop there, keeps the attach-deferred witness. With the ticks
/// inside the outage unactuated, a copy of each, actuated, with no plan and no request, that names zone 2 under
/// zone 2's loop and lists zone 1's shards carries no row of them, and the witness is unreached; the same copies
/// under zone 1's loop carry the rows.
#[test]
fn a_status_row_of_a_shard_is_one_of_a_tick_of_its_own_zone_s_loop() {
    let plane = passing(&Config::plane_outage(1));
    let shape = plane.config.shape;
    assert_eq!((shape.zones, shape.reconcilers), (1, 1));
    let row = &plane.degraded.planes[0];
    let down = row.fired..row.healed.expect("the heal");
    let deferred = |report: &Report| {
        let witnesses = oracles::plane_witnesses(report);
        witnesses.contains(&(true, oracles::ATTACH_DEFERRED))
    };
    let mut wide = plane.clone();
    wide.config.shape.zones = 2;
    let first = wide.config.shape.members();
    for tick in &mut wide.degraded.ticks {
        assert_eq!((tick.actor, tick.zone), (reconciler(), row.zone));
        tick.actor = first;
    }
    assert!(deferred(&wide));
    // The ticks inside the outage unactuated, and their copies under `actor`, naming `zone`.
    let rows = |(actor, zone): (u32, u16)| {
        let mut forged = wide.clone();
        let mut copies = Vec::new();
        let inside = |tick: &&mut Tick| down.contains(&tick.round);
        for tick in forged.degraded.ticks.iter_mut().filter(inside) {
            tick.actuated = false;
            copies.push(Tick {
                actor,
                zone,
                actuated: true,
                steps: Vec::new(),
                sent: Vec::new(),
                ..tick.clone()
            });
        }
        assert!(!copies.is_empty());
        forged.degraded.ticks.extend(copies);
        forged
    };
    assert!(!deferred(&rows((first + 1, row.zone + 1))));
    assert!(deferred(&rows((first, row.zone))));
}

/// A drawn-cycles report is read against its root's draw only under a shape a run plays. A run checks its shape and
/// its scenario's admission of that shape before its first draw, and `Topology::draw` panics on a shape the check
/// refuses: past a fixed layout's last host, or with no partition under a drawn placing. Root 1's passing report on
/// `large` fails [`oracles::UNSCRIPTED`] at the refusal, with no draw: under seven hosts a zone, which `Shape::check`
/// alone refuses, and under a drawn placing of the layout's counts, which the scenario's admission alone refuses.
/// Under no partition of a drawn placing, which each of the two refuses, it fails the rule as well. The end faults
/// of the report under seven hosts a zone read no episode, since their script comes from the same checked draw.
#[test]
fn a_drawn_cycles_report_of_a_shape_no_run_plays_fails_the_unscripted_rule_ahead_of_any_draw() {
    use super::bounds::Refused;
    let report = run_shared(&Config::large(1)).expect("a run inside the limits");
    assert_eq!(judged(&report), None);
    let reshaped = |edit: &dyn Fn(&mut Shape)| {
        let mut altered = report.clone();
        edit(&mut altered.config.shape);
        altered
    };
    let refusals = |report: &Report| {
        let shape = &report.config.shape;
        (shape.check(), report.config.scenario.admits(shape))
    };
    // `large` places six hosts a zone, and the scenario admits a zone of up to its detectors' bound of hosts.
    let hosts = reshaped(&|shape| shape.hosts = 7);
    let layout = Refused::Placing(Placing::Large);
    assert_eq!(refusals(&hosts), (Err(layout), Ok(())));
    let at = "the shape is refused: Placing(Large)".to_owned();
    assert_eq!(failed_at(&hosts), (oracles::UNSCRIPTED, at));
    assert_eq!(hosts.end_faults(), oracles::EndFaults::default());
    // A drawn placing takes any counts within the limits, and the drawn cycles run on `large` alone.
    let placing = reshaped(&|shape| shape.placing = Placing::Drawn);
    assert_eq!(refusals(&placing), (Ok(()), Err(Refused::Zones(2))));
    let at = "the scenario refuses the shape: Zones(2)".to_owned();
    assert_eq!(failed_at(&placing), (oracles::UNSCRIPTED, at));
    let partitions = reshaped(&|shape| {
        shape.placing = Placing::Drawn;
        shape.partitions = 0;
    });
    let refused = (Err(Refused::Partitions(0)), Err(Refused::Zones(2)));
    assert_eq!(refusals(&partitions), refused);
    assert_eq!(judged(&partitions), Some(oracles::UNSCRIPTED));
    let mut wide = reshaped(&|shape| shape.reconcilers = 2);
    assert_eq!(refusals(&wide), (Ok(()), Ok(())));
    wide.config = wide.config.hostile(Plant::WideCap, 0);
    let at = "the scenario refuses the shape: Reconcilers(3)".to_owned();
    assert_eq!(failed_at(&wide), (oracles::UNSCRIPTED, at));
}
