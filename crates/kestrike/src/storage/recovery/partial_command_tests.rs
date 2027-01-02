//! These tests check journal replay after a partial write of up to 16 blocks.
//!
//! - TAIL: The lowest missing block ends the suffix when it lies at or above the certified end and every verified
//!   block of the suffix names a command that starts at or below the lowest missing block. Replay applies the
//!   changes preceding the lowest missing block.
//! - DAMAGE: After all reads succeed, replay refuses the load if the lowest missing block lies below the certified
//!   end or any verified block names a command that starts above the lowest missing block.
//! - HELD: Replay refuses the load for a block the device could not read.

use super::capture::CaptureEntry;
use super::delta::{Cause, Record, UNIT_LEN, identity_of};
use super::delta_replay::{Fate, Fold, Hole, PLANT, Plant};
use super::delta_replay_oracle::{SuffixLoad, replay};
use super::delta_replay_tests::limits;
use super::delta_tests::{SESSION, remove, shard, wide};
use super::durable::LSN_SHIFT;
use super::load_guard::LoadLimits;
use super::suffix::{SuffixLimits, SuffixLog};
use super::suffix_tests::{layout, take_run};
use super::{HostShare, IoClass, IoShare};
use crate::bind::DeviceKind::Ebs;
use crate::failover::records::Suffix;
use crate::storage::device::{AttachShape, BlockWrite};
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;

type Unit = Box<[u8; UNIT_LEN]>;

const RUN: usize = 16;
const REGION: u64 = 1 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Landed { start: u64 },
    Hole,
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Tail(u64),
    Damage(u64),
    Held(Vec<u64>),
}

fn by_the_rule(first: u64, certified: u64, blocks: &[At]) -> Verdict {
    let lsns = |wanted: At| {
        let at = (first..).zip(blocks).filter(move |(_, at)| **at == wanted);
        at.map(|(lsn, _)| lsn)
    };
    let unread: Vec<u64> = lsns(At::Unread).collect();
    if !unread.is_empty() {
        return Verdict::Held(unread);
    }
    let hole = lsns(At::Hole).next().expect("a missing block");
    let above = (blocks.iter()).any(|at| matches!(at, At::Landed { start } if *start > hole));
    match hole < certified || above {
        true => Verdict::Damage(hole),
        false => Verdict::Tail(hole),
    }
}

fn held<'c>(
    base: &[CaptureEntry],
    changes: impl IntoIterator<Item = &'c Record>,
) -> Vec<CaptureEntry> {
    let mut entries = base.to_vec();
    for change in changes {
        match change {
            Record::Insert(entry) => entries.push(entry.clone()),
            Record::Remove { identity, .. } => entries.retain(|own| identity_of(own) != *identity),
            Record::Replace { old, new, .. } => {
                entries.retain(|own| identity_of(own) != *old);
                entries.push(new.clone());
            }
            Record::Move(_) => panic!("the cases of this file write no MOVE"),
            Record::Short { .. } => panic!("the cases of this file write no short removal"),
        }
    }
    entries
}

fn verdict_of(load: &SuffixLoad) -> Verdict {
    let lsns = |holes: &[Hole]| -> Vec<u64> { holes.iter().map(|hole| hole.lsn).collect() };
    let report = &load.report;
    match (&lsns(&report.damage)[..], &lsns(&report.tails)[..]) {
        _ if !report.unread.is_empty() => Verdict::Held(report.unread.clone()),
        ([], [tail]) => Verdict::Tail(*tail),
        ([damage], []) => Verdict::Damage(*damage),
        both => panic!("one suffix has one first hole: {both:?}"),
    }
}

fn suffix_of(session: u64, start: u64, certified: u64, end: u64) -> Suffix {
    Suffix {
        session,
        start,
        certified,
        end,
    }
}

fn log_of(session: u64, first: u64, run: usize) -> SuffixLog {
    let limits = SuffixLimits {
        flush_ns: AttachShape::suffix_flush_ns(Ebs),
        queue_blocks: AttachShape::suffix_queue(Ebs),
        oldest_ns: 1 << 40,
        uncertified: AttachShape::suffix_uncertified(Ebs),
        rest_ns: AttachShape::suffix_rest_ns(Ebs),
    };
    let own = suffix_of(session, first, first, first + 512);
    let mut log = SuffixLog::default();
    let crc = Crc32c::detect();
    assert!(log.open((crc, shard()), (limits, &layout(REGION)), own, first));
    log.runs(run, AttachShape::suffix_wait_ns(Ebs));
    log
}

fn sent(log: &mut SuffixLog, changes: &[Record]) -> Vec<(u64, Unit)> {
    for change in changes {
        log.append(1, change).expect("the log takes the change");
        log.seal();
    }
    let mut blocks = Vec::new();
    while let Some((start, units)) = take_run(log, RUN) {
        log.written(start);
        blocks.extend(units.into_iter().map(|unit| (start, unit)));
    }
    assert_eq!(blocks.len(), changes.len(), "one block a change");
    blocks
}

fn base() -> Vec<CaptureEntry> {
    (0..RUN)
        .map(|slot| wide(slot, 8 * slot as u64, 1))
        .collect()
}

fn changes(base: &[CaptureEntry], count: usize) -> Vec<Record> {
    let change = |n: usize| match n % 2 {
        0 => Record::Insert(wide(32 + n, 8 * (32 + n) as u64, 1)),
        _ => remove(&base[n], Cause::Evict),
    };
    (0..count).map(change).collect()
}

fn load(
    reader: u64,
    base: &[CaptureEntry],
    ancestry: &[Suffix],
    read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
) -> SuffixLoad {
    let limits = LoadLimits {
        slot_count: 1 << 12,
        ..limits()
    };
    let bounds = (&layout(REGION), &limits);
    let reader = (Crc32c::detect(), shard(), reader);
    replay(
        reader,
        bounds,
        base.to_vec(),
        ancestry[0].start,
        ancestry,
        read,
    )
    .expect("the limits")
}

#[test]
fn each_of_the_65_536_sets_of_landed_blocks_of_a_command_of_16_reads_as_the_rule_s_words_give() {
    let base = base();
    let changes = changes(&base, RUN + 1);
    let own = sent(&mut log_of(SESSION, REGION, RUN), &changes);
    let starts: Vec<u64> = own.iter().map(|(start, _)| start - REGION).collect();
    assert_eq!(starts, [vec![0; RUN], vec![16]].concat(), "premise");
    let earlier_lap = sent(&mut log_of(SESSION, 0, RUN), &changes);
    let displaced = sent(&mut log_of(SESSION - 2, 0, RUN), &changes);
    let (mut tails, mut refused) = (0_u32, 0_u32);
    for landed in 0..1_u32 << RUN {
        let under = [&earlier_lap, &displaced][landed.count_ones() as usize % 2];
        for (followed, certified) in [(false, 0), (true, 0), (false, 5)] {
            let row = format!("{landed:#018b}, a later block {followed}, certified {certified}");
            let at = |n: usize| match n {
                RUN if followed => At::Landed { start: own[n].0 },
                n if n < RUN && landed >> n & 1 == 1 => At::Landed { start: own[n].0 },
                _ => At::Hole,
            };
            let blocks: Vec<At> = (0..RUN + 3).map(at).collect();
            let (certified, end) = (REGION + certified, REGION + blocks.len() as u64);
            let suffix = suffix_of(SESSION, REGION, certified, end);
            let reader = SESSION + u64::from(landed % 3);
            let load = load(reader, &base, &[suffix], |lsn, unit| {
                let n = (lsn - REGION) as usize;
                *unit = match blocks[n] {
                    At::Landed { .. } => *own[n].1,
                    _ if n <= RUN => *under[n].1,
                    _ => [0; UNIT_LEN],
                };
                true
            });
            let verdict = by_the_rule(REGION, certified, &blocks);
            assert_eq!(verdict_of(&load), verdict, "{row}");
            match verdict {
                Verdict::Tail(hole) => {
                    let ahead = &changes[..(hole - REGION) as usize];
                    assert!(load.installable(), "{row}: {:?}", load.report);
                    assert_eq!(load.entries, held(&base, ahead), "{row}");
                    tails += 1;
                }
                _ => {
                    assert!(!load.installable(), "{row}: {:?}", load.report);
                    refused += 1;
                }
            }
        }
    }
    assert_eq!(
        (tails, refused),
        (65_536 + 1 + 2_048, 65_535 + 63_488),
        "every set alone is a tail, only the whole command is one under a later block, and the sets that hold \
         the five certified blocks are 2 to the 11th"
    );
}

type Folded = (Vec<CaptureEntry>, Vec<u64>, Vec<u64>, bool);

/// Each load of this control is the replay's fold under a planted fault that takes each verified block's own LSN for
/// its command's start, and the rule is given each landed block's true start, the command's first LSN. The planted
/// load reads damage, and is not installable, where a landed block stands above the lowest missing one; the rule
/// reads the tail there. On a run of first blocks the planted load reads the tail, as the rule does, and is
/// installable. The case takes each set's hole from its trailing ones and its class from whether the set is a run of
/// first blocks. By hand, 17 sets are, from none of the blocks to all 16, and 65,536 less 17 is 65,519.
#[test]
fn control_a_load_that_reads_each_block_as_its_own_command_parts_from_the_rule() {
    let base = base();
    let own = sent(&mut log_of(SESSION, REGION, RUN), &changes(&base, RUN));
    let suffix = suffix_of(SESSION, REGION, REGION, REGION + RUN as u64 + 1);
    let (mut agreed, mut parted) = (0_u32, 0_u32);
    for landed in 0..1_u32 << RUN {
        let mut bytes = vec![0; (RUN + 1) * UNIT_LEN];
        let mut blocks = [At::Hole; RUN + 1];
        let whole = |(n, _): &(usize, _)| landed >> n & 1 == 1;
        for (n, (start, unit)) in own.iter().enumerate().filter(whole) {
            bytes[n * UNIT_LEN..][..UNIT_LEN].copy_from_slice(&unit[..]);
            blocks[n] = At::Landed { start: *start };
        }
        PLANT.set(Some(Plant::OwnStart));
        let (_, damage, tails, installable) = folded(&base, suffix, &bytes, 0);
        PLANT.set(None);
        let hole = REGION + u64::from(landed.trailing_ones());
        let agrees = landed & (landed + 1) == 0;
        let planted = match agrees {
            true => {
                agreed += 1;
                (vec![], vec![hole])
            }
            false => {
                parted += 1;
                (vec![hole], vec![])
            }
        };
        assert_eq!(
            (
                (damage, tails),
                installable,
                by_the_rule(REGION, REGION, &blocks)
            ),
            (planted, agrees, Verdict::Tail(hole)),
            "{landed:#018b}: the planted load's damage and tails, whether it is installable, and the rule"
        );
    }
    assert_eq!(
        (agreed, parted),
        (17, 65_519),
        "control: a load that reads each block as its own command takes 65,519 of the 65,536 sets for damage"
    );
}

fn folded(base: &[CaptureEntry], suffix: Suffix, bytes: &[u8], edge: usize) -> Folded {
    let limits = LoadLimits {
        slot_count: 1 << 12,
        ..limits()
    };
    let mechanism = (Crc32c::detect(), BlockWrite::Atomic);
    let bounds = (&layout(REGION), &limits);
    let from = (suffix.start, &[suffix][..]);
    let fold = Fold::new(mechanism, (shard(), SESSION + 2), bounds, from);
    let mut fold = fold.expect("the limits");
    let (ahead, behind) = bytes.split_at(edge * UNIT_LEN);
    let mut at = suffix.start;
    for window in [ahead, behind] {
        let count = (window.len() / UNIT_LEN) as u64;
        fold.take(at, count, &mut window.to_vec());
        at += count;
    }
    let (live, report, patch, _) = fold.finish();
    let kept = base
        .iter()
        .filter(|entry| patch.fate_of(entry) == Fate::Kept);
    let live = live.iter().map(|member| member.entry());
    let lsns = |holes: &[Hole]| holes.iter().map(|hole| hole.lsn).collect();
    let (damage, tails) = (lsns(&report.damage), lsns(&report.tails));
    let entries = kept.cloned().chain(live).collect();
    (entries, damage, tails, report.installable())
}

fn misread(sets: impl Iterator<Item = u32>, edge: impl Fn(u32) -> usize) -> Vec<u32> {
    let base = base();
    let changes = changes(&base, RUN + 1);
    let own = sent(&mut log_of(SESSION, REGION, RUN), &changes);
    let misreads = |landed: &u32| {
        let followed = landed.count_ones().is_multiple_of(3);
        let whole = |n: usize| {
            if n == RUN {
                followed
            } else {
                landed >> n & 1 == 1
            }
        };
        let mut bytes = vec![0; (RUN + 2) * UNIT_LEN];
        let mut blocks = [At::Hole; RUN + 2];
        for (n, (start, unit)) in own.iter().enumerate().filter(|(n, _)| whole(*n)) {
            bytes[n * UNIT_LEN..][..UNIT_LEN].copy_from_slice(&unit[..]);
            blocks[n] = At::Landed { start: *start };
        }
        let suffix = suffix_of(SESSION, REGION, REGION, REGION + blocks.len() as u64);
        let (entries, damage, tails, _) = folded(&base, suffix, &bytes, edge(*landed));
        match by_the_rule(REGION, REGION, &blocks) {
            Verdict::Tail(hole) => {
                let ahead = &changes[..(hole - REGION) as usize];
                (damage, tails) != (vec![], vec![hole]) || entries != held(&base, ahead)
            }
            Verdict::Damage(hole) => (damage, tails) != (vec![hole], vec![]),
            Verdict::Held(unread) => panic!("the device read each block: {unread:?}"),
        }
    };
    sets.filter(misreads).collect()
}

fn inside(landed: u32) -> usize {
    1 + landed as usize % (RUN - 1)
}

#[test]
fn each_set_of_landed_blocks_of_a_command_that_straddles_two_windows_reads_as_the_rule_s_words_give()
 {
    let none: Vec<u32> = Vec::new();
    assert_eq!(misread(0..1 << RUN, inside), none);
}

#[test]
fn control_a_fold_that_forgets_a_hole_at_a_window_s_start_misreads_straddling_commands_alone() {
    PLANT.set(Some(Plant::ForgetHole));
    let [one, two] = [|_| 0, inside].map(|edge: fn(u32) -> usize| misread(0..1 << 12, edge));
    PLANT.set(None);
    assert!(
        one.is_empty() && two.len() > 1 << 10,
        "control: a fold that forgets a hole at a window's start misreads commands that straddle two windows and none \
         that one window holds: {} and {}",
        two.len(),
        one.len()
    );
}

#[test]
fn a_block_of_a_command_of_16_that_the_device_cannot_read_holds_the_load_whatever_landed() {
    let base = base();
    let changes = changes(&base, RUN + 1);
    let own = sent(&mut log_of(SESSION, REGION, RUN), &changes);
    let read_with = |blocks: &[At]| {
        let end = REGION + blocks.len() as u64;
        let suffix = suffix_of(SESSION, REGION, REGION, end);
        load(SESSION + 2, &base, &[suffix], |lsn, unit| {
            let n = (lsn - REGION) as usize;
            *unit = match blocks[n] {
                At::Landed { .. } => *own[n].1,
                _ => [0; UNIT_LEN],
            };
            blocks[n] != At::Unread
        })
    };
    let (mut held, mut installed) = (0, 0);
    for unread in 0..RUN {
        for hole in (0..=RUN).filter(|&hole| hole != unread) {
            for (behind, followed) in [(true, false), (false, false), (true, true), (false, true)] {
                let at = |n: usize| match n {
                    n if n == unread => At::Unread,
                    RUN if followed => At::Landed { start: own[n].0 },
                    n if n < hole.min(RUN) => At::Landed { start: own[n].0 },
                    n if behind && hole < n && n < RUN => At::Landed { start: own[n].0 },
                    _ => At::Hole,
                };
                let blocks: Vec<At> = (0..RUN + 3).map(at).collect();
                let verdict = by_the_rule(REGION, REGION, &blocks);
                assert_eq!(verdict, Verdict::Held(vec![REGION + unread as u64]));
                let load = read_with(&blocks);
                assert_eq!(verdict_of(&load), verdict, "{blocks:?}");
                assert!(!load.installable(), "{blocks:?}: {:?}", load.report);
                held += 1;
                PLANT.set(Some(Plant::HideUnread));
                installed += u32::from(read_with(&blocks).installable());
                PLANT.set(None);
            }
        }
    }
    assert_eq!(
        (held, installed),
        (1_024, 512),
        "a reader that takes the unread block for a missing one installs each row with no later command"
    );
}

const LOST_END: u64 = 64;

fn later(slot: usize) -> CaptureEntry {
    let mut entry = wide(slot, 8 * slot as u64, 1);
    entry.key[8] = 1;
    entry.allocation += 1;
    entry
}

fn successor_changes(base: &[CaptureEntry], lost: &[Record], hole: usize) -> Vec<Record> {
    let change = |n: usize| match (n % 2, n < hole) {
        (0, true) => match &lost[n] {
            Record::Insert(entry) => remove(entry, Cause::Evict),
            other => panic!("block {n} holds {other:?}"),
        },
        (0, false) => Record::Insert(later(32 + n)),
        (_, true) => Record::Insert(later(n)),
        (_, false) if n % 4 == 1 => remove(&base[n], Cause::Evict),
        (_, false) => Record::Insert(later(48 + n / 4)),
    };
    (0..RUN).map(change).collect()
}

fn sets_above(hole: usize) -> impl Iterator<Item = u32> {
    let mut drawn = SplitMix64::new(hole as u64 + 1);
    let whole = (1_u32 << RUN) - 1;
    let below = (1_u32 << hole) - 1;
    let sets = (0..64).map(move |_| drawn.below(1 << RUN) as u32 | below);
    [whole, below].into_iter().chain(sets)
}

#[test]
fn a_displaced_owner_s_command_is_read_to_its_first_missing_block_until_a_successor_s_suffix_follows_and_for_its_removals_alone_behind_it()
 {
    let base = base();
    let lost_changes = changes(&base, RUN);
    let command = sent(&mut log_of(SESSION, 0, RUN), &lost_changes);
    let whole = (1_u32 << RUN) - 1;
    for certified in 0..=RUN {
        let own = suffix_of(SESSION, 0, certified as u64, LOST_END);
        for ahead in sets_above(certified) {
            let medium = |landed: u32, lsn: u64, unit: &mut [u8; UNIT_LEN]| {
                let whole = lsn < RUN as u64 && landed >> lsn & 1 == 1;
                *unit = match whole {
                    true => *command[lsn as usize].1,
                    false => [0; UNIT_LEN],
                };
                true
            };
            let row = format!("certified {certified}, {ahead:#018b} landed ahead");
            let taken = load(SESSION + 2, &base, &[own], |lsn, unit| {
                medium(ahead, lsn, unit)
            });
            let hole = ahead.trailing_ones() as usize;
            assert_eq!(verdict_of(&taken), Verdict::Tail(hole as u64), "{row}");
            assert!(taken.installable(), "{row}: {:?}", taken.report);
            assert_eq!(taken.entries, held(&base, &lost_changes[..hole]), "{row}");

            let next = successor_changes(&base, &lost_changes, hole);
            let successor = sent(&mut log_of(SESSION + 2, LOST_END, RUN), &next);
            let ancestry = [
                suffix_of(SESSION, 0, hole as u64, LOST_END),
                suffix_of(SESSION + 2, LOST_END, LOST_END, LOST_END + 20),
            ];
            let wanted = held(&taken.entries, &next);
            for behind in [ahead, whole] {
                // Behind the successor's suffix a landed block at or above the lost owner's certified end counts
                // for its REMOVE alone, which names the entry of the checkpoint in its slot.
                let removed: Vec<_> = (hole..RUN)
                    .filter(|n| n % 2 == 1 && behind >> n & 1 == 1)
                    .map(|n| identity_of(&base[n]))
                    .collect();
                let stays = |entry: &&CaptureEntry| !removed.contains(&identity_of(entry));
                let counted: Vec<CaptureEntry> = wanted.iter().filter(stays).cloned().collect();
                let mut read = Vec::new();
                let mut start = || {
                    load(SESSION + 4, &base, &ancestry, |lsn, unit| {
                        read.push(lsn);
                        match lsn.checked_sub(LOST_END) {
                            None => return medium(behind, lsn, unit),
                            Some(n) if n < RUN as u64 => *unit = *successor[n as usize].1,
                            Some(_) => *unit = [0; UNIT_LEN],
                        }
                        true
                    })
                };
                let second = start();
                assert!(second.installable(), "{row}: {:?}", second.report);
                assert_eq!(second.entries, counted, "{row}, {behind:#018b} at the end");
                PLANT.set(Some(Plant::OpenTail));
                let open = start();
                PLANT.set(None);
                // The control reads the lost owner's suffix as the record's last. Where the command landed whole it
                // applies the same removals, and each insert of the command shares its slot and its unit with an
                // entry of the successor, which supersedes it. Where a block of the command is missing, that
                // block is the control's tail, and it counts no removal behind it.
                let taken = if behind == whole { &counted } else { &wanted };
                assert_eq!(
                    &open.entries, taken,
                    "{row}, {behind:#018b} at the end: the control"
                );
                let closed = hole as u64..LOST_END;
                let reads = read.iter().filter(|lsn| closed.contains(lsn)).count();
                assert_eq!(
                    reads,
                    2 * (LOST_END as usize - hole),
                    "{row}: the load and the control each read every block at and above the end once"
                );
            }
        }
    }
}

/// The lost owner's command lands but for the block at `hole`, which its successor certified as the end. Behind a
/// suffix of the owner's own session the hole is the tail, and the removals behind it stay out. Behind a suffix of
/// another session the end is closed, and each landed block behind it counts for its REMOVE alone.
#[test]
fn removals_behind_a_tail_stay_out_of_the_next_suffix_of_the_same_session_and_count_behind_a_closed_end()
 {
    let base = base();
    let lost_changes = changes(&base, RUN);
    let command = sent(&mut log_of(SESSION, 0, RUN), &lost_changes);
    for (session, hole) in [0, 1]
        .iter()
        .flat_map(|n| (0..RUN).map(move |hole| (SESSION + 2 * n, hole)))
    {
        let taken = held(&base, &lost_changes[..hole]);
        let next = successor_changes(&base, &lost_changes, hole);
        let successor = sent(&mut log_of(session, LOST_END, RUN), &next);
        let ancestry = [
            suffix_of(SESSION, 0, hole as u64, LOST_END),
            suffix_of(session, LOST_END, LOST_END, LOST_END + 20),
        ];
        let second = load(SESSION + 4, &base, &ancestry, |lsn, unit| {
            *unit = match (lsn, lsn.wrapping_sub(LOST_END)) {
                (lsn, _) if lsn < RUN as u64 && lsn != hole as u64 => *command[lsn as usize].1,
                (_, n) if n < RUN as u64 => *successor[n as usize].1,
                _ => [0; UNIT_LEN],
            };
            true
        });
        let row = format!("a suffix of session {session} behind the tail at block {hole}");
        assert!(second.installable(), "{row}: {:?}", second.report);
        let removed: Vec<_> = (hole + 1..RUN)
            .filter(|n| session != SESSION && n % 2 == 1)
            .map(|n| identity_of(&base[n]))
            .collect();
        let stays = |entry: &CaptureEntry| !removed.contains(&identity_of(entry));
        let mut wanted = held(&taken, &next);
        wanted.retain(stays);
        assert_eq!(second.entries, wanted, "{row}: {:?}", second.report.tails);
    }
}

#[test]
fn a_resend_that_ends_at_the_region_s_last_unit_carries_the_failed_command_s_blocks_or_none() {
    for blocks in 1..=RUN {
        let first = REGION - blocks as u64;
        let mut log = log_of(SESSION, first, RUN);
        log.turns();
        let base = base();
        for change in changes(&base, RUN) {
            log.append(1, &change).expect("the log takes the change");
            log.seal();
        }
        let sent = take_run(&mut log, RUN).expect("the command up to the turn");
        assert_eq!((sent.0, sent.1.len()), (first, blocks));
        log.failed(first);
        for slot in RUN..RUN + 8 {
            let entry = wide(slot, 8 * slot as u64, 1);
            log.append(1, &Record::Insert(entry)).expect("the change");
            log.seal();
        }
        let host = HostShare {
            bytes: 64 * UNIT_LEN as u64,
            interval: 64,
            owners: 1,
        };
        let mut share = IoShare::of(host, 16 * UNIT_LEN as u64).expect("the share");
        let command = blocks as u64 * UNIT_LEN as u64;
        while share.holds(0, command, IoClass::Suffix) {
            assert!(share.admit(0, UNIT_LEN as u64, IoClass::Suffix));
        }
        let mut units = vec![0; RUN * UNIT_LEN];
        let short = log.take_within(&mut share, 0, &mut units);
        assert_eq!(short, None, "the share is one block short of the {blocks}");
        assert_eq!(take_run(&mut log, blocks - 1), None, "{blocks} blocks");
        let again = take_run(&mut log, RUN).expect("the resend");
        assert!(
            again == sent,
            "{blocks} blocks: the places and bytes of the first attempt"
        );
        log.written(first);
        let (next, units) = take_run(&mut log, RUN).expect("the command behind the turn");
        assert_eq!((next, units.len()), (REGION, (RUN + 8 - blocks).min(RUN)));
    }
}

type Replaced = (Vec<(u64, Unit)>, Vec<CaptureEntry>, Vec<u64>, Vec<Record>);

fn replacements(run: usize) -> Replaced {
    let mut log = log_of(SESSION, 0, run);
    let (mut old, mut placed, mut changes) = (Vec::new(), Vec::new(), Vec::new());
    while log.head() < RUN as u64 {
        let slot = placed.len();
        let earlier = wide(2 * slot, 8 * slot as u64, 1);
        let mut new = wide(2 * slot + 1, (1 << 20) + 8 * slot as u64, 1);
        new.key = earlier.key;
        let change = Record::Replace {
            old: identity_of(&earlier),
            cause: Cause::Evict,
            new,
        };
        placed.push(log.append(1, &change).expect("the log takes the PUT") >> LSN_SHIFT);
        old.push(earlier);
        changes.push(change);
    }
    let mut blocks = Vec::new();
    while let Some((start, units)) = take_run(&mut log, RUN) {
        log.written(start);
        blocks.extend(units.into_iter().map(|unit| (start, unit)));
    }
    assert_eq!(blocks.len(), RUN, "sixteen full blocks");
    placed.retain(|lsn| *lsn < RUN as u64);
    old.truncate(placed.len());
    changes.truncate(placed.len());
    (blocks, old, placed, changes)
}

#[test]
fn a_lost_block_of_the_last_completed_command_reverts_its_own_replacements_alone_at_one_block_a_command_and_those_behind_it_at_16()
 {
    let mut most = Vec::new();
    for run in [1, RUN] {
        let (blocks, old, placed, changes) = replacements(run);
        let own = suffix_of(SESSION, 0, 0, RUN as u64 + 1);
        let mut reverted_at = Vec::new();
        for lost in 0..RUN {
            let load = load(SESSION + 2, &old, &[own], |lsn, unit| {
                *unit = match lsn as usize {
                    n if n < RUN && n != lost => *blocks[n].1,
                    _ => [0; UNIT_LEN],
                };
                true
            });
            let row = format!("run {run}, lost block {lost}");
            if run == 1 && lost + 1 < RUN {
                assert_eq!(verdict_of(&load), Verdict::Damage(lost as u64));
                assert!(!load.installable(), "{row}: {:?}", load.report);
                continue;
            }
            assert_eq!(verdict_of(&load), Verdict::Tail(lost as u64), "run {run}");
            assert!(load.installable(), "{row}: {:?}", load.report);
            let ended = placed.iter().filter(|lsn| **lsn < lost as u64).count();
            assert_eq!(load.entries, held(&old, &changes[..ended]), "{row}");
            let reverted: Vec<bool> = old.iter().map(|old| load.entries.contains(old)).collect();
            let behind: Vec<bool> = placed.iter().map(|lsn| *lsn >= lost as u64).collect();
            assert_eq!(reverted, behind, "run {run}, block {lost}");
            reverted_at.push(reverted.iter().filter(|reverted| **reverted).count());
        }
        most.push((reverted_at.len(), reverted_at[0]));
    }
    assert_eq!(
        most,
        [(1, 26), (RUN, 413)],
        "the lost blocks that read as the tail, and the replacements the first of them takes with it"
    );
}
