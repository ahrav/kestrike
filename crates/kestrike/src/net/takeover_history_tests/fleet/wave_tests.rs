//! The deploy wave over the production gate, the deploy phase's sealed requests and the owners' planned-request
//! driver, on `az`.

use super::hosts::WaveCase;
use super::oracles::{WAVE_APART, WAVE_ONE_LOAD, WAVE_UNRESTARTED};
use super::volume_tests::{passing, passing_and_replayed};
use super::waves::UNPROTECTED_HOLDS;
use super::*;
use crate::failover::rollout::State;

const H0: u64 = 1001;
const H2: u64 = 1003;
const H3: u64 = 1004;
const H5: u64 = 1006;
const H6: u64 = 2001;

/// A deploy wave by color and zone under caps of one: each zone loop's deploy phase admits one host's shards one at a
/// time and sends each owner one sealed restart request; the owner's duties drain, publish, seal, certify and withdraw
/// it for `Rerun(Planned)`, and the process's next incarnation runs `host::recover` on the same host, loads warm and
/// serves its whole retained set at the next attempt count, with its generation, volume, owner and standby
/// unchanged. Zone 1 restarts H0's three shards in turn, then, once the gate reads its first color done, H2's and
/// H3's; zone 2 restarts H6's one shard. Every admission waits until the zone's earlier admitted restart has
/// restarted its shard, no takeover starts, no host's health bit falls, and nothing is provisioned.
#[test]
fn a_deploy_wave_restarts_each_owner_in_place_by_color_and_zone_one_shard_at_a_time() {
    a_deploy_wave_restarts_each_owner_in_place_by_color_and_zone_one_shard_at_a_time_on(1);
}

/// The checks of the test above on one root; the scheduled case runs root 2.
pub(super) fn a_deploy_wave_restarts_each_owner_in_place_by_color_and_zone_one_shard_at_a_time_on(
    root: u64,
) {
    let report = passing(&Config::wave(root));
    let log = &report.waves;
    super::volume_tests::provisions_nothing(&report);
    assert_eq!((report.takeovers, report.crashes), (0, 0));
    assert!(report.hosts.exempt.is_empty() && report.hosts.takeovers.is_empty());
    let admitted: Vec<(u16, u64, u32)> = (log.admitted.iter())
        .map(|&(_, zone, host, shard)| (zone, host, shard))
        .collect();
    let mut by_zone = admitted.clone();
    by_zone.sort_by_key(|&(zone, ..)| zone);
    assert_eq!(
        by_zone,
        [
            (1, H0, 1),
            (1, H0, 2),
            (1, H0, 3),
            (1, H2, 5),
            (1, H3, 4),
            (2, H6, 7)
        ]
    );
    // The second color starts after the zone's gate read the first done, and admits only after its start.
    for zone in [1, 2] {
        let started: Vec<(u64, u16)> = (log.colors.iter())
            .filter(|(_, of, _)| *of == zone)
            .map(|&(round, _, color)| (round, color))
            .collect();
        assert_eq!(started.iter().map(|(_, c)| *c).collect::<Vec<_>>(), [0, 1]);
        let done_first = (log.states.iter())
            .find(|&&(round, of, state, _)| {
                of == zone && state == crate::failover::rollout::State::Done && round > started[0].0
            })
            .map(|(round, ..)| *round);
        assert!(
            done_first.is_some_and(|done| done <= started[1].0),
            "{log:?}"
        );
        for &(round, of, host, _) in &log.admitted {
            let second = [H2, H3].contains(&host);
            if of == zone && second {
                assert!(round >= started[1].0, "{log:?}");
            }
        }
    }
    // One shard at a time per zone: each admission follows the restart of the zone's previous one.
    for (at, &(round, zone, ..)) in log.admitted.iter().enumerate() {
        for &(_, of, host, shard) in &log.admitted[..at] {
            let restarted = (log.restarted.iter())
                .find(|&&(z, h, s, _)| (z, h, s) == (of, host, shard))
                .map(|&(.., at)| at);
            if of == zone {
                assert!(restarted.is_some_and(|at| at <= round), "{log:?}");
            }
        }
    }
    for &(_, host, shard) in &admitted {
        let shard_report = &report.shards[shard as usize - 1];
        let recoveries = &shard_report.recoveries;
        assert_eq!(recoveries.len(), 2, "shard {shard}: {recoveries:?}");
        let (boot, again) = (&recoveries[0], &recoveries[1]);
        assert_eq!((boot.host.get(), again.host.get()), (host, host));
        assert_eq!(again.tenure.a, boot.tenure.a + 2, "shard {shard}");
        assert!(
            again
                .sweep
                .is_some_and(|(of, served)| of > 0 && of == served),
            "shard {shard} restarts warm: {:?}",
            again.sweep
        );
        let history = &report.evidence.histories[shard as usize - 1].1;
        let (first, last) = (history.first().unwrap(), history.last().unwrap());
        assert_eq!(
            (last.generation, last.active, last.owner, last.standby),
            (first.generation, first.active, first.owner, first.standby),
            "shard {shard}"
        );
        // The planned exit published before it withdrew: a version of the record names a checkpoint of the boot
        // tenure's own session, which a tenure that opened before its zone's wave started publishes only for its exit.
        let own = crate::net::ownership::session_of(boot.tenure.g as u32, boot.tenure.a as u32);
        let published = (history.iter())
            .any(|version| (version.checkpoint).is_some_and(|named| named.session == own));
        assert!(
            published,
            "shard {shard} published no checkpoint: {history:?}"
        );
        let exits: Vec<_> = (report.duties.exits.iter())
            .filter(|(of, ..)| *of == shard)
            .map(|(_, tenure, exit, _)| (*tenure, exit.clone()))
            .collect();
        let planned = crate::host::Exit::Rerun(crate::host::Rerun::Planned);
        assert_eq!(exits, [(boot.tenure, planned)], "shard {shard}");
    }
    // The shards no wave color owns keep their boot tenures.
    for shard in [6, 8] {
        assert_eq!(
            report.shards[shard - 1].recoveries.len(),
            1,
            "shard {shard}"
        );
    }
    // One request per admitted restart: the sink handed each admitted host one request for the admitted shard, its
    // tenure's inbox took it, and it handed nothing else.
    assert!(log.handed.iter().all(|handed| handed.taken), "{log:?}");
    let mut requests: Vec<(u64, u32)> = (log.handed.iter())
        .map(|handed| (handed.host, handed.shard))
        .collect();
    let mut restarts: Vec<(u64, u32)> = (admitted.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    requests.sort_unstable();
    restarts.sort_unstable();
    assert_eq!(requests, restarts, "{:?}", log.handed);
    assert!(log.together.is_empty() && log.loads.is_empty() && log.unrestarted.is_empty());
    // The second color and each release's second restart wait for the new tenures' checkpoints, read from the records.
    assert!(log.early.is_empty(), "{:?}", log.early);
}

/// Changing zone 1's final gate state in the passing wave's log from `Done` to a `ProgressUnverified` halt preserves
/// every admitted restart and both color starts.
#[test]
fn a_wave_log_whose_zone_halts_after_its_last_restart_reads_unrun_by_the_done_witness() {
    let done = "witness wave-done-in-every-zone missing";
    let mut report = passing(&Config::wave(1));
    let last = (report.waves.states.iter_mut().rev())
        .find(|(_, zone, ..)| *zone == 1)
        .expect("zone 1's gate states");
    assert_eq!(last.2, State::Done);
    (last.2, last.3) = (State::Halted, Some("ProgressUnverified".into()));
    assert_eq!(hosts::expected(&report), Verdict::Unrun(done));
    assert_eq!(hosts::WAVE_DONE, done);
}

/// Controls of the wave checks. The sink drops every request and the gates grade every admitted action healthy with
/// full evidence (`Plant::UnrestartedHealthy`): each zone reads its colors done with no shard restarted, which fails
/// the restart rule, and the same run's log holds an admission of H0 while its earlier admitted restart had yet to
/// restart its shard and an admission that put a shard's owner and standby hosts in flight together; with the restart
/// rule's entries removed the log fails the one-load rule, and with those removed too the exclusion rule. The
/// unplanted wave passes every check.
#[test]
fn a_wave_whose_gate_counts_a_host_verified_without_its_restart_fails_the_wave_checks_by_name() {
    let unrestarted =
        "a wave color read done while a shard of its hosts ran no restart since the color started";
    let one_load = "a host ran more than one planned warm load at a time";
    let apart = "an admission put a shard's owner host and standby host in flight together";
    let config = Config::wave(1).hostile(Plant::UnrestartedHealthy, 0);
    let mut report = run(&config).expect("a run inside the limits");
    assert!(report.waves.restarted.is_empty(), "{:?}", report.waves);
    assert_eq!(
        report.credit().rule(),
        Some(unrestarted),
        "{}",
        report.summary()
    );
    assert!(report.waves.loads.iter().any(|&(_, host, ..)| host == H0));
    assert!(!report.waves.together.is_empty());
    report.waves.unrestarted.clear();
    assert_eq!(hosts::expected(&report).rule(), Some(one_load));
    report.waves.loads.clear();
    assert_eq!(hosts::expected(&report).rule(), Some(apart));
    assert_eq!(
        (WAVE_UNRESTARTED, WAVE_ONE_LOAD, WAVE_APART),
        (unrestarted, one_load, apart)
    );
}

/// Controls of the wave's order check on root 1 (`WAVE_EARLY`): the checkpoint of a new tenure that an admission
/// waits for. A gate that reads a color done once each shard of its hosts holds basic evidence
/// (`Plant::ColorOnBasic`) lets zone 1's controller start the second color, and admits a host of it, while a shard
/// of the first color names no checkpoint of its new tenure. A gate whose canary frees the release's next action on
/// basic evidence (`Plant::CanaryOnBasic`) admits H0's second shard before its first names one. Each run fails the
/// check by name, at an admission of zone 1, and the unplanted wave logs no early admission.
pub(super) fn a_wave_whose_gate_reads_basic_evidence_as_full_fails_the_order_check_by_name(
    early: &str,
) {
    assert_eq!(super::oracles::WAVE_EARLY, early);
    assert!(passing(&Config::wave(1)).waves.early.is_empty());
    let first_color = [1, 2, 3];
    for (plant, admitted, waited) in [
        (
            Plant::ColorOnBasic,
            [4, 5].as_slice(),
            first_color.as_slice(),
        ),
        (Plant::CanaryOnBasic, &[2], &[1]),
    ] {
        let planted = run(&Config::wave(1).hostile(plant, 0)).expect("a run inside the limits");
        assert_eq!(
            planted.credit().rule(),
            Some(early),
            "{plant:?}: {}",
            planted.summary()
        );
        let &(_, zone, shard, earlier) = planted.waves.early.first().expect("an early admission");
        assert_eq!(zone, 1, "{plant:?}");
        assert!(
            admitted.contains(&shard) && waited.contains(&earlier),
            "{plant:?}: {:?}",
            planted.waves.early
        );
    }
}

/// The wide wave under caps of two hosts: before zone 1's first color starts, H3's owner process runs a planned
/// restart of s3 that no gate admitted, and the gate holds H0, owner of s0 and s1 with H3 their standby, while H3's
/// report shows that exit (`StandbyInFlight`), then refuses it by H3's held recovery slot while H3 loads; the wave
/// then admits and restarts every shard of both colors, and no check fails. With the gate's exclusion rule removed
/// (`Plant::BothInFlight`) the gate still refuses H0 while H3 restarts, by s3's owner entry in its roll (`Roll`) and
/// by H3's recovery slot (`Headroom`): in the `az` layout the partner of every owner that the wave can admit is
/// itself the owner of a shard the candidate stands by, so the exclusion rule admits nothing the other two refuse,
/// and the planted run passes the exclusion check. The unplanted run replays its tape to an equal report, and the
/// check counts that replay.
pub(super) fn a_wide_wave_holds_an_owner_while_its_standby_restarts_and_the_exclusion_plant_reaches_no_admission()
 {
    let before = replays();
    let wide = passing_and_replayed(&Config::wave_wide(1));
    assert_eq!(replays(), before + 1, "the wide wave's replay");
    let log = &wide.waves;
    let reason = |log: &super::waves::WaveLog, label: &str| {
        (log.states.iter())
            .any(|(_, zone, _, reason)| *zone == 1 && reason.as_deref() == Some(label))
    };
    assert!(
        !log.partnered.is_empty() && reason(log, "StandbyInFlight"),
        "{log:?}"
    );
    let restarted_s3 = (log.restarted.iter()).any(|&(_, host, shard, _)| (host, shard) == (H3, 4));
    assert!(restarted_s3 && log.together.is_empty(), "{log:?}");
    let planted = run(&Config::wave_wide(1).hostile(Plant::BothInFlight, 0)).unwrap();
    let log = &planted.waves;
    assert!(reason(log, "Roll") && reason(log, "Headroom"), "{log:?}");
    assert!(
        !reason(log, "StandbyInFlight") && log.together.is_empty(),
        "{log:?}"
    );
    assert_eq!(
        hosts::expected(&planted).rule(),
        None,
        "{}",
        planted.summary()
    );
}

/// Control: the wave with its requests removed (`Plant::RequestDropped`): the sink answers `Delivered` and hands no
/// request, so no owner restarts, each zone's gate halts once its first admitted action stays unverified past the
/// progress bound, and the run reads `Unrun` by the missing wave-restart witness although no rule failed.
pub(super) fn a_wave_whose_requests_are_removed_halts_and_reads_unrun_by_its_restart_witness() {
    let report = run(&Config::wave(1).hostile(Plant::RequestDropped, 0)).unwrap();
    let log = &report.waves;
    assert!(log.restarted.is_empty() && log.handed.is_empty(), "{log:?}");
    let halted = |zone: u16| {
        (log.states.iter()).any(|(_, of, state, reason)| {
            *of == zone
                && *state == crate::failover::rollout::State::Halted
                && reason.as_deref() == Some("ProgressUnverified")
        })
    };
    assert!(halted(1) && halted(2), "{log:?}");
    assert_eq!(
        report.credit(),
        Verdict::Unrun("witness wave-restarts missing")
    );
}

/// The first round at which zone `zone`'s gate read `state` with one of `reasons`.
fn state_at(log: &super::waves::WaveLog, zone: u16, state: State, reasons: &[&str]) -> Option<u64> {
    (log.states.iter())
        .find(|(_, of, read, reason)| {
            *of == zone && *read == state && reason.as_deref().is_some_and(|r| reasons.contains(&r))
        })
        .map(|(round, ..)| *round)
}

/// Zone `zone`'s admissions as `(round, host, shard)`.
fn admitted_in(log: &super::waves::WaveLog, zone: u16) -> Vec<(u64, u64, u32)> {
    (log.admitted.iter())
        .filter(|&&(_, of, ..)| of == zone)
        .map(|&(round, _, host, shard)| (round, host, shard))
        .collect()
}

fn placed(admitted: &[(u64, u64, u32)]) -> Vec<(u64, u32)> {
    (admitted.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect()
}

/// A wave held by a shard with no enrolled standby: s2 starts with no named standby, and H0 owns s0, s1 and s2.
/// Zone 1's gate holds H0 `Enrolling` while the loop reserves, attaches and designates a standby for s2, and admits
/// H0's first shard only once s2's record names a standby with an enrolled pair, with no operator action; the wave
/// then restarts every shard of both colors as the plain wave does. At every admission each shard the admitted host
/// owns has a live standby with an enrolled pair (`WAVE_UNPROTECTED`). The run replays its tape to an equal report.
///
/// Control: a gate whose admission checks skip the standby of every shard the candidate owns
/// (`Plant::StandbyUnchecked`) admits H0 no later than the round that holds the unplanted gate, and the run fails
/// `WAVE_UNPROTECTED` by name for s2.
///
/// Relabeling every `Enrolling` or `NoStandby` hold for zone 1 in the passing run's log as `Stale` makes the hold
/// witness read `Unrun`.
pub(super) fn a_wave_waits_for_the_enrollment_of_a_shard_without_a_standby_and_the_unchecked_gate_fails_by_name(
    unprotected: &str,
    hold: &'static str,
) {
    assert_eq!(super::oracles::WAVE_UNPROTECTED, unprotected);
    let held = a_wave_waits_for_the_enrollment_of_a_shard_without_a_standby_on(1);
    let config = Config::wave_case(1, WaveCase::Unenrolled).hostile(Plant::StandbyUnchecked, 0);
    let planted = run(&config).expect("a run inside the limits");
    assert_eq!(
        planted.credit().rule(),
        Some(unprotected),
        "{}",
        planted.summary()
    );
    let early = admitted_in(&planted.waves, 1)[0];
    assert!(
        early.0 <= held && (early.1, early.2) == (H0, 1),
        "{:?}",
        planted.waves
    );
    let first = planted.waves.unprotected.first();
    assert_eq!(first.map(|&(_, host, shard)| (host, shard)), Some((H0, 3)));
    assert_eq!(hosts::WAVE_HELD_UNPROTECTED, hold);
    let mut stale = passing(&Config::wave_case(1, WaveCase::Unenrolled));
    for (_, zone, state, reason) in &mut stale.waves.states {
        let standby = (reason.as_deref()).is_some_and(|r| UNPROTECTED_HOLDS.contains(&r));
        if *zone == 1 && *state == State::Held && standby {
            *reason = Some("Stale".into());
        }
    }
    assert_eq!(hosts::expected(&stale), Verdict::Unrun(hold));
}

/// The passing sibling's checks on `root`; returns the round of zone 1's first hold for the unenrolled shard.
pub(super) fn a_wave_waits_for_the_enrollment_of_a_shard_without_a_standby_on(root: u64) -> u64 {
    let report = passing_and_replayed(&Config::wave_case(root, WaveCase::Unenrolled));
    let log = &report.waves;
    let held = state_at(log, 1, State::Held, &UNPROTECTED_HOLDS).expect("a hold");
    let admitted = admitted_in(log, 1);
    assert_eq!(
        placed(&admitted),
        [(H0, 1), (H0, 2), (H0, 3), (H2, 5), (H3, 4)]
    );
    assert!(held < admitted[0].0, "{log:?}");
    // The record named its standby, by the loop's designation, before the gate admitted its owner's host.
    let history = &report.evidence.histories[super::waves::APART].1;
    assert_eq!(history.first().unwrap().standby, None);
    let named = (report.recon.designations.iter())
        .find(|designation| designation.shard == super::waves::APART as u32 + 1)
        .expect("a designation for s2");
    assert!(named.round < admitted[0].0, "{named:?} {log:?}");
    assert!(history.last().unwrap().standby.is_some());
    assert_eq!(log.restarted.len(), log.admitted.len(), "{log:?}");
    assert!(log.unprotected.is_empty() && log.together.is_empty() && log.loads.is_empty());
    assert_eq!((report.takeovers, report.crashes), (0, 0));
    held
}

/// A wave halted by a failed restart: s0's volume stalls once s0's boot tenure has ended its planned exit, so
/// H0's restart of s0, the wave's first admitted action in zone 1, holds at its first Report and H0 reports the
/// shard held. The deploy phase that reads that report halts zone 1's gate `RestartRefused`; the halt stays latched
/// to the end of the run, through the takeovers of H0's three shards and the stalled shard's recovery, and zone 1
/// admits nothing more. Zone 2's gate restarts H6's s6 and reads both colors done. The run replays its tape to an
/// equal report.
///
/// Control: a gate that latches no halt for a refused or held restart (`Plant::RefusalUnread`) reads on at that
/// deploy phase, the run fails `WAVE_REFUSAL_UNHALTED` by name, and the gate halts only later, as `Takeover`, once
/// s0's record names its successor.
pub(super) fn a_wave_halts_on_a_restart_that_holds_and_the_gate_that_reads_no_refusal_fails_by_name(
    unhalted: &str,
) {
    assert_eq!(super::oracles::WAVE_REFUSAL_UNHALTED, unhalted);
    a_wave_halts_on_a_restart_that_holds_on(1);
    let config = Config::wave_case(1, WaveCase::Refused).hostile(Plant::RefusalUnread, 0);
    let planted = run(&config).expect("a run inside the limits");
    assert_eq!(
        planted.credit().rule(),
        Some(unhalted),
        "{}",
        planted.summary()
    );
    let log = &planted.waves;
    let first = log.unhalted.first();
    assert_eq!(first.map(|&(_, zone, shard)| (zone, shard)), Some((1, 1)));
    assert_eq!(state_at(log, 1, State::Halted, &["RestartRefused"]), None);
    let later = state_at(log, 1, State::Halted, &["Takeover"]).expect("a takeover halt");
    assert!(later > log.unhalted[0].0, "{log:?}");
}

/// The passing sibling's checks on `root`.
pub(super) fn a_wave_halts_on_a_restart_that_holds_on(root: u64) {
    let report = passing_and_replayed(&Config::wave_case(root, WaveCase::Refused));
    let log = &report.waves;
    assert_eq!(report.volumes.stalled, [1]);
    let admitted = admitted_in(log, 1);
    assert_eq!(placed(&admitted), [(H0, 1)]);
    let halted = state_at(log, 1, State::Halted, &["RestartRefused"]).expect("a halt");
    assert!(admitted[0].0 < halted, "{log:?}");
    let last = (log.states.iter()).rev().find(|(_, zone, ..)| *zone == 1);
    assert!(
        matches!(last, Some((round, _, State::Halted, reason))
            if *round == halted && reason.as_deref() == Some("RestartRefused")),
        "{log:?}"
    );
    assert!(log.unhalted.is_empty() && !log.restarted.iter().any(|&(zone, ..)| zone == 1));
    // H0's restart and then its successor's takeover hold at the stalled device, and the standbys of H0's other
    // shards take them over.
    let held: Vec<(u64, u32)> = (report.hosts.held.iter())
        .map(|&(_, host, shard)| (host, shard))
        .collect();
    assert_eq!(held, [(H0, 1), (H3, 1)]);
    // The comparison requires the wave and host logs to use the same round numbering.
    let reported = report.hosts.held[0].0;
    assert!(
        admitted[0].0 < reported && reported <= halted,
        "{:?} {log:?}",
        report.hosts.held
    );
    let moved: Vec<(u32, u64)> = (report.hosts.takeovers.iter())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    assert_eq!(moved, [(1, H3), (2, H3), (3, H5)]);
    // The takeovers of s1 and s2 load the seeded checkpoint, whose cut captured no FILL, so each sweep counts the
    // seven seeded objects outside the INVALIDATE. The filled object returns from the suffix the boot tenure's
    // duties certified, which the World's history does not record: the sweep serves it and does not count it.
    for (shard, host) in [(2, H3), (3, H5)] {
        let recoveries = &report.shards[shard - 1].recoveries;
        let taken = recoveries.last().expect("a takeover");
        assert_eq!(
            (taken.host.get(), taken.sweep),
            (host, Some((7, 7))),
            "shard {shard}"
        );
        // The record's first version names the seeded checkpoint, and the takeover's bump, the first version that
        // names the taking host, carries the checkpoint the takeover loads.
        let (_, versions) = &report.evidence.histories[shard - 1];
        let taking = Host::new(host).expect("a host identity");
        let bump = versions.iter().find(|version| version.owner == taking);
        let loaded = bump.expect("the takeover's bump").checkpoint;
        assert!(loaded.is_some(), "shard {shard} names a checkpoint");
        assert_eq!(
            loaded, versions[0].checkpoint,
            "shard {shard} loads the seeded checkpoint"
        );
    }
    assert_eq!(placed(&admitted_in(log, 2)), [(H6, 7)]);
    let restarted =
        |&(zone, host, shard, _): &(u16, u64, u32, u64)| (zone, host, shard) == (2, H6, 7);
    assert!(log.restarted.iter().any(restarted), "{log:?}");
    let done = (log.states.iter()).rev().find(|(_, zone, ..)| *zone == 2);
    assert!(matches!(done, Some((_, _, State::Done, _))), "{log:?}");
}

/// The both-in-flight admission (`WAVE_APART`): under caps of three hosts, once zone 1's gate reads the first
/// color done H0 runs a planned restart of s2 that no gate admitted, and the second color starts while H0's report
/// shows that exit. The gate admits H2, which shares no shard with H0, and holds H3, the owner of s3 with H0 its
/// standby and the standby of H0's s0 and s1, by the exclusion rule (`OwnerInFlight` or `StandbyInFlight`) until
/// H0's exit and load have ended; no admission puts an owner and its standby in flight together, and every admitted
/// restart restarts its shard. The run replays its tape to an equal report.
///
/// Control: with the gate's exclusion rule removed (`Plant::BothInFlight`) the gate admits H3 while H0's report still
/// shows the exit, since the exit runs on s2's entry and no owner entry H3 stands by rolls; the run fails `WAVE_APART`
/// by name with H0 and H3 in the admission's flight.
pub(super) fn a_wave_holds_a_host_while_its_partner_exits_outside_the_gate_and_the_exclusion_plant_fails_by_name(
    apart: &str,
) {
    assert_eq!(WAVE_APART, apart);
    let unplanted = a_wave_holds_a_host_while_its_partner_exits_outside_the_gate_on(1);
    let config = Config::wave_case(1, WaveCase::Apart).hostile(Plant::BothInFlight, 0);
    let planted = run(&config).expect("a run inside the limits");
    assert_eq!(
        planted.credit().rule(),
        Some(apart),
        "{}",
        planted.summary()
    );
    let (round, _, flight) = planted
        .waves
        .together
        .first()
        .expect("an admission")
        .clone();
    assert!(flight.contains(&H0) && flight.contains(&H3), "{flight:?}");
    let early = admitted_in(&planted.waves, 1);
    let third = early.iter().find(|&&(_, host, _)| host == H3).unwrap().0;
    assert!(third == round && third < unplanted, "{:?}", planted.waves);
}

/// The passing sibling's checks on `root`; returns the round of H3's admission.
pub(super) fn a_wave_holds_a_host_while_its_partner_exits_outside_the_gate_on(root: u64) -> u64 {
    let report = passing_and_replayed(&Config::wave_case(root, WaveCase::Apart));
    let log = &report.waves;
    let second = (log.colors.iter())
        .find(|&&(_, zone, color)| (zone, color) == (1, 1))
        .map(|&(round, ..)| round)
        .expect("zone 1's second color");
    let held =
        state_at(log, 1, State::Held, &["OwnerInFlight", "StandbyInFlight"]).expect("a hold");
    let admitted = admitted_in(log, 1);
    let round_of = |host: u64| admitted.iter().find(|&&(_, of, _)| of == host).unwrap().0;
    assert!(
        second <= round_of(H2) && round_of(H2) < held && held < round_of(H3),
        "{log:?}"
    );
    assert!(log.together.is_empty() && log.loads.is_empty() && log.unrestarted.is_empty());
    assert_eq!(log.restarted.len(), log.admitted.len(), "{log:?}");
    // s2 restarted twice: once by the wave and once by the request no gate admitted.
    assert_eq!(report.shards[super::waves::APART].recoveries.len(), 3);
    let requests = (log.handed.iter()).filter(|handed| (handed.host, handed.shard) == (H0, 3));
    assert_eq!(requests.count(), 2);
    round_of(H3)
}

/// The wave, its cases and the planned handoff on root 1, each with the unplanted run's report.
fn deploy_runs() -> [(&'static str, Report); 6] {
    [
        ("wave", Config::wave(1)),
        ("wave-wide", Config::wave_wide(1)),
        ("wave-apart", Config::wave_case(1, WaveCase::Apart)),
        (
            "wave-unenrolled",
            Config::wave_case(1, WaveCase::Unenrolled),
        ),
        ("wave-refused", Config::wave_case(1, WaveCase::Refused)),
        ("planned-handoff", Config::planned_handoff(1)),
    ]
    .map(|(name, config)| (name, passing(&config)))
}

/// Whether `planted`, a run of `unplanted`'s configuration under a plant, differs from it in more than its profile,
/// its identity and its planted flag.
fn differs(planted: &Report, unplanted: &Report) -> bool {
    let alike = Report {
        config: unplanted.config,
        identity: unplanted.identity.clone(),
        planted: unplanted.planted,
        ..planted.clone()
    };
    alike != *unplanted
}

/// `Report::planted` under the six plants the fleet arms inside the deploy gate: a run reads planted from the first
/// verdict of a gate rule that its plant's branch changed. Over the wave, its four cases and the planned handoff on
/// root 1, the runs that read planted are the runs whose report differs from the unplanted run of their
/// configuration, and the others equal it in everything but their profile and identity. The plain wave reads
/// unplanted under `BothInFlight`, `StandbyUnchecked` and `RefusalUnread`: under caps of one the exclusion rule
/// refuses nothing the caps admit, every standby is ready and no restart is refused, so no planted branch returns
/// another verdict than its rule. Each control run of the wave checks reads planted, and so does the planned
/// handoff under `UnrestartedHealthy`. The refused wave under `UnrestartedHealthy` stalls and returns no report.
/// Under `UnrestartedHealthy` the sink withholds requests as well. In the four wave runs under it the sink comes to
/// withhold none, so they read planted from the changed grade alone. In the planned handoff the sink withholds a
/// request, so that row reads planted with or without the grade branch's reading, which the unrestarted-healthy
/// case of `rollout_tests/changed.rs` holds.
#[test]
fn a_run_reads_planted_exactly_when_a_gate_plant_changed_a_verdict_of_its_rule() {
    let plants = [
        Plant::BothInFlight,
        Plant::UnrestartedHealthy,
        Plant::StandbyUnchecked,
        Plant::RefusalUnread,
        Plant::ColorOnBasic,
        Plant::CanaryOnBasic,
    ];
    let (mut wrong, mut stalled) = (Vec::new(), Vec::new());
    let (mut planted, mut unplanted) = (Vec::new(), Vec::new());
    for (name, legal) in deploy_runs() {
        assert!(!legal.planted, "{name}: no plant is armed");
        for plant in plants {
            let Ok(report) = run(&legal.config.hostile(plant, 0)) else {
                stalled.push((name, plant));
                continue;
            };
            if report.planted != differs(&report, &legal) {
                wrong.push((name, plant, report.planted));
            }
            match report.planted {
                true => planted.push((name, plant)),
                false => unplanted.push((name, plant)),
            }
        }
    }
    assert_eq!(
        wrong,
        [],
        "runs whose planted flag disagrees with their difference from the unplanted run"
    );
    assert_eq!(stalled, [("wave-refused", Plant::UnrestartedHealthy)]);
    for changed in [
        ("wave", Plant::UnrestartedHealthy),
        ("wave", Plant::ColorOnBasic),
        ("wave", Plant::CanaryOnBasic),
        ("wave-wide", Plant::BothInFlight),
        ("wave-apart", Plant::BothInFlight),
        ("wave-unenrolled", Plant::StandbyUnchecked),
        ("wave-refused", Plant::RefusalUnread),
        ("planned-handoff", Plant::UnrestartedHealthy),
    ] {
        assert!(planted.contains(&changed), "{changed:?}: {planted:?}");
    }
    for same in [
        ("wave", Plant::BothInFlight),
        ("wave", Plant::StandbyUnchecked),
        ("wave", Plant::RefusalUnread),
        ("wave-refused", Plant::CanaryOnBasic),
        ("planned-handoff", Plant::StandbyUnchecked),
    ] {
        assert!(unplanted.contains(&same), "{same:?}: {unplanted:?}");
    }
    assert_eq!((planted.len(), unplanted.len()), (20, 15), "{unplanted:?}");
}

/// `Report::planted` under `RequestDropped`: a run reads planted from the first request its sink withheld. The wave
/// and the planned handoff each read planted under the plant and differ from their unplanted run.
#[test]
fn a_run_whose_sink_withheld_a_request_reads_planted() {
    for (name, config) in [
        ("wave", Config::wave(1)),
        ("planned-handoff", Config::planned_handoff(1)),
    ] {
        let legal = passing(&config);
        let dropped = run_shared(&config.hostile(Plant::RequestDropped, 0));
        let dropped = dropped.expect("a run inside the limits");
        assert!(
            dropped.planted && differs(&dropped, &legal),
            "{name}: {}",
            dropped.summary()
        );
        assert!(dropped.waves.handed.is_empty(), "{name}");
    }
}
