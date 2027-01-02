use std::collections::BTreeSet;

use super::hosts::{self, Scenario};
use super::oracles::{self, Admission, Admitted};
use super::reconcile::Refused;
use super::volume_tests::{entered, passing, provisions_nothing};
use super::*;
use crate::failover::zone_loop::status::Blocker;
use crate::net::ownership::Shard;

const H0: u64 = 1001;
const H3: u64 = 1004;
/// The shards of zone 1, the zone the zone scenarios stop.
const DOWN: [u32; 6] = [1, 2, 3, 4, 5, 6];

/// The zone-loss case on root 1, which `run_shared` runs once for the tests that read it.
fn loss_on_root_1() -> Report {
    passing(&Config::zone_loss(1))
}

/// Zone 2 kept its boot tenures, owners and records through the outage, and served every GET drawn for it. `drawn`
/// is the least count of those GETs: the outage's episode and the return's episode each draw the configured
/// requests among zone 2's shards alone, since no shard of zone 1 serves then.
fn other_zone_untouched(report: &Report, drawn: std::ops::RangeInclusive<u32>) {
    let zones = &report.zones;
    assert_eq!(
        (&zones.other_moved, &zones.other_censuses),
        (&vec![], &vec![])
    );
    let (mut served, mut offered) = (0, 0);
    for shard in &report.shards[DOWN.len()..] {
        let at = shard.placement.shard.get();
        assert_eq!(
            shard.recoveries.len(),
            1,
            "shard {at} keeps its boot tenure"
        );
        assert_eq!(
            shard.neighbour.served, shard.neighbour.offered,
            "shard {at}"
        );
        assert_eq!(entered(report, at), [], "shard {at}");
        let (_, versions) = &report.evidence.histories[at as usize - 1];
        let owners: BTreeSet<u64> = versions.iter().map(|record| record.owner.get()).collect();
        assert_eq!(owners.len(), 1, "shard {at}");
        served += shard.neighbour.served;
        offered += shard.neighbour.offered;
    }
    assert_eq!(served, offered);
    assert!(drawn.contains(&offered), "{offered} GETs drawn for zone 2");
    assert_eq!(report.verdicts.untouched, Verdict::Pass);
}

/// Each of the six returning owners restarted at its shard's next attempt, swept its seven retained objects outside
/// the acknowledged INVALIDATE, acknowledged a FILL and an INVALIDATE, and was judged by the fence check.
fn six_owners_returned_warm(report: &Report) {
    let zones = &report.zones;
    let shards: BTreeSet<u32> = zones.restarts.iter().map(|(shard, ..)| *shard).collect();
    assert_eq!(shards, BTreeSet::from(DOWN));
    assert_eq!((zones.restarts.len(), zones.acknowledged), (6, 6));
    for &(shard, host, tenure, from) in &zones.restarts {
        let report_of = &report.shards[shard as usize - 1];
        let recoveries = &report_of.recoveries;
        let last = recoveries.last().expect("the returning tenure");
        let before = &recoveries[recoveries.len() - 2];
        assert_eq!(
            (last.tenure, last.host.get()),
            (tenure, host),
            "shard {shard}"
        );
        assert_eq!(
            tenure.a,
            before.tenure.a + 2,
            "shard {shard} bumps its attempt"
        );
        assert_eq!(last.sweep, Some((7, 7)), "shard {shard} loads warm");
        assert_eq!(u64::from(report_of.attempts) * 2, tenure.a, "shard {shard}");
        let first = (report.evidence.admissions.iter())
            .find(|of| of.shard.get() == shard && of.tenure == tenure)
            .expect("the returning tenure's first admission");
        assert_eq!(first.admitted, Admitted::Hit, "shard {shard}");
        assert_eq!(
            tenure.a,
            (u64::from(from) + 1) * 2,
            "shard {shard} is one attempt above the record its restart read"
        );
        // The stamp is taken when the first hit's GET is sent: each page then holds its fence commit as its last
        // version, and the tenure's INVALIDATE commits one more version on its page afterwards.
        let (_, pages) = &report.evidence.fences[shard as usize - 1];
        let commits = oracles::fence_commits(pages, tenure);
        let stamped: Vec<Option<usize>> = first.pages.iter().copied().map(Some).collect();
        assert_eq!(stamped, commits, "shard {shard}");
        let later: usize = pages.iter().map(Vec::len).sum();
        assert!(later > first.pages.iter().sum(), "shard {shard}");
    }
    assert_eq!(
        report.hosts.stale_hits, 0,
        "no acknowledged INVALIDATE is lost"
    );
    assert_eq!(report.verdicts.fenced, Some(Verdict::Pass));
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
}

/// The `az` topology passes the shape check with ten hosts: zone 1 holds `small` and zone 2 `tiny` on its own four
/// hosts. The no-fault sibling settles with one census per zone, eight entries in all, no restart after boot, and
/// a first admission judged for each of the eight boot tenures.
#[test]
fn az_places_small_and_tiny_in_two_zones_and_settles_with_no_fault() {
    let config = Config::az_settle(1);
    assert_eq!(config.shape.check(), Ok(()));
    assert_eq!(config.shape.members(), 10);
    az_settles_with_no_fault_on(1);
    let mut misplaced = config.shape;
    misplaced.shards = 6;
    let refused = bounds::Refused::Placing(topology::Placing::Az);
    assert_eq!(misplaced.check(), Err(refused));
}

/// The no-fault run on `az` on `root`: the fixed placement, one census per zone with eight entries in all, no restart
/// after boot, no takeover and no crash, a first admission judged for each of the eight boot tenures, and nothing
/// provisioned.
fn az_settles_with_no_fault_on(root: u64) {
    let report = passing(&Config::az_settle(root));
    let placed: Vec<(u16, u64, u64)> = (report.shards.iter())
        .map(|shard| {
            (
                shard.placement.zone.0,
                shard.owner.get(),
                shard.standby.get(),
            )
        })
        .collect();
    let small = [
        (1, 1001, 1004),
        (1, 1001, 1004),
        (1, 1001, 1006),
        (1, 1004, 1001),
        (1, 1003, 1006),
        (1, 1005, 1002),
    ];
    assert_eq!(placed[..6], small);
    assert_eq!(placed[6..], [(2, 2001, 2002), (2, 2004, 2003)]);
    assert_eq!(report.evidence.censuses, [6, 2]);
    assert_eq!(report.evidence.census_entries, 8);
    assert_eq!(report.zones, zones::ZoneLog::default());
    assert_eq!(report.recon.blockers, []);
    assert!(
        report
            .shards
            .iter()
            .all(|shard| shard.recoveries.len() == 1)
    );
    assert_eq!(report.verdicts.fenced, Some(Verdict::Pass));
    assert_eq!(report.evidence.admissions.len(), 8);
    assert_eq!((report.takeovers, report.crashes), (0, 0));
    provisions_nothing(&report);
}

/// The coverage pages of the returning tenures, each counted from its first admitted operation's page counts.
fn returning_pages(report: &Report) -> usize {
    let admissions = report.evidence.admissions.iter();
    let pages = |shard: u32, tenure| {
        let admitted = admissions
            .clone()
            .find(|of| of.shard.get() == shard && of.tenure == tenure);
        admitted.map_or(0, |of| of.pages.len())
    };
    let restarts = report.zones.restarts.iter();
    restarts
        .map(|&(shard, _, tenure, _)| pages(shard, tenure))
        .sum()
}

/// HOST-LOSS-KEEPS-VOLUME: every host of zone 1 stops while the store and both reconcilers stay
/// up. No takeover starts in zone 1, its six shards carry `NoEligibleHost` entered from the loop's status rows, and
/// the outage writes no shard record, volume record or receipt for zone 1 and calls no provider. Zone 2's records,
/// census and tenures stay as they were and its GETs settle. On return each owner restarts by an attempt bump,
/// commits its last coverage fence before its first admitted operation and serves its retained set warm, in an
/// order the run's decisions draw.
#[test]
fn a_lost_zone_keeps_its_volumes_under_a_blocker_and_each_owner_returns_fenced_and_warm() {
    keeps_its_volumes_and_returns_fenced_and_warm(&loss_on_root_1());
}

/// The checks of the zone-loss case on one run; the scheduled case runs root 2.
fn keeps_its_volumes_and_returns_fenced_and_warm(report: &Report) {
    let zones = &report.zones;
    assert_eq!(zones.down, DOWN);
    assert!(zones.returned);
    assert_eq!(zones.unplaced, DOWN);
    assert_eq!((zones.down_writes, zones.down_calls), (0, 0));
    assert!(zones.down_ends.is_empty(), "{:?}", zones.down_ends);
    for shard in DOWN {
        let entered = entered(report, shard);
        assert!(
            entered.contains(&Blocker::NoEligibleHost),
            "shard {shard}: {entered:?}"
        );
        let refused = report.recon.refusals.iter();
        let backing = refused.filter(|(_, of, _)| *of == shard);
        let named = |(_, _, refused): &&(u64, u32, Refused)| {
            matches!(refused, Refused::Status(_, Blocker::NoEligibleHost))
        };
        assert!(backing.into_iter().any(|entry| named(&entry)));
    }
    assert_eq!((report.takeovers, report.hosts.nominations), (0, 0));
    assert_eq!((report.crashes, report.hosts.host_losses), (6, 6));
    assert_eq!(report.evidence.losses.host_shards(), DOWN);
    assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
    provisions_nothing(report);
    other_zone_untouched(report, 4..=4);
    six_owners_returned_warm(report);
    assert!(zones.deposed.is_empty());
    assert_eq!(
        zones.fence_writes,
        returning_pages(report),
        "one fence write for each coverage page of each returning tenure"
    );
    let settled_in = zones
        .settled_in
        .expect("every returned shard served with a standby");
    assert!(
        settled_in <= reconcile::REPAIR_SETTLE_ROUNDS,
        "{settled_in}"
    );
    let printed = report.lines().join("\n");
    let tally = format!(" fence-writes {} ", zones.fence_writes);
    assert!(printed.contains(&tally), "{printed}");
    let settled = report.evidence.settled.iter();
    assert!(
        settled
            .into_iter()
            .all(|shard| shard.served && shard.blocker.is_none())
    );
    assert_eq!(report.verdicts.settles, Verdict::Pass);
}

/// LOSS-NEEDS-EVIDENCE: while zone 1 is down the control plane reports each of its volumes impaired.
/// `Reconciler::replacement` retains each one, the shard carries `VolumeImpaired`, and nothing is provisioned. The
/// return is the zone-loss case's.
#[test]
fn impaired_evidence_for_a_down_zone_retains_every_volume_and_provisions_nothing() {
    let report = passing(&Config::zone_impaired(1));
    assert_eq!(report.volumes.retained, 6);
    assert_eq!(report.zones.impaired, DOWN);
    for shard in DOWN {
        assert!(entered(&report, shard).contains(&Blocker::VolumeImpaired));
        let refused = report.recon.refusals.iter();
        let retained = refused.filter(|(_, of, r)| {
            *of == shard && matches!(r, Refused::Status(_, Blocker::VolumeImpaired))
        });
        assert_eq!(retained.count(), 1, "shard {shard}");
    }
    assert_eq!((report.zones.down_writes, report.zones.down_calls), (0, 0));
    assert_eq!(report.takeovers, 0);
    assert!(report.zones.down_ends.is_empty());
    provisions_nothing(&report);
    other_zone_untouched(&report, 4..=4);
    six_owners_returned_warm(&report);
}

/// One owner per tenure: H3 crashes and H0 takes s3 over before the zone stops. On return H3's role read of s3 names
/// it unnamed under a record that names H0, so its incarnation waits and serves nothing, and H0 restarts s3 at the
/// next attempt.
#[test]
fn a_returning_host_whose_record_names_another_owner_waits_unnamed_and_serves_nothing() {
    let report = passing(&Config::zone_deposed(1));
    let zones = &report.zones;
    let [(shard, host, check, attempts)] = &zones.deposed[..] else {
        panic!("one deposed host: {:?}", zones.deposed);
    };
    assert_eq!((*shard, *host, check.as_str()), (4, H3, "Unnamed"));
    // H0's takeover left the record at attempt 6, and H0's restart on return raises it to 7.
    assert!([6, 7].contains(attempts), "{attempts}");
    assert_eq!(report.takeovers, 1);
    let activations = report.evidence.activations.iter();
    let by_h3: Vec<Tenure> = activations
        .filter(|(shard, _, host, _)| shard.get() == 4 && host.get() == H3)
        .map(|(_, tenure, _, _)| *tenure)
        .collect();
    assert_eq!(
        by_h3,
        [Tenure { g: 3, a: 10 }],
        "H3 activated its boot tenure alone"
    );
    let returned = zones.restarts.iter().find(|(shard, ..)| *shard == 4);
    assert_eq!(returned, Some(&(4, H0, Tenure { g: 3, a: 14 }, 6)));
    let s3 = &report.shards[3].recoveries;
    let hosts: Vec<u64> = s3.iter().map(|recovered| recovered.host.get()).collect();
    assert_eq!(hosts, [H3, H0, H0]);
    assert_eq!((zones.down_writes, zones.down_calls), (0, 0));
    assert!(zones.down_ends.is_empty(), "{:?}", zones.down_ends);
    let [Some(crashed), Some(stopped)] = report.hosts.fired[..] else {
        panic!("H3's crash and the zone's stop: {:?}", report.hosts.fired);
    };
    let released: Vec<(u32, u64)> = (report.recon.outcomes.iter())
        .filter_map(|row| {
            use crate::failover::zone_loop::plan::Step;
            match row.step {
                Step::ReleaseAttach { shard, host } if host.get() == H3 && row.advanced() => {
                    Some((shard.get(), row.round))
                }
                _ => None,
            }
        })
        .collect();
    let shards: BTreeSet<u32> = released.iter().map(|(shard, _)| *shard).collect();
    let inside = released.iter().filter(|(_, round)| *round >= stopped);
    assert!(
        zones.down_releases == inside.count() && shards == BTreeSet::from([1, 2, 4]),
        "the loop releases H3's ended attaches on its three shards, and the outage counts the ones from the round \
         of the zone's stop on: it opens at round {stopped}: H0's \
         takeover of s3 waits for the fence's mark of H3's entry, and the zone stops once H0 recovered s3: \
         {released:?}"
    );
    let healed = crashed + super::zones::DEPOSED_DOWN_ROUNDS;
    assert!(
        stopped < healed && healed < stopped + super::zones::ZONE_DOWN_ROUNDS,
        "H3's crash at round {crashed} heals at round {healed}, inside the outage that opens at round {stopped} behind \
         H0's takeover of s3 and its wait for the fence's mark, so H3 returns with its zone"
    );
    provisions_nothing(&report);
    other_zone_untouched(&report, 4..=8);
    six_owners_returned_warm(&report);
}

/// The deposed-owner guard's fast witness: the zone-loss run's log altered so that s2's returning host is named
/// deposed with the `Restarted` check, as under plant `ForeignPreRead` (code 96), fails DEPOSED_SERVED by name. The
/// scheduled case runs the live control ([`foreign_pre_read_on`]) on root 1.
#[test]
fn a_zone_log_naming_the_returning_host_deposed_fails_deposed_served() {
    let rule = "a deposed host served after its zone returned";
    assert_eq!(rule, hosts::DEPOSED_SERVED);
    let report = passing(&Config::zone_loss(1));
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    let mut deposed = report.clone();
    let (_, host, ..) = *(report.zones.restarts.iter())
        .find(|(shard, ..)| *shard == 3)
        .expect("s2's returning restart");
    let restarted = super::zones::RESTARTED.to_owned();
    (deposed.zones.deposed).push((3, host, restarted, 0));
    assert_eq!(hosts::expected(&deposed).rule(), Some(rule));
}

/// The live control on `root`: under plant `ForeignPreRead` the returning restart of s2 reads its pre-read record with
/// another host named owner while its incarnation acquires a tenure. `Fleet::restart_by` drops that tenure unserved,
/// the zone log names the host deposed with the `Restarted` check, and the zone outcome fails DEPOSED_SERVED by name;
/// s2 keeps no recovery by its returning owner, and its activations hold no tenure past the boot one.
fn foreign_pre_read_on(root: u64) {
    let report = run(&Config::zone_loss(root).hostile(Plant::ForeignPreRead, 2))
        .expect("a run inside the limits");
    assert!(report.planted);
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(hosts::DEPOSED_SERVED),
        "{}",
        report.summary()
    );
    let deposed: Vec<_> = (report.zones.deposed.iter())
        .map(|(shard, _, check, _)| (*shard, check.as_str()))
        .collect();
    assert_eq!(deposed, [(3, super::zones::RESTARTED)]);
    let activated = (report.evidence.activations.iter()).filter(|(shard, ..)| shard.get() == 3);
    assert_eq!(activated.count(), 1, "the boot tenure alone");
    assert_eq!(
        report.shards[2].recoveries.len(),
        1,
        "the boot recovery alone"
    );
}

/// Plant `ForeignPreRead` acts on a returning restart whose incarnation acquires a tenure, of the shard at its
/// index, and on no other. On a started host-loss fleet under the plant at cell 3, cell 3's restart by its seeded
/// owner as a returning host reads its pre-read record with another host named owner: `Fleet::restart_by` drops the
/// acquired tenure and the run is planted. Each other case alters one condition, rises with its tenure or holds as
/// the unplanted restart does, and leaves the run unplanted: the same restart after a loss that is no return, which
/// `Fleet::restart_named` and a refusal's rerun start and whose `Restarted` they discard; the returning restart of
/// cell 3 under the plant at cell 2; and the returning restart whose bump times out, which acquires no tenure.
#[test]
fn the_foreign_pre_read_plant_acts_on_a_returning_restart_that_acquires_a_tenure_and_no_other() {
    use super::volumes::Restarted;
    use crate::storage::store::sim::Arm;
    let at = 3;
    // Cell 3's restart by its seeded owner under the plant at cell `planted`, and whether the run reads planted.
    let restarted = |planted: u32, returned: bool, timeout: bool| {
        let config = Config::host_loss(1).hostile(Plant::ForeignPreRead, planted);
        let _inline = Inline::set();
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.start_hosts();
        fleet.draws = Some(draws);
        let member = fleet.cells[at].placement.owner;
        if timeout {
            let timeout = Arm::Timeout { commit: false };
            let mut store = fleet.faults.store.borrow_mut();
            store.arm_write(member as u32, timeout);
        }
        let grounds = [Grounds::shared(fleet.share_on(member))];
        let pools = [Pools::new(&grounds[0])];
        let mut slots = Slots {
            grounds: &grounds,
            pools: &pools,
            members: vec![member],
            used: vec![false],
        };
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let restarted = fleet.restart_by(&mut live, &mut slots, (at, true, returned), member);
        (
            restarted.expect("a restart that stops on no wait"),
            fleet.planted,
        )
    };
    let dropped = restarted(at as u32, true, false);
    assert!(
        matches!(dropped, (Restarted::Deposed { check: None, .. }, true)),
        "a returning restart under the plant drops its acquired tenure"
    );
    let no_return = restarted(at as u32, false, false);
    assert!(
        matches!(no_return, (Restarted::Rising, false)),
        "a restart that is no return rises under the plant"
    );
    let elsewhere = restarted(2, true, false);
    assert!(
        matches!(elsewhere, (Restarted::Rising, false)),
        "a returning restart rises under the plant at another shard"
    );
    let held = restarted(at as u32, true, true);
    assert!(
        matches!(held, (Restarted::Held, false)),
        "a returning restart that acquires no tenure holds as it does unplanted"
    );
}

/// When the shard record names another owner, both role-read outcomes of the returning host leave the cell
/// unblocked. `zones::deposed` accepts the logged check when the role read succeeds and rejects it when the read
/// fails.
#[test]
fn a_returning_hosts_failed_role_read_under_another_owners_record_leaves_the_cell_unblocked() {
    let returned = |stopped: bool| {
        let config = Config::zone_deposed(1);
        let mut draws = Draws::record(config.root);
        let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
        let mut fleet = seeded.expect("a recorded topology");
        fleet.start_hosts();
        let at = 3;
        let member = fleet.cells[at].placement.owner;
        // The write models a completed takeover by the successor before the former owner returns.
        let members = &fleet.topology.members;
        let successor = members[(member + 1) % members.len()].host;
        let key = Key::Shard(fleet.cells[at].placement.shard);
        let item = (fleet.store.0.borrow().current(&key).cloned()).expect("a stored shard record");
        let before = fleet.record_now(at);
        let taken = ShardRecord {
            owner: successor,
            attempts: before.attempts + 1,
            ..before
        };
        let write = Write::Exact {
            expect: item.version,
            value: taken.encode(),
        };
        let committed = Store::write(&mut fleet.store.clone(), &key, &write);
        assert!(matches!(committed, Outcome::Committed(_)));
        if stopped {
            let mut store = fleet.faults.store.borrow_mut();
            store.outage(Some(member as u32), 0, u64::MAX);
        }
        let grounds = [Grounds::shared(fleet.share(at))];
        let pools = [Pools::new(&grounds[0])];
        let mut slots = Slots {
            grounds: &grounds,
            pools: &pools,
            members: vec![member],
            used: vec![false],
        };
        let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let returning = fleet.restart_returned(&mut live, &mut slots, (at, member));
        returning.expect("a return that stops on no wait");
        assert_eq!(slots.used, [false]);
        let cell = &fleet.cells[at];
        let state = (cell.blocked, cell.blockers.clone(), cell.flip_requests);
        (fleet.zone_log.deposed.clone(), state, taken.attempts)
    };

    let unchanged = (false, Vec::new(), 0);
    let (deposed, cell, attempts) = returned(false);
    let [(shard, host, check, read)] = &deposed[..] else {
        panic!("one deposed host: {deposed:?}");
    };
    assert_eq!((*shard, *host, *read), (4, H3, attempts));
    assert!(super::zones::deposed(check), "{check}");
    assert_eq!(cell, unchanged);

    let (deposed, cell, attempts) = returned(true);
    let [(shard, host, check, read)] = &deposed[..] else {
        panic!("one deposed host: {deposed:?}");
    };
    assert_eq!((*shard, *host, *read), (4, H3, attempts));
    assert!(!super::zones::deposed(check), "{check}");
    assert_eq!(cell, unchanged);
}

/// `zones::deposed` depends on the `Debug` text in a returning host's check, so the cases format production values.
#[test]
fn the_deposed_witness_accepts_a_waiting_role_and_a_deposed_refusal_alone() {
    use crate::failover::report::RecoveryCheck;
    use crate::failover::retire::Target;
    use crate::host::Role;
    use crate::net::ownership::ShardGeneration;
    use crate::storage::store::StoreError;

    let target = Target {
        generation: ShardGeneration::new(3).unwrap(),
        owner: Host::new(H0).unwrap(),
        attempts: 6,
    };
    let named = |check: &dyn std::fmt::Debug| format!("{check:?}");
    for witness in [
        named(&Role::Unnamed),
        named(&Role::Standby { target }),
        named(&RecoveryCheck::Deposed),
    ] {
        assert!(super::zones::deposed(&witness), "{witness}");
    }
    for other in [
        super::zones::RESTARTED.to_owned(),
        named(&Role::Restart),
        named(&Role::Retired),
        named(&RecoveryCheck::NotHolding),
        named(&StoreError::Unavailable),
    ] {
        assert!(!super::zones::deposed(&other), "{other}");
    }
}

/// Control of the fence-before-admission check, over the zone-loss run's report: the stamp of s2's first returning
/// tenure's first admitted operation altered to zero commits on every page, as plant `EarlyAdmission` writes it, fails
/// the check by its rule naming the shard and the credit with it, and the unaltered run passes. The scheduled case
/// runs the live plant ([`early_admission_live`]) on root 1.
#[test]
fn control_an_admission_logged_ahead_of_its_fence_fails_fence_before_admission() {
    let rule = "a tenure admitted an operation before its last coverage fence commit";
    let sibling = &loss_on_root_1();
    assert_eq!(sibling.verdicts.fenced, Some(Verdict::Pass));
    assert_eq!(sibling.credit(), Verdict::Pass);
    let mut early = sibling.clone();
    let returned = (sibling.zones.restarts.iter()).find(|(shard, ..)| *shard == 3);
    let &(_, _, tenure, _) = returned.expect("s2's returning restart");
    let admissions = early.evidence.admissions.iter_mut();
    let mut stamped = admissions.filter(|of| of.shard.get() == 3 && of.tenure == tenure);
    let admission = stamped
        .next()
        .expect("the returning tenure's first admission");
    admission.pages.iter_mut().for_each(|count| *count = 0);
    let at = format!("shard 3 tenure {tenure:?} {:?}", admission.admitted);
    let fenced =
        oracles::fenced_before_admission(&early.evidence.fences, &early.evidence.admissions);
    let failed = Verdict::Fail(rule, at);
    assert_eq!(fenced, failed.clone());
    early.verdicts.fenced = Some(fenced);
    assert_eq!(early.credit(), failed);
}

/// The live `EarlyAdmission` control on root 1: the log of one returning tenure's first admitted operation is
/// moved ahead of its fence commits, and the run fails by the check's rule naming the shard, with the six returning
/// tenures judged.
fn early_admission_live() {
    let rule = oracles::FENCE_ORDER;
    let config = Config::zone_loss(1).hostile(Plant::EarlyAdmission, 2);
    let report = run(&config).expect("a run inside the limits");
    assert!(report.planted);
    let at = "shard 3 tenure Tenure { g: 3, a: 12 } Hit".to_owned();
    let failed = Verdict::Fail(rule, at);
    assert_eq!(report.verdicts.fenced, Some(failed.clone()));
    assert_eq!(report.credit(), failed);
    assert_eq!(report.zones.restarts.len(), 6);
    let judged = (report.zones.restarts.iter()).filter(|&&(shard, _, tenure, _)| {
        let admissions = report.evidence.admissions.iter();
        admissions
            .into_iter()
            .any(|of| of.shard.get() == shard && of.tenure == tenure)
    });
    assert_eq!(judged.count(), 6, "fence-before-admission checked");
}

/// The check takes a tenure's fence commit on a page as the first version carrying its session. It passes an
/// admission at or after every page's fence commit, a later coverage write of the tenure included, fails an admission
/// before one page's fence commit, a page the tenure never fenced, a page count that differs and an unknown shard,
/// and reads a run with no admission `Unrun`.
#[test]
fn the_fence_check_fails_an_early_admission_by_name_and_reads_no_admission_unrun() {
    let order = "a tenure admitted an operation before its last coverage fence commit";
    let shard = Shard::new(1).unwrap();
    let tenure = Tenure { g: 3, a: 12 };
    let (old, own) = ((3 << 32) | 10, (3 << 32) | 12);
    let fences = vec![(shard, vec![vec![old, own, own], vec![old, old, own]])];
    let admitted = |pages: Vec<usize>| {
        vec![Admission {
            shard,
            tenure,
            admitted: Admitted::Fill,
            pages,
        }]
    };
    let judge = |admissions: &[Admission]| oracles::fenced_before_admission(&fences, admissions);
    assert_eq!(
        oracles::fence_commits(&fences[0].1, tenure),
        [Some(2), Some(3)]
    );
    assert_eq!(judge(&admitted(vec![2, 3])), Verdict::Pass);
    assert_eq!(judge(&admitted(vec![3, 3])), Verdict::Pass);
    let early = judge(&admitted(vec![2, 2]));
    let at = "shard 1 tenure Tenure { g: 3, a: 12 } Fill".to_owned();
    assert_eq!(early, Verdict::Fail(order, at));
    assert_eq!(judge(&admitted(vec![1, 3])).rule(), Some(order));
    assert_eq!(judge(&admitted(vec![3])).rule(), Some(order));
    let mut unfenced = admitted(vec![3, 3]);
    unfenced[0].tenure = Tenure { g: 3, a: 14 };
    assert_eq!(judge(&unfenced).rule(), Some(order));
    let mut elsewhere = admitted(vec![3, 3]);
    elsewhere[0].shard = Shard::new(2).unwrap();
    assert_eq!(judge(&elsewhere).rule(), Some(order));
    assert_eq!(
        judge(&[]),
        Verdict::Unrun("no tenure admitted an operation")
    );
}

/// Each required outcome of a zone scenario fails by its own rule when the run's log is altered, and each witness
/// reads `Unrun` when the log lacks it.
#[test]
fn each_zone_outcome_fails_by_its_rule_and_a_missing_witness_reads_unrun() {
    let legal = &loss_on_root_1();
    assert_eq!(hosts::expected(legal), Verdict::Pass);
    let judged = |edit: fn(&mut Report)| {
        let mut report = legal.clone();
        edit(&mut report);
        hosts::expected(&report)
    };
    let rule = |edit| judged(edit).rule();
    let down_write = "a zone with every host stopped took a shard-record or receipt commit, a volume-record commit other than one non-role entry's end, or a create, attach or detach request";
    let other_zone =
        "a zone loss changed another zone's shard record, volume record, census or tenure";
    let no_bump = "a returning owner restarted without an attempt bump";
    let cold = "a returning owner did not serve its retained set warm";
    let deposed_served = "a deposed host served after its zone returned";
    assert_eq!(rule(|r| r.zones.down_writes = 1), Some(down_write));
    assert_eq!(rule(|r| r.zones.down_calls = 1), Some(down_write));
    assert_eq!(
        rule(|r| r.zones.down_requests = [1, 0, 0]),
        Some(down_write)
    );
    assert_eq!(
        rule(|r| r.zones.down_requests = [0, 1, 0]),
        Some(down_write)
    );
    assert_eq!(
        rule(|r| r.zones.down_requests = [0, 0, 1]),
        Some(down_write)
    );
    assert_eq!(rule(|r| r.zones.other_moved.push(7)), Some(other_zone));
    assert_eq!(rule(|r| r.zones.other_censuses.push(2)), Some(other_zone));
    // The tenure and its recovery stay as the run left them, and the record the restart read already held the
    // tenure's attempt.
    assert_eq!(rule(|r| r.zones.restarts[0].3 += 1), Some(no_bump));
    assert_eq!(rule(|r| r.zones.restarts[0].3 -= 1), Some(no_bump));
    assert_eq!(rule(|r| r.zones.restarts[0].2.a += 2), Some(no_bump));
    let chilled = |r: &mut Report| {
        let shard = r.zones.restarts[0].0 as usize;
        r.shards[shard - 1].recoveries.last_mut().unwrap().sweep = Some((7, 6));
    };
    assert_eq!(rule(chilled), Some(cold));
    assert_eq!(legal.zones.restarts.len(), 6);
    for &(shard, _, tenure, _) in &legal.zones.restarts {
        let returned = shard as usize - 1;
        let versions = &legal.evidence.histories[returned].1;
        let seeded = versions[0].checkpoint.expect("a seeded checkpoint");
        let own = crate::failover::records::NamedCheckpoint {
            slot: 1,
            session: super::degraded::fence_of(tenure),
            capture: 1,
            units: 2,
        };
        let named: Vec<_> = versions.iter().map(|version| version.checkpoint).collect();
        let published = named.iter().position(|named| *named == Some(own));
        let published = published.expect("the restart's first capture, published at its open");
        assert!(
            named[..published]
                .iter()
                .all(|named| *named == Some(seeded))
        );
        assert!(named[published..].iter().all(|named| *named == Some(own)));
        // The seeded capture landed at zero, below the store version of the record's first version.
        let stored = &legal.evidence.shard_versions[returned].1;
        assert!(stored[0] > 0, "the record's first store version");
        let captures = &legal.evidence.captures[returned];
        assert_eq!(captures.len(), 2, "shard {shard}: {captures:?}");
        assert_eq!(captures[0], (seeded, 8, Some(0)));
        let (of, entries, landed) = captures[1];
        assert_eq!(
            (of, entries),
            (own, 7),
            "shard {shard}: the eight seeded entries less object 1, whose INVALIDATE the boot tenure acknowledged"
        );
        assert!(
            landed.is_some_and(|landed| landed < stored[published]),
            "shard {shard}: the capture's units landed ahead of its Publish"
        );
    }
    let emptied = |r: &mut Report| {
        let shard = r.zones.restarts[0].0 as usize;
        r.shards[shard - 1].recoveries.last_mut().unwrap().sweep = Some((0, 0));
    };
    assert_eq!(rule(emptied), Some(cold));
    let unswept = |r: &mut Report| {
        let shard = r.zones.restarts[0].0 as usize;
        r.shards[shard - 1].recoveries.last_mut().unwrap().sweep = None;
    };
    assert_eq!(rule(unswept), Some(cold));
    // H3's record named H0 before its restart, and the restart returned a session.
    let served = |r: &mut Report| {
        let restarted = super::zones::RESTARTED.to_owned();
        r.zones.deposed.push((4, H3, restarted, 6));
    };
    assert_eq!(rule(served), Some(deposed_served));
    assert_eq!(
        rule(|r| r.zones.deposed.push((4, H3, "Deposed".to_owned(), 6))),
        None,
        "a deposed host that refused passes"
    );

    let unrun = |edit| judged(edit);
    let missing = Verdict::Unrun;
    assert_eq!(unrun(|r| r.zones.returned = false), missing(hosts::AZ_DOWN));
    assert_eq!(
        unrun(|r| r.zones.restarts.truncate(5)),
        missing(hosts::AZ_RESTARTS)
    );
    assert_eq!(
        unrun(|r| r.zones.acknowledged = 5),
        missing(hosts::AZ_ACKNOWLEDGED)
    );
    let unjudged = |r: &mut Report| {
        let (shard, _, tenure, _) = r.zones.restarts[0];
        let admissions = &mut r.evidence.admissions;
        admissions.retain(|of| (of.shard.get(), of.tenure) != (shard, tenure));
    };
    assert_eq!(unrun(unjudged), missing(hosts::FENCE_CHECKED));
    assert_eq!(
        unrun(|r| r.zones.unplaced.truncate(5)),
        missing(hosts::AZ_DOWN)
    );
    // Judged as the other two zone scenarios, the zone-loss log lacks their witnesses.
    assert_eq!(
        unrun(|r| r.config.scenario = Scenario::ZoneDeposed),
        missing(hosts::AZ_DEPOSED)
    );
    assert_eq!(
        unrun(|r| r.config.scenario = Scenario::ZoneImpaired),
        missing(hosts::AZ_IMPAIRED)
    );
    // A host whose record named another owner and whose restart refused at another check earns no deposed witness.
    let elsewhere = |r: &mut Report| {
        r.config.scenario = Scenario::ZoneDeposed;
        let refused = "Records(Unavailable)".to_owned();
        r.zones.deposed.push((4, H3, refused, 6));
    };
    assert_eq!(unrun(elsewhere), missing(hosts::AZ_DEPOSED));
    // The retained-volumes witness needs the six retained volumes and the six impaired blockers carried at the
    // return; the log passes as the impaired arm once it holds both.
    let counted = |r: &mut Report| {
        r.config.scenario = Scenario::ZoneImpaired;
        r.volumes.retained = 6;
    };
    assert_eq!(unrun(counted), missing(hosts::AZ_IMPAIRED));
    let carried = |r: &mut Report| {
        r.config.scenario = Scenario::ZoneImpaired;
        r.zones.impaired = DOWN.to_vec();
    };
    assert_eq!(unrun(carried), missing(hosts::AZ_IMPAIRED));
    let retained = |r: &mut Report| {
        r.config.scenario = Scenario::ZoneImpaired;
        (r.volumes.retained, r.zones.impaired) = (6, DOWN.to_vec());
    };
    assert_eq!(unrun(retained), Verdict::Pass);
    // A zone that stayed down leaves the impaired and the deposed arm unrun too.
    let impaired_down = |r: &mut Report| {
        r.config.scenario = Scenario::ZoneImpaired;
        r.zones.returned = false;
    };
    assert_eq!(unrun(impaired_down), missing(hosts::AZ_DOWN));
    let deposed_down = |r: &mut Report| {
        r.config.scenario = Scenario::ZoneDeposed;
        r.zones.returned = false;
    };
    assert_eq!(unrun(deposed_down), missing(hosts::AZ_DOWN));
}

/// The zone scenarios and the early-admission plant have their own identity bytes, plant code 45 among them.
#[test]
fn a_zone_run_has_its_own_identity() {
    assert_eq!(Plant::EarlyAdmission.code(), 45);
    let scenarios = [
        Scenario::ZoneLoss,
        Scenario::ZoneImpaired,
        Scenario::ZoneDeposed,
    ];
    assert_eq!(scenarios.map(Scenario::code), [[23, 0], [24, 0], [25, 0]]);
    let configs = [
        Config::az_settle(1),
        Config::zone_loss(1),
        Config::zone_impaired(1),
        Config::zone_deposed(1),
        Config::zone_loss(1).hostile(Plant::EarlyAdmission, 2),
    ];
    let identities: BTreeSet<String> = configs.iter().map(Config::identity).collect();
    assert_eq!(identities.len(), 5);
}

/// The zone-loss run on root 1 replays its tape to an equal report, and a tape one byte short is refused; the
/// scheduled case runs it.
fn a_zone_run_replays_its_recording() {
    let (config, report) = (Config::zone_loss(1), &loss_on_root_1());
    assert_eq!(replay(&config, &report.recording()), Ok(report.clone()));
    let mut short = report.recording();
    short.tape.truncate(short.tape.len() - 1);
    let refused = replay(&config, &short);
    assert!(matches!(refused, Err(Stopped::Choice(_))), "{refused:?}");
}

/// A fleet seeded on `az` with its hosts started and no tenure serving.
fn started(config: &Config) -> Fleet<'_> {
    let mut draws = draws::Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    fleet
}

/// Commits the current value of `key` again.
fn rewrite(fleet: &Fleet<'_>, key: crate::storage::store::Key) {
    edit_stored(&fleet.store, key, |value| value);
}

/// Commits `edit` of the current value of `key`, as a writer of its own.
fn edit_stored(
    store: &Shared,
    key: crate::storage::store::Key,
    edit: impl FnOnce(Vec<u8>) -> Vec<u8>,
) {
    use crate::storage::store::{Outcome, Store, Write};
    let item = (store.0.borrow().current(&key).cloned()).expect("a stored value");
    let write = Write::Exact {
        expect: item.version,
        value: edit(item.value),
    };
    let outcome = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

/// The outage's counters read the store and the down zone's provider double: commits of a down zone's shard record and
/// replacement receipt and a call on that zone's provider, and commits of another zone's shard record, volume record
/// and census, made while every host of zone 1 is down, reach the zone log; a call on zone 2's provider does not
/// count as the down zone's. The outage stays open while one host of zone 1 is still down,
/// and a commit made in that interval is counted. A shard counts as unplaced only when the log entered the blocker
/// during the outage and its cell carries it at the return.
#[test]
fn an_outage_counts_real_commits_and_closes_when_the_whole_zone_runs_again() {
    use crate::failover::loss::{Health, Provider};
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::standbys::Zone;
    use crate::storage::store::Key;
    let config = Config::zone_loss(1);
    let mut fleet = started(&config);
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let enter = |fleet: &mut Fleet<'_>, at: usize| {
        let shard = fleet.cells[at].placement.shard.get();
        let row = Refused::row(Blocker::NoEligibleHost);
        (fleet.recon).enter(shard, row, Blocker::NoEligibleHost);
        fleet.cells[at].blocker = Some(Blocker::NoEligibleHost);
    };
    // s2 took its blocker before the outage and carries it through.
    enter(&mut fleet, 1);
    let create = |fleet: &mut Fleet<'_>, zone: u16| {
        let double = fleet.double(Zone(zone)).expect("the zone's double");
        let token = "a create during the outage";
        (double.provider.create(token, layout())).expect("a created volume");
    };
    // A create before the outage is the down zone's baseline, and zone 2's creates are another zone's: zone 1's
    // count reads its one create of the outage.
    create(&mut fleet, 1);
    for member in 0..6 {
        fleet.hosts[member].up = hosts::Up::Down;
    }
    fleet.zone_down(&live);
    assert_eq!(fleet.zone_log.down, DOWN);
    for at in [0, 2, 3, 4, 5] {
        enter(&mut fleet, at);
    }
    fleet.cells[2].blocker = None;
    let (down, other) = (fleet.cells[0].placement, fleet.cells[6].placement);
    rewrite(&fleet, Key::Shard(down.shard));
    let gate = StandbyGate::qualified();
    let lost = (down.volume, Health::Lost);
    let receipt = (fleet.recon_client(0))
        .replacement(&gate, down.shard, lost, 0, layout())
        .expect("a receipt write");
    assert!(receipt.is_some());
    create(&mut fleet, 1);
    create(&mut fleet, 2);
    create(&mut fleet, 2);
    rewrite(&fleet, Key::Shard(other.shard));
    rewrite(&fleet, Key::Volume(fleet.cells[7].placement.volume));
    rewrite(&fleet, Key::Standbys(Zone(2)));

    fleet.hosts[0].up = hosts::Up::Running;
    assert!(
        !fleet.zone_returned(&live),
        "five hosts of the zone are down"
    );
    assert!(!fleet.zone_log.returned);
    rewrite(&fleet, Key::Volume(down.volume));
    for member in 1..6 {
        fleet.hosts[member].up = hosts::Up::Running;
    }
    assert!(fleet.zone_returned(&live));
    let log = &fleet.zone_log;
    assert!(log.returned);
    assert_eq!((log.down_writes, log.down_calls), (3, 1));
    assert_eq!(
        (&log.other_moved, &log.other_censuses),
        (&vec![7, 8], &vec![2])
    );
    let unplaced = "s2 took its blocker before the outage and s3 carries none";
    assert_eq!(log.unplaced, [1, 4, 5, 6], "{unplaced}");
    assert!(!fleet.zone_returned(&live), "the outage closes once");
}

/// A leftover entry's end owns the write-back it sends and no other commit of the shard record. Where another
/// writer commits the record unchanged behind the end's shard read, or behind its volume write, the end's own
/// write-back is refused and the end returns `Conflict`: the record then holds one unchanged commit beside one ended
/// entry, as it does after an end that returned, and the zone log counts that commit against the rule. It counts the
/// unchanged commit of another operation of the same reconciler as well, behind an end whose volume write committed
/// with its reply lost and which sent no write-back. A write-back that the store parks is the end's own when it
/// commits, also once its reconciler restarted, and so is that of a second reconciler's end of the same entry, which
/// finds it ended and writes the shard record alone.
#[test]
fn an_outage_credits_an_end_with_its_own_write_back_alone() {
    use crate::failover::reconcile::{ReconcileError, StandbyGate};
    use crate::failover::records::{ERA, EventKind, Record, ShardRecord, VolumeRecord};
    use crate::failover::sim::instance_of_host;
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Key, StoreError};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Peer {
        Absent,
        BehindTheShardRead,
        BehindTheVolumeWrite,
        ParkedWriteBack,
        ParkedAcrossARestart,
        LostVolumeReply,
        SecondReconciler,
    }
    for peer in [
        Peer::Absent,
        Peer::BehindTheShardRead,
        Peer::BehindTheVolumeWrite,
        Peer::ParkedWriteBack,
        Peer::ParkedAcrossARestart,
        Peer::LostVolumeReply,
        Peer::SecondReconciler,
    ] {
        let config = Config::zone_loss(1);
        let mut fleet = started(&config);
        let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let (shard, volume) = (
            fleet.cells[0].placement.shard,
            fleet.cells[0].placement.volume,
        );
        let tenure = Key::Shard(shard);
        edit_stored(&fleet.store, tenure, |value| {
            let record = ShardRecord::decode(&value).expect("a shard record");
            ShardRecord {
                attempts: record.attempts.max(1),
                ..record
            }
            .encode()
        });
        let leftover = Host::new(9001).expect("a host");
        edit_stored(&fleet.store, Key::Volume(volume), |value| {
            let mut held = VolumeRecord::decode(&value).expect("a volume record");
            held.push(EventKind::Attach, leftover, ERA)
                .expect("an entry");
            let entry = held.events.last_mut().expect("the entry");
            entry.instance = Some(instance_of_host(leftover));
            held.encode()
        });
        let seq = (fleet.volume_now(0).live(leftover)).expect("the leftover entry");
        for member in 0..6 {
            fleet.hosts[member].up = hosts::Up::Down;
        }
        fleet.zone_down(&live);
        let store = fleet.store.clone();
        let writes: Box<dyn FnOnce()> =
            Box::new(move || edit_stored(&store, tenure, |value| value));
        {
            let mut effects = fleet.reconcilers[0].effects.borrow_mut();
            match peer {
                Peer::BehindTheShardRead => effects.hook = Some((tenure, writes)),
                Peer::BehindTheVolumeWrite => effects.before = Some((tenure, writes)),
                _ => {}
            }
        }
        // The arms of the end's volume write and, behind it, of its write-back.
        let arms: &[Arm] = match peer {
            Peer::ParkedWriteBack | Peer::ParkedAcrossARestart => &[Arm::Pass, Arm::Hold],
            Peer::LostVolumeReply => &[Arm::Timeout { commit: true }],
            _ => &[],
        };
        let actor = fleet.reconcilers[0].actor_id(fleet.topology.members.len());
        for &arm in arms {
            fleet.faults.store.borrow_mut().arm_write(actor, arm);
        }
        let gate = StandbyGate::qualified();
        let ended = (fleet.recon_client(0)).end_attach(&gate, shard, volume, leftover, seq);
        let unknown = Err(ReconcileError::Store(StoreError::Unknown));
        let (reply, counted) = match peer {
            Peer::Absent | Peer::SecondReconciler => (Ok(()), 0),
            Peer::BehindTheShardRead | Peer::BehindTheVolumeWrite => {
                (Err(ReconcileError::Conflict), 1)
            }
            Peer::ParkedWriteBack | Peer::ParkedAcrossARestart => (unknown, 0),
            Peer::LostVolumeReply => (unknown, 1),
        };
        assert_eq!(ended.map(drop), reply, "{peer:?}");
        let commits = fleet.store.0.borrow().commit_count(&tenure);
        match peer {
            Peer::ParkedWriteBack => {}
            Peer::ParkedAcrossARestart => fleet.reconcilers[0].restart(),
            Peer::LostVolumeReply => {
                let surveyed = fleet.record_now(0);
                let confirmed = (fleet.recon_client(0)).confirm_ends(&gate, &surveyed, leftover);
                assert_eq!(confirmed, Ok(None));
            }
            Peer::SecondReconciler => {
                let asked = reconcile::Ended {
                    shard,
                    volume,
                    seq,
                    host: leftover,
                };
                fleet.reconcilers[1].effects.borrow_mut().ends = vec![asked];
                let again = (fleet.recon_client(1)).end_attach(&gate, shard, volume, leftover, seq);
                assert!(again.is_ok(), "{again:?}");
            }
            _ => {}
        }
        let released = fleet.store.release().len();
        let late = fleet.store.0.borrow().commit_count(&tenure) - commits;
        let parked = matches!(peer, Peer::ParkedWriteBack | Peer::ParkedAcrossARestart);
        let other = matches!(peer, Peer::LostVolumeReply | Peer::SecondReconciler);
        assert_eq!(
            (released, late),
            (usize::from(parked), usize::from(parked || other)),
            "{peer:?}"
        );
        for member in 0..6 {
            fleet.hosts[member].up = hosts::Up::Running;
        }
        assert!(fleet.zone_returned(&live));
        let log = &fleet.zone_log;
        assert_eq!(log.down_ends, [(shard.get(), leftover.get())], "{peer:?}");
        assert_eq!(log.down_writes, counted, "{peer:?}");
    }
}

/// The outage compares each other zone's serving tenures: s7's tenure ends while zone 1 is down, with no store
/// write, and the zone log names s7 alone.
#[test]
fn an_outage_reads_an_ended_tenure_of_another_zone_as_changed() {
    let config = Config::zone_loss(1);
    let mut draws = draws::Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let owner = fleet.cells[6].placement.owner;
    let grounds = Grounds::shared(fleet.share_on(owner));
    let pools = Pools::new(&grounds);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _inline = Inline::set();
    let booted = fleet.recover(&mut live, (&grounds, &pools), (6, false), &mut draws);
    assert_eq!(booted, Ok(()));
    fleet.start_hosts();
    for member in 0..6 {
        fleet.hosts[member].up = hosts::Up::Down;
    }
    fleet.zone_down(&live);
    let serving = live[6].take().expect("s7's boot tenure");
    fleet.cells[6].close(&serving, true);
    for member in 0..6 {
        fleet.hosts[member].up = hosts::Up::Running;
    }
    assert!(fleet.zone_returned(&live));
    let log = &fleet.zone_log;
    assert_eq!((log.down_writes, log.down_calls), (0, 0));
    assert_eq!((&log.other_moved, &log.other_censuses), (&vec![7], &vec![]));
}

/// A first admission carries the page counts read when its operation was submitted: a coverage commit that lands
/// while s7's GET is in flight lies outside the stamp. An admitted operation submitted later leaves the stamp, and
/// one submitted earlier replaces it.
#[test]
fn a_first_admission_is_stamped_with_the_page_counts_at_its_submission() {
    use crate::storage::store::Key;
    let config = Config::zone_loss(1);
    let mut draws = draws::Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let owner = fleet.cells[6].placement.owner;
    let grounds = Grounds::shared(fleet.share_on(owner));
    let pools = Pools::new(&grounds);
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let _inline = Inline::set();
    let booted = fleet.recover(&mut live, (&grounds, &pools), (6, false), &mut draws);
    assert_eq!(booted, Ok(()));
    let shard = fleet.cells[6].placement.shard;
    let tenure = live[6].as_ref().expect("s7's boot tenure").tenure;
    let counts = |fleet: &Fleet<'_>| -> Vec<usize> {
        let store = fleet.store.0.borrow();
        (0..fleet.cells[6].pages)
            .map(|page| store.commit_count(&Key::Page(shard, page)))
            .collect()
    };
    fleet.admissions.clear();
    let sent = counts(&fleet);
    fleet.send(&mut live, 6, 1, Purpose::Sweep);
    assert_eq!(fleet.admissions, [], "the GET is in flight");
    rewrite(&fleet, Key::Page(shard, 0));
    assert_ne!(counts(&fleet), sent);
    assert_eq!(fleet.drain(&mut live), Ok(()));
    let first = Admission {
        shard,
        tenure,
        admitted: Admitted::Hit,
        pages: sent,
    };
    assert_eq!(fleet.admissions, std::slice::from_ref(&first));
    let later = counts(&fleet);
    fleet.admit(6, tenure, Admitted::Invalidate, later);
    assert_eq!(fleet.admissions, [first]);
    fleet.admit(6, tenure, Admitted::Fill, vec![2, 2]);
    let earlier = Admission {
        shard,
        tenure,
        admitted: Admitted::Fill,
        pages: vec![2, 2],
    };
    assert_eq!(fleet.admissions, [earlier]);
}

/// `LIMITS.tenures` caps the run's planned tenure slots.
#[test]
fn a_run_is_refused_before_any_draw_when_its_planned_slots_pass_the_limit() {
    assert_eq!(
        Config::zone_loss(1).slots(),
        42,
        "az: one slot per owner and standby role, two more per owned shard and one more per member"
    );
    assert_eq!(Config::settle(1).slots(), 48);
    assert_eq!(Config::host_loss(1).slots(), 12);
    assert_eq!(Config::six(1).slots(), 12);
    let mut wide = Config::dense(1);
    (wide.shape.hosts, wide.scenario) = (16, Scenario::Settle);
    assert_eq!(wide.slots(), 16 + 32 * 6);
    let refused = play(&wide, || panic!("no draw precedes the refusal"));
    let tenures = bounds::Refused::Tenures(208);
    assert_eq!(refused, Err(Stopped::Shape(tenures)));
}

/// The scheduled roots of the zone scenarios: the zone-loss case on root 2, whose decisions restart the six returning
/// owners in another order than root 1's, the replay of root 1's zone-loss tape, the no-fault sibling on root 2, and
/// the live `ForeignPreRead` and `EarlyAdmission` controls on root 1.
/// Each check that passes prints one line, and the last line counts them.
#[test]
#[ignore = "zone scenarios on their second root; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn the_zone_scenarios_pass_on_their_scheduled_roots() {
    let unprotected = "an admission restarted a host that owned a shard with no live standby holding an enrolled pair";
    let unhalted =
        "a deploy phase read an admitted restart held or refused and its gate did not halt for it";
    let apart = "an admission put a shard's owner host and standby host in flight together";
    let hold = "witness wave-held-by-an-unprotected-shard missing";
    let early = "an admitted restart came before the checkpoint of a new tenure it waits for: its zone's first admitted restart, or a restart of an earlier color";
    let retried = "witness wave-canary-retried missing";
    let checks: [(&str, &dyn Fn()); 20] = [
        ("loss root 2", &|| {
            let second = passing(&Config::zone_loss(2));
            keeps_its_volumes_and_returns_fenced_and_warm(&second);
            // The run's decisions order the returning restarts, so the two roots restart the six shards in two
            // orders.
            let order = |report: &Report| -> Vec<u32> {
                let restarts = report.zones.restarts.iter();
                restarts.map(|(shard, ..)| *shard).collect()
            };
            assert_ne!(order(&loss_on_root_1()), order(&second));
        }),
        ("loss-replay root 1", &a_zone_run_replays_its_recording),
        ("settle root 2", &|| az_settles_with_no_fault_on(2)),
        ("foreign-pre-read root 1", &|| foreign_pre_read_on(1)),
        ("early-admission root 1", &early_admission_live),
        ("wave root 2", &|| {
            super::wave_tests::a_deploy_wave_restarts_each_owner_in_place_by_color_and_zone_one_shard_at_a_time_on(2)
        }),
        ("wave-wide root 1", &super::wave_tests::a_wide_wave_holds_an_owner_while_its_standby_restarts_and_the_exclusion_plant_reaches_no_admission),
        ("control request-removed root 1", &super::wave_tests::a_wave_whose_requests_are_removed_halts_and_reads_unrun_by_its_restart_witness),
        ("wave-unenrolled root 1", &|| {
            super::wave_tests::a_wave_waits_for_the_enrollment_of_a_shard_without_a_standby_and_the_unchecked_gate_fails_by_name(unprotected, hold)
        }),
        ("wave-unenrolled root 2", &|| {
            super::wave_tests::a_wave_waits_for_the_enrollment_of_a_shard_without_a_standby_on(2);
        }),
        ("wave-refused root 1", &|| {
            super::wave_tests::a_wave_halts_on_a_restart_that_holds_and_the_gate_that_reads_no_refusal_fails_by_name(unhalted)
        }),
        ("wave-refused root 2", &|| super::wave_tests::a_wave_halts_on_a_restart_that_holds_on(2)),
        ("wave-apart root 1", &|| {
            super::wave_tests::a_wave_holds_a_host_while_its_partner_exits_outside_the_gate_and_the_exclusion_plant_fails_by_name(apart)
        }),
        ("wave-apart root 2", &|| {
            super::wave_tests::a_wave_holds_a_host_while_its_partner_exits_outside_the_gate_on(2);
        }),
        ("wave-retried root 1", &|| {
            super::wave_tests::a_wave_retries_a_canary_restart_that_resumed_in_place_and_the_basic_canary_fails_the_order_check_by_name(early, retried)
        }),
        ("wave-retried root 2", &|| {
            super::wave_tests::a_wave_retries_a_canary_restart_that_resumed_in_place_on(2);
        }),
        ("control wave-order root 1", &|| {
            super::wave_tests::a_wave_whose_gate_reads_basic_evidence_as_full_fails_the_order_check_by_name(early)
        }),
        ("planned-handoff root 2", &|| {
            super::planned_handoff_tests::a_planned_handoff_moves_one_of_h0_s_shards_to_its_named_standby_while_its_other_shards_keep_serving_on(2);
        }),
        ("control planned-handoff-request-removed root 1", &super::planned_handoff_tests::a_planned_handoff_whose_request_is_removed_halts_and_reads_unrun_by_its_witness),
        ("planned-handoff-ended root 2", &|| {
            super::planned_handoff_tests::a_planned_handoff_to_a_target_whose_attach_ends_parks_it_and_the_outgoing_owner_takes_the_shard_over_warm_on(2);
        }),
    ];
    for (name, check) in checks {
        check();
        println!("fleet: scheduled zone {name}: pass");
    }
    // The planned handoff's fault cells on root 1, each listed by name, then the unarmed control of one cell of each
    // witness the cells add.
    use super::handoff_faults::{Boundary, HandoffFault};
    let cells = HandoffFault::all();
    for &fault in &cells {
        super::planned_handoff_tests::a_planned_handoff_fault_cell_ends_as_its_cell_states_on(
            1, fault,
        );
        println!(
            "fleet: scheduled zone handoff-{} root 1: pass",
            fault.name()
        );
    }
    let controls = [
        HandoffFault::Refused,
        HandoffFault::Deadline,
        HandoffFault::TransferRefused,
        HandoffFault::Crash(Boundary::Published),
        HandoffFault::TargetDies,
        HandoffFault::UnreadTakeover,
    ];
    let unarmed = "witness handoff-fault-met missing";
    for fault in controls {
        super::planned_handoff_tests::control_a_handoff_fault_cell_whose_fault_stays_unarmed_reads_unrun_on(fault, unarmed);
        println!(
            "fleet: scheduled zone control handoff-{}-unarmed root 1: pass",
            fault.name()
        );
    }
    let count = checks.len() + cells.len() + controls.len();
    println!("fleet: scheduled zone: {count} checks passed");
}

#[test]
#[ignore = "the zone rule's case of a zone lost after a host's pause; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn a_zone_lost_after_a_pause_ends_only_the_resumed_hosts_leftover_entries() {
    let mut report = standby_lost_run(None);
    unfenced(&report);
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    let zones = &report.zones;
    assert_eq!((zones.down_writes, zones.down_calls), (0, 0));
    assert_eq!(zones.down_requests, [0, 0, 0]);
    assert_eq!(zones.down_releases, 0);
    assert!(
        zones.leftover.iter().all(|&(_, host)| host == H5),
        "{:?} of H5",
        zones.leftover
    );
    assert_eq!(
        zones.down_ends,
        [],
        "no owner serves while the zone is down"
    );
    assert_eq!(
        zones.ended, zones.leftover,
        "each ends once behind the return"
    );
    assert!(
        zones.end_ticks.iter().all(|tick| tick.3),
        "{:?}",
        zones.end_ticks
    );
    let leftover = zones.leftover.len();
    assert_eq!(
        (leftover, zones.dropped, zones.detached),
        (2, 2, 2),
        "H5 of az, the standby of s3 and s5 and the owner of no shard, crashes and returns, then zone 1 stops and returns: while the zone is down its loop ends H5's two leftover live entries, each one volume-record commit that moves the entry from Attach to Ended with its pair kept, under the zone host hold, and sends no create, attach or detach; after the return the record-named owners restart warm and fenced, their serving duties drop each of H5's ended pairs, the loop sends each of H5's instances its detach, and after two clean listings a detach settle time apart it marks both entries gone"
    );
    assert_eq!(zones.reclaimed, 2, "each leftover entry is marked gone");
    assert!(zones.returned);
    assert_eq!(zones.unplaced, DOWN);
    provisions_nothing(&report);
    assert!(report.zones.other_moved.is_empty() && report.zones.other_censuses.is_empty());
    six_owners_returned_warm(&report);
    assert_eq!(
        zones.fence_writes,
        returning_pages(&report),
        "one fence write for each coverage page of each returning tenure"
    );
    each_zone_paused_judgment_refuses_a_report_altered_to_miss_it(&report);
    // The hold witness pairs each committed end with one tick of the loop's own end of its shard and host: a tick of
    // another host among three, one tick fewer and every tick outside the hold each leave it unreached, as one tick
    // outside the hold does among the altered copies above.
    let ticks = report.zones.end_ticks.clone();
    let mut foreign = ticks.clone();
    foreign[0].1 = H5 + 1;
    let unheld = ticks
        .iter()
        .map(|&(shard, host, round, _)| (shard, host, round, false));
    for altered in [foreign, ticks[1..].to_vec(), unheld.collect()] {
        report.zones.end_ticks = altered;
        assert_eq!(
            hosts::expected(&report),
            Verdict::Unrun(hosts::SERVED_ENDS),
            "{:?}",
            report.zones.end_ticks
        );
    }
    println!("fleet: scheduled zone-rule paused root 1: pass");
}

/// Copies of the passing zone-paused report, each altered in one field of the zone log: a create, an attach or a
/// detach request into the down zone, a refused commit and a provider call each fail the zone rule by its text, and
/// each of the four witnesses of the leftover entries reads unrun by its own name when the log misses it alone: an
/// end that was not committed or was committed twice, no committed end, an end of the loop on a tick without the
/// hold, no end of the loop, a committed end with no end of the loop for its shard and host, and a pair drop or a
/// detach one short of the leftover entries. Four more copies alter the leftover set and every list that follows it,
/// so their ends, ticks, drops and detaches agree with the set they hold and the exact-ends witness alone reads them
/// unrun: the set short of one of the paused host's three shards, with an entry of another host in place of the
/// paused host's, with a fourth entry on a shard the paused host never owned, and with one entry listed twice. A last
/// copy holds the entry of another host and names that host the owner in its shard's row, and reads unrun by the
/// same witness.
fn each_zone_paused_judgment_refuses_a_report_altered_to_miss_it(report: &Report) {
    type Edit = fn(&mut zones::ZoneLog);
    let judged = |edit: Edit| {
        let mut report = report.clone();
        edit(&mut report.zones);
        hosts::expected(&report)
    };
    let broken: [Edit; 6] = [
        |zones| zones.down_requests = [1, 0, 0],
        |zones| zones.down_requests = [0, 1, 0],
        |zones| zones.down_requests = [0, 0, 1],
        |zones| zones.down_writes = 1,
        |zones| zones.down_calls = 1,
        // A sum of these counts in a `u32` wraps to zero.
        |zones| zones.down_requests = [u32::MAX, 1, 0],
    ];
    for (at, edit) in broken.into_iter().enumerate() {
        let verdict = judged(edit);
        assert_eq!(verdict.rule(), Some(hosts::DOWN_ZONE_WRITE), "edit {at}");
    }
    // The first entry under another host, with its end and its tick.
    let foreign: Edit = |zones| {
        let (shard, host) = zones.leftover[0];
        let other = |entry: &mut (u32, u64)| {
            if *entry == (shard, host) {
                entry.1 = host + 1;
            }
        };
        zones.leftover.iter_mut().for_each(other);
        zones.ended.iter_mut().for_each(other);
        for tick in &mut zones.end_ticks {
            if (tick.0, tick.1) == (shard, host) {
                tick.1 = host + 1;
            }
        }
    };
    let missing: [(Edit, &str); 13] = [
        (
            |zones| {
                zones.ended.pop();
            },
            hosts::LEFTOVER_ENDS,
        ),
        (
            |zones| {
                let again = zones.ended[0];
                zones.ended.push(again);
            },
            hosts::LEFTOVER_ENDS,
        ),
        (|zones| zones.ended.clear(), hosts::LEFTOVER_ENDS),
        (
            |zones| zones.down_ends.push(zones.leftover[0]),
            hosts::LEFTOVER_ENDS,
        ),
        // One leftover entry fewer, with its end, its tick, its drop, its detach and its gone mark.
        (
            |zones| {
                let last = zones.leftover.pop().expect("a leftover entry");
                zones.ended.retain(|end| *end != last);
                (zones.end_ticks).retain(|tick| (tick.0, tick.1) != last);
                zones.drops_at_return.pop();
                zones.dropped -= 1;
                zones.detached -= 1;
                zones.reclaimed -= 1;
            },
            hosts::LEFTOVER_ENDS,
        ),
        (foreign, hosts::LEFTOVER_ENDS),
        // A fourth entry of the paused host on shard 4, which H3 owns at boot with the paused host its standby.
        (
            |zones| {
                let (_, host) = zones.leftover[0];
                let (_, _, round, _) = zones.end_ticks[0];
                zones.leftover.push((4, host));
                zones.ended.push((4, host));
                zones.end_ticks.push((4, host, round, true));
                zones.drops_at_return.push(None);
                zones.dropped += 1;
                zones.detached += 1;
                zones.reclaimed += 1;
            },
            hosts::LEFTOVER_ENDS,
        ),
        // The first entry listed twice, with a drop and a detach for the repeat.
        (
            |zones| {
                let again = zones.leftover[0];
                zones.leftover.push(again);
                let dropped = zones.drops_at_return[0].clone();
                zones.drops_at_return.push(dropped);
                zones.dropped += 1;
                zones.detached += 1;
            },
            hosts::LEFTOVER_ENDS,
        ),
        (|zones| zones.end_ticks[0].3 = false, hosts::SERVED_ENDS),
        (|zones| zones.end_ticks.clear(), hosts::SERVED_ENDS),
        (
            |zones| {
                let first = zones.ended[0];
                (zones.end_ticks).retain(|tick| (tick.0, tick.1) != first);
            },
            hosts::SERVED_ENDS,
        ),
        (|zones| zones.dropped -= 1, hosts::LEFTOVER_DROPS),
        (|zones| zones.detached -= 1, hosts::LEFTOVER_DETACHES),
    ];
    // Every copy is judged before any is asserted, so a failure lists each edit that read another verdict.
    let misjudged: Vec<(usize, Verdict)> = (missing.into_iter().enumerate())
        .map(|(at, (edit, witness))| (at, judged(edit), Verdict::Unrun(witness)))
        .filter(|(_, verdict, unrun)| verdict != unrun)
        .map(|(at, verdict, _)| (at, verdict))
        .collect();
    assert_eq!(
        misjudged,
        [],
        "each edit that did not read its witness unrun"
    );
    // The same entry under another host in a copy whose row of that shard names that host its owner: the witness
    // takes the paused host's shards from the run's shape, so the report's rows do not stand in for them.
    let mut rowed = report.clone();
    let (shard, _) = rowed.zones.leftover[0];
    foreign(&mut rowed.zones);
    let (_, other) = rowed.zones.leftover[0];
    rowed.shards[shard as usize - 1].owner = Host::new(other).expect("a host");
    assert_eq!(
        hosts::expected(&rowed),
        Verdict::Unrun(hosts::LEFTOVER_ENDS),
        "the first entry under another host, which the shard's row names its owner"
    );
}

/// The zone rule's control: an end of the owner's entry in a down zone's volume record fails it by name, through the
/// planted commit.
#[test]
#[ignore = "the zone rule's control of a role host's end; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn control_a_down_zone_end_of_the_owners_entry_fails_the_zone_rule() {
    let rule = "a zone with every host stopped took a shard-record or receipt commit, a volume-record commit other than one non-role entry's end, or a create, attach or detach request";
    let report =
        run(&Config::zone_paused(1).hostile(Plant::RoleEnd, 0)).expect("a run inside the limits");
    assert!(report.planted);
    let zones = &report.zones;
    assert_eq!(
        (zones.down_writes, zones.down_calls),
        (3, 0),
        "{}",
        report.summary()
    );
    assert_eq!(zones.down_requests, [0, 0, 1]);
    let mut detached = (report.recon.reclaims.iter())
        .filter(|&&(_, step, _)| step == super::reconcile::Reclaim::Detach);
    assert_eq!(
        detached.next_back(),
        Some(&(1, super::reconcile::Reclaim::Detach, 1004))
    );
    let mut alone = report.clone();
    (alone.zones.down_writes, alone.zones.down_requests) = (1, [0, 0, 0]);
    assert_eq!(hosts::expected(&alone).rule(), Some(rule));
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(rule),
        "{}",
        report.summary()
    );
    println!("fleet: scheduled zone-rule control role-end root 1: pass");
}

/// The zone rule's control: a pair drop in a down zone's volume record fails it by name. The drop has two effects,
/// and the control names both: the one refused commit, and the detach requests the down zone's loop then sends for
/// the ended entry the dropped pair no longer pins.
/// The control runs on [`standby_lost_run`], whose down zone holds H5's leftover live entries, and the plant drops
/// the pair for entry `(3, H5)`.
#[test]
#[ignore = "the zone rule's control of a pair drop; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn control_a_down_zone_pair_drop_fails_the_zone_rule() {
    let rule = "a zone with every host stopped took a shard-record or receipt commit, a volume-record commit other than one non-role entry's end, or a create, attach or detach request";
    let report = standby_lost_run(Some(Plant::DownPairDrop));
    assert!(report.planted);
    assert_eq!(report.zones.leftover, [(3, H5), (5, H5)]);
    assert_eq!(
        (report.zones.down_writes, report.zones.down_calls),
        (1, 0),
        "{}",
        report.summary()
    );
    assert_eq!(report.zones.down_requests, [0, 0, 1]);
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(rule),
        "{}",
        report.summary()
    );
    println!("fleet: scheduled zone-rule control pair-drop root 1: pass");
}

/// The zone rule's control: one detach request into a down zone, with no create, fails it by name, through the
/// request count alone.
#[test]
#[ignore = "the zone rule's control of a detach into a down zone; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn control_a_detach_request_into_a_down_zone_fails_the_zone_rule() {
    let rule = "a zone with every host stopped took a shard-record or receipt commit, a volume-record commit other than one non-role entry's end, or a create, attach or detach request";
    let report = run(&Config::zone_paused(1).hostile(Plant::DownDetach, 0))
        .expect("a run inside the limits");
    assert!(report.planted);
    assert_eq!((report.zones.down_writes, report.zones.down_calls), (0, 0));
    assert_eq!(report.zones.down_requests, [0, 0, 1]);
    assert_eq!(
        hosts::expected(&report).rule(),
        Some(rule),
        "{}",
        report.summary()
    );
    println!("fleet: scheduled zone-rule control detach root 1: pass");
}

/// The rounds since the hosts started at which a planted zone-paused run whose reclaims stay due is stopped; the
/// unplanted run ends inside them.
const RECLAIM_HORIZON: u64 = 2_400;

/// The report of a zone-paused run on root 1 under `plant`, a plant that leaves a reclaim of H0's leftover entries
/// due: the run stalls at the host scenario's settle under [`RECLAIM_HORIZON`] with a reclaim due, and the report is
/// the stalled fleet's.
fn stalled_with_a_reclaim_due(plant: Plant) -> Report {
    let unplanted = standby_lost_run(None);
    assert!(
        unplanted.rounds < RECLAIM_HORIZON,
        "{} rounds",
        unplanted.rounds
    );
    let config = Config::zone_paused(1).hostile(plant, 0);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    standby_lost(&mut fleet);
    let _inline = Inline::set();
    let mut stalled = None;
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        list_h5_running(fleet, live, slots);
        fleet.horizon = RECLAIM_HORIZON;
        match fleet.run_hosts(live, slots) {
            Err(Stopped::Stalled(stall)) => {
                stalled = Some((stall.waited, fleet.unwinding()));
                Ok(())
            }
            other => other,
        }
    });
    assert_eq!(stalled, Some(("the host scenario's settle", true)));
    report.expect("the stalled fleet's report")
}

/// The pair-drop witness's control: with no control plane the serving duties' polls read unobserved, no tenure
/// drops H0's ended pairs, and the loop sends no detach. The reclaims stay due, so the run stalls, and the stalled
/// fleet's report fails the witness by name.
#[test]
#[ignore = "the pair-drop witness's live control; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn control_duties_with_no_listing_fail_the_pair_drop_witness() {
    let report = stalled_with_a_reclaim_due(Plant::ListingWithheld);
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!(
        (zones.dropped, zones.detached, zones.reclaimed),
        (0, 0, 0),
        "on the standby-loss run with the listing withheld no duty drops either of H5's ended pairs, so the loop sends no detach and both reclaims stay due"
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-pairs-dropped missing"),
        "{}",
        report.summary()
    );
    println!("fleet: scheduled zone-rule control listing-withheld root 1: pass");
}

/// The detach witness's control: a loop that actuates its surveys without their `Detach` steps after the return
/// leaves H0's instances attached. The owners' polls drop the three pairs, the reclaims stay due, so the run stalls,
/// and the stalled fleet's report fails the witness by name.
#[test]
#[ignore = "the detach witness's live control; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn control_a_loop_that_withholds_its_detaches_fails_the_detach_witness() {
    let report = stalled_with_a_reclaim_due(Plant::DetachWithheld);
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!(
        (zones.dropped, zones.detached, zones.reclaimed),
        (2, 0, 0),
        "on the standby-loss run the owners' polls drop both of H5's ended pairs, and the loop withholds its detaches, so H5's instances stay attached and both reclaims stay due"
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-instances-detached missing"),
        "{}",
        report.summary()
    );
    println!("fleet: scheduled zone-rule control detach-withheld root 1: pass");
}

/// The zone rule's judgment of one down-zone volume-record commit, over a record whose owner, standby and two other
/// hosts each hold a live, paired entry. Its classifier of an end ([`zones::ends_one_leftover`]) names the host whose
/// end the rule accepts for the one commit that moves one non-role host's live entry from `Attach` to `Ended` and
/// changes nothing else. It names no host for any other commit: the same end beside a dropped pair, a raised fence,
/// another next sequence, another state, a second ended entry or an appended entry; the end of the owner's or the
/// standby's entry; a move of the entry to `Gone` or `Detach`; the end of an entry its host has superseded; a commit
/// that ends nothing; and one that moves an ended entry on. Over the versions of one record,
/// [`zones::outage_commits`] judges each commit past the versions that stood when the outage opened and refuses a
/// record the outage created. Beside the ends it accepts one more commit, the release [`zones::releases_one`] names:
/// one ended entry marked gone with nothing else changed. It counts each release the outage holds and none that
/// preceded it. An earlier commit dropped the released entry's pair, and the record's successor rule admits that
/// drop and then the release; the zone rule refuses the drop where the outage holds it. Every other commit that
/// marks an entry gone is refused and counted as no release: a release beside a raised fence or beside the drop of
/// the entry's pair, the release of two entries in one commit, and a gone mark of a live entry.
#[test]
fn the_zone_rule_accepts_the_end_of_one_non_role_entry_alone_and_refuses_every_other_commit() {
    use crate::failover::records::{
        AttachmentEvent, ERA, EventKind, Record, RecordedPair, VolumeRecord, VolumeState,
    };
    use crate::failover::sim::{host, instance_of_host};
    let hosts = [host(1), host(2), host(3), host(4)];
    let [owner, standby, leftover, other] = hosts;
    let entry = |seq: usize, host| AttachmentEvent {
        seq: seq as u32,
        kind: EventKind::Attach,
        host,
        era: ERA,
        instance: Some(instance_of_host(host)),
    };
    let pair = crate::failover::restart::tests::own();
    let before = VolumeRecord {
        next: hosts.len() as u32,
        events: (hosts.iter().enumerate())
            .map(|(seq, host)| entry(seq, *host))
            .collect(),
        pairs: (hosts.iter().enumerate())
            .map(|(seq, host)| RecordedPair {
                host: *host,
                pair,
                attach: seq as u32,
                limits: None,
            })
            .collect(),
        ..crate::failover::poll_tests::volume(VolumeState::Active, owner)
    };
    let roles = [Some(owner), Some(standby)];
    // The record after `kind` replaces the kind of `host`'s latest entry.
    let moved = |from: &VolumeRecord, host, kind| {
        let mut after = from.clone();
        let last = after.events.iter_mut().rfind(|event| event.host == host);
        last.expect("an entry of the host").kind = kind;
        after
    };
    let ended = moved(&before, leftover, EventKind::Ended);
    let judged = |after: &VolumeRecord| zones::ends_one_leftover(&before, after, &roles);
    assert_eq!(judged(&ended), Some(leftover));
    assert_eq!(
        judged(&moved(&before, other, EventKind::Ended)),
        Some(other)
    );

    type Edit = fn(&mut VolumeRecord);
    let beside: [(&str, Edit); 7] = [
        ("the ended host's pair dropped", |after| {
            after.pairs.retain(|pair| pair.host != host(3));
        }),
        ("another host's pair dropped", |after| {
            after.pairs.retain(|pair| pair.host != host(4));
        }),
        ("a raised fence", |after| after.fence += 1),
        ("another next sequence", |after| after.next += 1),
        ("another state", |after| after.state = VolumeState::Retired),
        ("a second ended entry", |after| {
            after.events[3].kind = EventKind::Ended;
        }),
        ("an appended entry", |after| {
            let again = after.events[3];
            after.events.push(AttachmentEvent {
                seq: after.next,
                ..again
            });
        }),
    ];
    for (what, edit) in beside {
        let mut after = ended.clone();
        edit(&mut after);
        assert_eq!(judged(&after), None, "one non-role end beside {what}");
    }

    let alone: [(&str, VolumeRecord); 7] = [
        ("no change", before.clone()),
        ("the owner's end", moved(&before, owner, EventKind::Ended)),
        (
            "the standby's end",
            moved(&before, standby, EventKind::Ended),
        ),
        ("a gone mark", moved(&before, leftover, EventKind::Gone)),
        ("a detach", moved(&before, leftover, EventKind::Detach)),
        ("a pair drop", {
            let mut after = before.clone();
            after.pairs.retain(|pair| pair.host != leftover);
            after
        }),
        ("a pair drop of a role host", {
            let mut after = before.clone();
            after.pairs.retain(|pair| pair.host != owner);
            after
        }),
    ];
    for (what, after) in alone {
        assert_eq!(judged(&after), None, "{what}");
    }

    // An ended entry that moves on, or back, is no end of a live entry.
    for kind in [EventKind::Gone, EventKind::Attach] {
        let after = moved(&ended, leftover, kind);
        assert_eq!(
            zones::ends_one_leftover(&ended, &after, &roles),
            None,
            "{kind:?}"
        );
    }
    // The leftover host attached again: its earlier `Attach` entry is superseded, and only the later one is live.
    let mut again = before.clone();
    again.events.push(entry(4, leftover));
    again.next = 5;
    let mut superseded = again.clone();
    superseded.events[2].kind = EventKind::Ended;
    assert_eq!(zones::ends_one_leftover(&again, &superseded, &roles), None);
    let live = moved(&again, leftover, EventKind::Ended);
    assert_eq!(
        zones::ends_one_leftover(&again, &live, &roles),
        Some(leftover)
    );
    // A shard record that names no standby leaves the standby's former host outside the roles.
    let unnamed = moved(&before, standby, EventKind::Ended);
    assert_eq!(
        zones::ends_one_leftover(&before, &unnamed, &[Some(owner), None]),
        Some(standby)
    );

    // The commits of one outage: each version past those that stood at its opening is judged against the version
    // before it, and a record the outage created is refused.
    let both = moved(&ended, other, EventKind::Ended);
    let mut dropped = both.clone();
    dropped.pairs.retain(|pair| pair.host != leftover);
    let versions = [before.clone(), ended.clone(), both, dropped];
    let commits = |opened: usize| zones::outage_commits(opened, &versions, &roles);
    assert_eq!(commits(1), (1, vec![leftover, other], 0));
    assert_eq!(
        commits(2),
        (1, vec![other], 0),
        "the first end preceded the outage"
    );
    assert_eq!(commits(3), (1, vec![], 0));
    assert_eq!(commits(4), (0, vec![], 0), "no commit during the outage");
    assert_eq!(
        commits(0),
        (2, vec![leftover, other], 0),
        "a created record"
    );
    assert_eq!(
        zones::outage_commits(0, &versions[..1], &roles),
        (1, vec![], 0)
    );
    assert_eq!(zones::outage_commits(0, &[], &roles), (0, vec![], 0));
    // The release of an ended entry whose pair an earlier commit dropped. The record's successor rule admits the
    // drop of a pair that pins an ended entry, and then the release of the entry no pair pins.
    let mut unpaired = ended.clone();
    unpaired.pairs.retain(|pair| pair.host != leftover);
    assert_eq!(unpaired.succeeds(&ended), Ok(()));
    let gone = moved(&unpaired, leftover, EventKind::Gone);
    assert_eq!(gone.succeeds(&unpaired), Ok(()));
    let released = [
        before.clone(),
        ended.clone(),
        unpaired.clone(),
        gone.clone(),
    ];
    // The release is accepted and counted where the outage holds it, whether or not the end preceded the outage.
    let releases = |opened: usize| zones::outage_commits(opened, &released, &roles);
    assert_eq!(
        releases(3),
        (0, vec![], 1),
        "the release of the ended entry"
    );
    assert_eq!(
        releases(1),
        (1, vec![leftover], 1),
        "the end and the release, and the pair's drop refused between them"
    );
    assert_eq!(releases(4), (0, vec![], 0), "the release preceded it too");
    // Every other commit that marks an entry gone is refused once, with no end and no release.
    let mut fenced = gone.clone();
    fenced.fence += 1;
    let mut dropping = moved(&ended, leftover, EventKind::Gone);
    dropping.pairs.retain(|pair| pair.host != leftover);
    let mut two_ended = moved(&unpaired, other, EventKind::Ended);
    two_ended.pairs.retain(|pair| pair.host != other);
    let one_gone = moved(&two_ended, leftover, EventKind::Gone);
    let two_gone = moved(&one_gone, other, EventKind::Gone);
    let live_gone = moved(&before, leftover, EventKind::Gone);
    let marked: [(&str, &VolumeRecord, &VolumeRecord); 4] = [
        ("a release beside a raised fence", &unpaired, &fenced),
        ("a release beside its pair's drop", &ended, &dropping),
        ("two releases in one commit", &two_ended, &two_gone),
        ("a gone mark of a live entry", &before, &live_gone),
    ];
    for (what, prior, after) in marked {
        let versions = [prior.clone(), after.clone()];
        let judged = zones::outage_commits(1, &versions, &roles);
        assert_eq!(judged, (1, vec![], 0), "{what}");
    }
}

#[test]
fn control_a_leftover_end_while_no_owner_serves_fails_the_exact_ends_witness() {
    let report = standby_lost_run(Some(Plant::LeftoverEnd));
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!(zones.leftover, [(3, H5), (5, H5)]);
    assert_eq!((zones.down_writes, zones.down_ends.len()), (0, 1));
    assert_eq!((zones.ended.len(), zones.end_ticks.len()), (1, 1));
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-entries-ended missing"),
        "{}",
        report.summary()
    );
    assert_eq!(
        missing(&report),
        [hosts::LEFTOVER_ENDS],
        "the one witness missing"
    );
}

#[test]
fn control_a_leftover_end_another_writer_committed_fails_the_served_ends_witness() {
    let report = standby_lost_run(Some(Plant::EndedElsewhere));
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!(zones.leftover, [(3, H5), (5, H5)]);
    assert_eq!((zones.down_writes, zones.down_ends.len()), (0, 0));
    assert_eq!(zones.ended.len(), 2, "{:?}", zones.ended);
    assert_eq!(zones.end_ticks.len(), 1, "{:?}", zones.end_ticks);
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness ends-behind-the-return missing"),
        "{}",
        report.summary()
    );
    assert_eq!(
        missing(&report),
        [hosts::SERVED_ENDS],
        "the one witness missing"
    );
}

/// The pair-drop witness's second control: a pair the plant removes as the outage closes is absent before any
/// returning owner polls, so the witness counts one drop of two.
#[test]
fn control_a_pair_gone_before_the_owners_poll_fails_the_pair_drop_witness() {
    let report = standby_lost_run(Some(Plant::ReturnPairDrop));
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!(zones.down_writes, 0);
    assert_eq!((zones.leftover.len(), zones.dropped), (2, 1));
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-pairs-dropped missing"),
        "{}",
        report.summary()
    );
    assert_eq!(
        missing(&report),
        [hosts::LEFTOVER_DROPS],
        "the one witness missing"
    );
}

const RETURN_HORIZON: u64 = 700;

/// H5 of `az`, which serves as the standby of s3 and s5 alone: its loss leaves every shard's owner in place.
const H5: u64 = 1006;
const STANDBY_ONLY: usize = zones::STANDBY_LOST;
const STANDBY_DOWN_ROUNDS: u64 = 80;

/// H5 has restarted, at least `STANDBY_DOWN_ROUNDS + hosts::RESUMED_ROUNDS` rounds have elapsed since its stop, and
/// every open loss has sent its drawn GETs.
fn h5_returned(fleet: &Fleet<'_>) -> bool {
    let sent = fleet.losses.iter().all(|loss| loss.episode.due.is_empty());
    let h5 = &fleet.hosts[STANDBY_ONLY];
    let since = h5.stopped + STANDBY_DOWN_ROUNDS + hosts::RESUMED_ROUNDS;
    sent && h5.up == hosts::Up::Running && h5.boot > 1 && fleet.round >= since
}

fn standby_lost(fleet: &mut Fleet<'_>) {
    use super::faults::{Action, Episode, Faults, Trigger};
    let zone: Vec<usize> = (0..super::topology::Placing::SMALL_PARTITIONS.len()).collect();
    let script = vec![
        Episode {
            trigger: Trigger::When(hosts::booted),
            scope: vec![STANDBY_ONLY],
            action: Action::Crash,
            heal: Some(STANDBY_DOWN_ROUNDS),
        },
        Episode {
            trigger: Trigger::When(h5_returned),
            scope: zone,
            action: Action::Crash,
            heal: Some(zones::ZONE_DOWN_ROUNDS),
        },
    ];
    fleet.faults = Faults::new(script, fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.retires_down = Some(H5);
}

fn list_h5_running<'w>(fleet: &mut Fleet<'_>, live: &mut Live<'w>, slots: &mut Slots<'w>) {
    use crate::failover::zone_loop::evidence::InstanceState;
    let moved = |fleet: &Fleet<'_>| {
        (0..fleet.cells.len()).all(|at| {
            let record = fleet.record_now(at);
            record.owner.get() != H5 && record.standby.is_some_and(|host| host.get() != H5)
        })
    };
    let horizon = fleet.horizon;
    while fleet.hosts[STANDBY_ONLY].up != hosts::Up::Down || !moved(fleet) {
        fleet.horizon = fleet.round - fleet.host_start;
        let stopped = fleet.run_hosts(live, slots);
        assert!(matches!(stopped, Err(Stopped::Stalled(_))), "{stopped:?}");
    }
    assert!(
        fleet.end_due(),
        "the end of H5's attaches is due; listed running from here, H5's silence reads unknown and never lost (LOST-NEEDS-TWO-CLASSES in failover::zone_loop::evidence), so its attaches stay live outside every role until zone 1 stops and the listing shows H5 stopped"
    );
    fleet.list_instance(STANDBY_ONLY, InstanceState::Running);
    fleet.horizon = horizon;
}

fn standby_lost_run(plant: Option<Plant>) -> Report {
    let config = match plant {
        Some(plant) => Config::zone_paused(1).hostile(plant, 0),
        None => Config::zone_paused(1),
    };
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    standby_lost(&mut fleet);
    let _guards = super::guards(&config);
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        list_h5_running(fleet, live, slots);
        fleet.run_hosts(live, slots)
    });
    report.expect("a run inside the limits")
}

fn unfenced(report: &Report) {
    assert_eq!(
        (report.hosts.nominations, report.takeovers),
        (0, 0),
        "H5, the standby of s3 and s5, owns no shard: its loss brings no nomination and so no takeover fence: {}",
        report.summary()
    );
}

fn missing(report: &Report) -> Vec<&'static str> {
    let situations = hosts::situations(report).into_iter();
    situations
        .filter(|(reached, _)| !reached)
        .map(|(_, witness)| witness)
        .collect()
}

/// What a serving duty's store writes to a leftover entry's active volume record before another writer's rewrite.
#[derive(Clone, Copy)]
enum DutyWrite {
    None,
    /// The other writer commits the record unchanged, and the duty's drop of the host's ended pairs, conditioned on
    /// the version before that commit, is refused.
    RefusedDrop,
    /// The other writer adds a second ended entry of the host with a pair of its own, and the duty's drop of that
    /// pair alone commits.
    DropOfASecondPair,
}

/// The report of a zone-paused run on root 1 under `plant`, whose fleet, once its host loop ends or stalls under
/// [`RETURN_HORIZON`], rewrites each leftover entry's active volume record by `rewrite` of the record and the entry's
/// host, after the duty store's write `duty` names. Each rewrite is one exact-version write straight to the shared
/// store, a writer that is no serving duty.
fn rewritten_after_the_host_loop(
    plant: Option<Plant>,
    duty: DutyWrite,
    rewrite: fn(&mut crate::failover::records::VolumeRecord, crate::failover::records::Host),
) -> Report {
    use crate::failover::records::{
        AttachmentEvent, EventKind, Host, RecordedPair, VolumeRecord, attachment_key,
    };
    use crate::storage::store::{Outcome, Store, Write};
    let config = match plant {
        Some(plant) => Config::zone_paused(1).hostile(plant, 0),
        None => Config::zone_paused(1),
    };
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    standby_lost(&mut fleet);
    let _inline = Inline::set();
    let report = fleet.play_script_with(draws, |fleet, live, slots| {
        list_h5_running(fleet, live, slots);
        fleet.horizon = RETURN_HORIZON;
        match fleet.run_hosts(live, slots) {
            Ok(()) | Err(Stopped::Stalled(_)) => {}
            Err(other) => return Err(other),
        }
        for (shard, host) in fleet.zone_log.leftover.clone() {
            let key = fleet
                .volume_key(shard)
                .expect("a down cell's volume record");
            let host = Host::new(host).expect("a host");
            let current = |fleet: &Fleet<'_>| {
                let item = fleet.store.0.borrow().current(&key).cloned();
                let item = item.expect("a stored volume record");
                let volume = VolumeRecord::decode(&item.value).expect("a stored volume record");
                (item.version, volume)
            };
            let commit = |fleet: &Fleet<'_>, expect, volume: &VolumeRecord| {
                let value = volume.encode();
                let outcome = Store::write(
                    &mut fleet.store.clone(),
                    &key,
                    &Write::Exact { expect, value },
                );
                assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
            };
            let (version, read) = current(fleet);
            match duty {
                DutyWrite::None => {}
                DutyWrite::RefusedDrop => {
                    commit(fleet, version, &read);
                    let mut dropped = read.clone();
                    dropped.pairs.retain(|pair| pair.host != host);
                    let drop = Write::Exact {
                        expect: version,
                        value: dropped.encode(),
                    };
                    let outcome = Store::write(&mut fleet.duty_store(), &key, &drop);
                    assert!(matches!(outcome, Outcome::NotCommitted(_)), "{outcome:?}");
                }
                DutyWrite::DropOfASecondPair => {
                    let held = (read.pairs.iter()).find(|pair| pair.host == host);
                    let held = *held.expect("the leftover entry's pair");
                    let ended = read.events.iter().find(|event| event.seq == held.attach);
                    let ended = *ended.expect("the pair's ended entry");
                    assert_eq!(ended.kind, EventKind::Ended);
                    let mut second = held;
                    second.attach = read.next;
                    second.pair.exhid =
                        crate::failover::identity::Exhid::new([0xEE; 16]).expect("an EXHID");
                    second.pair.key = attachment_key(read.next).expect("the entry's key");
                    let mut both = read.clone();
                    both.events.push(AttachmentEvent {
                        seq: read.next,
                        ..ended
                    });
                    both.next += 1;
                    both.pairs.push(second);
                    commit(fleet, version, &both);
                    let (version, both) = current(fleet);
                    let mut dropped = both.clone();
                    dropped.pairs.retain(|pair: &RecordedPair| *pair != second);
                    let drop = Write::Exact {
                        expect: version,
                        value: dropped.encode(),
                    };
                    let outcome = Store::write(&mut fleet.duty_store(), &key, &drop);
                    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
                }
            }
            let (version, mut volume) = current(fleet);
            rewrite(&mut volume, host);
            commit(fleet, version, &volume);
        }
        Ok(())
    });
    report.expect("the fleet's report")
}

#[test]
fn control_pairs_a_writer_other_than_the_duties_removes_fail_the_pair_drop_witness() {
    let report = rewritten_after_the_host_loop(
        Some(Plant::ListingWithheld),
        DutyWrite::None,
        |volume, host| {
            volume.pairs.retain(|pair| pair.host != host);
        },
    );
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!((zones.leftover.len(), zones.detached), (2, 0));
    assert_eq!(
        zones.dropped,
        0,
        "the pair-drop witness's third control: with the listing withheld the serving duties drop neither of H5's two pairs, and after the host loop a separate writer removes both; the witness credits a pair only after a serving duty's drop of ended pairs from its record, so it counts no drop: {}",
        report.summary()
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-pairs-dropped missing"),
        "{}",
        report.summary()
    );
    assert_eq!(
        missing(&report),
        [
            hosts::LEFTOVER_DROPS,
            hosts::LEFTOVER_DETACHES,
            hosts::FIXPOINT_TICKS
        ],
        "the run's host loop stops at RETURN_HORIZON with both pairs held, ahead of any detach of H5's instances and of a fixpoint count over the settle window, and the rewrite follows it; every witness ahead of the pair drops is reached"
    );
}

#[test]
fn control_pairs_a_writer_removes_after_a_duties_refused_drop_fail_the_pair_drop_witness() {
    let report = rewritten_after_the_host_loop(
        Some(Plant::ListingWithheld),
        DutyWrite::RefusedDrop,
        |volume, host| {
            volume.pairs.retain(|pair| pair.host != host);
        },
    );
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!((zones.leftover.len(), zones.detached), (2, 0));
    assert_eq!(
        zones.dropped,
        0,
        "the pair-drop witness's fourth control: with the listing withheld the serving duties commit no drop, and after the host loop a serving duty's drop of each of H5's two ended pairs is refused on a version another writer's commit took, and that writer then removes the pair; the witness credits a pair only to a serving duty's committed drop that removed it, so it counts no drop: {}",
        report.summary()
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-pairs-dropped missing"),
        "{}",
        report.summary()
    );
    assert_eq!(
        missing(&report),
        [
            hosts::LEFTOVER_DROPS,
            hosts::LEFTOVER_DETACHES,
            hosts::FIXPOINT_TICKS
        ],
        "the run's host loop stops at RETURN_HORIZON with both pairs held, ahead of any detach of H5's instances and of a fixpoint count over the settle window, and the rewrite follows it; every witness ahead of the pair drops is reached"
    );
}

#[test]
fn control_pairs_a_writer_removes_beside_a_duties_drop_of_another_pair_fail_the_pair_drop_witness()
{
    let report = rewritten_after_the_host_loop(
        Some(Plant::ListingWithheld),
        DutyWrite::DropOfASecondPair,
        |volume, host| volume.pairs.retain(|pair| pair.host != host),
    );
    assert!(report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!((zones.leftover.len(), zones.detached), (2, 0));
    assert_eq!(
        zones.dropped,
        0,
        "the pair-drop witness's fifth control: with the listing withheld the serving duties drop neither of H5's two pairs; after the host loop each record takes a second ended entry of H5 with a pair of its own, a serving duty's drop of that second pair commits, and a separate writer removes the pair the record held at the return; the witness credits an entry only when the duties' committed drops removed every pair its host held at the return, so it counts no drop: {}",
        report.summary()
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Unrun("witness leftover-pairs-dropped missing"),
        "{}",
        report.summary()
    );
    assert_eq!(
        missing(&report),
        [
            hosts::LEFTOVER_DROPS,
            hosts::LEFTOVER_DETACHES,
            hosts::FIXPOINT_TICKS
        ],
        "the run's host loop stops at RETURN_HORIZON with both pairs held, ahead of any detach of H5's instances and of a fixpoint count over the settle window, and the rewrite follows it; every witness ahead of the pair drops is reached"
    );
}

/// [`Fleet::reclaims`] requires a `Gone` event for the leftover host in the shard's volume record to credit a reclaim.
#[test]
fn a_leftover_entry_deleted_from_its_record_counts_no_reclaim() {
    let report = rewritten_after_the_host_loop(None, DutyWrite::None, |volume, host| {
        volume.events.retain(|event| event.host != host)
    });
    let zones = &report.zones;
    assert_eq!(
        (report.hosts.nominations, report.takeovers),
        (0, 0),
        "H5, the standby of s3 and s5, owns no shard: its loss brings no nomination and so no takeover fence"
    );
    assert_eq!(
        zones.leftover,
        [(3, H5), (5, H5)],
        "H5's attaches of s3 and s5 stand as leftover entries when zone 1 stops, and the standby-loss run returns zone 1 and drops, detaches and marks them gone inside RETURN_HORIZON"
    );
    assert_eq!((zones.dropped, zones.detached), (2, 2));
    assert_eq!(
        zones.reclaimed,
        0,
        "after the reclaims a writer deletes every entry of H5 from both records, so no record holds a Gone event of H5 and no entry counts reclaimed, while the pairs stay dropped and the instances detached: {}",
        report.summary()
    );
}

/// The standby's first nomination sets the earliest round for the fence's `End` of H0's attach.
#[test]
fn the_fence_ends_a_paused_owners_attach_at_its_standbys_nomination_before_any_leftover_end() {
    use crate::failover::zone_loop::plan::Step;
    let report = run_shared(&Config::zone_paused(1)).expect("a run inside the limits");
    let stopped = report.hosts.fired[1].expect("zone 1's stop");
    let advanced = |shard: u32, mark: bool| -> Vec<u64> {
        let rows = report.recon.outcomes.iter().filter(|row| row.advanced());
        let of_h0 = rows.filter(|row| match row.step {
            Step::End {
                shard: of, host, ..
            } => !mark && (of.get(), host.get()) == (shard, H0),
            Step::ReleaseAttach { shard: of, host } => {
                mark && (of.get(), host.get()) == (shard, H0)
            }
            _ => false,
        });
        of_h0.map(|row| row.round).collect()
    };
    for shard in [1, 2, 3] {
        let witnesses = report.hosts.addressed_witnesses.iter();
        let mut of_h0 =
            witnesses.filter(|witness| witness.2 == shard && witness.3.owner.get() == H0);
        let nominated = of_h0.next().map(|witness| witness.0);
        let ended = advanced(shard, false);
        let marked = advanced(shard, true).first().copied();
        let mut acquired = (report.hosts.takeovers.iter())
            .filter(|attempt| attempt.shard == shard && attempt.refused.is_none());
        let acquired = acquired.next().map(|attempt| attempt.round);
        let order = (nominated, ended.as_slice(), marked, acquired);
        assert!(
            matches!(order, (Some(nominated), &[ended], Some(marked), Some(acquired))
                if nominated <= ended && ended < marked && marked < acquired && acquired < stopped),
            "shard {shard}: H0 pauses and the standby nominates; the first nomination of H0's tenure, the fence's one End of H0's attach, its ReleaseAttach mark and the successor's acquired takeover stand in that order, ahead of zone 1's stop at round {stopped}: {order:?}"
        );
    }
    let zones = &report.zones;
    assert_eq!(
        (
            zones.leftover.len(),
            zones.down_ends.len(),
            zones.end_ticks.len(),
            zones.reclaimed
        ),
        (0, 0, 0, 0),
        "the fence ended and marked H0's attaches before zone 1 stopped, so the outage holds no leftover entry, no end and no reclaim of them: {:?}",
        zones.leftover
    );
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "the scenario's own run reaches the fenced form's witnesses, withdrawn and paused-owner-attaches-fenced: {}",
        report.summary()
    );
    let judged = |edit: fn(&mut Report)| {
        let mut altered = report.clone();
        edit(&mut altered);
        hosts::expected(&altered)
    };
    let unended: fn(&mut Report) = |report| {
        (report.recon.outcomes)
            .retain(|row| !matches!(row.step, Step::End { shard, .. } if shard.get() == 1));
    };
    let unmarked: fn(&mut Report) = |report| {
        (report.recon.outcomes).retain(
            |row| !matches!(row.step, Step::ReleaseAttach { shard, .. } if shard.get() == 2),
        );
    };
    let left: fn(&mut Report) = |report| report.zones.leftover.push((3, H0));
    let unnominated: fn(&mut Report) = |report| {
        (report.hosts.addressed_witnesses).retain(|witness| witness.2 != 3);
    };
    let unwithdrawn: fn(&mut Report) = |report| report.hosts.withdrawals.clear();
    let copies = [
        ("s1's End rows removed", unended, hosts::FENCED_ENDS),
        (
            "s2's ReleaseAttach rows removed",
            unmarked,
            hosts::FENCED_ENDS,
        ),
        ("H0's s3 entry left over", left, hosts::FENCED_ENDS),
        ("s3's nominations removed", unnominated, hosts::FENCED_ENDS),
        ("the withdrawals cleared", unwithdrawn, hosts::WITHDRAWN),
    ];
    for (what, edit, witness) in copies {
        assert_eq!(judged(edit), Verdict::Unrun(witness), "a copy with {what}");
    }
    assert_eq!(
        judged(|report| report.hosts.nominations = 0),
        Verdict::Unrun(hosts::LEFTOVER_ENDS),
        "a copy with no nomination is judged by the unfenced form, whose exact-ends witness the fenced run's empty leftover set misses"
    );
}

#[test]
fn the_standby_loss_run_ends_drops_detaches_and_reclaims_the_lost_standbys_leftover_entries() {
    let report = standby_lost_run(None);
    assert!(!report.planted);
    unfenced(&report);
    let zones = &report.zones;
    assert_eq!(zones.leftover, [(3, H5), (5, H5)]);
    assert_eq!(
        zones.down_ends,
        [],
        "no owner serves while the zone is down"
    );
    assert_eq!(
        zones.ended, zones.leftover,
        "each ends once behind the return"
    );
    assert_eq!(
        (zones.down_writes, zones.down_calls, zones.down_requests),
        (0, 0, [0, 0, 0])
    );
    assert!(
        zones.end_ticks.iter().all(|tick| tick.3),
        "{:?}",
        zones.end_ticks
    );
    assert_eq!((zones.dropped, zones.detached, zones.reclaimed), (2, 2, 2));
    assert_eq!(
        hosts::expected(&report),
        Verdict::Pass,
        "{}",
        report.summary()
    );
    let mut catalog = super::catalog::catalog().into_iter();
    let entry = catalog.find(|entry| entry.name == "zone-paused");
    let entry = entry.expect("the catalog's zone-paused entry");
    assert!(
        entry.met(&report),
        "the standby-loss run meets the catalog's zone-paused entry by the unfenced form of its outcome: {}",
        report.summary()
    );
    each_zone_paused_judgment_refuses_a_report_altered_to_miss_it(&report);
}

/// The restart queue of root 15's drawn zone loss: H0, H2 and H4 of zone 1 stop and return, five of
/// their eight queued restarts run, and H2 stops again while its cell 4 still waits. Its second return queues each
/// of its cells once, and a stopped host's queued restart leaves the queue until that return.
#[test]
fn a_host_that_stops_again_before_its_queued_restart_queues_each_cell_once() {
    let (mut returns, mut held) = (Vec::new(), Vec::new());
    for (member, lost) in [(0, &[0, 1, 2, 3][..]), (2, &[4, 5]), (4, &[6, 7])] {
        zones::stopped(&mut returns, &mut held, (member, lost));
    }
    for member in 0..6 {
        zones::returned(&mut returns, &mut held, member);
    }
    for ran in [(7, 4), (5, 2), (2, 0), (6, 4), (3, 0)] {
        returns.retain(|&queued| queued != ran);
    }
    assert_eq!(returns, [(0, 0), (1, 0), (4, 2)]);
    zones::stopped(&mut returns, &mut held, (2, &[4, 5]));
    assert_eq!(returns, [(0, 0), (1, 0)], "a stopped host's queued restart");
    returns.retain(|&queued| queued != (0, 0));
    zones::returned(&mut returns, &mut held, 2);
    assert_eq!(returns, [(1, 0), (4, 2), (5, 2)]);
}

/// A capturing cell's further INVALIDATEs on the two-zone layout, where the fleet judges the fence-before-admission
/// check. In the zone-loss run s0's duties run under a capture policy, and s0's boot workload acknowledges, after
/// its own INVALIDATE, an INVALIDATE of the other object of the group the history oracle judges its first
/// checkpoint object in ([`Fleet::also_invalidated`]). `Fleet::invalidate_each` stamps no admission for that
/// INVALIDATE. The check needs none: it judges a tenure's first admitted operation, the operation submitted
/// first, and s0's boot tenure submitted the first hit of its sweep before its workload ran. The stamp is that
/// hit's, and it reads fewer page commits than the shard's pages hold when the run ends, the workload's coverage
/// writes among them. The returning tenure restarts from a checkpoint the boot tenure published, is stamped by
/// its own sweep's first hit, and that sweep counts and receives the six seeded objects outside the two
/// INVALIDATEs. The fence check, retention and one owner pass, and the six returning owners acknowledge their
/// workloads.
#[test]
fn a_capturing_cells_further_invalidate_on_two_zones_leaves_its_tenures_stamped_by_their_sweeps() {
    use crate::oracle::MAX_KEYS;
    const CAPTURING: usize = 0;
    let config = Config::zone_loss(1);
    let mut draws = draws::Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    let objects = &fleet.cells[CAPTURING].world.objects;
    let numbers: Vec<u8> = objects.iter().map(|object| object.n).collect();
    let mut groups = numbers.chunks(MAX_KEYS);
    let group = groups.find(|group| group.contains(&BOOT_INVALIDATE));
    let group = group.expect("the group of the first checkpoint object");
    let other = group.iter().copied().find(|n| *n != BOOT_INVALIDATE);
    let other = other.expect("a whole group");
    // The return's workload invalidates object 2, which the boot workload must leave to it.
    assert_ne!(other, 2, "the group's other object");
    fleet.capturing = vec![CAPTURING];
    fleet.also_invalidated = vec![other];
    fleet.alarms.scripted = true;
    let _guards = super::guards(&config);
    let report = fleet.play_script(draws).expect("a run inside the limits");
    let shard = &report.shards[CAPTURING];
    let (boot, returned) = (shard.recoveries[0], shard.recoveries[1]);
    assert_eq!(shard.recoveries.len(), 2, "the boot and the return");
    assert_eq!(
        shard.invalidated,
        BTreeSet::from([BOOT_INVALIDATE, 2, other])
    );
    assert_eq!((boot.sweep, returned.sweep), (Some((8, 8)), Some((6, 6))));
    let (_, versions) = &report.evidence.histories[CAPTURING];
    let bump = versions.iter().find(|version| {
        (version.generation.get(), u64::from(version.attempts) * 2)
            == (returned.tenure.g, returned.tenure.a)
    });
    let named = bump.expect("the return's bump").checkpoint;
    let session = named.expect("a named checkpoint").session;
    assert_eq!(
        tenure_of(session),
        boot.tenure,
        "the return loaded a checkpoint the boot tenure published"
    );
    let (_, pages) = &report.evidence.fences[CAPTURING];
    let committed: usize = pages.iter().map(Vec::len).sum();
    for tenure in [boot.tenure, returned.tenure] {
        let stamps = report.evidence.admissions.iter();
        let stamp = stamps
            .into_iter()
            .find(|of| of.shard == shard.placement.shard && of.tenure == tenure);
        let stamp = stamp.expect("the tenure's first admission");
        assert_eq!(stamp.admitted, Admitted::Hit, "{tenure:?}");
        assert!(stamp.pages.iter().sum::<usize>() < committed, "{tenure:?}");
    }
    assert_eq!(report.zones.acknowledged, 6, "{:?}", report.zones.restarts);
    assert_eq!(
        report.verdicts.fenced,
        Some(Verdict::Pass),
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.retained,
        Verdict::Pass,
        "{}",
        report.summary()
    );
    assert_eq!(
        report.verdicts.one_owner,
        Verdict::Pass,
        "{}",
        report.summary()
    );
}
