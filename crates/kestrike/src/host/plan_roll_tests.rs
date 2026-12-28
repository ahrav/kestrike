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
    stream_over(plan, bytes, at, paced, held, 1, None)
}

fn stream_over(
    plan: &Plan,
    bytes: u64,
    at: (Role, &Volume),
    (first_version, device_rounds_from_first_exit): (u64, u64),
    (cut, by_margin): (Cut, bool),
    device_rounds_to_first_publication: u64,
    pass_run: Option<u32>,
) -> Left {
    roll_tests::reset();
    let volume = at.1;
    let mut named = volume.shard().checkpoint;
    let (mut upload, mut sent, mut published) = (None, 0_u64, BTreeMap::new());
    let (mut changes, mut started, mut cut_volume) = (0_u32, Vec::new(), None::<Volume>);
    let mut published_behind_resume = 0_u32;
    let (mut refused, mut ahead) = (0_u32, 0_u32);
    let (mut under, mut above) = (None, Vec::new());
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
        let Ok(Some((_, short))) = round.storage.with_suffix(|log| log.headroom()) else {
            return;
        };
        under.get_or_insert(short);
        let (n, version) = (sent % KEYS, first_version + sent / KEYS);
        let named = (key(n), version);
        let client = &mut round.clients[0];
        if client.state() != SessionState::Active {
            return;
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
        pass_run,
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
        ((false, false), [ahead, ahead], (2, 1)),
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
                Some(MARGIN + 5),
                "the blocks the first tenure's cut lies under its bound: the margin, and 5 that a pass of the \
                 lab's pool lets in, 39 rounds at a block each 8 to 9 rounds; counted by the unit of the opening \
                 pass's one run, the same pass of 26 units reads 21 blocks"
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
        assert_eq!(
            (left.checkpoint_changes, left.resumes),
            (1, 0),
            "{by_margin}: the tenure's passes and resumes"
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
            under < at_the_roll && at_the_roll <= reach,
            "the head above the record's cut at the roll's start, {at_the_roll}: the roll starts the margin \
             ahead of the bound, and the cut lies the {under} blocks under the bound, the margin and what the \
             pass lets in ahead of the capacity, within {reach}"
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
fn a_warm_tenure_64_blocks_under_its_bound_runs_one_pass_beside_its_fills_and_rolls_with_none() {
    let ahead = ExitKind::Roll { publish: false };
    a_warm_tenure_under_its_bound(64, vec![ahead], (vec![ahead], 64));
}

#[test]
fn a_warm_tenure_96_blocks_under_its_bound_runs_one_pass_beside_its_fills_and_rolls_with_none() {
    let ahead = ExitKind::Roll { publish: false };
    a_warm_tenure_under_its_bound(96, vec![ahead], (vec![ahead], 96));
}

fn a_warm_tenure_32_blocks_under_its_bound_with_units_paced_at(unit_ms: u64) -> (Left, u64) {
    let (mut plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let fresh = (Role::Fresh, &volume);
    let ahead_of_it = stream(&plan, bytes, fresh, (0, 1), (Cut::Never, true));
    assert_eq!(ahead_of_it.exit, Exit::Rerun(Rerun::Planned));
    let unit_ns = unit_ms * 1_000_000;
    (plan.capture.paced_unit_ns, plan.capture.fast_unit_ns) = (unit_ns, unit_ns);
    let warm = (Role::Restart, &volume);
    let left = stream_over(
        &plan,
        bytes,
        warm,
        (1_000, 1),
        (Cut::Never, false),
        1,
        Some(1),
    );
    assert_eq!(
        left.under_the_bound_at_the_open,
        Some(MARGIN),
        "the premise"
    );
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    (left, reach)
}

const UNITS: u64 = KEYS.div_ceil(41) + 1;

#[test]
fn a_warm_tenure_whose_first_pass_outlasts_its_blocks_under_the_bound_publishes_ahead_by_that_pass()
{
    const UNIT_MS: u64 = 4;
    let (left, reach) = a_warm_tenure_32_blocks_under_its_bound_with_units_paced_at(UNIT_MS);
    let lets_in = UNITS * UNIT_MS;
    assert!(
        2 * MARGIN < lets_in && lets_in < reach - 2 * MARGIN,
        "the premise: at the stream's block a millisecond the pass's {UNITS} unit writes alone let in more \
         blocks than the margin and the blocks under the bound, and fewer than the roll's reach"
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
        MARGIN + lets_in <= at_the_roll && at_the_roll <= reach,
        "the head above the record's cut at the roll's start, {at_the_roll}: the tenure has measured no pass, \
         so its publication leads the capacity by the margin and by what a pass of its units lets in"
    );
}

#[test]
fn a_roll_that_comes_due_over_a_running_pass_waits_for_it_and_takes_its_publication() {
    const UNIT_MS: u64 = 100;
    let (left, reach) = a_warm_tenure_32_blocks_under_its_bound_with_units_paced_at(UNIT_MS);
    assert!(
        UNITS * UNIT_MS > reach,
        "the premise: at the stream's block a millisecond the pass lets in more than half the region"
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
fn a_tenure_whose_measured_pass_lets_in_more_than_half_the_region_publishes_half_the_region_ahead()
{
    let ahead = ExitKind::Roll { publish: false };
    for opening_pass_rounds in [1, SLOW_DEVICE_ROUNDS] {
        let (plan, bytes, volume) = standby_named();
        let reach = super::delta_blocks(&plan.layout()) / 2;
        let fresh = (Role::Fresh, &volume);
        let held = (Cut::Never, false);
        let left = stream_over(&plan, bytes, fresh, (0, 1), held, opening_pass_rounds, None);
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
        assert_eq!(left.started, [ahead], "{opening_pass_rounds}: the roll");
        assert_eq!(
            (left.checkpoint_changes, left.resumes),
            (2, 0),
            "{opening_pass_rounds}: the opening publication and one more"
        );
        if opening_pass_rounds == SLOW_DEVICE_ROUNDS {
            assert_eq!(
                left.above_the_cut_at_each_start,
                [reach - MARGIN],
                "the second pass starts where its cut lies half the region under the bound"
            );
        }
        assert_eq!(left.last_published_version.len() as u64, KEYS);
    }
}

#[test]
fn nine_tenures_in_a_row_run_one_pass_each_while_their_first_cut_lies_within_half_the_region() {
    let (plan, bytes, volume) = standby_named();
    let reach = super::delta_blocks(&plan.layout()) / 2;
    let ahead = ExitKind::Roll { publish: false };
    let (mut under, mut passes) = (Vec::new(), Vec::new());
    for tenure in 0..9_u64 {
        let role = match tenure {
            0 => Role::Fresh,
            _ => Role::Restart,
        };
        let paced = (1_000 * tenure, 1);
        let left = stream(&plan, bytes, (role, &volume), paced, (Cut::Never, false));
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned), "tenure {tenure}");
        assert_eq!(left.started, [ahead], "tenure {tenure}: the roll");
        assert_eq!(left.resumes, 0, "tenure {tenure}");
        under.push(left.under_the_bound_at_the_open.expect("the log opened"));
        passes.push(left.checkpoint_changes);
    }
    assert_eq!(
        passes,
        [2, 1, 1, 1, 1, 1, 1, 1, 1],
        "the publications of each tenure: the fresh tenure's opening one and one ahead of its bound, and one \
         for each warm tenure; the tenures opened {under:?} blocks under their bounds"
    );
    assert_eq!(
        under[0], 0,
        "the fresh tenure's capacity stands at its bound"
    );
    for tenure in 1..9 {
        let (opened, earlier) = (under[tenure], under[tenure - 1]);
        assert!(
            earlier + MARGIN < opened && opened <= reach,
            "tenure {tenure} opens {opened} blocks under its bound behind one that opened {earlier} under: a \
             tenure's publication leads its capacity by the margin and by what its pass lets in, and the next \
             tenure opens that much further under its bound, within {reach}"
        );
    }
}
