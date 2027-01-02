use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use super::ring::filled_fresh;
use super::{LAB, LIMITS, ROUND_US, Round, Stage, Stepping, opened, planned, tenure_under};
use crate::failover::records::delta_blocks;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::storage::IO_UNIT;
use crate::storage::seeded::SplitMix64;

const MEMBERS: u64 = 67_527;
const LAST_RUN: u16 = 48;
const WRITE_US: u64 = 1_000;
const CLAIM_US: u64 = 2_000 + 2 * WRITE_US;
const FILLS_A_SECOND: u64 = 24_000;
const BURST: u64 = 650;
const BURST_US: u64 = 3_900;
const SPAN_US: u64 = 1_500_000;
const CUT_US: u64 = 40_000;

#[derive(Debug, Default)]
struct Waited {
    oldest_us: (u64, u64),
    cuts: u64,
    most_lost: u64,
    passes: u64,
    last_runs: u64,
    whole_commands: u64,
    refused: u64,
}

fn beside_a_pass() -> Waited {
    let filled = filled_fresh(MEMBERS, 8, None);
    let config = Config {
        volume_iops: Some(256_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..filled.config
    };
    let plan = &planned(&config).expect("a volume that states both rates plans");
    let volume = &filled.volume;
    let layout = plan.layout();
    assert_eq!(layout, filled.plan.layout());
    let region = delta_blocks(&layout);
    let journal = layout.units - region;
    let before = volume.shard().checkpoint.map(|named| named.session);
    let mut drawn = SplitMix64::new(MEMBERS);
    let (mut rounds, mut began, mut offered) = (0_u64, None::<u64>, 0_u64);
    let (mut cut, mut waited) = (0, Waited::default());
    let mut acknowledged = VecDeque::<(u64, u64)>::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        rounds += 1;
        if began.is_none() {
            let named = volume.shard().checkpoint.map(|named| named.session);
            assert!(rounds < 400_000, "the tenure's journal opens");
            if !rounds.is_multiple_of(50) || named == before || !opened(volume) {
                return;
            }
            (began, cut) = (Some(now), volume.shard().cut);
        }
        let at = now - began.expect("the fills began");
        if volume.shard().cut != cut {
            (cut, waited.passes) = (volume.shard().cut, waited.passes + 1);
        }
        round.control.advance_to(now);
        let sized = round.control.candidates(Stage::Post);
        for (token, sized) in round.control.ready(Stage::Post).into_iter().zip(sized) {
            let blocks = u16::from_be_bytes([sized.0[11], sized.0[12]]) / 8;
            if (round.control)
                .try_delay(token, now - ROUND_US + WRITE_US)
                .is_ok()
            {
                waited.last_runs += u64::from(blocks == LAST_RUN);
                waited.whole_commands += u64::from(blocks == 16);
            }
        }
        let read = round.storage.with_suffix(|log| {
            let backlog = log.backlog(|| Some(now * 1_000)).expect("an open log");
            let age_ns = backlog.age_ns.expect("a clock that runs");
            (log.durable(), age_ns / 1_000)
        });
        let (durable, age_us) = read.expect("the capture mutex");
        waited.oldest_us = waited.oldest_us.max((age_us, at));
        while acknowledged.front().is_some_and(|(lsn, _)| *lsn < durable) {
            acknowledged.pop_front();
        }
        if at.is_multiple_of(CUT_US) && at > 0 {
            let landed = drawn.below(1 << 16) & drawn.below(1 << 16);
            let read = |lsn: u64, unit: &mut [u8; IO_UNIT]| {
                let start = (journal + lsn % region) as usize * IO_UNIT;
                match lsn.checked_sub(durable) {
                    Some(n) if n >= 16 || landed >> n & 1 == 0 => *unit = [0; IO_UNIT],
                    _ => unit.copy_from_slice(&round.control.device(start, IO_UNIT)),
                }
                true
            };
            let (damage, tails) = round.storage.probe_tails(&volume.shard(), &layout, read);
            assert!(
                damage.is_empty(),
                "a cut at {at} us reads as damage: {damage:?}"
            );
            let tail = *tails.last().expect("the recorded end lies past the head");
            // The fills below the log's word are left out of what the cut takes, so the medium holds that word to
            // account: a word that runs ahead of a write leaves a hole below it.
            assert!(
                tail >= durable,
                "a cut at {at} us: the log names every block below {durable} durable, and the medium ends at {tail}"
            );
            let lost: Vec<u64> = (acknowledged.iter())
                .filter(|(lsn, _)| *lsn >= tail)
                .map(|(_, taken)| now - taken)
                .collect();
            let oldest = lost.iter().copied().max().unwrap_or(0);
            assert!(oldest <= age_us, "a cut at {at} us loses a durable record");
            (waited.cuts, waited.most_lost) =
                (waited.cuts + 1, waited.most_lost.max(lost.len() as u64));
        }
        let offering = at.min(SPAN_US);
        let due = offering * FILLS_A_SECOND / 1_000_000 + offering / BURST_US * BURST;
        for n in offered..due {
            match round.storage.probe_fill_of(now * 1_000, n) {
                Some(Ok(lsn)) => acknowledged.push_back((lsn, now)),
                _ => waited.refused += 1,
            }
        }
        offered = due;
        if at >= SPAN_US {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 5_000,
        ..LAB
    };
    let bytes = config.volume_bytes;
    let restart = (Role::Restart, volume);
    LIMITS.set(Some(config.limits));
    let (exit, _) = tenure_under(plan, bytes, restart, (2, Some(stepping)), script);
    LIMITS.set(None);
    assert_eq!(exit, Exit::Stopped);
    waited
}

#[test]
fn beside_the_last_run_of_a_pass_no_record_of_a_burst_waits_longer_than_two_milliseconds_and_two_writes()
 {
    let _memory = super::holding_mib(510);
    let waited = beside_a_pass();
    assert!(
        waited.passes > 0 && waited.last_runs >= 2 && waited.whole_commands > 0 && waited.cuts > 30,
        "premise: a pass writes and reads back a last run of {LAST_RUN} units beside commands of 16 blocks: \
         {waited:?}"
    );
    assert!(
        waited.oldest_us.0 <= CLAIM_US,
        "(the longest wait, when it was read) in microseconds: {waited:?}"
    );
}
