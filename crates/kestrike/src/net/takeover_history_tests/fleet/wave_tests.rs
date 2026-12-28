//! The deploy wave over the production gate, the deploy phase's sealed requests and the owners' planned-request
//! driver, on `az`.

use super::hosts::WaveCase;
use super::oracles::{WAVE_APART, WAVE_ONE_LOAD, WAVE_UNRESTARTED};
use super::volume_tests::{passing, passing_and_replayed};
use super::waves::UNPROTECTED_HOLDS;
use super::waves::{Met, Waves};
use super::*;
use crate::failover::records::NamedCheckpoint;
use crate::failover::rollout::tests as gate_tests;
use crate::failover::rollout::tests::{A, B, NEW, release, start};
use crate::failover::rollout::{Action, Command, State};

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
        // tenure's own session, which a tenure that opened over a named checkpoint before its zone's wave started
        // publishes only for its exit. A boot tenure that opened cold would publish one at its open as well
        // (`Duties::settle`), and this check would not tell the two apart.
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

/// Control of the restart rule at a color the gate reads done on the tick that started it. A gate that reads every
/// color after the release's first done (`Plant::LaterColorDone`) restarts zone 1's first color as the unplanted
/// wave does, and reads its second color done at once: its outcome repeats the state and reason of the first color's
/// end, no host of the second color is admitted, and s3 and s4, which H3 and H2 own, keep their boot tenures. The
/// run reaches every wave witness, and fails the restart rule by name at zone 1's second color.
#[test]
fn a_wave_whose_gate_reads_its_second_color_done_at_its_start_fails_the_restart_rule_by_name() {
    let unrestarted =
        "a wave color read done while a shard of its hosts ran no restart since the color started";
    let planted = run(&Config::wave(1).hostile(Plant::LaterColorDone, 0)).expect("a run");
    let log = &planted.waves;
    let first: Vec<(u64, u32)> = placed(&admitted_in(log, 1));
    assert_eq!(first, [(H0, 1), (H0, 2), (H0, 3)], "{log:?}");
    let witnesses = super::waves::witnesses(&planted);
    assert!(
        witnesses.iter().all(|(reached, _)| *reached),
        "{witnesses:?}"
    );
    // Zone 1's gate changed state for the last time when it read the first color done.
    let started: Vec<u64> = (log.colors.iter())
        .filter(|(_, zone, _)| *zone == 1)
        .map(|(round, ..)| *round)
        .collect();
    let (last, _, state, _) = (log.states.iter().rev())
        .find(|(_, zone, ..)| *zone == 1)
        .expect("zone 1's gate states");
    assert_eq!(*state, State::Done);
    assert!(started.len() == 2 && *last <= started[1], "{log:?}");
    for shard in [4, 5] {
        assert_eq!(planted.shards[shard - 1].recoveries.len(), 1, "{shard}");
    }
    let flagged: Vec<(u16, u16, u32)> = (log.unrestarted.iter())
        .map(|&(_, zone, color, shard)| (zone, color, shard))
        .collect();
    assert_eq!(flagged, [(1, 1, 4), (1, 1, 5)]);
    assert_eq!(
        planted.credit().rule(),
        Some(unrestarted),
        "{}",
        planted.summary()
    );
    assert_eq!(WAVE_UNRESTARTED, unrestarted);
}

/// Control of the one-load rule past the attempt bump. A gate that grades a restart healthy once its record reads
/// the next attempt count on the admitted host (`Plant::HealthyAtBump`) admits H0's second shard on the tick that
/// reads the first shard's bump, while the first shard's new tenure is still in its bring-up: that tenure's sweep
/// starts later than the admission. The run fails the one-load rule by name at that admission, and at the admission
/// of H0's third shard the log holds the same row for the second. The unplanted wave logs none.
#[test]
fn a_wave_whose_gate_reads_a_restart_healthy_at_its_bump_fails_the_one_load_rule_by_name() {
    let one_load = "a host ran more than one planned warm load at a time";
    assert!(passing(&Config::wave(1)).waves.loads.is_empty());
    let planted = run(&Config::wave(1).hostile(Plant::HealthyAtBump, 0)).expect("a run");
    let log = &planted.waves;
    let loads: Vec<(u64, u32, u32)> = (log.loads.iter())
        .map(|&(_, host, earlier, shard)| (host, earlier, shard))
        .collect();
    assert_eq!(loads, [(H0, 1, 2), (H0, 2, 3)]);
    for &(round, host, earlier, _) in &log.loads {
        // The earlier restart had restarted its shard on the host by the admission, and its sweep, which follows
        // its bring-up, had yet to start.
        let restarted = (log.restarted.iter())
            .any(|&(_, by, shard, at)| (by, shard) == (host, earlier) && at <= round);
        let swept = (planted.hosts.sweeps.iter())
            .filter(|(shard, ..)| *shard == earlier)
            .map(|&(_, from, _)| from)
            .max();
        assert!(restarted, "{:?}", log.restarted);
        assert!(swept.is_some_and(|from| from > round), "{swept:?}");
    }
    assert_eq!(
        planted.credit().rule(),
        Some(one_load),
        "{}",
        planted.summary()
    );
    assert_eq!(WAVE_ONE_LOAD, one_load);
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
/// to the end of the run, through the takeover of the stalled shard and its recovery, and zone 1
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
    // H0's restart and then its successor's takeover hold at the stalled device.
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
    let attempts: Vec<(u32, u64, Option<&str>, u64)> = (report.hosts.takeovers.iter())
        .map(|attempt| {
            (
                attempt.shard,
                attempt.host,
                attempt.refused.as_deref(),
                attempt.round,
            )
        })
        .collect();
    type Seen<'a> = (u32, u64, Option<&'a str>, u64);
    let (waited, taken): (Vec<&Seen>, Vec<&Seen>) =
        (attempts.iter()).partition(|attempt| attempt.2 == Some("Stopped"));
    let moved: Vec<(u32, u64)> = taken.iter().map(|attempt| (attempt.0, attempt.1)).collect();
    assert_eq!(moved, [(1, H3)], "{attempts:?}");
    let (_, versions) = &report.evidence.histories[0];
    let owners: Vec<(u64, Option<u64>)> = (versions.iter())
        .map(|version| (version.owner.get(), version.standby.map(|host| host.get())))
        .collect();
    assert!(
        (owners.windows(2)).any(|pair| pair[0] == (H0, Some(H3)) && pair[1].0 == H3),
        "s0's record moves from H0 to H3, the standby it named: {owners:?}"
    );
    assert!(
        waited
            .iter()
            .filter(|attempt| taken[0].3 >= attempt.3)
            .all(|attempt| (attempt.0, attempt.1) == (1, H3)),
        "each period that ended Stopped ahead of the takeover is H3's wait for s0, its step 1 refused Unfenced until the fence's mark of H0's entry stands: {attempts:?}"
    );
    for (shard, versions) in &report.evidence.histories[1..3] {
        let owners: BTreeSet<u64> = versions.iter().map(|version| version.owner.get()).collect();
        assert_eq!(owners, BTreeSet::from([H0]), "shard {shard:?}");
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

/// A wave whose canary restart resumes in place and is retried (`WaveCase::Retried`): the first request for s0, the
/// first restart zone 1's gate admits, carries a deadline of one microsecond, so the planned exit of s0's boot tenure
/// resumes in place. Zone 1's gate holds `Resumed`, admits H0 and s0 again as that restart's one retry, and the
/// retry's request restarts the shard; the wave then restarts every shard of both colors as the plain wave does.
/// The retry takes its parent's place in the wave checks: H0 runs one load at the retry (`WAVE_ONE_LOAD`), the retry
/// waits for no tenure of its parent's, whose exit opened none (`WAVE_EARLY`), and the admissions after it wait for
/// the retry's new tenure. The run replays its tape to an equal report.
///
/// Control: a gate whose canary frees the release's next action on basic evidence (`Plant::CanaryOnBasic`) admits
/// H0's second shard after the retry and before the retry's new tenure names its checkpoint, and the run fails
/// `WAVE_EARLY` by name against s0, whose only row left is the retry's.
///
/// Relabeling zone 1's `Resumed` holds in the passing run's log as `Stale`, moving them to the round of the first
/// admission or to a round behind the second, logging a restart of s0 between the two admissions, or removing the
/// second admission, makes the retry witness read `Unrun`.
pub(super) fn a_wave_retries_a_canary_restart_that_resumed_in_place_and_the_basic_canary_fails_the_order_check_by_name(
    early: &str,
    retried: &'static str,
) {
    assert_eq!(super::oracles::WAVE_EARLY, early);
    assert_eq!(hosts::WAVE_RETRIED, retried);
    let passing = a_wave_retries_a_canary_restart_that_resumed_in_place_on(1);
    let config = Config::wave_case(1, WaveCase::Retried).hostile(Plant::CanaryOnBasic, 0);
    let planted = run(&config).expect("a run inside the limits");
    assert_eq!(
        planted.credit().rule(),
        Some(early),
        "{}",
        planted.summary()
    );
    assert!(planted.planted, "the canary's branch changed a verdict");
    let log = &planted.waves;
    assert_eq!(placed(&admitted_in(log, 1))[..2], [(H0, 1), (H0, 1)]);
    let first = log.early.first().expect("an early admission");
    assert_eq!((first.1, first.2, first.3), (1, 2, 1), "{:?}", log.early);
    assert!(first.0 > admitted_in(log, 1)[1].0, "{log:?}");
    let mut stale = passing.clone();
    for (_, zone, state, reason) in &mut stale.waves.states {
        if *zone == 1 && *state == State::Held && reason.as_deref() == Some("Resumed") {
            *reason = Some("Stale".into());
        }
    }
    assert_eq!(hosts::expected(&stale), Verdict::Unrun(retried));
    // A hold that is not between the two admissions shows no resumed exit the second admission answered.
    let (first, retry) = (
        admitted_in(&passing.waves, 1)[0].0,
        admitted_in(&passing.waves, 1)[1].0,
    );
    for moved in [first, retry + 1] {
        let mut unordered = passing.clone();
        for (round, zone, state, reason) in &mut unordered.waves.states {
            if *zone == 1 && *state == State::Held && reason.as_deref() == Some("Resumed") {
                *round = moved;
            }
        }
        assert_eq!(
            hosts::expected(&unordered),
            Verdict::Unrun(retried),
            "a hold at round {moved}"
        );
    }
    // A restart of s0 between the two admissions ended the tenure the first one restarted, so the second answers no
    // resumed exit. The rows read such an admission as a load only while the first one's tenure stands.
    let mut restarted = passing.clone();
    (restarted.waves.restarted).push((1, H0, 1, retry - 1));
    assert_eq!(hosts::expected(&restarted), Verdict::Unrun(retried));
    let mut once = passing;
    (once.waves.admitted).retain(|&(round, zone, ..)| (round, zone) != (retry, 1));
    assert_eq!(hosts::expected(&once), Verdict::Unrun(retried));
}

/// The passing sibling's checks on `root`; returns the run's report.
pub(super) fn a_wave_retries_a_canary_restart_that_resumed_in_place_on(root: u64) -> Report {
    let report = passing_and_replayed(&Config::wave_case(root, WaveCase::Retried));
    // The shortened deadline is the case's script: the sink withholds nothing and no plant is armed.
    assert!(!report.planted, "{}", report.summary());
    let log = &report.waves;
    let admitted = admitted_in(log, 1);
    assert_eq!(
        placed(&admitted),
        [(H0, 1), (H0, 1), (H0, 2), (H0, 3), (H2, 5), (H3, 4)]
    );
    let held = state_at(log, 1, State::Held, &["Resumed"]).expect("a hold");
    assert!(admitted[0].0 < held && held < admitted[1].0, "{log:?}");
    // One request for each admission: the sink handed H0 two for s0, both bound to its boot tenure, and each
    // tenure's inbox took its request.
    assert!(log.handed.iter().all(|handed| handed.taken), "{log:?}");
    let mut requests: Vec<(u64, u32)> = (log.handed.iter())
        .map(|handed| (handed.host, handed.shard))
        .collect();
    let mut admissions: Vec<(u64, u32)> = (log.admitted.iter())
        .map(|&(_, _, host, shard)| (host, shard))
        .collect();
    requests.sort_unstable();
    admissions.sort_unstable();
    assert_eq!(requests, admissions, "{:?}", log.handed);
    let canary: Vec<crate::oracle::Tenure> = (log.handed.iter())
        .filter(|handed| (handed.host, handed.shard) == (H0, 1))
        .map(|handed| handed.tenure)
        .collect();
    let boot = report.shards[0].recoveries[0].tenure;
    assert_eq!(canary, [boot, boot]);
    // The resumed exit ended no tenure: s0 restarted once, at the retry's request, and the retry restarted it after
    // its own admission.
    let recoveries = &report.shards[0].recoveries;
    assert_eq!(recoveries.len(), 2, "{recoveries:?}");
    assert_eq!(recoveries[1].tenure.a, boot.a + 2);
    let exits: Vec<_> = (report.duties.exits.iter())
        .filter(|(of, ..)| *of == 1)
        .map(|(_, tenure, exit, _)| (*tenure, exit.clone()))
        .collect();
    let planned = crate::host::Exit::Rerun(crate::host::Rerun::Planned);
    assert_eq!(exits, [(boot, planned)]);
    let restarted: Vec<u64> = (log.restarted.iter())
        .filter(|&&(zone, host, shard, _)| (zone, host, shard) == (1, H0, 1))
        .map(|&(.., round)| round)
        .collect();
    assert!(
        matches!(restarted[..], [round] if round > admitted[1].0),
        "{log:?}"
    );
    assert_eq!(log.restarted.len() + 1, log.admitted.len(), "{log:?}");
    assert!(log.loads.is_empty() && log.early.is_empty(), "{log:?}");
    assert!(log.together.is_empty() && log.unrestarted.is_empty());
    assert_eq!((report.takeovers, report.crashes), (0, 0));
    report
}

/// The fixture zone of the deploy gate's own tests beside the wave's rows: a production gate over four hosts in two
/// colors, H1 and H2 then H3 and H4, with five shards. Each tick hands the zone's records to `Waves::latch` and each
/// action the gate admitted to `Waves::admit`, as `Fleet::log_wave` does. A shard's cell is its number, counted from
/// `base`.
struct Gated {
    world: gate_tests::World,
    gate: crate::failover::rollout::Gate,
    zone: u16,
    base: usize,
}

impl Gated {
    fn new(zone: u16, base: usize) -> Self {
        Self {
            world: gate_tests::World::new(),
            gate: gate_tests::gate(),
            zone,
            base,
        }
    }

    fn cell(&self, shard: u32) -> usize {
        self.base + shard as usize
    }

    /// One tick of the gate, under `plant` when one is named; returns each admitted action with what the rows met.
    fn tick(
        &mut self,
        rows: &mut Waves,
        commands: Vec<Command>,
        plant: Option<gate_tests::Plant>,
    ) -> Vec<(Action, Met)> {
        let records: Vec<_> = (self.world.records.values())
            .map(|record| (self.cell(record.shard.get()), *record))
            .collect();
        rows.latch(self.zone, &records);
        let observation = self.world.observation();
        let outcome = match plant {
            Some(plant) => gate_tests::with_plant(plant, || self.gate.tick(&observation, commands)),
            None => self.gate.tick(&observation, commands),
        };
        let mut met = Vec::new();
        for action in outcome.admitted {
            let placed = self.world.hosts[&action.host].placement.color;
            let color = [A, B].iter().position(|of| *of == placed);
            let cell = self.cell(action.shard.0.get());
            met.push((action, rows.admit(self.zone, &action, cell, color)));
        }
        met
    }

    /// One tick of a gate whose canary frees its release's next action on basic evidence (`Plant::CanaryOnBasic`).
    fn planted(&mut self, rows: &mut Waves) -> Vec<(Action, Met)> {
        self.tick(rows, Vec::new(), Some(gate_tests::Plant::CanaryOnBasic))
    }

    /// Starts release `id` and returns its canary, H1's restart of shard 1, with what the rows met at it.
    fn canary(&mut self, rows: &mut Waves, id: u64) -> (Action, Met) {
        let mut first = self.tick(rows, vec![start(A, release(id, NEW))], None);
        assert_eq!(first.len(), 1, "{first:?}");
        let (canary, met) = first.remove(0);
        let admitted = (canary.host.get(), canary.shard.0.get(), canary.retry);
        assert_eq!((admitted, canary.release()), ((1, 1, 0), Some(id)));
        (canary, met)
    }

    /// Has `parent`'s exit resume in place and returns the retry the gate admits once its backoff has passed, with
    /// what the rows met at the retry.
    fn retry_of(&mut self, rows: &mut Waves, parent: &Action) -> (Action, Met) {
        self.world.later(1);
        let resumed = gate_tests::exit(parent.id, gate_tests::resumed());
        self.world.entry(parent.shard.0.get()).exit = resumed;
        assert_eq!(self.tick(rows, Vec::new(), None), []);
        self.world.later(100);
        let mut admitted = self.tick(rows, Vec::new(), None);
        assert_eq!(admitted.len(), 1, "{admitted:?}");
        let (retry, met) = admitted.remove(0);
        let tenure = (retry.host, retry.shard, retry.kind);
        assert_eq!(tenure, (parent.host, parent.shard, parent.kind));
        assert_eq!(retry.retry, 1);
        (retry, met)
    }

    /// Restarts `action`'s shard on its host and returns the checkpoint of the new tenure, which the record names
    /// only when `named` holds; without it the action reads basic evidence and no more.
    fn restart(&mut self, action: &Action, named: bool) -> Option<NamedCheckpoint> {
        self.world.later(20);
        self.world.complete(action);
        let record = self.world.records.get_mut(&action.shard.0);
        let record = record.expect("the restarted shard's record");
        let checkpoint = record.checkpoint;
        if !named {
            record.checkpoint = None;
        }
        checkpoint
    }
}

/// The wave's rows over a production gate whose canary restart resumed in place. The retry the gate admits takes
/// its parent's place: the rows meet no earlier load of its host and no tenure it waits for, though another zone's
/// gate admitted a restart since the parent's admission. The same holds for the retry of H1's second shard, which is
/// no canary. The release then runs both colors to their end with no second load and no early admission.
#[test]
fn the_wave_rows_take_a_gate_s_retry_in_its_parent_s_place() {
    let mut rows = Waves::default();
    let (mut zone, mut beside) = (Gated::new(1, 0), Gated::new(2, 10));
    let (canary, first) = zone.canary(&mut rows, 1);
    let (other, second) = beside.canary(&mut rows, 1);
    assert_eq!((first, second), (Met::default(), Met::default()));
    let (retry, met) = zone.retry_of(&mut rows, &canary);
    assert_eq!(met, Met::default());
    let mut order = vec![(1, 1), (1, 1)];
    let mut pending = vec![retry];
    for _ in 0..6 {
        for action in pending.drain(..) {
            zone.restart(&action, true);
        }
        let later = start(B, release(1, NEW));
        for (mut action, met) in zone.tick(&mut rows, vec![later], None) {
            assert_eq!(met, Met::default(), "{action:?}");
            order.push((action.host.get(), action.shard.0.get()));
            if order.len() == 3 {
                let (again, met) = zone.retry_of(&mut rows, &action);
                assert_eq!(met, Met::default());
                order.push((again.host.get(), again.shard.0.get()));
                action = again;
            }
            pending.push(action);
        }
    }
    let admitted = [(1, 1), (1, 1), (1, 5), (1, 5), (2, 2), (3, 3), (4, 4)];
    assert_eq!(order, admitted);
    // The other zone's canary kept its rows: its restart frees its host, and its zone's next admission waits on it.
    beside.restart(&other, false);
    let planted = beside.planted(&mut rows);
    let [(_, met)] = &planted[..] else {
        panic!("one admission: {planted:?}");
    };
    let early = Met {
        load: None,
        early: vec![beside.cell(1)],
    };
    assert_eq!(*met, early);
}

/// The retry that replaced a canary is the canary: once the retry's restart holds basic evidence and its new tenure
/// names no checkpoint, the gate admits nothing more of the release, and a gate whose canary frees the next action
/// on basic evidence (`Plant::CanaryOnBasic`) admits H1's second shard, which the rows read early against the
/// retry's shard.
#[test]
fn the_wave_rows_wait_for_the_retry_that_replaced_a_canary() {
    let mut rows = Waves::default();
    let mut zone = Gated::new(1, 0);
    let (canary, _) = zone.canary(&mut rows, 1);
    let (retry, _) = zone.retry_of(&mut rows, &canary);
    zone.restart(&retry, false);
    assert_eq!(zone.tick(&mut rows, Vec::new(), None), []);
    let planted = zone.planted(&mut rows);
    let [(action, met)] = &planted[..] else {
        panic!("one admission: {planted:?}");
    };
    assert_eq!((action.host.get(), action.shard.0.get()), (1, 5));
    let early = Met {
        load: None,
        early: vec![zone.cell(1)],
    };
    assert_eq!(*met, early);
}

/// Only a retry takes an earlier admission's place. A second admission of the canary's host, shard and tenure that
/// is no retry, which no gate tick returns, is a second load of its host and comes before the first one's tenure.
#[test]
fn the_wave_rows_read_a_second_admission_of_a_tenure_that_is_no_retry_as_a_load_and_as_early() {
    let mut rows = Waves::default();
    let mut zone = Gated::new(1, 0);
    let (canary, _) = zone.canary(&mut rows, 1);
    assert_eq!(canary.retry, 0);
    let cell = zone.cell(1);
    let again = rows.admit(1, &canary, cell, Some(0));
    let both = Met {
        load: Some(cell),
        early: vec![cell],
    };
    assert_eq!(again, both);
}

/// The rows scope the canary by release. A gate takes the start of a second release while the first release's
/// canary holds basic evidence and its new tenure names no checkpoint; the second release's first admission is its
/// own canary, and the rows meet nothing it waits for. Once the first release's tenure has named its checkpoint
/// and the second release's canary holds basic evidence alone, a gate whose canary frees the next action on basic
/// evidence (`Plant::CanaryOnBasic`) admits H1's second shard, which the rows read early against the second
/// release's canary.
#[test]
fn the_wave_rows_read_each_release_s_own_canary() {
    let mut rows = Waves::default();
    let mut zone = Gated::new(1, 0);
    let (first, _) = zone.canary(&mut rows, 1);
    let named = zone.restart(&first, false);
    assert_eq!(zone.tick(&mut rows, Vec::new(), None), []);
    let (canary, met) = zone.canary(&mut rows, 2);
    assert_eq!(met, Met::default());
    let record = zone.world.records.get_mut(&first.shard.0);
    record.expect("shard 1's record").checkpoint = named;
    assert_eq!(zone.tick(&mut rows, Vec::new(), None), []);
    zone.restart(&canary, false);
    assert_eq!(zone.tick(&mut rows, Vec::new(), None), []);
    let planted = zone.planted(&mut rows);
    let [(action, met)] = &planted[..] else {
        panic!("one admission: {planted:?}");
    };
    let admitted = (action.host.get(), action.shard.0.get(), action.release());
    assert_eq!(admitted, (1, 5, Some(2)));
    let early = Met {
        load: None,
        early: vec![zone.cell(1)],
    };
    assert_eq!(*met, early);
}

/// The wave, its cases and the planned handoff on root 1, each with the unplanted run's report.
fn deploy_runs() -> [(&'static str, Report); 7] {
    [
        ("wave", Config::wave(1)),
        ("wave-wide", Config::wave_wide(1)),
        ("wave-apart", Config::wave_case(1, WaveCase::Apart)),
        (
            "wave-unenrolled",
            Config::wave_case(1, WaveCase::Unenrolled),
        ),
        ("wave-refused", Config::wave_case(1, WaveCase::Refused)),
        ("wave-retried", Config::wave_case(1, WaveCase::Retried)),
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

/// `Report::planted` under the eight plants the fleet arms inside the deploy gate: a run reads planted from the first
/// verdict of a gate rule that its plant's branch changed. Over the wave, its five cases and the planned handoff on
/// root 1, the runs that read planted are the runs whose report differs from the unplanted run of their configuration,
/// and the others equal it in everything but their profile and identity. The plain wave reads unplanted under
/// `BothInFlight`, `StandbyUnchecked` and `RefusalUnread`: under caps of one the exclusion rule refuses nothing the
/// caps admit, every standby is ready and no restart is refused, so no planted branch returns another verdict than its
/// rule. The retried wave reads as the plain wave does under each of the eight: its shortened deadline and its retry
/// are the case's script, and they change no verdict of a planted branch. Each control run of the wave checks reads
/// planted, and so does the planned handoff under `UnrestartedHealthy`. Under `LaterColorDone` the refused wave and
/// the planned handoff read unplanted and the five other runs read planted; under `HealthyAtBump` each of the seven
/// runs reads planted. In the apart case under `HealthyAtBump` the gate reads the first color done inside a bring-up
/// of the cell that the case restarts outside the gate, and the controller sends that restart once that bring-up
/// and its recovery's sweep have ended (`Fleet::control_wave`). Under `UnrestartedHealthy`, the refused wave stalls
/// before reporting.
/// Under `UnrestartedHealthy` the sink withholds requests as well. In the wave, the wide wave and the apart and
/// unenrolled cases under it the sink comes to withhold none, so they read planted from the changed grade alone. In
/// the planned handoff the sink withholds a request, so that row reads planted with or without the grade branch's
/// reading, which the unrestarted-healthy case of `rollout_tests/changed.rs` holds.
#[test]
fn a_run_reads_planted_exactly_when_a_gate_plant_changed_a_verdict_of_its_rule() {
    let plants = [
        Plant::BothInFlight,
        Plant::UnrestartedHealthy,
        Plant::StandbyUnchecked,
        Plant::RefusalUnread,
        Plant::ColorOnBasic,
        Plant::CanaryOnBasic,
        Plant::LaterColorDone,
        Plant::HealthyAtBump,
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
        ("wave-retried", Plant::UnrestartedHealthy),
        ("wave-retried", Plant::ColorOnBasic),
        ("wave-retried", Plant::CanaryOnBasic),
        ("planned-handoff", Plant::UnrestartedHealthy),
        ("wave", Plant::LaterColorDone),
        ("wave-wide", Plant::LaterColorDone),
        ("wave-apart", Plant::LaterColorDone),
        ("wave-unenrolled", Plant::LaterColorDone),
        ("wave-retried", Plant::LaterColorDone),
        ("wave", Plant::HealthyAtBump),
        ("wave-wide", Plant::HealthyAtBump),
        ("wave-apart", Plant::HealthyAtBump),
        ("wave-unenrolled", Plant::HealthyAtBump),
        ("wave-refused", Plant::HealthyAtBump),
        ("wave-retried", Plant::HealthyAtBump),
        ("planned-handoff", Plant::HealthyAtBump),
    ] {
        assert!(planted.contains(&changed), "{changed:?}: {planted:?}");
    }
    for same in [
        ("wave", Plant::BothInFlight),
        ("wave", Plant::StandbyUnchecked),
        ("wave", Plant::RefusalUnread),
        ("wave-refused", Plant::CanaryOnBasic),
        ("wave-retried", Plant::BothInFlight),
        ("wave-retried", Plant::StandbyUnchecked),
        ("wave-retried", Plant::RefusalUnread),
        ("planned-handoff", Plant::StandbyUnchecked),
        ("wave-refused", Plant::LaterColorDone),
        ("planned-handoff", Plant::LaterColorDone),
    ] {
        assert!(unplanted.contains(&same), "{same:?}: {unplanted:?}");
    }
    assert_eq!((planted.len(), unplanted.len()), (35, 20), "{unplanted:?}");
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

/// Every wave and planned-handoff configuration of the fleet, by name: its loops run under `Controller::Serves`.
fn served_configs() -> Vec<(String, Config)> {
    let cases = [
        WaveCase::Apart,
        WaveCase::Unenrolled,
        WaveCase::Refused,
        WaveCase::Retried,
    ];
    let mut served = vec![
        ("wave".to_string(), Config::wave(1)),
        ("wave-wide".to_string(), Config::wave_wide(1)),
        ("planned-handoff".to_string(), Config::planned_handoff(1)),
        (
            "planned-handoff-ended".to_string(),
            Config::planned_handoff_ended(1),
        ),
        ("handoff-wave".to_string(), Config::handoff_wave(1, 20)),
    ];
    served.extend(cases.map(|case| (format!("{case:?}"), Config::wave_case(1, case))));
    let faults = super::handoff_faults::HandoffFault::all();
    served.extend(
        (faults.into_iter()).map(|fault| (format!("{fault:?}"), Config::handoff_fault(1, fault))),
    );
    served
}

/// Preflight: the fleet's controller opens and rebuilds the deploy phase of one loop a zone, and every loop of a wave
/// or a planned handoff is served. Each such configuration is admitted with its one reconciler a zone, and with two
/// it is refused by its reconciler count before any draw, so no run holds a served loop the controller does not
/// open.
#[test]
fn a_wave_or_planned_handoff_shape_of_two_reconcilers_is_refused_before_any_draw() {
    use super::bounds::Refused;
    let served = served_configs();
    assert_eq!(
        served.len(),
        9 + super::handoff_faults::HandoffFault::all().len()
    );
    for (name, config) in served {
        assert!(config.scenario.plans(), "{name}");
        assert_eq!(config.shape.reconcilers, 1, "{name}");
        assert_eq!(config.scenario.admits(&config.shape), Ok(()), "{name}");
        let mut two = config;
        two.shape.reconcilers = 2;
        let refused = play(&two, || panic!("a draw preceded the refusal"));
        let refusal = Stopped::Shape(Refused::Reconcilers(2));
        assert_eq!(refused.err(), Some(refusal), "{name}");
        let wide = config.hostile(Plant::WideCap, 0);
        let refused = play(&wide, || panic!("a draw preceded the refusal"));
        let refusal = Stopped::Shape(Refused::Reconcilers(2));
        assert_eq!(refused.err(), Some(refusal), "{name}: WideCap");
    }
    let mut unserved = Config::settle(1);
    unserved.shape.reconcilers = 2;
    assert_eq!(unserved.scenario.admits(&unserved.shape), Ok(()));
}

fn lost_at(config: &Config, lost: &[u64]) -> Report {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.waves.lost = lost.to_vec();
    let _guards = guards(config);
    let played = fleet.play_script_with(draws, |fleet, live, slots| fleet.run_hosts(live, slots));
    played.expect("a run inside the limits")
}

fn gate_of_zone_1(report: &Report) -> Vec<(u64, State, Option<&str>)> {
    (report.waves.states.iter())
        .filter(|(_, zone, ..)| *zone == 1)
        .map(|(round, _, state, reason)| (*round, *state, reason.as_deref()))
        .collect()
}

fn admitted_in_zone_1(report: &Report) -> Vec<(u64, u32)> {
    (report.waves.admitted.iter())
        .filter(|(_, zone, ..)| *zone == 1)
        .map(|&(_, _, host, shard)| (host, shard))
        .collect()
}

#[test]
fn a_successor_loop_of_a_served_zone_releases_the_handoff_whose_exit_its_predecessor_read() {
    for root in 1..=3 {
        for lost in (52..=84).step_by(2) {
            let report = lost_at(&Config::planned_handoff(root), &[lost]);
            let states = gate_of_zone_1(&report);
            let halts = states
                .iter()
                .filter(|(_, state, _)| *state == State::Halted);
            let released = match lost {
                ..=80 => lost + 46,
                _ => lost + 26,
            };
            assert_eq!(
                (halts.count(), states.last(), report.recon.restarts),
                (0, Some(&(released, State::Idle, Some("NoWave"))), 1),
                "root {root}, the loop lost at round {lost}: its successor starts 6 rounds later and releases \
                 the handoff where the row's window of 40 rounds from the rebuild ends; behind round 80 the \
                 lost gate had released it, and the successor reads idle behind its warm-up of 20 rounds. A \
                 successor that drops the row reads idle there for every loss: {states:?}"
            );
            assert_eq!(
                report.credit(),
                Verdict::Pass,
                "root {root}, lost at {lost}"
            );
        }
    }
}

#[test]
fn a_handoff_whose_exit_ended_while_no_loop_ran_releases_by_the_ended_exit_its_successor_reads() {
    for root in 1..=3 {
        for lost in (44..=50).step_by(2) {
            let report = lost_at(&Config::planned_handoff(root), &[lost]);
            let states = gate_of_zone_1(&report);
            let halts = states
                .iter()
                .filter(|(_, state, _)| *state == State::Halted);
            assert_eq!(
                (halts.count(), states.last(), report.recon.restarts),
                (0, Some(&(lost + 46, State::Idle, Some("NoWave"))), 1),
                "root {root}, the loop lost at round {lost}: the owner is draining when the loop is lost, and \
                 the report with its exit's last status is sealed while no loop runs. The owner's agent \
                 seals that exit as the ended exit in the entry of the process behind it, so the successor \
                 reads it and releases the handoff where the row's window of 40 rounds from the rebuild \
                 ends. A gate that reads the present exit alone halts at the progress bound: {states:?}"
            );
            assert_eq!(
                report.credit(),
                Verdict::Pass,
                "root {root}, lost at {lost}"
            );
        }
    }
}

fn rounds_in_zone_1(report: &Report) -> (Vec<u64>, Option<u64>) {
    let admitted = (report.waves.admitted.iter())
        .filter(|(_, zone, ..)| *zone == 1)
        .map(|&(round, ..)| round)
        .collect();
    let done = gate_of_zone_1(report).last().map(|&(round, ..)| round);
    (admitted, done)
}

#[test]
fn a_successor_loop_of_a_served_zone_restarts_no_shard_of_its_wave_again() {
    let whole = lost_at(&Config::wave(1), &[]);
    let restarted = admitted_in_zone_1(&whole);
    assert_eq!(restarted.len(), 5, "{restarted:?}");
    let losses = [12, 30, 80, 214, 232, 300, 356, 368];
    for (lost, logged) in losses.into_iter().zip([0, 1, 1, 3, 4, 5, 5, 0]) {
        let report = lost_at(&Config::wave(1), &[lost]);
        assert_eq!(
            report.waves.replayed,
            [logged],
            "the loop lost at round {lost}: the log that the controller gives the successor's rebuild holds each \
             restart admitted so far, at rounds {restarted:?}, until the last color reads `Done` at round 366, \
             and none behind it; a log of the unreleased actions alone holds one row or none at each loss"
        );
        let states = gate_of_zone_1(&report);
        let halts = states
            .iter()
            .filter(|(_, state, _)| *state == State::Halted);
        let last = states.last().map(|&(_, state, _)| state);
        assert_eq!(
            (admitted_in_zone_1(&report), halts.count(), last),
            (restarted.clone(), 0, Some(State::Done)),
            "the loop lost at round {lost}: {states:?}"
        );
        assert_eq!((report.recon.restarts, report.credit()), (1, Verdict::Pass));
        if lost == 232 {
            assert_eq!(
                rounds_in_zone_1(&report),
                rounds_in_zone_1(&whole),
                "the loop lost at round 232, between the fourth admission and the fifth: the successor holds \
                 each verified restart by its record, so the wave admits and ends at the rounds of the run with \
                 no loss; a successor that grades those restarts again from the log's rows holds the fifth \
                 admission behind its canary: {states:?}"
            );
        }
    }
}

#[test]
fn a_restart_leaves_the_controller_s_log_at_the_admission_of_its_retry() {
    use super::hosts::WaveCase;
    let config = Config::wave_case(1, WaveCase::Retried);
    let whole = lost_at(&config, &[]);
    let restarted = admitted_in_zone_1(&whole);
    assert_eq!(restarted[..2], [(1001, 1), (1001, 1)], "{restarted:?}");
    assert_eq!(rounds_in_zone_1(&whole).0[..3], [20, 70, 146]);
    for (lost, logged) in [(60, 1), (100, 1), (180, 2)] {
        let report = lost_at(&config, &[lost]);
        assert_eq!(
            report.waves.replayed,
            [logged],
            "the loop lost at round {lost}: the canary's restart is admitted at round 20, its retry at round \
             70 and the next restart at round 146, and the restart leaves the log at the admission of its \
             retry; a log that keeps it beside the retry holds 2 rows at round 100 and 3 at round 180"
        );
        assert_eq!(
            (admitted_in_zone_1(&report), report.credit()),
            (restarted.clone(), Verdict::Pass),
            "the loop lost at round {lost}"
        );
    }
}

#[test]
fn a_successor_loop_of_a_zone_no_controller_serves_surveys_with_no_phase() {
    let config = Config::settle(1);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.start_hosts();
    fleet.survey_turn(0);
    fleet.drop_loop(0);
    fleet.round += 1;
    fleet.survey_turn(0);
    let later = fleet.reconcilers[0]
        .zone_loop
        .as_ref()
        .expect("a later loop");
    assert!(later.gate().is_none() && later.deadline().is_some());
}

#[test]
fn a_handoff_that_never_verifies_halts_one_progress_bound_behind_its_first_copy_under_each_loss_of_its_loop()
 {
    use super::handoff_faults::HandoffFault;
    let every = |rounds: u64| (1..=4).map(|at| at * rounds).collect::<Vec<u64>>();
    let cases = [
        (Vec::new(), 0, 624),
        (vec![100], 1, 632),
        (every(300), 2, 646),
        (every(500), 1, 632),
        (every(700), 0, 624),
    ];
    for (lost, losses, halted) in cases {
        let config = Config::handoff_fault(1, HandoffFault::TransferLost);
        let report = lost_at(&config, &lost);
        let states = gate_of_zone_1(&report);
        let halt = states.iter().find(|(_, state, _)| *state == State::Halted);
        let handed = report.waves.transfers.first().and_then(|sent| sent.handed);
        assert_eq!(
            (handed, report.credit()),
            (Some(22), Verdict::Pass),
            "the loop lost at rounds {lost:?}: the request is handed at round 22 and the cell's lost write is met"
        );
        assert_eq!(
            (halt, report.recon.restarts),
            (
                Some(&(halted, State::Halted, Some("ProgressUnverified"))),
                losses
            ),
            "the loop lost at rounds {lost:?}: the first copy leaves at round 22, the first tick more than 600 \
             rounds behind it is round 624, each loss ahead of the halt adds the 8 rounds from the lost \
             loop's last tick to its successor's start, and a successor that starts at round 606 halts no \
             earlier than its window of 40 rounds lets it grade the row: {states:?}"
        );
    }
}

const LADDER_ROUNDS: u64 = 6_930;

struct Swept {
    report: Report,
    answered: u64,
    waited: u64,
    cut: bool,
}

fn restarted_in_sweep(config: &Config) -> Swept {
    use super::super::{Answer, Event};
    use super::waves::APART;
    refuse_armed_controls();
    let gets = u64::from(config.shape.objects) + 1;
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a seeded fleet");
    fleet.restart_in_sweep = true;
    let _guards = super::guards(config);
    let mut reads = Vec::new();
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        fleet.horizon = hosts::HORIZON_ROUNDS + gets * (LADDER_ROUNDS + 1);
        let ran = fleet.run_hosts(live, slots);
        for event in &fleet.cells[APART].world.events {
            if let Event::Read { tenure, answer, .. } = event {
                let waited = matches!(answer, Answer::Unanswered(Decider::Wait));
                reads.push((*tenure, event.answered().is_some(), waited));
            }
        }
        ran
    });
    let report = ran.expect(
        "the run settles inside a horizon of one fetch ladder more for each GET of a sweep",
    );
    let shard = APART as u32 + 1;
    let handed: Vec<_> = (report.waves.handed.iter())
        .filter(|handed| handed.shard == shard)
        .collect();
    let [_, restart] = handed[..] else {
        panic!("the wave's request and the controller's restart: {handed:?}");
    };
    let ended = restart.tenure;
    let sweeps: Vec<_> = (report.hosts.sweeps.iter())
        .filter(|(of, ..)| *of == shard)
        .collect();
    let [&(_, from, to), _] = sweeps[..] else {
        panic!("the sweeps of the ended tenure and of the next: {sweeps:?}");
    };
    assert!(
        (from..to).contains(&restart.round),
        "premise: the restart is handed inside the sweep of the tenure it binds: {restart:?}, {sweeps:?}"
    );
    let of_ended = || reads.iter().filter(|(tenure, ..)| *tenure == ended);
    let answered = of_ended().filter(|(_, answered, _)| *answered).count() as u64;
    let waited = of_ended().filter(|(.., waited)| *waited).count() as u64;
    let sent = of_ended().count() as u64;
    let recoveries = &report.shards[APART].recoveries;
    let [_, recovery, next] = recoveries[..] else {
        panic!("the boot, the ended tenure and the next: {recoveries:?}");
    };
    assert_eq!(recovery.tenure, ended);
    let cut = recovery.sweep.is_none();
    assert_eq!(
        answered + waited,
        sent,
        "the owner answers each GET the sweep sent or the client's own wait decides it: {reads:?}"
    );
    assert!(
        sent == gets || (cut && sent < gets),
        "a whole sweep sends a GET for each object, and a sweep the tenure's exit ended sends none behind that exit: {sent} of {gets}, {recovery:?}"
    );
    let settled = answered + u64::from(cut);
    let bound = settled * super::degraded::SETTLE_ROUNDS + waited * (LADDER_ROUNDS + 1);
    assert!(
        to - from <= bound,
        "an answered GET and the GET an exit interrupts settle in `SETTLE_ROUNDS`, and a GET the wait decides one ladder and the round of its collection after its send: {sweeps:?}, {answered} answered, {waited} waited, cut {cut}"
    );
    let torn = &report.duties.torn;
    assert!(
        torn.contains(&(shard, ended, true)),
        "the ended tenure is torn down with its owner shut down: {torn:?}"
    );
    assert!(
        matches!(next.sweep, Some((eligible, served)) if eligible > 0 && served == eligible),
        "the next tenure's sweep serves every eligible object: {next:?}"
    );
    Swept {
        report,
        answered,
        waited,
        cut,
    }
}

/// Returns whether zone 1's second color started with the restart complete: the gate then read no partner of a
/// candidate in flight, and the run's verdict lacks that one witness. A run whose gate read one passes.
fn started_behind_the_restart(report: &Report, more: u8) -> bool {
    let behind = report.waves.partnered.is_empty();
    let verdict = match behind {
        true => Verdict::Unrun(hosts::PARTNER_IN_FLIGHT),
        false => Verdict::Pass,
    };
    assert_eq!(
        report.credit(),
        verdict,
        "{more} objects more: {}",
        report.summary()
    );
    behind
}

#[test]
fn a_restart_sent_inside_a_recovery_sweep_ends_each_get_of_the_sweep_and_tears_its_tenure_down() {
    let fetch = crate::net::owner_tests::client_config(0).fetch;
    assert_eq!(
        (fetch.retry_us, fetch.attempts, ROUND_US),
        (3_000, 30, 100),
        "`LADDER_ROUNDS`: 3,000 us x (1 + 2 + 4 + 28 x 8) = 693,000 us, which is 6,930 rounds of 100 us"
    );
    let apart = |root: u64| {
        let mut config = Config::wave_case(root, WaveCase::Apart);
        config.shape.objects += 3;
        config
    };
    // Varying the object count exercises both report timings: a report shows the restart in flight, or the restart
    // completes between two reports.
    let behind = (1..=8u8).filter(|&more| {
        let mut config = Config::wave_case(1, WaveCase::Apart);
        config.shape.objects += more;
        let run = restarted_in_sweep(&config);
        assert_eq!(
            (run.waited, run.cut),
            (0, more >= 3),
            "{more} objects more: under the unplanted gate the restart takes the publication that stands and no GET waits; the sweep of one or two objects more ends ahead of the exit, and from three on the tenure withdraws inside its sweep"
        );
        started_behind_the_restart(&run.report, more)
    });
    let behind = behind.count();
    assert!(
        (1..8).contains(&behind),
        "premise: among one to eight objects more, one count's exit ends between two reports of its host and another count's exit shows in a report: {behind} of 8"
    );
    // Varying the object count exercises both report timings: a report shows the restart in flight, or the restart
    // completes between two reports.
    let behind = (1..=8u8).filter(|&more| {
        let mut config = Config::wave_case(1, WaveCase::Apart);
        config.shape.objects += more;
        let run = restarted_in_sweep(&config);
        assert_eq!((run.waited, run.cut), (0, true), "{more} objects more");
        started_behind_the_restart(&run.report, more)
    });
    let behind = behind.count();
    assert!(
        (1..8).contains(&behind),
        "premise: among one to eight objects more, one count's exit ends between two reports of its host and another count's exit shows in a report: {behind} of 8"
    );
    let planted = [1, 2].map(|root| {
        let config = apart(root).hostile(Plant::HealthyAtBump, 0);
        let run = restarted_in_sweep(&config);
        assert!(run.report.planted, "root {root}: the plant fired");
        (run.answered, run.waited, run.cut)
    });
    assert!(
        planted.iter().any(|&(.., cut)| cut),
        "premise: under `HealthyAtBump` a tenure names its exit inside its sweep on root 1 or on root 2, and the sweep ends at that exit: {planted:?}"
    );
}

/// The apart wave settles at each object count from its own to eight more: s2 restarts twice, and the run passes or
/// lacks only the witness of a partner in flight.
#[test]
fn the_apart_wave_settles_at_each_object_count_with_its_restart_shown_in_a_report_or_complete() {
    let behind = (0..=8u8).filter(|&more| {
        let mut config = Config::wave_case(1, WaveCase::Apart);
        config.shape.objects += more;
        let report =
            run(&config).unwrap_or_else(|stopped| panic!("{more} objects more: {stopped:?}"));
        let restarts = report.shards[super::waves::APART].recoveries.len();
        assert_eq!(
            restarts, 3,
            "{more} objects more: the boot and two restarts"
        );
        started_behind_the_restart(&report, more)
    });
    let behind = behind.count();
    assert!(
        (1..9).contains(&behind),
        "premise: among zero to eight objects more, one count's exit ends between two reports of its host and another count's exit shows in a report: {behind} of 9"
    );
}

const SECOND_NS: u64 = 1_000_000_000;

pub(super) struct PastAnEndedMember {
    pub(super) report: Report,
    pub(super) standing: Option<usize>,
    pub(super) load: (u64, u64, u64),
}

pub(super) fn played_past_an_ended_member(config: &Config, at: usize) -> PastAnEndedMember {
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let _agent = AgentPlant::set(config);
    let _inline = Inline::set();
    let (mut standing, mut load) = (None, None);
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        let member = fleet.config.shape.objects + 2;
        let serving = live[at].as_mut().expect("the boot tenure");
        let world = &mut fleet.cells[at].world;
        let published = serving.fill_ending(world, member, SECOND_NS, |serving, _| {
            serving.step();
        });
        assert!(published, "the member's publication");
        fleet.clock_ahead_ns = SECOND_NS;
        fleet.turn(live);
        let boot = live[at].as_ref().expect("the boot tenure");
        standing = boot.storage.expired_in_place();
        let ran = fleet.run_hosts(live, slots);
        load = live[at].as_ref().map(|serving| {
            let warm = serving.owner.recovery_report().warm;
            (warm.installed, warm.omitted, warm.expired)
        });
        ran
    });
    PastAnEndedMember {
        report: ran.expect("a run inside the limits"),
        standing,
        load: load.expect("a tenure that holds the cell at the run's end"),
    }
}

#[test]
fn a_deploy_wave_restarts_its_canary_past_an_ended_resident_and_goes_on() {
    let past = played_past_an_ended_member(&Config::wave(1), super::waves::RETRIED);
    assert_eq!(past.standing, Some(1), "the member ended in place");
    let (installed, omitted, expired) = past.load;
    assert!(installed > 0, "the restart installed its living members");
    assert_eq!((omitted, expired), (0, 1), "the restart's load");
    let log = &past.report.waves;
    let halted: Vec<_> = (log.states.iter())
        .filter(|(_, _, state, _)| *state == State::Halted)
        .collect();
    assert!(halted.is_empty(), "{halted:?}");
    let mut admitted: Vec<(u16, u64, u32)> = (log.admitted.iter())
        .map(|&(_, zone, host, shard)| (zone, host, shard))
        .collect();
    admitted.sort_unstable();
    assert_eq!(
        admitted,
        [
            (1, H0, 1),
            (1, H0, 2),
            (1, H0, 3),
            (1, H2, 5),
            (1, H3, 4),
            (2, H6, 7)
        ]
    );
    assert_eq!(log.restarted.len(), admitted.len(), "{log:?}");
    for zone in [1, 2] {
        let last = log.states.iter().rev().find(|(_, of, ..)| *of == zone);
        assert_eq!(last.map(|&(_, _, state, _)| state), Some(State::Done));
    }
}
