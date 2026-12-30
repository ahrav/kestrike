//! The power is cut under a volume's journal whose load stands above its drain: what each cut loses is no older than
//! the journal's claim, the interval and two writes.

use std::sync::atomic::Ordering;

use super::{
    BEGUN, LAB, LIMITS, ROUND_US, Round, SlotRun, Stepping, SuffixBounds, Volume, WHOLE_SLOT,
    configured, holding_mib, opened, planned, tenure_under,
};
use crate::failover::records::{UNIT_ENTRIES, delta_blocks};
use crate::host::config::Config;
use crate::host::duties::capture_tests::project_members;
use crate::host::recover::Role;
use crate::net::owner_tests::OWNER;
use crate::storage::checkpoint::SuffixLimits;
use crate::storage::device::Operation;
use crate::storage::device::sim::Captured;
use crate::storage::test_platform::journal_holes;
use crate::storage::{IO_UNIT, SuffixLog, SuffixRefusal};

/// The interval of the claim on a volume, in microseconds.
const INTERVAL_US: u64 = 2_000;
const STALL_US: u64 = 3_000;
const CUTS: u64 = 40;
/// Each tenure samples `CUTS / TENURES` cuts per arm.
const TENURES: u64 = 8;
const SETTLED_US: u64 = 50_000;
const APPROACH: u64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beside {
    /// The journal alone, in its first region.
    Load,
    /// A pass over the slot of 200,000 keys runs from its first unit to behind the cut.
    Pass,
    /// One journal write takes [`STALL_US`].
    Stall,
    /// The region's last unit lies between the durable end and the head.
    Wrap,
}

#[derive(Debug, Clone, Copy)]
struct Arm {
    write_us: u64,
    beside: Beside,
    /// The blocks a command and the queue, where the arm replaces the volume's.
    row: Option<(usize, usize)>,
    /// Whether the owner's configuration states both rates of its volume.
    stated: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Lost {
    /// The age at the cut of the oldest acknowledged fill the medium does not hold, in microseconds.
    oldest_us: u64,
    fills: u64,
    /// The blocks between the first hole and the head.
    blocks: u64,
    damage: usize,
    tails: usize,
    /// The most blocks one journal command carried, and the journal commands.
    longest: u64,
    commands: u64,
    wrapped: bool,
    passing: bool,
}

struct Projected;

impl Drop for Projected {
    fn drop(&mut self) {
        project_members(None);
        WHOLE_SLOT.set(None);
        BEGUN.take();
        SuffixLog::hold_runs(0);
        LIMITS.set(None);
    }
}

/// Each tenure samples every `TENURES`th cut starting at index `tenure`; its final cut stops the tenure.
fn cuts(arm: Arm, tenure: u64) -> Vec<Lost> {
    let pass = arm.beside == Beside::Pass;
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 30,
        keys_max: if pass { 200_000 } else { 4_096 },
        object_bytes: 1 << 10,
        volume_iops: arm.stated.then_some(64_000),
        volume_bytes_per_sec: arm.stated.then_some(4_000_000_000),
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let layout = plan.layout();
    let region = delta_blocks(&layout);
    assert_eq!(region, 16_387);
    let journal = layout.units - region..layout.units;
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let _projected = Projected;
    // The Report deadline of a stated rate's plan.
    LIMITS.set(Some(config.limits));
    if pass {
        project_members(Some(config.keys_max));
        let each = SlotRun {
            each: true,
            ..SlotRun::default()
        };
        WHOLE_SLOT.set(Some((
            1 + config.keys_max.div_ceil(UNIT_ENTRIES) as u32,
            each,
        )));
    }
    let row = plan.suffix;
    let bounds = arm.row.map(|(run, queue)| {
        SuffixLog::hold_runs(run);
        SuffixBounds {
            limits: SuffixLimits {
                queue_blocks: queue,
                ..row.limits
            },
            ..row
        }
    });
    let (mut longest, mut commands, mut lost) = (0_u64, 0_u64, Vec::new());
    let (mut open, mut rounds, mut began) = (false, 0_u64, None::<u64>);
    let approached = match arm.beside {
        Beside::Load | Beside::Stall => 0,
        Beside::Pass => region / 2,
        Beside::Wrap => region,
    };
    let mut near = false;
    let mut acked = std::collections::VecDeque::<(u64, u64)>::new();
    let (mut from, mut stalled) = (None::<u64>, false);
    let span_us = match arm.beside {
        Beside::Load | Beside::Pass | Beside::Wrap => 2 * arm.write_us,
        Beside::Stall => STALL_US + 3 * arm.write_us,
    };
    let (mut sealed, mut rested) = (None::<u64>, None::<u64>);
    let script = &mut |round: &mut Round<'_, '_>| {
        let at = tenure + TENURES * lost.len() as u64;
        if at >= CUTS {
            return;
        }
        rounds += 1;
        round.control.advance_to(round.now);
        let sent = |event: &Captured| match event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } if journal.contains(&(device.start() / IO_UNIT as u64)) => {
                Some((*token, u64::from(device.byte_len()) / IO_UNIT as u64))
            }
            _ => None,
        };
        let writes: Vec<_> = round
            .control
            .capture()
            .events
            .iter()
            .filter_map(sent)
            .collect();
        round.control.clear_capture();
        for token in round
            .control
            .ready(crate::storage::device::sim::Stage::Post)
        {
            let write = writes.iter().any(|(sent, _)| *sent == token);
            let long = write
                && arm.beside == Beside::Stall
                && !stalled
                && rested.is_some_and(|at| round.now >= at + 100 * tenure);
            let us = match (long, near) {
                (true, _) => STALL_US,
                (false, true) => arm.write_us,
                (false, false) => ROUND_US,
            };
            let _ = round.control.try_delay(token, round.now + us - ROUND_US);
            if long {
                (stalled, from) = (true, Some(round.now - ROUND_US));
            }
        }
        if !open {
            open = rounds.is_multiple_of(50) && opened(&volume);
            assert!(rounds < 200_000, "the suffix never opened");
            return;
        }
        if began.is_some() {
            for (_, blocks) in &writes {
                commands += 1;
                longest = longest.max(*blocks);
            }
        }
        let began = *began.get_or_insert(round.now);
        let (head, durable, capacity) = round
            .storage
            .with_suffix(|log| (log.head(), log.durable(), log.capacity()))
            .expect("the capture mutex is free ahead of the poll");
        while acked.front().is_some_and(|(block, _)| *block < durable) {
            acked.pop_front();
        }
        let wrapped = durable / region != head / region && !head.is_multiple_of(region);
        near |= head + APPROACH >= approached;
        let begun = || BEGUN.with_borrow(|begun| begun.iter().any(|(now, _)| *now >= began));
        let settled = match arm.beside {
            Beside::Load | Beside::Stall => round.now >= began + SETTLED_US,
            Beside::Pass => near && begun(),
            Beside::Wrap => head + 96 >= region,
        };
        let on_volume = sealed.is_some_and(|first| first <= durable);
        rested = rested.or(on_volume.then_some(round.now));
        from = from.or(match arm.beside {
            Beside::Load | Beside::Pass => rested,
            Beside::Stall => None,
            Beside::Wrap => (on_volume && wrapped).then_some(round.now),
        });
        let offset = at * span_us / CUTS / ROUND_US * ROUND_US;
        if from.is_some_and(|from| round.now >= from + offset) {
            let record = volume.shard();
            let first = sealed.expect("a cut behind the seal");
            let (tails, damage) = (round.control).as_cut(at + 1, |medium| {
                journal_holes(medium, &record, &layout, first)
            });
            let hole = tails.iter().chain(&damage).copied().min().unwrap_or(head);
            let gone = || acked.iter().filter(|(block, _)| *block >= hole);
            lost.push(Lost {
                oldest_us: gone()
                    .map(|(_, since)| round.now - since)
                    .max()
                    .unwrap_or(0),
                fills: gone().count() as u64,
                blocks: head.saturating_sub(hole),
                damage: damage.len(),
                tails: tails.len(),
                longest,
                commands,
                wrapped,
                passing: WHOLE_SLOT.get().is_some_and(|(_, run)| run.running),
            });
            if at + TENURES >= CUTS {
                round.control.cut(at + 1);
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
        }
        if settled && sealed.is_none() {
            let first = round.storage.with_suffix(|log| log.seal_cut());
            sealed = Some(first.expect("the capture mutex is free ahead of the poll"));
        }
        // Each tenure shifts command timing relative to the region's end and the cuts.
        let held = if round.now < began + 1_000 {
            2 * tenure + u64::from(arm.write_us == 1_000)
        } else {
            u64::MAX
        };
        // At the turn the load waits for the pass that lets the head go on, so the queue is full across the turn.
        let held = match arm.beside == Beside::Wrap && capacity - head < 1_000 {
            true => 0,
            false => held,
        };
        let mut taken = 0;
        while !near && taken < held {
            match round.storage.probe_widest(round.now * 1_000) {
                Some(Ok(_)) => taken += 1,
                Some(Err(SuffixRefusal::Closed)) | None => panic!("the log closed"),
                Some(Err(_)) => break,
            }
        }
        while near && taken / 23 < held {
            match round.storage.probe_fill(round.now * 1_000) {
                Some(Ok(_)) => {
                    let block = round.storage.with_suffix(|log| log.last_block());
                    acked.push_back((block.expect("the mutex is free"), round.now));
                    taken += 1;
                }
                Some(Err(SuffixRefusal::Closed)) | None => panic!("the log closed"),
                Some(Err(_)) => break,
            }
        }
    };
    let stepping = Stepping {
        view_us: 500_000,
        store_us: 10_000,
        bounds,
        ..LAB
    };
    let fresh = (Role::Fresh, &volume);
    let _ = tenure_under(
        &plan,
        config.volume_bytes,
        fresh,
        (1, Some(stepping)),
        script,
    );
    assert_eq!(lost.len() as u64, CUTS / TENURES, "the tenure met its cuts");
    lost
}

fn arm_of(arm: Arm) -> Vec<Lost> {
    let tenures = crate::failover::sim::on_threads(TENURES as usize, |at| cuts(arm, at as u64));
    tenures.into_iter().flatten().collect()
}

/// The claim of a volume's journal, an acknowledged fill is on the volume within 2 ms and two writes, at 40 cuts an
/// arm. The one long write of [`Beside::Stall`] is one of the two. Under one block a command and a queue of 8 the same
/// judge finds a fill 7.9 ms old at 1.0 ms a write.
#[test]
fn no_cut_loses_a_change_older_than_the_interval_and_two_writes_at_16_blocks() {
    let _memory = holding_mib(980);
    let mut oldest = Vec::new();
    for write_us in [400, 1_000] {
        for beside in [Beside::Load, Beside::Pass, Beside::Stall, Beside::Wrap] {
            let cuts = arm_of(Arm {
                write_us,
                beside,
                row: None,
                stated: true,
            });
            let long_us = if beside == Beside::Stall {
                STALL_US
            } else {
                write_us
            };
            let two_us = long_us + write_us;
            let most = cuts.iter().map(|cut| cut.oldest_us).max().unwrap_or(0);
            let row = format!(
                "{beside:?} at {write_us} us a write: the oldest change lost is {most} us old, where the interval and \
                 two writes allow {} and two writes and a poll {}: {cuts:?}",
                INTERVAL_US + two_us,
                two_us + ROUND_US
            );
            assert!(most <= INTERVAL_US + two_us, "{row}");
            assert!(
                cuts.iter().all(|cut| (cut.tails, cut.damage) == (1, 0)),
                "{row}"
            );
            assert!(
                cuts.iter().all(|cut| cut.longest == 16)
                    && cuts.iter().filter(|cut| cut.fills > 0).count() >= 36,
                "premise, commands of 16 blocks and cuts that take fills, {row}"
            );
            let met = cuts.iter().filter(|cut| match beside {
                Beside::Load | Beside::Stall => true,
                Beside::Pass => cut.passing,
                Beside::Wrap => cut.wrapped,
            });
            assert!(met.count() >= 30, "premise, {row}");
            oldest.push(most);
        }
    }
    let single = arm_of(Arm {
        write_us: 1_000,
        beside: Beside::Load,
        row: Some((1, 8)),
        stated: true,
    });
    let most = single.iter().map(|cut| cut.oldest_us).max().unwrap_or(0);
    assert!(
        most > INTERVAL_US + 2_000,
        "control: {most} us, beside {oldest:?}: {single:?}"
    );
}

#[test]
fn an_owner_sends_16_blocks_a_command_where_its_volume_states_both_rates_and_one_where_it_states_none()
 {
    let longest = [true, false].map(|stated| {
        let arm = Arm {
            write_us: 1_000,
            beside: Beside::Load,
            row: None,
            stated,
        };
        let lost = cuts(arm, 0)[0];
        (lost.longest, lost.commands > 10)
    });
    assert_eq!(longest, [(16, true), (1, true)]);
}

const SMALL_KEYS: u64 = 6;

fn object_key(n: u64) -> [u8; 32] {
    let mut key = [0x4B_u8; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

fn object_of(n: u64, version: u64) -> Vec<u8> {
    let mut bytes = vec![0x5A_u8; 1024];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8..16].copy_from_slice(&version.to_le_bytes());
    bytes
}

/// A client's PUT of key 0 is published into the open block behind 18 sealed blocks, so the second command behind it
/// takes the block along, and the client's INVALIDATE of that version is acknowledged. The power is cut `after_us`
/// behind the acknowledgment, and the owner restarts. Returns whether a command carried the open block ahead of the cut,
/// the records of the tail, and what each key answers.
fn invalidated_in_an_open_block(after_us: u64) -> (bool, u64, Vec<Option<u64>>) {
    use super::{get, put};
    use crate::net::{Outcome as Fetched, UploadOutcome};
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4_096,
        volume_iops: Some(64_000),
        volume_bytes_per_sec: Some(4_000_000_000),
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let _projected = Projected;
    LIMITS.set(Some(config.limits));
    let (mut upload, mut sent, mut open) = (None, 1_u64, false);
    let (mut asked, mut acked, mut cut) = (false, None::<u64>, None::<Volume>);
    let (mut block, mut carried, mut tail) = (None::<u64>, false, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        round.control.advance_to(round.now);
        for token in round
            .control
            .ready(crate::storage::device::sim::Stage::Post)
        {
            let _ = round.control.try_delay(token, round.now + 1_000 - ROUND_US);
        }
        open = open || opened(&volume);
        if !open {
            return;
        }
        let read = round
            .storage
            .with_suffix(|log| (log.head(), log.durable(), log.last_block()));
        let (head, durable, last) = read.expect("the capture mutex is free ahead of the poll");
        carried |= block.is_some_and(|block| head > block && durable <= block);
        let client = &mut round.clients[0];
        while let Some(done) = client.take_invalidated() {
            assert_eq!((done.key, done.high), (object_key(0), 1));
            acked = Some(round.now);
        }
        if acked.is_some_and(|acked| round.now >= acked + after_us) {
            tail = head - durable;
            round.control.cut(after_us + 1);
            cut = Some(volume.copied());
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        // Keys 1 to 5 go first and rest on the volume, and key 0 last.
        let n = sent % SMALL_KEYS;
        if sent <= SMALL_KEYS {
            if sent == SMALL_KEYS && upload.is_some() && block.is_none() {
                while round
                    .storage
                    .with_suffix(|log| log.head() < log.durable() + 18)
                    == Ok(true)
                {
                    let taken = round.storage.probe_append(round.now * 1_000);
                    assert!(matches!(taken, Some(Ok(_))), "{taken:?}");
                }
            }
            let named = (object_key(n), 1);
            if let Some(outcome) = put(client, &mut upload, named, &object_of(n, 1), round.now).0 {
                assert_eq!(outcome, UploadOutcome::Published);
                sent += 1;
                block = (n == 0).then_some(last);
            }
            return;
        }
        asked = asked || client.invalidate(object_key(0), 0, 1).is_ok();
    };
    let fresh = (Role::Fresh, &volume);
    let _ = tenure_under(&plan, config.volume_bytes, fresh, (1, Some(LAB)), script);
    let cut = cut.expect("the power was cut");
    let (mut fetch, mut answers) = (None, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let n = answers.len() as u64;
        if n == SMALL_KEYS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        if let Some((outcome, bytes)) =
            get(&mut round.clients[0], &mut fetch, object_key(n), round.now)
        {
            answers.push(match outcome {
                Fetched::Complete if bytes == object_of(n, 1) => Some(1),
                Fetched::Missing => None,
                other => panic!("key {n} answers {other:?} with {} bytes", bytes.len()),
            });
        }
    };
    let restart = (Role::Restart, &cut);
    let ended = tenure_under(&plan, config.volume_bytes, restart, (1, Some(LAB)), script);
    assert_eq!(
        ended,
        (crate::host::Exit::Stopped, true),
        "the restart loads warm"
    );
    (carried, tail, answers)
}

#[test]
fn no_cut_brings_back_a_version_whose_invalidate_was_acknowledged_behind_an_open_block_that_a_command_took_along()
 {
    let _memory = holding_mib(630);
    let cuts: Vec<_> = std::thread::scope(|scope| {
        let cuts: Vec<_> = (0..CUTS)
            .map(|at| scope.spawn(move || invalidated_in_an_open_block(at * ROUND_US)))
            .collect();
        cuts.into_iter()
            .map(|cut| cut.join().expect("the cut"))
            .collect()
    });
    let served = [None, Some(1), Some(1), Some(1), Some(1), Some(1)];
    assert!(
        cuts.iter().all(|(_, _, answers)| answers[..] == served),
        "{cuts:?}"
    );
    let taken = cuts
        .iter()
        .filter(|(carried, tail, _)| *carried && *tail > 0)
        .count();
    assert!(
        taken >= 4,
        "premise: cuts with the command out that took the open block along: {cuts:?}"
    );
}

const MEMBERS: u64 = 256;

/// What two clients know of one key: each version whose PUT ended published with its time, each acknowledged INVALIDATE
/// with its highest version, and the highest version whose INVALIDATE was sent.
#[derive(Debug, Clone, Default)]
struct Story {
    published: Vec<(u64, u64)>,
    removed: u64,
    leaving: u64,
}

#[derive(Debug, Default)]
struct Behind {
    /// The keys served older than the claim allows, those served behind an acknowledged INVALIDATE, and those missed
    /// though a version older than the claim stands.
    older: Vec<(u64, u64)>,
    revived: Vec<(u64, u64)>,
    missed: Vec<u64>,
    /// The PUTs and INVALIDATEs acknowledged ahead of the cut, those acknowledged inside the pass, the newest versions the
    /// cut took, the longest journal command, and the time of the cut behind the pass's first command.
    acknowledged: u64,
    inside: u64,
    taken: u64,
    longest: u64,
    into_us: u64,
}

/// Two clients put and invalidate [`MEMBERS`] keys while a capture pass over the members takes `pass_us`, half of it for the
/// write of its units and half for their read-back. The power is cut at the fraction `at` of [`CUTS`] of the pass, and the
/// owner restarts and reads each key.
fn cut_beside_a_pass(write_us: u64, pass_us: u64, at: u64) -> Behind {
    let _memory = holding_mib(80);
    use super::{get, put};
    use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: 4_096,
        volume_iops: Some(64_000),
        volume_bytes_per_sec: Some(4_000_000_000),
        ..configured()
    };
    let plan = planned(&config).expect("the sizing plans");
    let layout = plan.layout();
    let region = delta_blocks(&layout);
    let volume = Volume::fresh(&plan, config.volume_bytes);
    let _projected = Projected;
    LIMITS.set(Some(config.limits));
    let mut stories = vec![Story::default(); MEMBERS as usize];
    let (mut uploads, mut sent) = ([None, None], [0_u64, 1]);
    let mut leaving = [None::<(u64, u64, u64)>; 2];
    let (mut open, mut from, mut cut) = (false, None::<u64>, None::<(Volume, u64)>);
    let mut behind = Behind::default();
    let script = &mut |round: &mut Round<'_, '_>| {
        if cut.is_some() {
            return;
        }
        let now = round.now;
        round.control.advance_to(now);
        let sent_writes: Vec<_> = (round.control.capture().events.iter())
            .filter_map(|event| match event {
                Captured::Submitted {
                    token,
                    operation,
                    device,
                    ..
                } => Some((
                    *token,
                    *operation == Operation::Write,
                    device.start() / IO_UNIT as u64,
                    device.byte_len() as u64 / IO_UNIT as u64,
                )),
                _ => None,
            })
            .collect();
        round.control.clear_capture();
        let full = stories
            .iter()
            .filter(|story| !story.published.is_empty())
            .count() as u64
            == MEMBERS;
        for (token, write, unit, blocks) in sent_writes {
            let slot =
                (crate::failover::records::FIRST_SLOT_UNIT..layout.units - region).contains(&unit);
            let us = if slot && open && full {
                pass_us / 2
            } else {
                write_us
            };
            if slot && open && full {
                from.get_or_insert(now);
            }
            if write && (layout.units - region..layout.units).contains(&unit) {
                behind.longest = behind.longest.max(blocks);
            }
            let _ = round.control.try_delay(token, now + us - ROUND_US);
        }
        open = open || opened(&volume);
        if !open {
            return;
        }
        if let Some(from) = from
            && now >= from + at * pass_us / CUTS + 100 * (at % 9)
        {
            behind.into_us = now - from;
            round.control.cut(at + 1);
            cut = Some((volume.copied(), now));
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        // REMOVEs of no member stand for other changes. They bring the head to half its region, where a pass begins, and
        // then come as a burst of ten blocks each 16 ms.
        let head = round.storage.with_suffix(|log| log.head()).unwrap_or(0);
        let burst = match (full, from) {
            (true, None) => 450 * u64::from(head < region / 2 + 64),
            (true, Some(from)) if (now - from).is_multiple_of(16_000) => 1_200,
            _ => 0,
        };
        for _ in 0..burst {
            if !matches!(round.storage.probe_append(now * 1_000), Some(Ok(_))) {
                break;
            }
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            if client.state() != SessionState::Active {
                continue;
            }
            while let Some(done) = client.take_invalidated() {
                if let Some((n, version, _)) = leaving[peer]
                    && (done.key, done.high) == (object_key(n), version)
                {
                    stories[n as usize].removed = version;
                    behind.acknowledged += 1;
                    behind.inside += u64::from(from.is_some());
                    leaving[peer] = None;
                    sent[peer] += 2;
                }
            }
            if let Some((n, version, asked)) = &mut leaving[peer] {
                if now >= *asked + 20_000 && client.invalidate(object_key(*n), 0, *version).is_ok()
                {
                    *asked = now;
                }
                continue;
            }
            let turn = sent[peer] / MEMBERS;
            let n = sent[peer] % MEMBERS;
            let version = 1 + turn;
            if uploads[peer].is_none() && n < 16 && !turn.is_multiple_of(2) {
                if client.invalidate(object_key(n), 0, version).is_ok() {
                    stories[n as usize].leaving = version;
                    leaving[peer] = Some((n, version, now));
                }
                continue;
            }
            match put(
                client,
                &mut uploads[peer],
                (object_key(n), version),
                &object_of(n, version),
                now,
            )
            .0
            {
                None => {}
                Some(UploadOutcome::Published) => {
                    stories[n as usize].published.push((version, now));
                    behind.acknowledged += 1;
                    behind.inside += u64::from(from.is_some());
                    sent[peer] += 2;
                }
                Some(UploadOutcome::Failed(_)) => {}
                Some(other) => panic!("a PUT ended {other:?}"),
            }
        }
    };
    let fresh = (Role::Fresh, &volume);
    let _ = tenure_under(&plan, config.volume_bytes, fresh, (2, Some(LAB)), script);
    let (cut, at_us) = cut.expect("the power was cut");
    let settled_us = at_us - (INTERVAL_US + 2 * write_us + ROUND_US);
    let before = cut.shard();
    let page = crate::storage::store::Key::Page(before.shard, 0);
    let page = crate::storage::store_tests::client(&cut.store)
        .read::<crate::failover::records::CoveragePage>(page);
    let page = page.expect("the coverage page");
    assert!(
        !page.value().saturated,
        "premise: the INVALIDATEs shut out their own keys alone"
    );
    let (mut fetch, mut n) = (None, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        if n == MEMBERS {
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        let Some((outcome, bytes)) =
            get(&mut round.clients[0], &mut fetch, object_key(n), round.now)
        else {
            return;
        };
        let story = &stories[n as usize];
        let served = match outcome {
            Fetched::Complete => {
                let version = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
                assert!(bytes == object_of(n, version), "key {n}: a wrong byte");
                version
            }
            Fetched::Missing => 0,
            other => panic!("key {n} answers {other:?}"),
        };
        let settled = (story.published.iter()).filter(|(_, since)| *since <= settled_us);
        let settled = settled.map(|(version, _)| *version).max().unwrap_or(0);
        let newest = story.published.last().map_or(0, |(version, _)| *version);
        behind.taken += u64::from(served < newest && newest > story.leaving);
        if served != 0 && served <= story.removed {
            behind.revived.push((n, served));
        } else if served == 0 && settled > story.leaving {
            behind.missed.push(n);
        } else if served != 0 && served < settled {
            behind.older.push((n, served));
        }
        n += 1;
    };
    let restart = (Role::Restart, &cut);
    let ended = tenure_under(&plan, config.volume_bytes, restart, (1, Some(LAB)), script);
    assert_eq!(
        ended,
        (crate::host::Exit::Stopped, true),
        "the restart loads warm"
    );
    behind
}

/// Two shapes of the four that a pass of 1 s and of 9 s give at writes of 0.4 and 1.0 ms.
#[test]
fn no_cut_beside_a_pass_of_1_s_or_of_9_s_takes_a_put_older_than_the_claim_or_brings_back_an_invalidated_version()
 {
    let ats: Vec<_> = (0..CUTS).collect();
    for (write_us, pass_us) in [(400, 1_000_000), (1_000, 9_000_000)] {
        let cuts = ats.chunks(16).flat_map(|ats| {
            std::thread::scope(|scope| {
                let cuts: Vec<_> = (ats.iter())
                    .map(|&at| scope.spawn(move || cut_beside_a_pass(write_us, pass_us, at)))
                    .collect();
                let ended = cuts.into_iter().map(|cut| cut.join().expect("the cut"));
                ended.collect::<Vec<_>>()
            })
        });
        let cuts: Vec<_> = cuts.collect();
        let bad = cuts.iter().filter(|cut| {
            !cut.older.is_empty() || !cut.revived.is_empty() || !cut.missed.is_empty()
        });
        let bad: Vec<_> = bad.collect();
        assert!(bad.is_empty(), "{bad:?}");
        let met = |of: fn(&Behind) -> bool| cuts.iter().filter(|cut| of(cut)).count();
        assert!(
            met(|cut| cut.inside > 0) >= 36
                && met(|cut| cut.taken > 0) >= 4
                && met(|cut| cut.longest >= 15) == 40,
            "premise, {write_us} us and a pass of {pass_us} us: changes acknowledged inside the pass, cuts that take one, and \
             commands of 15 blocks or more: {cuts:?}"
        );
    }
}
