//! These tests exercise roll exits when the plan starts an owner on a shard whose record names a standby.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::{
    ALLOWANCE, JUDGE, LAB, LINES, Plan, READS, READS_FROM, REFUSED, Round, Volume, WORDS,
    configured, cpus, get, journal_at_rest, media, nvme_facts, planned, planned_on, put,
    single_reach_served, six_keys, tenure,
};
use crate::bind::DeviceKind;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::tests::volume_record;
use crate::failover::planned::ExitKind;
use crate::failover::records::{Reach, VolumeRecord};
use crate::failover::single_reach::tests::{created, first_generation, single};
use crate::failover::takeover::tests::{d_host, designate};
use crate::host::config::Config;
use crate::host::config::tests::{Scratch, VALID, edited};
use crate::host::duties::roll_tests;
use crate::host::fencer_tests::shared_table;
use crate::host::plan::judged;
use crate::host::recover::Role;
use crate::host::{Exit, Rerun};
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
use crate::storage::{AttachError, StartRefusal};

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
    Published(usize),
    At(u64),
}

struct Left {
    exit: Exit,
    last_published_version: BTreeMap<u64, u64>,
    checkpoint_changes: u32,
    started: Vec<ExitKind>,
    first_start_us: Option<u64>,
    resumes: u32,
    cut: Option<Volume>,
}

fn stream(plan: &Plan, bytes: u64, at: (Role, &Volume), paced: (u64, u64), cut: Cut) -> Left {
    let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
        tenure(plan, bytes, at, (1, true), script).0
    };
    stream_of(KEYS, at.1, paced, cut, run)
}

fn stream_of(
    keys: u64,
    volume: &Volume,
    (first_version, device_rounds_from_first_exit): (u64, u64),
    cut: Cut,
    run: impl FnOnce(&mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)) -> Exit,
) -> Left {
    roll_tests::reset();
    let mut named = volume.shard().checkpoint;
    let (mut upload, mut sent, mut published) = (None, 0_u64, BTreeMap::new());
    let (mut changes, mut started, mut cut_volume) = (0_u32, Vec::new(), None::<Volume>);
    let mut published_behind_resume = 0_u32;
    let mut first_start_us = None::<u64>;
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut_volume.is_some() {
            return;
        }
        let now = volume.shard().checkpoint;
        if now != named {
            (named, changes) = (now, changes + 1);
        }
        if roll_tests::starts() as usize > started.len() {
            started.extend(roll_tests::started_kind());
            first_start_us.get_or_insert(round.now);
            round.pace.set(device_rounds_from_first_exit);
        }
        let ended = match cut {
            Cut::Published(count) => published.len() >= count,
            Cut::At(us) => round.now >= us,
            Cut::Never | Cut::BehindTheResumedPass => false,
        };
        if ended {
            round.stop.store(true, Ordering::Relaxed);
            return;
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
        if !matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true)) {
            return;
        }
        let (n, version) = (sent % keys, first_version + sent / keys);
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
            }
        }
    };
    let exit = run(script);
    Left {
        exit,
        last_published_version: published,
        checkpoint_changes: changes,
        started,
        first_start_us,
        resumes: roll_tests::resumes(),
        cut: cut_volume,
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
fn a_tenure_that_follows_a_roll_ends_behind_one_capture_pass() {
    let (plan, bytes, volume) = standby_named();
    let first = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), Cut::Never);
    assert_eq!(first.exit, Exit::Rerun(Rerun::Planned));
    let second = stream(
        &plan,
        bytes,
        (Role::Restart, &volume),
        (1_000, 1),
        Cut::Never,
    );
    assert_eq!(second.exit, Exit::Rerun(Rerun::Planned));
    assert_eq!(second.started, [ExitKind::Roll { publish: true }]);
    assert_eq!(
        (second.checkpoint_changes, second.resumes),
        (1, 0),
        "the roll's pass is the one publication of a tenure that follows a roll"
    );
    assert!(second.last_published_version.len() > 900);
}

#[test]
fn a_roll_whose_pass_outlasts_the_cap_resumes_once_and_takes_that_pass_at_its_next_start() {
    let (plan, bytes, volume) = standby_named();
    let fresh = (Role::Fresh, &volume);
    let left = stream(&plan, bytes, fresh, (0, SLOW_DEVICE_ROUNDS), Cut::Never);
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
        Cut::BehindTheResumedPass,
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
    let (exit, warm) = tenure(&plan, bytes, restart, (1, true), script);
    assert_eq!((exit, warm), (Exit::Stopped, true));
    let expected: Vec<_> = (wanted.iter())
        .map(|&(n, version)| (Fetched::Complete, object(n, version)))
        .collect();
    assert!(served == expected, "a published object is not served");
}

const LEAST_US: u64 = 50_000_000;

fn no_standby_named() -> (Plan, u64, Volume) {
    let config = Config {
        endpoint: OWNER.endpoint,
        ..configured()
    };
    let plan = planned(&config).expect("the lab configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    assert_eq!(volume.shard().standby, None);
    (plan, config.volume_bytes, volume)
}

#[test]
fn the_plan_s_owner_rolls_at_its_journals_end_with_no_standby_named_and_takes_changes_behind_it() {
    let (plan, bytes, volume) = no_standby_named();
    let first = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), Cut::Never);
    assert_eq!(first.exit, Exit::Rerun(Rerun::Planned));
    let started = first.first_start_us.expect("the roll started");
    assert!(
        (LEAST_US..LEAST_US + 2_000_000).contains(&started),
        "the roll starts a least period behind the open, and within two seconds of it: {started}"
    );
    assert_eq!(volume.shard().standby, None);
    let restart = (Role::Restart, &volume);
    let second = stream(&plan, bytes, restart, (1_000, 1), Cut::Published(900));
    assert_eq!(second.exit, Exit::Stopped);
    assert_eq!(second.last_published_version.len(), 900);
}

#[test]
fn a_next_start_whose_budget_is_short_holds_the_plan_s_roll_and_the_duties_name_the_refusal() {
    let (plan, bytes, volume) = no_standby_named();
    ALLOWANCE.set(Some(1 << 20));
    let until = Cut::At(LEAST_US + 5_000_000);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        (left.started.len(), left.first_start_us),
        (0, None),
        "no roll starts through the least period and five seconds behind it"
    );
    assert!(
        left.last_published_version.len() > 900,
        "premise: the tenure took its journal of changes"
    );
    let refused = REFUSED.get().expect("the duties hold the start's refusal");
    assert!(
        matches!(refused, StartRefusal::Attach(AttachError::Envelope(_))),
        "{refused:?}"
    );
    assert_eq!(refused.stage(), "attach");
}

const OBJECT_REFUSED: &str = "the values of object_bytes are refused: the largest object of 253889 bytes passes \
                              its limit of 253888 bytes";

/// The text of a file that the plan takes: [`VALID`] with the largest object the plan admits, the values of
/// `configured`.
fn planned_file() -> String {
    edited(VALID, "object_bytes", Some("253888"))
}

/// Makes the fixture's reader judge the file at `path` as a start does.
fn judging(path: PathBuf) {
    JUDGE.set(Some(Box::new(move |_| judged(&path, cpus(), None))));
}

#[test]
fn a_file_that_the_next_start_refuses_holds_the_plan_s_roll_in_the_start_s_words_until_it_loads() {
    let scratch = Scratch::new("next-start");
    let refused = edited(VALID, "object_bytes", Some("253889"));
    let path = scratch.file("owner.conf", refused.as_bytes(), 0o600);
    assert!(
        Config::load(&path).is_ok(),
        "premise: the loader takes the file, and the plan refuses it"
    );
    judging(path.clone());
    let (plan, bytes, volume) = no_standby_named();
    let until = Cut::At(LEAST_US + 5_000_000);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        (left.started.len(), left.first_start_us),
        (0, None),
        "no roll starts over a file the next start refuses"
    );
    let refusal = REFUSED.get().expect("the duties hold the start's refusal");
    assert_eq!(
        (refusal, refusal.stage()),
        (StartRefusal::File, "configuration")
    );
    let words = WORDS.take().expect("the duties hold the file's words");
    assert!(words.starts_with(OBJECT_REFUSED), "{words}");
    let (_, reads) = READS.get();
    assert!(reads >= 3, "a held roll has the file read again: {reads}");

    let unkeyed = edited(VALID, "keys_max", None);
    let unkeyed = scratch.file("unkeyed.conf", unkeyed.as_bytes(), 0o600);
    let loader = Config::load(&unkeyed).expect_err("the loader refuses a file with no keys_max");
    assert_eq!(judged(&unkeyed, cpus(), None), Err(format!("{loader:?}")));

    let valid = scratch.file("owner.conf.next", planned_file().as_bytes(), 0o600);
    assert_eq!(
        judged(&valid, cpus(), None),
        Ok(()),
        "premise: the plan takes the file"
    );
    let corrected = Rc::new(Cell::new(None::<u64>));
    let at = Rc::clone(&corrected);
    JUDGE.set(Some(Box::new(move |now| {
        if now >= LEAST_US + 3_000_000 && at.get().is_none() {
            std::fs::rename(&valid, &path).expect("the corrected file takes the name");
            at.set(Some(now));
        }
        judged(&path, cpus(), None)
    })));
    let (plan, bytes, volume) = no_standby_named();
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), Cut::Never);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let corrected = corrected.get().expect("the file was corrected");
    let started = left.first_start_us.expect("the roll started");
    assert!(
        (corrected..corrected + 1_000_000).contains(&started),
        "the roll starts behind the read that took the corrected file: {started} against {corrected}"
    );
}

#[test]
fn a_second_fault_in_the_file_of_a_held_roll_is_told_once_under_the_one_stage_with_its_own_words() {
    let scratch = Scratch::new("next-start");
    let first = edited(VALID, "object_bytes", Some("253889"));
    let path = scratch.file("owner.conf", first.as_bytes(), 0o600);
    let second = edited(VALID, "keys_max", None);
    let second = scratch.file("owner.conf.next", second.as_bytes(), 0o600);
    let loader = Config::load(&second).expect_err("the loader refuses a file with no keys_max");
    let changes_at = LEAST_US + 3_000_000;
    let mut changed = false;
    JUDGE.set(Some(Box::new(move |now| {
        if now >= changes_at && !changed {
            std::fs::rename(&second, &path).expect("the second fault takes the name");
            changed = true;
        }
        judged(&path, cpus(), None)
    })));
    let (plan, bytes, volume) = no_standby_named();
    let until = Cut::At(changes_at + 3_000_000);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.started.len(), 0, "a roll started over a refused file");
    let (_, reads) = READS.get();
    assert!(
        reads >= 6,
        "premise: each fault is read three times or more: {reads}"
    );
    let lines = LINES.take();
    let stages: Vec<_> = lines.iter().map(|(stage, _)| *stage).collect();
    assert_eq!(
        stages, ["configuration"; 2],
        "one line for each fault: {lines:?}"
    );
    let words = |line: usize| lines[line].1.as_deref().expect("the file's words");
    assert!(words(0).starts_with(OBJECT_REFUSED), "{}", words(0));
    assert_eq!(words(1), format!("{loader:?}"));
}

#[test]
fn a_valid_file_other_than_the_running_one_lets_the_plan_s_roll_go_on_behind_one_read() {
    let scratch = Scratch::new("next-start");
    let other = edited(VALID, "object_bytes", Some("131072"));
    let path = scratch.file("owner.conf", other.as_bytes(), 0o600);
    assert_eq!(
        judged(&path, cpus(), None),
        Ok(()),
        "premise: the plan takes the file"
    );
    let loaded = Config::load(&path).expect("the file loads");
    let (plan, bytes, volume) = no_standby_named();
    assert_ne!(
        loaded.object_bytes,
        configured().object_bytes,
        "premise: the file is another than the running plan's"
    );
    judging(path);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), Cut::Never);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let started = left.first_start_us.expect("the roll started");
    assert!(
        (LEAST_US..LEAST_US + 2_000_000).contains(&started),
        "the roll starts a least period behind the open, and within two seconds of it: {started}"
    );
    let (read_at, reads) = READS.get();
    assert_eq!(
        reads, 1,
        "one read ahead of the roll, whose judgment stands at the withdrawal"
    );
    assert!((LEAST_US..=started).contains(&read_at), "{read_at}");
}

#[test]
fn a_roll_waits_for_the_reader_s_judgment_and_a_reader_that_ended_holds_it() {
    let scratch = Scratch::new("next-start");
    let path = scratch.file("owner.conf", planned_file().as_bytes(), 0o600);
    assert_eq!(
        judged(&path, cpus(), None),
        Ok(()),
        "premise: the plan takes the file"
    );
    judging(path);
    let answers_from = LEAST_US + 3_000_000;
    READS_FROM.set(answers_from);
    let (plan, bytes, volume) = no_standby_named();
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), Cut::Never);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
    let started = left.first_start_us.expect("the roll started");
    assert!(
        (answers_from..answers_from + 500_000).contains(&started),
        "the roll starts behind the reader's first answer and within half a second of it: {started}"
    );
    assert_eq!(READS.get().1, 1);
    assert!(
        left.last_published_version.len() > 900,
        "premise: the tenure took its journal of changes while it waited"
    );

    READS_FROM.set(u64::MAX);
    let (plan, bytes, volume) = no_standby_named();
    let until = Cut::At(LEAST_US + 5_000_000);
    let left = stream(&plan, bytes, (Role::Fresh, &volume), (0, 1), until);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!((left.started.len(), left.first_start_us), (0, None));
    assert_eq!(REFUSED.get(), Some(StartRefusal::File));
    assert_eq!(
        WORDS.take().as_deref(),
        Some("the reader of the configuration ended")
    );
}
#[test]
fn the_plan_s_owner_on_a_disk_of_one_host_rolls_at_its_journals_end_and_takes_changes_behind_it() {
    let config = Config {
        volume_bytes: 1 << 24,
        object_bytes: 253_888,
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let served = |role: Role, paced: (u64, u64), cut: Cut| {
        let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
        let run = |script: &mut dyn for<'r, 'm> FnMut(&mut Round<'r, 'm>)| {
            let held = (role, &volume);
            single_reach_served(device, &plan, config.volume_bytes, held, Some(LAB), script)
        };
        stream_of(config.keys_max, &volume, paced, cut, run)
    };
    let first = served(Role::Fresh, (0, 1), Cut::Never);
    assert_eq!(first.exit, Exit::Rerun(Rerun::Planned));
    let started = first.first_start_us.expect("the roll started");
    assert!(
        (LEAST_US..LEAST_US + 2_000_000).contains(&started),
        "the roll starts a least period behind the open, and within two seconds of it: {started}"
    );
    assert_eq!(volume.shard().standby, None);
    let second = served(Role::Restart, (1_000, 1), Cut::Published(6));
    assert_eq!(second.exit, Exit::Stopped);
    assert_eq!(second.last_published_version.len(), 6);
}

#[test]
fn the_plan_s_next_start_states_the_owner_s_bytes_the_duties_stated_last_and_its_reach_s_reservation()
 {
    use crate::host::duties::Composes;
    use crate::host::plan::Next;
    let config = configured();
    let plan = planned(&config).expect("the lab configuration plans");
    let mut next = Next::of(&plan, super::hosted(&plan, &std::rc::Rc::default()));
    assert_eq!(next.next_start().owner_bytes, usize::MAX);
    next.owner_charged(Some(4_096));
    assert_eq!(next.next_start().owner_bytes, 4_096);
    next.owner_charged(None);
    assert_eq!(next.next_start().owner_bytes, usize::MAX);
    let shared = next.next_start();
    assert_eq!(
        (shared.reservation, shared.limits, shared.bounds),
        (Some(config.limits), config.limits, config.bounds)
    );
    let single = planned_on(&six_keys(), DeviceKind::Nvme).expect("the configuration plans");
    let mut next = Next::of(&single, super::hosted(&single, &std::rc::Rc::default()));
    assert_eq!(next.next_start().reservation, None);
}
