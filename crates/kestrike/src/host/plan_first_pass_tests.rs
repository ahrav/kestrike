use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::atomic::Ordering;

use super::pace::{Projected, UnitCommands};
use super::{
    LAB, LIMITS, REQUESTS, ROUND_US, Round, SlotRun, Stepping, SuffixBounds, Volume, WHOLE_SLOT,
    WORDS, configured, get, hdd_facts, journal_at_rest, media, nvme_facts, opened, planned_on, put,
    rotating, single_reach_served, tenure_under,
};
use crate::bind::DeviceKind;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::planned::Kind;
use crate::failover::records::{MAX_CHAIN, Reach, UNIT_ENTRIES, VolumeRecord, delta_blocks};
use crate::failover::report::Resume;
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::host::config::{Config, ENGINE_BYTES};
use crate::host::duties::capture_tests::project_members;
use crate::host::duties::{roll_tests, transfer_tests};
use crate::host::fencer_tests::shared_table;
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, UploadOutcome};
use crate::storage::checkpoint::SuffixLimits;

const DEADLINE_US: u64 = 10_000_000;
const WITH_NO_PASS_US: u64 = 10_000;

pub(super) fn ask(volume: &Volume, n: u8) {
    let deadline = NonZeroU32::new(u32::MAX).expect("a deadline above zero");
    let request = transfer_tests::sealed_by(&volume.shard(), Kind::Restart, n, deadline);
    REQUESTS.with_borrow_mut(|requests| requests.as_mut().expect("a list").push(request));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// The first turn on which the pass runs, ahead of its first unit.
    Walk,
    FirstUnit,
    HalfTheUnits,
    OpenFor(u64),
}

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    exit: Exit,
    resumed: Option<Resume>,
    /// The record names a later checkpoint at the end than at the request.
    published: bool,
}

fn planned(published: bool) -> Ended {
    Ended {
        exit: Exit::Rerun(Rerun::Planned),
        resumed: None,
        published,
    }
}

#[derive(Debug, Clone, Copy)]
struct Scene {
    /// The most memory, in MiB, that a process of this scene alone held.
    mib: u32,
    kind: DeviceKind,
    members: u64,
    unit_us: u64,
    fills_ahead_of_the_first_pass: u64,
    fills_from_the_first_pass_on: u64,
    blocks_left_by_the_predecessor: Option<u64>,
    at: At,
}

const ROTATING: Scene = Scene {
    mib: 620,
    kind: DeviceKind::Hdd,
    members: 2_000_000,
    unit_us: 48_000,
    fills_ahead_of_the_first_pass: 7_150,
    fills_from_the_first_pass_on: 7_150,
    blocks_left_by_the_predecessor: None,
    at: At::FirstUnit,
};

#[derive(Debug)]
struct Resumed {
    reason: Resume,
    took_us: u64,
    shut_us: u64,
    words: Option<String>,
}

#[derive(Debug)]
struct Asked {
    ended: Ended,
    took_us: u64,
    shut_us: u64,
    above: u64,
    resumed: Option<Resumed>,
}

fn volume_of(kind: DeviceKind, plan: &super::Plan, bytes: u64) -> Volume {
    match kind {
        DeviceKind::Hdd => rotating(plan, bytes),
        DeviceKind::Ebs => Volume::fresh(plan, bytes),
        DeviceKind::Nvme => {
            let record = VolumeRecord {
                layout: plan.layout(),
                ..volume_record()
            };
            let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
            Volume {
                store: created(shard, |shared| fresh_tests::store(shared, record)),
                media: media(bytes),
                registry: shared_table(Vec::new()),
            }
        }
    }
}

fn asked_in(scene: Scene) -> Asked {
    let _memory = super::holding_mib(scene.mib);
    let stated = scene.kind == DeviceKind::Ebs;
    // The region of 65,539 blocks asks 16 GiB of an `ebs` volume.
    let least = if stated { 16 } else { 1 };
    let gib = (scene.members >> 18).next_power_of_two().max(least);
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: scene.members,
        volume_bytes: gib << 30,
        engine_bytes: (2 + scene.members / 1_000_000) * ENGINE_BYTES,
        volume_iops: stated.then_some(256_000),
        volume_bytes_per_sec: stated.then_some(4_000_000_000),
        ..configured()
    };
    let bytes = config.volume_bytes;
    let plan = planned_on(&config, scene.kind).expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), 65_539, "premise");
    let volume = volume_of(scene.kind, &plan, bytes);
    LIMITS.set(stated.then_some(config.limits));
    let stepping = Stepping {
        view_us: 500_000,
        ..LAB
    };
    let serve = |role, script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        let (tenure, serving) = ((role, &volume), (1, Some(stepping)));
        let facts = match scene.kind {
            DeviceKind::Ebs => return tenure_under(&plan, bytes, tenure, serving, script).0,
            DeviceKind::Hdd => hdd_facts(bytes),
            DeviceKind::Nvme => nvme_facts(bytes),
        };
        single_reach_served((scene.kind, facts), &plan, bytes, tenure, serving, script)
    };
    REQUESTS.set(Some(Vec::new()));
    roll_tests::reset();
    let behind = scene.blocks_left_by_the_predecessor;
    if let Some(behind) = behind {
        let (mut rounds, mut open, mut asked) = (0_u64, false, false);
        let script = &mut |round: &mut Round<'_, '_>| {
            round.control.clear_capture();
            rounds += 1;
            open = open || (rounds.is_multiple_of(50) && opened(&volume));
            let head = round.storage.with_suffix(|log| log.head());
            if !open || asked {
                return;
            }
            let _ = round.storage.probe_append(round.now * 1_000);
            if head.is_ok_and(|head| head >= volume.shard().cut + behind) {
                ask(&volume, 1);
                asked = true;
            }
        };
        let left = serve(Role::Fresh, script);
        assert_eq!(left, Exit::Rerun(Rerun::Planned), "premise");
        roll_tests::reset();
    }
    let _projected = Projected;
    project_members(Some(scene.members));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    let units = 1 + scene.members.div_ceil(UNIT_ENTRIES);
    WHOLE_SLOT.set(Some((units as u32, each)));
    let (mut open, mut rounds, mut from) = (false, 0_u64, None::<u64>);
    let (mut began, mut asked, mut ended_us) = (None::<(u64, u64)>, None::<(u64, u64)>, 0_u64);
    let (mut credit, mut last_us, mut above) = (0_u64, 0_u64, 0_u64);
    let (mut started_us, mut resumed) = (None::<u64>, None::<Resumed>);
    let mut commands = UnitCommands::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        ended_us = now;
        if open {
            commands.answer(round, scene.unit_us, false);
        }
        round.control.clear_capture();
        let since_us = now - std::mem::replace(&mut last_us, now);
        rounds += 1;
        if !open {
            open = match behind {
                None => rounds.is_multiple_of(50) && opened(&volume),
                Some(_) => round.storage.with_suffix(|log| log.is_open()) == Ok(true),
            };
            return;
        }
        let elapsed = now - *from.get_or_insert(now);
        volume.blank_behind(&plan.layout(), now);
        let running = WHOLE_SLOT.get().is_some_and(|(_, run)| run.running);
        if running && began.is_none() {
            began = Some((now, commands.written));
        }
        let inside = running.then_some(began).flatten();
        let inside = inside.map(|(began, written)| (now - began, commands.written - written));
        let met = match scene.at {
            At::Walk => inside.is_some(),
            At::FirstUnit => inside.is_some_and(|(_, written)| written > 0),
            At::HalfTheUnits => inside.is_some_and(|(_, written)| 2 * written >= units),
            At::OpenFor(us) => elapsed >= us,
        };
        let cut = volume.shard().cut;
        let again = resumed.is_some() && !running && asked.is_some_and(|(_, stood)| cut != stood);
        if (asked.is_none() && met) || again {
            ask(&volume, 1 + u8::from(again));
            asked = Some((now, cut));
        }
        if roll_tests::starts() > 0 {
            started_us.get_or_insert(now);
        }
        if roll_tests::resumes() > 0 && resumed.is_none() {
            resumed = Some(Resumed {
                reason: roll_tests::resumed_reason().expect("the exit resumed"),
                took_us: now - asked.expect("a request resumed").0,
                shut_us: started_us.map_or(0, |at| now - at),
                words: WORDS.take(),
            });
            (asked, started_us) = (Some((now, cut)), None);
            roll_tests::reset();
        }
        if started_us.is_none() {
            let head = round.storage.with_suffix(|log| log.head());
            above = head.expect("the log is free").saturating_sub(cut);
        }
        // `probe_fill` appends directly to the log, so the script stops once the exit starts.
        if started_us.is_none() {
            credit += since_us
                * match began {
                    None => scene.fills_ahead_of_the_first_pass,
                    Some(_) => scene.fills_from_the_first_pass_on,
                };
            while credit >= 1_000_000 {
                credit -= 1_000_000;
                let _ = round.storage.probe_fill(now * 1_000);
            }
        }
    };
    let role = behind.map_or(Role::Fresh, |_| Role::Restart);
    let exit = serve(role, script);
    REQUESTS.set(None);
    LIMITS.set(None);
    let (asked_us, cut) = asked.expect("the scene met the instant");
    Asked {
        ended: Ended {
            exit,
            resumed: roll_tests::resumed_reason(),
            published: volume.shard().cut != cut,
        },
        took_us: ended_us - asked_us,
        shut_us: started_us.map_or(0, |at| ended_us - at),
        above,
        resumed,
    }
}

fn each_of<const N: usize>(scenes: [Scene; N]) -> [Asked; N] {
    scenes
        .map(|scene| std::thread::spawn(move || asked_in(scene)))
        .map(|run| run.join().expect("the tenure ends"))
}

#[test]
fn a_restart_asked_at_any_instant_of_the_first_pass_behind_a_start_ends_planned_inside_its_10_seconds_at_2_000_000_objects()
 {
    let rows = [
        (Some(2_000), At::Walk, false),
        (None, At::FirstUnit, false),
        (None, At::HalfTheUnits, true),
    ];
    // The pass walks its objects for 4.9 s, and each of its 191 runs of 1 MiB is out for 48 ms beside the next: longer
    // than a restart waits.
    let runs = each_of(rows.map(|(behind, at, _)| Scene {
        blocks_left_by_the_predecessor: behind,
        at,
        ..ROTATING
    }));
    for ((behind, at, published), run) in rows.into_iter().zip(runs) {
        assert!(
            run.ended == planned(published) && run.took_us < DEADLINE_US && run.resumed.is_none(),
            "a restart ends planned, over the checkpoint that stood where the pass outlasts its wait, and over the \
             pass's own where half of the units are left: {behind:?}, {at:?}: {run:?}"
        );
    }
}

const KEYS: u64 = 128;
const OBJECTS: u64 = 100;
const REGION: u64 = 515;

fn small() -> (Config, super::Plan, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: KEYS,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), REGION, "premise");
    let volume = volume_of(DeviceKind::Nvme, &plan, config.volume_bytes);
    (config, plan, volume)
}

fn waited_for(pass_us: u64) -> (Ended, u64) {
    let (config, plan, volume) = small();
    REQUESTS.set(Some(Vec::new()));
    roll_tests::reset();
    let (mut open, mut rounds, mut ended_us) = (false, 0_u64, 0_u64);
    let mut asked = None::<(u64, u64, u64)>;
    let mut commands = UnitCommands::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        ended_us = now;
        if open {
            commands.answer(round, pass_us / 2, false);
        }
        round.control.clear_capture();
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        if asked.is_some() {
            return;
        }
        if commands.written > 0 {
            let head = round.storage.with_suffix(|log| log.head());
            let cut = volume.shard().cut;
            asked = Some((now, cut, head.expect("the log is free") - cut));
            ask(&volume, 1);
        } else {
            let _ = round.storage.probe_append(now * 1_000);
        }
    };
    let exit = single_reach_served(
        (DeviceKind::Nvme, nvme_facts(config.volume_bytes)),
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (1, Some(LAB)),
        script,
    );
    REQUESTS.set(None);
    let (asked_us, cut, above) = asked.expect("the second pass wrote a unit");
    assert!(
        above > REGION / 2 && above < REGION - REGION / 4,
        "premise: {above} blocks stand above the cut"
    );
    let ended = Ended {
        exit,
        resumed: roll_tests::resumed_reason(),
        published: volume.shard().cut != cut,
    };
    (ended, ended_us - asked_us)
}

#[test]
fn a_restart_waits_8_of_its_10_seconds_for_the_pass_it_meets_past_half_the_region_and_then_drops_it()
 {
    let ends = [7_900_000, 8_100_000].map(waited_for);
    let within = |took_us: u64, pass_us: u64| took_us.abs_diff(pass_us) < 100_000;
    assert_eq!(ends[0].0, planned(true), "a pass that ends at 7.9 s");
    assert_eq!(ends[1].0, planned(false), "a pass that ends at 8.1 s");
    assert!(
        within(ends[0].1, 7_900_000) && within(ends[1].1, 8_100_000),
        "{ends:?}"
    );
}

/// The blocks of a log of 515 that were left at the least while a pass of 3 s ran beside a block each 10 ms, and those
/// left where its first unit was written. The pass ahead of it runs as long beside a block each 50 ms, so the tenure
/// has measured one.
fn beside_a_pass_of_3_s() -> (u64, u64) {
    let mut block_us = 50_000;
    let (config, plan, volume) = small();
    let (mut open, mut rounds, mut appended) = (false, 0_u64, 0_u64);
    let (mut from, mut cut) = (None::<u64>, 0);
    let (mut began, mut least) = (None::<u64>, u64::MAX);
    let mut commands = UnitCommands::default();
    let mut ahead = 0;
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        if open {
            commands.answer(round, 1_500_000, false);
        }
        round.control.clear_capture();
        rounds += 1;
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        let shard = volume.shard();
        let Some(from_us) = from else {
            if shard.checkpoint.is_some() && rounds.is_multiple_of(50) {
                (from, cut, ahead) = (Some(now), shard.cut, commands.written);
            }
            return;
        };
        if shard.cut != cut {
            if block_us == 10_000 {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            (from, cut, ahead) = (Some(now), shard.cut, commands.written);
            (block_us, appended, began, least) = (10_000, 0, None, u64::MAX);
            return;
        }
        if now - from_us >= appended * block_us {
            let block = round.storage.probe_append(now * 1_000);
            assert!(
                matches!(block, Some(Ok(_))),
                "block {appended}, {began:?} left at the pass's first write, {least} since: {block:?}"
            );
            appended += 1;
        }
        let left = round.storage.with_suffix(|log| log.headroom());
        let (left, _) = left.expect("the log is free").expect("an open log");
        if commands.written > ahead {
            began.get_or_insert(left);
            least = least.min(left);
        }
    };
    let exit = single_reach_served(
        (DeviceKind::Nvme, nvme_facts(config.volume_bytes)),
        &plan,
        config.volume_bytes,
        (Role::Fresh, &volume),
        (1, Some(LAB)),
        script,
    );
    assert_eq!(exit, Exit::Stopped);
    (began.expect("the second pass wrote a unit"), least)
}

/// A pass of 3 s beside 100 blocks a second lets in 300, and half of this region are 257: a pass that waits for half of
/// it ends behind the log's last block.
#[test]
fn a_local_drive_s_pass_that_lets_in_more_than_half_of_a_small_region_begins_ahead_of_that_half() {
    let (began, least) = beside_a_pass_of_3_s();
    assert!(
        began > REGION / 2 + 32 && least >= 8,
        "{began} blocks left at the first write and {least} at the least"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaves {
    Restart,
    PowerCut,
    PowerCutOverAnOpenBlock,
    Stop,
}

#[derive(Debug)]
struct Left {
    ended: Ended,
    resumes: Vec<Resume>,
    took_us: u64,
    above: u64,
    chain: usize,
    served: Vec<(u64, Fetched, Vec<u8>)>,
}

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

type Acknowledged = BTreeMap<u64, Option<u64>>;

fn tenure_behind(
    (config, plan, volume): (&Config, &super::Plan, &mut Volume),
    held: &mut Acknowledged,
    (changes, unit_us): (u64, u64),
    leaves: Leaves,
) -> Left {
    REQUESTS.set(Some(Vec::new()));
    roll_tests::reset();
    let role = match held.is_empty() {
        true => Role::Fresh,
        false => Role::Restart,
    };
    let wanted: Vec<u64> = held.keys().copied().collect();
    let version = held.values().flatten().max().map_or(1, |last| last + 1);
    let gone = version % 12;
    let (mut served, mut fetch) = (Vec::new(), None);
    let (mut upload, mut sent, mut removing) = (None, 0_u64, None::<bool>);
    let (mut open, mut rounds, mut ended_us) = (false, 0_u64, 0_u64);
    let (mut asked, mut resumes) = (None::<(u64, u64)>, Vec::new());
    let mut above = 0;
    let mut cut = None::<Volume>;
    let over_an_open_block = leaves == Leaves::PowerCutOverAnOpenBlock;
    let bounds = over_an_open_block.then_some(SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 215_000_000,
            ..plan.suffix.limits
        },
        ..plan.suffix
    });
    let one_unit_a_command = Stepping {
        pass_run: Some(1),
        bounds,
        ..LAB
    };
    let mut commands = UnitCommands::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        ended_us = now;
        if open {
            commands.answer(round, unit_us, false);
        }
        round.control.clear_capture();
        rounds += 1;
        if cut.is_some() {
            return;
        }
        if !open {
            open = match role {
                Role::Fresh => rounds.is_multiple_of(50) && opened(volume),
                _ => round.storage.with_suffix(|log| log.is_open()) == Ok(true),
            };
            return;
        }
        let client = &mut round.clients[0];
        if let Some(&n) = wanted.get(served.len()) {
            served.extend(get(client, &mut fetch, key(n), now).map(|(got, bytes)| (n, got, bytes)));
        } else if sent < changes {
            let (n, version) = (sent % OBJECTS, version + sent);
            let put = put(
                client,
                &mut upload,
                (key(n), version),
                &object(n, version),
                now,
            );
            if let Some(outcome) = put.0 {
                assert_eq!(outcome, UploadOutcome::Published, "premise");
                held.insert(n, Some(version));
                sent += 1;
            }
            if over_an_open_block && sent == changes {
                let idle = round.storage.with_suffix(|log| log.idle());
                assert_eq!(
                    idle,
                    Ok(false),
                    "premise: the last change stands in an open block"
                );
                round.control.cut(7);
                cut = Some(volume.copied());
                round.stop.store(true, Ordering::Relaxed);
            }
        } else if removing != Some(true) && changes > 0 {
            let last = held[&gone].expect("a version was published");
            if removing.is_none() {
                removing = (client.invalidate(key(gone), 0, last))
                    .is_ok()
                    .then_some(false);
            }
            while let Some(done) = client.take_invalidated() {
                if (done.key, done.high) == (key(gone), last) {
                    (removing, _) = (Some(true), held.insert(gone, None));
                }
            }
        } else {
            match leaves {
                Leaves::Stop => round.stop.store(true, Ordering::Relaxed),
                Leaves::PowerCut if journal_at_rest(round) => {
                    round.control.cut(7);
                    cut = Some(volume.copied());
                    round.stop.store(true, Ordering::Relaxed);
                }
                Leaves::PowerCut | Leaves::PowerCutOverAnOpenBlock => {}
                Leaves::Restart => {
                    let again = roll_tests::resumes() as usize > resumes.len();
                    if again {
                        resumes.extend(roll_tests::resumed_reason());
                    }
                    if asked.is_none() || again {
                        let first = asked.map_or(volume.shard().cut, |(_, cut)| cut);
                        let head = round.storage.with_suffix(|log| log.head());
                        above = head.expect("the log is free") - volume.shard().cut;
                        asked = Some((now, first));
                        ask(volume, resumes.len() as u8 + 1);
                    }
                }
            }
        }
    };
    let exit = single_reach_served(
        (DeviceKind::Nvme, nvme_facts(config.volume_bytes)),
        plan,
        config.volume_bytes,
        (role, volume),
        (1, Some(one_unit_a_command)),
        script,
    );
    REQUESTS.set(None);
    if let Some(cut) = cut {
        *volume = cut;
    }
    let record = volume.shard();
    Left {
        ended: Ended {
            exit,
            resumed: None,
            published: asked.is_some_and(|(_, cut)| record.cut != cut),
        },
        resumes,
        took_us: asked.map_or(0, |(at, _)| ended_us - at),
        above,
        chain: record.ancestry.as_slice().len(),
        served,
    }
}

fn wanted(held: &Acknowledged) -> Vec<(u64, Fetched, Vec<u8>)> {
    (held.iter())
        .map(|(&n, &version)| match version {
            Some(version) => (n, Fetched::Complete, object(n, version)),
            None => (n, Fetched::Missing, Vec::new()),
        })
        .collect()
}

#[test]
fn restarts_in_a_row_inside_first_passes_keep_each_acknowledged_change_and_a_place_for_the_next_tenure_s_suffix()
 {
    const COMMAND_US: u64 = 1_750_000;
    let (config, plan, mut volume) = small();
    let mut held = Acknowledged::new();
    let mut lefts = Vec::new();
    for changes in [OBJECTS, 12, 12, 12] {
        let before = wanted(&held);
        let at = (&config, &plan, &mut volume);
        let left = tenure_behind(at, &mut held, (changes, COMMAND_US), Leaves::Restart);
        assert_eq!(left.served, before, "the acknowledged changes: {left:?}");
        assert!(left.took_us < DEADLINE_US, "{left:?}");
        lefts.push((left.ended, left.resumes, left.chain));
    }
    assert_eq!(
        lefts[..3],
        [1, 2, 3].map(|chain| (planned(false), Vec::new(), chain)),
        "each of the three ends over the first tenure's checkpoint"
    );
    assert_eq!(
        lefts[3],
        (planned(true), vec![Resume::Deadline], 1),
        "the fourth holds all {MAX_CHAIN} suffixes, so its restart waits for the pass: the first request ends at its \
         deadline, and the second takes the pass's checkpoint"
    );
    let before = wanted(&held);
    let at = (&config, &plan, &mut volume);
    let last = tenure_behind(at, &mut held, (0, ROUND_US), Leaves::Stop);
    assert_eq!(last.served, before, "{last:?}");
}

#[test]
fn a_power_cut_with_the_journal_at_rest_behind_restarts_in_a_row_loses_no_acknowledged_change() {
    const COMMAND_US: u64 = 1_750_000;
    for (restarts, last) in [(1, 3), (2, MAX_CHAIN), (3, 1)] {
        let (config, plan, mut volume) = small();
        let mut held = Acknowledged::new();
        let mut leaves = vec![Leaves::Restart; restarts];
        leaves.extend([Leaves::PowerCut, Leaves::Stop]);
        let mut chains = Vec::new();
        for (tenure, &leaves) in leaves.iter().enumerate() {
            let changes = match (tenure, leaves) {
                (0, _) => OBJECTS,
                (_, Leaves::Stop) => 0,
                _ => 12,
            };
            let before = wanted(&held);
            let at = (&config, &plan, &mut volume);
            let left = tenure_behind(at, &mut held, (changes, COMMAND_US), leaves);
            assert_eq!(left.served, before, "{restarts}, {tenure}: {left:?}");
            chains.push(left.chain);
        }
        let grown = (1..=restarts + 1).chain([last]);
        assert_eq!(chains, Vec::from_iter(grown), "behind {restarts} restarts");
    }
}

#[test]
fn a_power_cut_over_an_open_block_behind_two_restarts_loses_changes_of_that_block_alone() {
    const COMMAND_US: u64 = 1_750_000;
    const CHANGES: u64 = 12;
    let (config, plan, mut volume) = small();
    let mut held = Acknowledged::new();
    let mut serve = |held: &mut Acknowledged, changes, leaves| {
        let at = (&config, &plan, &mut volume);
        tenure_behind(at, held, (changes, COMMAND_US), leaves)
    };
    for changes in [OBJECTS, CHANGES] {
        let left = serve(&mut held, changes, Leaves::Restart);
        assert_eq!(left.ended, planned(false), "premise: {left:?}");
    }
    let certified = wanted(&held);
    let third = serve(&mut held, CHANGES, Leaves::PowerCutOverAnOpenBlock);
    assert_eq!((third.served, third.chain), (certified.clone(), 3));
    let last = wanted(&held);
    let read = serve(&mut held, 0, Leaves::Stop).served;
    let kept = |at: usize| read[at] == certified[at] || read[at] == last[at];
    assert!((0..read.len()).all(kept), "{read:?}");
    let lost: Vec<u64> = (read.iter().zip(&last))
        .filter(|(read, last)| read != last)
        .map(|((n, ..), _)| *n)
        .collect();
    assert!(
        lost.last() == Some(&(CHANGES - 1)) && read.len() as u64 == OBJECTS,
        "the cut takes the block that holds the last change, and each key that the third tenure left alone reads its \
         last version: {lost:?}"
    );
}

#[test]
fn a_restart_at_rest_past_half_of_the_region_ends_planned_with_no_fill_stopped_on_each_kind_at_its_plan()
 {
    const HALF: u64 = 32_769;
    // The disk answers a command of this pass in the time of four of one over 4,000,000 objects, so its units take as long.
    let busy_disk = Scene {
        mib: 340,
        members: 1_000_000,
        unit_us: 13_600,
        fills_ahead_of_the_first_pass: 28_000,
        fills_from_the_first_pass_on: 28_000,
        at: At::OpenFor(60_000_000),
        ..ROTATING
    };
    let local_drive = Scene {
        mib: 340,
        kind: DeviceKind::Nvme,
        members: 1_000_000,
        unit_us: 250,
        fills_ahead_of_the_first_pass: 400,
        fills_from_the_first_pass_on: 1_200_000,
        at: At::HalfTheUnits,
        ..ROTATING
    };
    // A command of this pass is out for 17.5 ms, so the pass takes the 11 s of one over 4,000,000 objects at 0.5 ms.
    let network_volume = Scene {
        mib: 360,
        kind: DeviceKind::Ebs,
        members: 1_050_000,
        unit_us: 17_500,
        fills_ahead_of_the_first_pass: 9_000,
        fills_from_the_first_pass_on: 95_000,
        at: At::OpenFor(60_000_000),
        ..ROTATING
    };
    let scenes = [local_drive, network_volume, busy_disk];
    for ((scene, published), run) in
        (scenes.into_iter().zip([true, true, false])).zip(each_of(scenes))
    {
        assert!(run.above > HALF, "premise: {scene:?}: {run:?}");
        assert!(
            run.ended == planned(published)
                && run.resumed.is_none()
                && run.shut_us < WITH_NO_PASS_US,
            "{scene:?}: {run:?}"
        );
    }
}

#[test]
fn a_restart_that_would_leave_the_next_start_s_first_pass_no_room_is_refused_ahead_of_the_stop_of_fills_and_ends_behind_the_next_pass()
 {
    const REACH: u64 = 65_538 - 16_384;
    const ASKED_US: u64 = 6_000_000;
    let [run] = each_of([Scene {
        mib: 470,
        kind: DeviceKind::Ebs,
        members: 1_050_000,
        unit_us: 17_500,
        fills_ahead_of_the_first_pass: 150_000,
        fills_from_the_first_pass_on: 150_000,
        blocks_left_by_the_predecessor: Some(3_072),
        at: At::OpenFor(ASKED_US),
    }]);
    let first = run.resumed.as_ref().expect("the first request resumes");
    assert_eq!(
        (first.reason, first.shut_us),
        (Resume::Deadline, 0),
        "{run:?}"
    );
    assert!(first.took_us < DEADLINE_US - 4_000_000, "{run:?}");
    let words = first.words.as_deref().expect("the refusal has words");
    let told = |part: &str| assert!(words.contains(part), "{part}: {words}");
    told(&format!("at most {REACH};"));
    // The pass runs from the open to the turn on which the first request resumes.
    let pass_s = (ASKED_US + first.took_us).div_ceil(1_000_000);
    told(&format!("takes about {pass_s} s"));
    assert!(
        run.ended == planned(false) && run.shut_us < WITH_NO_PASS_US,
        "{run:?}"
    );
}

#[test]
fn a_restart_at_rest_past_half_of_the_region_keeps_each_acknowledged_change_and_leaves_the_next_tenure_room()
 {
    let (config, plan, mut volume) = small();
    let mut held = Acknowledged::new();
    for changes in [700, 100] {
        let before = wanted(&held);
        let at = (&config, &plan, &mut volume);
        let left = tenure_behind(at, &mut held, (changes, ROUND_US), Leaves::Restart);
        assert_eq!(left.served, before, "the acknowledged changes: {left:?}");
        assert_eq!((left.ended, left.resumes), (planned(false), Vec::new()));
        assert!(
            changes == 100 || left.above > REGION / 2,
            "premise: {} blocks",
            left.above
        );
    }
    let before = wanted(&held);
    let at = (&config, &plan, &mut volume);
    let last = tenure_behind(at, &mut held, (0, ROUND_US), Leaves::Stop);
    assert_eq!(last.served, before, "{last:?}");
}
