//! A reservation Report behind a table that reads and writes fill together.

use std::sync::atomic::Ordering;

use super::{
    Config, Fetched, LIMITS, Role, Round, SLOTS, Upload, UploadOutcome, Volume, configured, get,
    object_key, planned, put, tenure, turning_key,
};
use crate::host::Exit;
use crate::host::config::RESERVATION_COMMANDS;
use crate::host::serve::loop_tests::ROUND_US;
use crate::net::owner_tests::OWNER;
use crate::net::{RequestId, Status};
use crate::storage::{Operation, REPORT_SERVICE_US, ReservationLimits};

const KEYS: u64 = 98_240;
const LARGE: usize = 253_888;
const SMALL: usize = 1_000;
const TIMED: usize = 12;

#[derive(Debug, Clone, Copy)]
struct Load {
    clients: usize,
    /// GETs in flight of the object of `LARGE` bytes and of the one of `SMALL` bytes.
    gets: (usize, usize),
    /// PUTs in flight of `LARGE` bytes and of `SMALL` bytes.
    puts: (usize, usize),
    full: (usize, usize),
    short: (usize, usize),
}

#[derive(Debug, Default)]
struct Seen {
    /// The longest timed Report in rounds, from the poll that submits it to the poll that applies it.
    longest: u64,
    /// Commands at the device as each timed Report was taken.
    ahead: Vec<usize>,
    /// GETs that ended, and those that read the object whole.
    read: (usize, usize),
    refused: usize,
    /// PUTs that ended, and those that were published.
    written: (usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Filling { owed: Option<usize> },
    Full,
    Timing { taken: u64, answered: usize },
}

fn reports_behind_a_full_table(
    config: &Config,
    load: Load,
    (operations, bytes): (u64, u64),
) -> Seen {
    const PICOSECONDS: u128 = 1_000_000_000_000;
    let Load {
        clients,
        gets,
        puts,
        full,
        short,
    } = load;
    let asked = gets.0 + gets.1 + puts.0 + puts.1;
    SLOTS.set(Some(asked.div_ceil(clients) as u32 + 1));
    LIMITS.set(Some(config.limits));
    let plan = planned(config).expect("the configuration plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let bodies = [vec![0xC3_u8; LARGE], vec![0x5A_u8; SMALL]];
    let mut seeds: [(Upload, Option<UploadOutcome>); 2] = [(None, None), (None, None)];
    let mut fetches: Vec<Option<(RequestId, Vec<u8>)>> = vec![None; gets.0 + gets.1];
    let mut uploads: Vec<(Upload, u32)> = vec![(None, 0); puts.0 + puts.1];
    let (mut seen, mut phase) = (Seen::default(), Phase::Filling { owed: None });
    let (mut rounds, mut names, mut small_at, mut free_at) = (0_u64, 1_u32, 0_u64, 0_u128);
    let mut stopped = false;
    let script = &mut |round: &mut Round<'_, '_>| {
        let control = round.control;
        if stopped {
            return;
        }
        if seeds.iter().any(|(_, end)| end.is_none()) {
            let client = &mut round.clients[0];
            for ((key, body), (upload, end)) in (1..).zip(&bodies).zip(&mut seeds) {
                if end.is_none() {
                    *end = put(client, upload, (object_key(key), 0), body, round.now).0;
                }
            }
            if seeds.iter().all(|(_, end)| end.is_some()) {
                let mut registry = volume.registry.borrow_mut();
                (registry.behind, registry.budget) = (Some(control.clone()), Some(0));
                round.pace.set(u64::MAX);
            }
            return;
        }
        rounds += 1;
        let ended = control.delivered(Operation::Read) + control.delivered(Operation::Write);
        let accepted = control.accepted(Operation::Read) + control.accepted(Operation::Write);
        let held = [Operation::Read, Operation::Write]
            .map(|op| control.accepted(op) - control.delivered(op));
        let within = |full: usize, short: usize, held: usize| (full - short..=full).contains(&held);
        let filled = within(full.0, short.0, held[0]) && within(full.1, short.1, held[1]);
        let mut registry = volume.registry.borrow_mut();
        let stands = registry.reports() > registry.answered;
        assert!(
            rounds < 40_000,
            "{held:?} at the device of {full:?}, {} Reports timed",
            seen.ahead.len()
        );
        phase = match phase {
            Phase::Filling { owed: None } => Phase::Filling {
                owed: stands.then_some(accepted),
            },
            Phase::Filling { owed: Some(owed) } if ended >= owed && filled => {
                registry.budget = Some(1);
                Phase::Full
            }
            Phase::Full if registry.budget == Some(0) && stands => {
                registry.budget = None;
                seen.ahead.push(accepted - ended);
                free_at = u128::from(round.now - ROUND_US) * 1_000_000;
                Phase::Timing {
                    taken: rounds,
                    answered: registry.answered,
                }
            }
            Phase::Timing { taken, answered } if registry.answered > answered => {
                registry.budget = Some(0);
                seen.longest = seen.longest.max(rounds - taken);
                if seen.ahead.len() == TIMED {
                    (registry.budget, registry.behind) = (None, None);
                    round.pace.set(1);
                    stopped = true;
                    round.stop.store(true, Ordering::Relaxed);
                }
                Phase::Filling { owed: None }
            }
            same => same,
        };
        drop(registry);
        for (lane, fetch) in fetches.iter_mut().enumerate() {
            let client = &mut round.clients[lane % clients];
            let (key, body) = match lane < gets.1 {
                true => (object_key(2), &bodies[1]),
                false => (object_key(1), &bodies[0]),
            };
            if let Some((end, bytes)) = get(client, fetch, key, round.now) {
                let whole = end == Fetched::Complete;
                seen.refused += usize::from(end == Fetched::Pressure(Status::RequestPressure));
                seen.read.0 += 1;
                seen.read.1 += usize::from(whole && bytes == *body);
            }
        }
        for (lane, (upload, name)) in uploads.iter_mut().enumerate() {
            let small = lane >= puts.0;
            if upload.is_none() {
                if small && rounds < small_at + 2 {
                    continue;
                }
                small_at = if small { rounds } else { small_at };
                names += 1;
                *name = names;
            }
            let client = &mut round.clients[lane % clients];
            let (key, body) = ((turning_key(*name), 0), &bodies[usize::from(small)]);
            if let Some(end) = put(client, upload, key, body, round.now).0 {
                seen.written.0 += 1;
                seen.written.1 += usize::from(end == UploadOutcome::Published);
            }
        }
        match phase {
            Phase::Filling { owed: Some(owed) } if ended < owed => control.tick(64),
            Phase::Timing { .. } => {
                let now = u128::from(round.now) * 1_000_000;
                for command in control.held().iter().filter(|command| !command.posted) {
                    let by_bytes = u128::from(command.len) * PICOSECONDS / u128::from(bytes);
                    let end = free_at + by_bytes.max(PICOSECONDS / u128::from(operations));
                    if end > now {
                        break;
                    }
                    control.post(command.token);
                    free_at = end;
                }
            }
            Phase::Filling { .. } | Phase::Full => {}
        }
    };
    let fresh = (Role::Fresh, &volume);
    let (exit, _) = tenure(&plan, config.volume_bytes, fresh, (clients, false), script);
    SLOTS.set(None);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    seen
}

#[test]
fn each_report_behind_a_table_full_of_reads_and_writes_returns_inside_half_its_deadline_at_four_rates()
 {
    let _memory = super::holding_mib(550);
    const IO2: u64 = 4_194_304_000;
    const ANY: u64 = u64::MAX;
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 100).unwrap();
    let half = (limits.report_timeout() / 2 - REPORT_SERVICE_US) / ROUND_US;
    assert_eq!(half, 450);
    let load = |clients, gets, puts, full, short| Load {
        clients,
        gets,
        puts,
        full,
        short,
    };
    let rows = [
        (
            3_000,
            131_072_000,
            131_072_000,
            18,
            load(5, (10, 0), (5, 1), (10, 6), (3, 1)),
            80,
        ),
        (
            3_000,
            786_432_000,
            ANY,
            18,
            load(5, (0, 10), (0, 12), (10, 5), (0, 1)),
            50,
        ),
        (
            16_000,
            IO2,
            IO2,
            96,
            load(2, (70, 0), (22, 4), (70, 23), (0, 1)),
            59,
        ),
        (
            16_000,
            IO2,
            ANY,
            96,
            load(2, (0, 70), (22, 4), (70, 23), (0, 1)),
            59,
        ),
        (
            64_000,
            IO2,
            IO2,
            179,
            load(2, (128, 0), (48, 0), (128, 49), (3, 1)),
            28,
        ),
        (
            64_000,
            IO2,
            ANY,
            179,
            load(2, (0, 128), (48, 0), (128, 49), (0, 1)),
            28,
        ),
        (
            256_000,
            IO2,
            IO2,
            192,
            load(2, (128, 0), (48, 0), (128, 62), (7, 1)),
            30,
        ),
        (
            256_000,
            IO2,
            ANY,
            192,
            load(2, (0, 128), (48, 0), (128, 62), (0, 1)),
            8,
        ),
    ];
    crate::failover::sim::on_threads(rows.len(), |row| {
        let (operations, stated, bytes, depth, load, most) = rows[row];
        let config = super::clients::crowded(
            Config {
                limits,
                keys_max: KEYS,
                volume_bytes: 1 << 28,
                volume_iops: Some(operations),
                volume_bytes_per_sec: Some(stated),
                endpoint: OWNER.endpoint,
                ..configured()
            },
            load.clients as u8,
        );
        let by = match bytes {
            ANY => "its operations",
            _ => "its bytes",
        };
        let named = format!("{operations} operations a second and {stated} bytes, bound by {by}");
        let plan = planned(&config).expect("the configuration plans");
        assert_eq!(plan.depth(), depth, "{named}");
        let seen = reports_behind_a_full_table(&config, load, (operations, bytes));
        println!(
            "{named}: a table of {depth}, {:?} reads and writes, the longest of {TIMED} Reports {} us",
            load.full,
            seen.longest * ROUND_US
        );
        let full = load.full.0 + load.full.1;
        let least = full - load.short.0 - load.short.1;
        let behind = |ahead: &usize| (least..=full).contains(ahead);
        assert!(
            seen.ahead.len() == TIMED && seen.ahead.iter().all(behind),
            "{named}: {seen:?}"
        );
        assert!(seen.longest <= most && most <= half, "{named}: {seen:?}");
        assert!(
            seen.read.1 > 0 && seen.read.0 == seen.read.1 + seen.refused,
            "{named}: {seen:?}"
        );
        assert!(
            seen.written.0 > 0 && seen.written.0 == seen.written.1,
            "{named}: {seen:?}"
        );
    });
}
