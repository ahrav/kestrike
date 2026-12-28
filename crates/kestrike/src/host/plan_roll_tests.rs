//! These tests exercise roll exits when the plan starts an owner on a shard whose record names a standby.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use super::{Plan, Round, Volume, configured, get, journal_at_rest, planned, put, tenure};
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
    cut: Option<Volume>,
}

fn stream(
    plan: &Plan,
    bytes: u64,
    at: (Role, &Volume),
    (first_version, device_rounds_from_first_exit): (u64, u64),
    cut: Cut,
) -> Left {
    roll_tests::reset();
    let volume = at.1;
    let mut named = volume.shard().checkpoint;
    let (mut upload, mut sent, mut published) = (None, 0_u64, BTreeMap::new());
    let (mut changes, mut started, mut cut_volume) = (0_u32, Vec::new(), None::<Volume>);
    let mut published_behind_resume = 0_u32;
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
        if !matches!(round.storage.with_suffix(|log| log.is_open()), Ok(true)) {
            return;
        }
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
            }
        }
    };
    let (exit, _) = tenure(plan, bytes, at, (1, true), script);
    Left {
        exit,
        last_published_version: published,
        checkpoint_changes: changes,
        started,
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
