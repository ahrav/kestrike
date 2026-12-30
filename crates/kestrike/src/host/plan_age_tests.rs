//! The power is cut under a volume's journal whose load stands above its drain: what each cut loses is no older than
//! the journal's claim, the interval and two writes.

use std::sync::atomic::Ordering;

use super::{
    BEGUN, LAB, LIMITS, ROUND_US, Round, SlotRun, Stepping, SuffixBounds, Volume, WHOLE_SLOT,
    configured, one_of_two_at_400_mib, opened, planned, tenure_under,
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
/// One cut holds 102 MiB.
const AT_ONCE: usize = 5;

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

/// One tenure under `arm` whose journal takes each evicting fill it admits, until cut `at` of the arm.
fn cut(arm: Arm, at: u64) -> Lost {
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
    let mut lost = Lost::default();
    let (mut open, mut rounds, mut began) = (false, 0_u64, None::<u64>);
    let mut acked = std::collections::VecDeque::<(u64, u64)>::new();
    let (mut from, mut stalled, mut done) = (None::<u64>, false, false);
    // Each LSN here starts with a whole record, so a replay can start at it.
    let mut starts = vec![0_u64];
    let script = &mut |round: &mut Round<'_, '_>| {
        if done {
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
                && began.is_some_and(|began| round.now >= began + 50_000 + 100 * (at % 7));
            let us = if long { STALL_US } else { arm.write_us };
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
                lost.commands += 1;
                lost.longest = lost.longest.max(*blocks);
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
        match arm.beside {
            Beside::Load => _ = from.get_or_insert(began + 50_000),
            Beside::Pass => {
                let begun =
                    BEGUN.with_borrow(|begun| begun.iter().find(|(now, _)| *now >= began).copied());
                from = from.or(begun.map(|(now, _)| now + 5_000));
            }
            Beside::Stall => {}
            Beside::Wrap => from = from.or(wrapped.then_some(round.now)),
        }
        let offset = match arm.beside {
            Beside::Load | Beside::Pass => at * 2_300,
            Beside::Stall => at * (STALL_US + 3 * arm.write_us) / CUTS / ROUND_US * ROUND_US,
            Beside::Wrap => at % (2 * arm.write_us / ROUND_US) * ROUND_US,
        };
        if from.is_some_and(|from| round.now >= from + offset) {
            round.control.cut(at + 1);
            let medium = round.control.shared_media();
            let record = volume.shard();
            let first = starts.iter().rev().find(|start| **start <= durable);
            let first = *first.expect("the log's first block");
            let (tails, damage) = journal_holes(&medium.borrow()[..], &record, &layout, first);
            (lost.tails, lost.damage) = (tails.len(), damage.len());
            let hole = tails.iter().chain(&damage).copied().min().unwrap_or(head);
            let gone = || acked.iter().filter(|(block, _)| *block >= hole);
            lost.oldest_us = gone()
                .map(|(_, since)| round.now - since)
                .max()
                .unwrap_or(0);
            lost.fills = gone().count() as u64;
            lost.blocks = head.saturating_sub(hole);
            (lost.wrapped, done) = (wrapped, true);
            lost.passing = WHOLE_SLOT.get().is_some_and(|(_, run)| run.running);
            round.stop.store(true, Ordering::Relaxed);
            return;
        }
        if (round.now - began).is_multiple_of(10_000) {
            let start = round.storage.with_suffix(|log| log.seal_cut());
            starts.push(start.expect("the capture mutex is free ahead of the poll"));
        }
        // The phase of the commands against the region's end and against the cuts turns with the cut.
        let held = if round.now < began + 1_000 {
            at % 16
        } else {
            u64::MAX
        };
        // At the turn the load waits for the pass that lets the head go on, so the queue is full across the turn.
        let held = match arm.beside == Beside::Wrap && capacity - head < 1_000 {
            true => 0,
            false => held,
        };
        let mut taken = 0;
        while taken / 23 < held {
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
    assert!(done, "the power was cut");
    lost
}

/// The cuts of `arm`, [`AT_ONCE`] at a time.
fn arm_of(arm: Arm) -> Vec<Lost> {
    let ats: Vec<_> = (0..CUTS).collect();
    let mut lost = Vec::new();
    for ats in ats.chunks(AT_ONCE) {
        std::thread::scope(|scope| {
            let cuts: Vec<_> = (ats.iter())
                .map(|&at| scope.spawn(move || cut(arm, at)))
                .collect();
            lost.extend(cuts.into_iter().map(|cut| cut.join().expect("the cut")));
        });
    }
    lost
}

/// The claim of a volume's journal, an acknowledged fill is on the volume within 2 ms and two writes, at 40 cuts an
/// arm. The one long write of [`Beside::Stall`] is one of the two. Under one block a command and a queue of 8 the same
/// judge finds a fill 7.9 ms old at 1.0 ms a write.
#[test]
fn no_cut_loses_a_change_older_than_the_interval_and_two_writes_at_16_blocks() {
    let _turn = one_of_two_at_400_mib();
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
        let lost = cut(arm, 0);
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
