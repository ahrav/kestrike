//! These tests exercise roll exits when the plan starts an owner on a shard whose record names a standby.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use super::{
    LAB, Plan, Round, Stepping, Volume, configured, get, journal_at_rest, planned, put, tenure,
    tenure_by_margin, tenure_under,
};
use crate::failover::planned::ExitKind;
use crate::failover::takeover::tests::{d_host, designate};
use crate::host::config::Config;
use crate::host::duties::roll_tests;
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};

const KEYS: u64 = 1_000;
const SLOW_DEVICE_ROUNDS: u64 = 72_000;

fn key(n: u64) -> [u8; 32] {
    let mut key = [0x4B_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn object(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Never,
    BehindTheResumedPass,
}

struct Left {
    exit: Exit,
    last_published_version: BTreeMap<u64, u64>,
    checkpoint_changes: u32,
    started: Vec<ExitKind>,
    resumes: u32,
    refused_ahead_of_the_exit: u32,
    refused: u32,
    sent: u64,
    cut: Option<Volume>,
    under_the_bound_at_the_open: Option<u64>,
    above_the_cut_at_each_start: Vec<u64>,
}

fn stream(
    plan: &Plan,
    bytes: u64,
    at: (Role, &Volume),
    paced: (u64, u64),
    held: (Cut, bool),
) -> Left {
    stream_over(plan, bytes, at, paced, held, 1, OFFER)
}

#[derive(Clone, Copy)]
struct Offer {
    pass_run: Option<u32>,
    view_us: u64,
    /// Consecutive PUTs start at least `put_us` microseconds apart while the journal's head stands more than
    /// `fast_from` blocks under its bound. The one-time `rest_us` wait begins on the first round with no PUT in
    /// flight and the head `fast_from` blocks or fewer under the bound.
    put_us: u64,
    fast_from: u64,
    rest_us: u64,
}

const OFFER: Offer = Offer {
    pass_run: None,
    view_us: LAB.view_us,
    put_us: 0,
    fast_from: 0,
    rest_us: 0,
};

fn stream_over(
    plan: &Plan,
    bytes: u64,
    at: (Role, &Volume),
    (first_version, device_rounds_from_first_exit): (u64, u64),
    (cut, by_margin): (Cut, bool),
    device_rounds_to_first_publication: u64,
    offer: Offer,
) -> Left {
    roll_tests::reset();
    let volume = at.1;
    let mut named = volume.shard().checkpoint;
    let (mut upload, mut sent, mut published) = (None, 0_u64, BTreeMap::new());
    let (mut changes, mut started, mut cut_volume) = (0_u32, Vec::new(), None::<Volume>);
    let mut published_behind_resume = 0_u32;
    let (mut refused, mut ahead) = (0_u32, 0_u32);
    let (mut under, mut above) = (None, Vec::new());
    let (mut next_put_us, mut rested_at_us) = (0_u64, None);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut_volume.is_some() {
            return;
        }
        let now = volume.shard().checkpoint;
        if now != named {
            (named, changes) = (now, changes + 1);
        }
        if started.is_empty() {
            let slow = changes == 0 && named.is_none();
            round.pace.set(if slow {
                device_rounds_to_first_publication
            } else {
                1
            });
        }
        if roll_tests::starts() as usize > started.len() {
            started.extend(roll_tests::started_kind());
            let head = round.storage.with_suffix(|log| log.head()).ok();
            above.extend(head.map(|head| head.saturating_sub(volume.shard().cut)));
            round.pace.set(device_rounds_from_first_exit);
        }
        let resumed = roll_tests::resumes() > 0;
        let stream_ended =
            cut == Cut::BehindTheResumedPass && published_behind_resume > 0 && upload.is_none();
        if stream_ended {
            if changes == 2 && journal_at_rest(round) {
                round.control.cut(7);
                cut_volume = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        let Ok(Some((left, short))) = round.storage.with_suffix(|log| log.headroom()) else {
            return;
        };
        under.get_or_insert(short);
        let (n, version) = (sent % KEYS, first_version + sent / KEYS);
        let named = (key(n), version);
        let client = &mut round.clients[0];
        if client.state() != SessionState::Active {
            return;
        }
        if upload.is_none() && left + short > offer.fast_from {
            if round.now < next_put_us {
                return;
            }
            next_put_us = round.now + offer.put_us;
        } else if upload.is_none() {
            let rested_at_us = *rested_at_us.get_or_insert(round.now + offer.rest_us);
            if round.now < rested_at_us {
                return;
            }
        }
        if let Some(outcome) = put(client, &mut upload, named, &object(n, version), round.now).0 {
            sent += 1;
            if outcome == UploadOutcome::Published {
                published.insert(n, version);
                published_behind_resume += u32::from(resumed);
            } else {
                refused += 1;
                ahead += u32::from(roll_tests::starts() == 0);
            }
        }
    };
    let stepping = Stepping {
        margin_only: by_margin,
        pass_run: offer.pass_run,
        view_us: offer.view_us,
        ..LAB
    };
    let (exit, _) = tenure_under(plan, bytes, at, (1, Some(stepping)), script);
    Left {
        exit,
        last_published_version: published,
        checkpoint_changes: changes,
        started,
        resumes: roll_tests::resumes(),
        refused_ahead_of_the_exit: ahead,
        refused,
        sent,
        cut: cut_volume,
        under_the_bound_at_the_open: under,
        above_the_cut_at_each_start: above,
    }
}

fn standby_named() -> (Plan, u64, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    designate(&volume.store, Some(d_host()));
    (plan, config.volume_bytes, volume)
}

#[test]
fn a_tenure_publishes_while_fills_go_on_and_its_roll_starts_no_capture_pass() {
    let mut refusals = Vec::new();
    let (ahead, own) = (
        ExitKind::Roll { publish: false },
        ExitKind::Roll { publish: true },
    );
    for (by_margin, kinds, publications) in [
        ((false, false), [ahead, ahead], (2, 2)),
        ((true, true), [own, own], (2, 1)),
        ((true, false), [own, ahead], (2, 1)),
    ] {
        let (plan, bytes, volume) = standby_named();
        let cut = (Cut::Never, by_margin.0);
        let first = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), cut);
        assert_eq!(first.exit, Exit::Rerun(Rerun::Planned), "{by_margin:?}");
        let cut = (Cut::Never, by_margin.1);
        let second = stream(&plan, bytes, (Role::Restart, &volume), (1_000, 1), cut);
        assert_eq!(second.exit, Exit::Rerun(Rerun::Planned), "{by_margin:?}");
        let started = [first.started.as_slice(), second.started.as_slice()];
        assert_eq!(started, [&kinds[..1], &kinds[1..]], "{by_margin:?}");
        let published = (first.checkpoint_changes, second.checkpoint_changes);
        assert_eq!(published, publications, "{by_margin:?}");
        assert_eq!((first.resumes, second.resumes), (0, 0), "{by_margin:?}");
        let refused = (first.refused, second.refused);
        assert_eq!(
            second.refused_ahead_of_the_exit, 0,
            "{by_margin:?}: PUTs refused ahead of the second tenure's roll"
        );
        refusals.push(refused);
        if by_margin == (false, false) {
            assert_eq!(
                second.under_the_bound_at_the_open,
                Some(MARGIN + 2 * 6),
                "the blocks the first tenure's cut lies under its bound: the margin, and twice the 6 that a \
                 pass of the lab's pool lets in, 39 rounds at the pace of the fastest sample, which the \
                 blocks of a quarter view period set where a whole period's block each 8 to 9 rounds gives \
                 5; the second tenure opens more than the margin under its bound, so it publishes at its \
                 open and once more ahead of its bound"
            );
        }
        assert!(second.last_published_version.len() > 900);
    }
    let (ahead, by_margin, behind) = (refusals[0], refusals[1], refusals[2]);
    assert!(
        ahead.0 < by_margin.0 && ahead.1 < by_margin.1 && behind.1 < by_margin.1,
        "the PUT tries refused in each tenure: {ahead:?} and {behind:?} against {by_margin:?}"
    );
}

#[test]
fn a_roll_whose_pass_outlasts_the_cap_resumes_once_and_takes_that_pass_at_its_next_start() {
    let (plan, bytes, volume) = standby_named();
    let fresh = (Role::Fresh, &volume);
    let cut = (Cut::Never, true);
    let left = stream(&plan, bytes, fresh, (0, SLOW_DEVICE_ROUNDS), cut);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(
        left.started,
        [
            ExitKind::Roll { publish: true },
            ExitKind::Roll { publish: false }
        ]
    );
    assert_eq!(
        (left.resumes, left.checkpoint_changes),
        (1, 2),
        "one resume at the cap, and the ceiling's pass and the roll's one pass"
    );
}

#[test]
fn a_power_cut_behind_the_resumed_roll_s_publication_restarts_warm_on_every_published_object() {
    let (plan, bytes, volume) = standby_named();
    let fresh = (Role::Fresh, &volume);
    let left = stream(
        &plan,
        bytes,
        fresh,
        (0, SLOW_DEVICE_ROUNDS),
        (Cut::BehindTheResumedPass, true),
    );
    assert_eq!((left.resumes, left.checkpoint_changes), (1, 2));
    let cut = left.cut.expect("the power was cut behind the publication");
    let wanted: Vec<(u64, u64)> = left.last_published_version.into_iter().collect();
    assert!(wanted.len() > 900);
    let (mut fetch, mut served) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let Some(&(n, _)) = wanted.get(served.len()) else {
            round.stop.store(true, Ordering::Relaxed);
            return;
        };
        served.extend(get(&mut round.clients[0], &mut fetch, key(n), round.now));
    };
    let restart = (Role::Restart, &cut);
    let (exit, warm) = tenure_by_margin(&plan, bytes, restart, 1, script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let expected: Vec<_> = (wanted.iter())
        .map(|&(n, version)| (Fetched::Complete, object(n, version)))
        .collect();
    assert!(served == expected, "a published object is not served");
}

#[test]
fn a_tenure_whose_records_fill_their_bytes_behind_its_last_slot_rolls_and_no_sooner() {
    const ROOM: u64 = 4_087_460 / 73;
    roll_tests::reset();
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4096,
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    designate(&volume.store, Some(d_host()));
    let (mut taken, mut rounds, mut open) = (0_u64, 0_u64, false);
    let script = &mut |round: &mut Round<'_, '_>| {
        rounds += 1;
        if !open {
            open = rounds % 50 == 0 && super::opened(&volume);
            return;
        }
        for _ in 0..8 {
            let appended = round.storage.probe_append(round.now * 1_000);
            taken += u64::from(matches!(appended, Some(Ok(_))));
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (1, true), script);
    assert_eq!(exit, Exit::Rerun(Rerun::Planned));
    assert!(
        (3 * ROOM..=4 * ROOM).contains(&taken),
        "{taken} REMOVEs of 73 bytes: four checkpoint slots give four rooms of {ROOM} at the most"
    );
}

const MARGIN: u64 = 32;

fn a_warm_tenure_under_its_bound(under: u64, lead: Vec<ExitKind>, margin: (Vec<ExitKind>, u64)) {
    for (by_margin, (kinds, above)) in [(false, (lead, 0)), (true, margin)] {
        let (plan, bytes, volume) = standby_named();
        let reach = super::delta_blocks(&plan.layout()) / 2;
        let chain = [
            (Role::Fresh, 1),
            (Role::Restart, SLOW_DEVICE_ROUNDS),
            (Role::Restart, 1),
        ];
        let earlier = (under / MARGIN) as usize;
        for (tenure, (role, pace)) in chain.into_iter().take(earlier).enumerate() {
            let paced = (1_000 * tenure as u64, pace);
            let left = stream(&plan, bytes, (role, &volume), paced, (Cut::Never, true));
            assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
        }
        let warm = (Role::Restart, &volume);
        let left = stream(
            &plan,
            bytes,
            warm,
            (1_000 * earlier as u64, 1),
            (Cut::Never, by_margin),
        );
        assert_eq!(left.under_the_bound_at_the_open, Some(under), "the premise");
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{by_margin}");
        assert_eq!(left.started, kinds, "{by_margin}: the roll");
        let passes = match by_margin || under <= MARGIN {
            true => 1,
            false => 2,
        };
        assert_eq!(
            (left.checkpoint_changes, left.resumes),
            (passes, 0),
            "{by_margin}: the tenure's passes and resumes; ahead of the margin a tenure whose capacity lies \
             more than the margin under its bound runs a pass at its open and one ahead of its bound"
        );
        let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
            panic!("{by_margin}: one roll starts");
        };
        if by_margin {
            assert_eq!(
                at_the_roll, above,
                "the head above the record's cut at the roll's start, within {reach}"
            );
            continue;
        }
        assert!(
            0 < at_the_roll && at_the_roll <= 2 * MARGIN,
            "the head above the record's cut at the roll's start, {at_the_roll}: the cut lies the margin and \
             twice what a pass lets in under the bound, the stage's pass of one run lets in fewer blocks \
             than the margin, and the roll starts the margin ahead of the bound"
        );
        assert_eq!(
            left.refused_ahead_of_the_exit, 0,
            "PUTs refused ahead of the roll"
        );
        let wanted: Vec<(u64, u64)> = left.last_published_version.into_iter().collect();
        assert_eq!(wanted.len() as u64, KEYS);
        let (mut fetch, mut served) = (None, Vec::new());
        let script = &mut |round: &mut Round<'_, '_>| {
            let Some(&(n, _)) = wanted.get(served.len()) else {
                round.stop.store(true, Ordering::Relaxed);
                return;
            };
            served.extend(get(&mut round.clients[0], &mut fetch, key(n), round.now));
        };
        let restart = (Role::Restart, &volume);
        let (exit, warm) = tenure_by_margin(&plan, bytes, restart, 1, script);
        assert_eq!((exit, warm), (Exit::Stopped, true));
        let expected: Vec<_> = (wanted.iter())
            .map(|&(n, version)| (Fetched::Complete, object(n, version)))
            .collect();
        assert!(served == expected, "a published object is not served");
    }
}

#[test]
fn a_warm_tenure_32_blocks_under_its_bound_runs_one_pass_beside_its_fills_and_rolls_with_none() {
    let (ahead, own) = (
        ExitKind::Roll { publish: false },
        ExitKind::Roll { publish: true },
    );
    a_warm_tenure_under_its_bound(32, vec![ahead], (vec![own], 4_067));
}

#[test]
fn a_warm_tenure_64_blocks_under_its_bound_publishes_beside_its_fills_and_rolls_with_no_pass() {
    let ahead = ExitKind::Roll { publish: false };
    a_warm_tenure_under_its_bound(64, vec![ahead], (vec![ahead], 64));
}

#[test]
fn a_warm_tenure_96_blocks_under_its_bound_publishes_beside_its_fills_and_rolls_with_no_pass() {
    let ahead = ExitKind::Roll { publish: false };
    a_warm_tenure_under_its_bound(96, vec![ahead], (vec![ahead], 96));
}

fn a_warm_tenure_whose_units_are_paced(unit_ms: u64, warm_tenures: u64) -> (Left, u64) {
    let (mut plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let fresh = (Role::Fresh, &volume);
    let ahead_of_them = stream(&plan, bytes, fresh, (0, 1), (Cut::Never, true));
    assert_eq!(ahead_of_them.exit, Exit::Rerun(Rerun::Planned));
    let unit_ns = unit_ms * 1_000_000;
    (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
    let mut last = None;
    for tenure in 1..=warm_tenures {
        let warm = (Role::Restart, &volume);
        let paced = (1_000 * tenure, 1);
        let left = stream_over(
            &plan,
            bytes,
            warm,
            paced,
            (Cut::Never, false),
            1,
            Offer {
                pass_run: Some(1),
                ..OFFER
            },
        );
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
        last = Some(left);
    }
    (last.expect("a warm tenure ran"), reach)
}

const UNITS: u64 = KEYS.div_ceil(41) + 1;

#[test]
fn a_cold_tenure_whose_opening_pass_wrote_one_unit_leads_its_bound_by_its_units_at_their_pace_and_refuses_no_put()
 {
    const UNIT_MS: u64 = 4;
    let (mut plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let unit_ns = UNIT_MS * 1_000_000;
    (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
    let (fresh, held) = ((Role::Fresh, &volume), (Cut::Never, false));
    let paced = Offer {
        pass_run: Some(1),
        ..OFFER
    };
    let left = stream_over(&plan, bytes, fresh, (0, 1), held, 1, paced);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let lets_in = (UNITS - 1) * UNIT_MS;
    assert!(
        2 * MARGIN < lets_in && 4 * lets_in + MARGIN < reach,
        "the premise: the policy holds each of the pass's {UNITS} runs of one unit but the last for \
         {UNIT_MS} ms, and at the stream's block a millisecond those holds alone let in more blocks than \
         twice the margin, and four times that fits the reach"
    );
    assert_eq!(left.started, [ExitKind::Roll { publish: false }]);
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (2, 0),
        "the opening publication, one run of one unit over an empty pool, and one ahead of the bound"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll: the opening pass measured one run with no hold behind it, and the \
         pass for the bound takes its runs' holds at the policy's pace where they are longer"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        2 * lets_in <= at_the_roll && at_the_roll <= 4 * lets_in,
        "the head above the record's cut at the roll's start, {at_the_roll}: the publication leads the \
         bound by the margin and twice what the pass lets in, and the roll starts the margin ahead of the \
         bound"
    );
}

#[test]
fn a_warm_tenure_that_has_measured_no_pass_publishes_twice_its_pass_ahead_of_its_bound_and_refuses_no_put()
 {
    const UNIT_MS: u64 = 4;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 1);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    let lets_in = UNITS * UNIT_MS;
    assert!(
        2 * MARGIN < lets_in && 4 * lets_in + MARGIN < reach,
        "the premise: at the stream's block a millisecond the pass's {UNITS} unit writes alone let in more \
         blocks than the margin and the blocks under the bound, and four times that fits the reach"
    );
    assert_eq!(left.started, [ExitKind::Roll { publish: false }]);
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (1, 0),
        "the tenure's passes and resumes"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        2 * lets_in <= at_the_roll && at_the_roll <= 4 * lets_in,
        "the head above the record's cut at the roll's start, {at_the_roll}: the tenure has measured no pass, \
         so its publication leads the bound by the margin and twice what a pass of its units lets in, and \
         the roll starts the margin ahead of the bound"
    );
}

#[test]
fn a_tenure_that_opens_half_the_region_under_its_bound_runs_a_pass_at_its_open_and_one_ahead_of_its_bound()
 {
    const UNIT_MS: u64 = 40;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 2);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(reach),
        "the premise: the tenure ahead rolled over a cut half the region under its bound"
    );
    let lets_in = UNITS * UNIT_MS;
    assert!(
        2 * lets_in + MARGIN > reach && lets_in + MARGIN < reach,
        "the premise: at the stream's block a millisecond a pass lets in {lets_in} blocks, more than half \
         the reach of {reach} and fewer than the reach"
    );
    assert_eq!(left.started, [ExitKind::Roll { publish: false }]);
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (2, 0),
        "one pass for the capacity and one for the roll"
    );
    assert_eq!(
        left.refused_ahead_of_the_exit, 0,
        "PUTs refused ahead of the roll"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        reach - MARGIN <= at_the_roll && at_the_roll <= reach,
        "the head above the record's cut at the roll's start, {at_the_roll}, within {reach}"
    );
}

#[test]
fn a_warm_tenure_whose_pass_lets_in_more_than_the_region_starts_none_ahead_and_its_roll_publishes()
{
    const UNIT_MS: u64 = 170;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 1);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    assert!(
        UNITS * UNIT_MS > 2 * reach,
        "the premise: at the stream's block a millisecond the pass lets in more than twice the reach"
    );
    assert_eq!(
        left.started,
        [ExitKind::Roll { publish: true }],
        "the roll runs the tenure's one pass"
    );
    assert_eq!((left.checkpoint_changes, left.resumes), (1, 0));
    assert_eq!(
        left.above_the_cut_at_each_start,
        [2 * reach + 1 - MARGIN],
        "the roll starts the margin ahead of the bound, over the cut the tenure opened with"
    );
}

#[test]
fn a_roll_that_comes_due_over_a_running_pass_waits_for_it_and_takes_its_publication() {
    const UNIT_MS: u64 = 100;
    let (left, reach) = a_warm_tenure_whose_units_are_paced(UNIT_MS, 1);
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    assert!(
        UNITS * UNIT_MS > reach && UNITS * UNIT_MS + MARGIN < 2 * reach,
        "the premise: at the stream's block a millisecond the pass lets in more than the reach and fewer \
         than twice the reach"
    );
    assert!(
        left.refused_ahead_of_the_exit > 0,
        "the premise: the pass outlasts the tenure's blocks, so the roll comes due while it runs"
    );
    assert_eq!(
        left.started,
        [ExitKind::Roll { publish: false }],
        "the roll takes the publication of the pass it waited for"
    );
    assert_eq!(
        (left.checkpoint_changes, left.resumes),
        (1, 0),
        "one pass, and none behind it"
    );
    let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
        panic!("one roll starts");
    };
    assert!(
        reach - MARGIN <= at_the_roll && at_the_roll <= reach,
        "the head above the record's cut at the roll's start, {at_the_roll}: the pass starts where its cut \
         lies half the region, {reach} blocks, under the bound, and the roll starts the margin ahead of the \
         bound or above"
    );
}

#[test]
fn a_tenure_whose_measured_pass_lets_in_more_than_the_region_starts_none_ahead_and_its_roll_publishes()
 {
    let (ahead, own) = (
        ExitKind::Roll { publish: false },
        ExitKind::Roll { publish: true },
    );
    for (opening_pass_rounds, kind) in [(1, ahead), (SLOW_DEVICE_ROUNDS, own)] {
        let (plan, bytes, volume) = standby_named();
        let fresh = (Role::Fresh, &volume);
        let held = (Cut::Never, false);
        let left = stream_over(
            &plan,
            bytes,
            fresh,
            (0, 1),
            held,
            opening_pass_rounds,
            OFFER,
        );
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
        assert_eq!(left.started, [kind], "{opening_pass_rounds}: the roll");
        assert_eq!(
            (left.checkpoint_changes, left.resumes),
            (2, 0),
            "{opening_pass_rounds}: the opening publication and one more"
        );
        let above = [super::delta_blocks(&plan.layout()) - MARGIN];
        if kind == own {
            assert_eq!(left.above_the_cut_at_each_start, above);
        }
        assert_eq!(left.last_published_version.len() as u64, KEYS);
    }
}

fn ten_tenures_in_a_row(put_us: u64) {
    let (plan, bytes, volume) = standby_named();
    let ahead = ExitKind::Roll { publish: false };
    let (mut under, mut passes) = (Vec::new(), Vec::new());
    let (mut sent, mut refused) = (0_u64, 0_u64);
    for tenure in 0..10_u64 {
        let role = match tenure {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        let paced = (1_000 * tenure, 1);
        let held = (Cut::Never, false);
        let left = stream_over(
            &plan,
            bytes,
            (role, &volume),
            paced,
            held,
            1,
            Offer { put_us, ..OFFER },
        );
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
        assert_eq!(left.started, [ahead], "tenure {tenure}: the roll");
        assert_eq!(left.resumes, 0, "tenure {tenure}");
        assert_eq!(left.refused_ahead_of_the_exit, 0, "tenure {tenure}");
        under.push(left.under_the_bound_at_the_open.expect("the log opened"));
        passes.push(left.checkpoint_changes);
        (sent, refused) = (sent + left.sent, refused + u64::from(left.refused));
    }
    assert_eq!(
        passes, [2; 10],
        "the publications of each tenure: the fresh tenure's opening one and a warm tenure's one at its \
         open, for its capacity, and one ahead of each tenure's bound, for its roll; the tenures opened \
         {under:?} blocks under their bounds"
    );
    assert_eq!(
        under[0], 0,
        "the fresh tenure's capacity stands at its bound"
    );
    for (tenure, &opened) in under.iter().enumerate().skip(1) {
        assert!(
            MARGIN < opened && opened <= 3 * MARGIN,
            "tenure {tenure} opens {opened} blocks under its bound: the margin and twice what a pass lets \
             in, and the stage's pass of one run lets in fewer blocks than the margin"
        );
    }
    assert!(
        sent > 10 * KEYS && 100 * refused <= sent,
        "the tenures answered {sent} PUTs and refused {refused} of them, each behind its roll's start; 99 \
         in 100 are published"
    );
}

#[test]
fn ten_tenures_at_the_stream_s_pace_publish_99_puts_in_100_and_open_the_same_blocks_under_their_bounds()
 {
    ten_tenures_in_a_row(0);
}

#[test]
fn ten_tenures_at_300_puts_a_second_publish_99_puts_in_100_and_open_the_same_blocks_under_their_bounds()
 {
    ten_tenures_in_a_row(1_000_000 / 300);
}

#[test]
fn a_pace_that_returns_behind_a_rest_250_blocks_under_the_bound_is_read_in_a_quarter_view_period_and_no_put_is_refused()
 {
    const UNIT_MS: u64 = 4;
    const UNDER: u64 = 250;
    for view_us in [50_000, 500_000] {
        let (mut plan, bytes, volume) = standby_named();
        let unit_ns = UNIT_MS * 1_000_000;
        (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
        let (fresh, held) = ((Role::Fresh, &volume), (Cut::Never, false));
        let offer = Offer {
            pass_run: Some(1),
            view_us,
            put_us: 10_000,
            fast_from: UNDER,
            rest_us: 3 * view_us,
        };
        let left = stream_over(&plan, bytes, fresh, (0, 1), held, 1, offer);
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "{view_us}");
        assert_eq!(
            left.started,
            [ExitKind::Roll { publish: false }],
            "{view_us}"
        );
        assert_eq!(
            (left.checkpoint_changes, left.resumes),
            (2, 0),
            "{view_us}: the opening publication and one ahead of the bound"
        );
        let [at_the_roll] = left.above_the_cut_at_each_start[..] else {
            panic!("{view_us}: one roll starts");
        };
        let lets_in = (UNITS - 1) * UNIT_MS;
        assert!(
            lets_in < at_the_roll && at_the_roll + MARGIN < UNDER,
            "{view_us}: the pass for the bound starts {at_the_roll} blocks and the margin ahead of the bound: \
             behind the rest, and further ahead than the {lets_in} blocks its unit holds let in at a block a \
             millisecond"
        );
        assert_eq!(
            left.refused_ahead_of_the_exit, 0,
            "{view_us}: PUTs refused ahead of the roll: 100 PUTs a second bring the head to {UNDER} blocks \
             under the bound, the stream rests three view periods and returns at a block a millisecond; the \
             running sample divides its blocks by the time since the turn before the first of them, and by \
             a quarter view period at the least"
        );
    }
}
