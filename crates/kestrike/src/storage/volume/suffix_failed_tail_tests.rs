//! When a predecessor records a key's removal in its last suffix block, the successor's answer for the key depends
//! on the removal's kind and on whether that block passes its checks.
//!
//! A's shard record names a checkpoint of six published objects and an uncertified suffix of two blocks. Block 0
//! holds a bystander's REMOVE; block 1 holds the row's [`Removal`] of the named object's entry. Both blocks land
//! and A is lost with its host. Block 1 then holds the bytes the row's [`Tail`] names. The standby C takes the
//! volume over, fences every coverage page and attaches warm.
//!
//! - An acknowledged INVALIDATE behind a failed block 1: the replay takes the block for the tail. C's fenced
//!   coverage carries the key's entry (CARRY-FORWARD of `storage::cache::coverage`), so the conversion omits the
//!   captured entry (RETAINED-OR-REFUSED of `warm`), the key answers `Missing`, and C's fencing refuses a FILL of
//!   the covered version.
//! - An eviction's REMOVE behind a failed block 1: an eviction leaves coverage unchanged, so the load restores the
//!   captured entry and the key serves its published bytes.
//! - A REPLACE behind a failed block 1: the load restores the first publication's entry and the key serves the
//!   first publication's bytes.
//! - Each removal in a whole block 1: the tombstone excludes the captured entry (FRONTIER of
//!   `storage::recovery::delta_replay`). An invalidated or evicted key answers `Missing`, and a replaced key
//!   serves its second publication.

use crate::failover::restart::Restarted;
use crate::failover::restart::tests::{Stored, shard_now};
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, d_host, designate_fresh_host, fence_owner,
    stored_c, takeover_of,
};
use crate::storage::device::sim::{Captured, Media, SimControl};
use crate::storage::device::{BlockWrite, Operation};
use crate::storage::layout::SECTOR;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::{Block, BlockHole, open};
use crate::storage::recovery::delta_tests::{packed_at, renamed};
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::{MAINTENANCE_LEN, OfKind, read_back};
use crate::storage::warm_sim::{
    acknowledged_invalidation, append_suffix_to, attach_successor, block_unit, invalidation_of,
    manifest, object_key, removal_of, shard_store, storage, tenure_replacing, tick,
};
use crate::storage::{
    CacheVersion, IO_UNIT, MetadataOutcome, ReadStatus, Readiness, ServingAuthority,
};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::warm_sim::predecessor_session;

mod completed_block;
mod pair_histories;
mod run_of_16;

/// `COUNT` counts the published objects in A's checkpoint.
const COUNT: u8 = 6;
/// `NAMED` is the object whose captured entry the last block's record removes.
const NAMED: u8 = 3;
/// `BYSTANDER` is the object whose captured entry block 0's REMOVE names.
const BYSTANDER: u8 = 5;
/// `START` is the first LSN of the owner's suffix and the record's cut.
const START: u64 = 0;
/// `LAST` is the LSN of the block that holds the row's removal, the last block of a two-block suffix.
const LAST: u64 = START + 1;
/// `LATER` is the object whose captured entry the REMOVE of a third block names.
const LATER: u8 = 6;
/// `OTHER` is the object whose captured entry the REMOVE of a [`Returned::Other`] image names.
const OTHER: u8 = 1;

/// `content` returns object `n`'s first publication: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

/// `second` returns the named object's second publication, whose body differs from the first at every byte.
fn second() -> Vec<u8> {
    [&object_key(NAMED)[..4], &[!NAMED; 40][..]].concat()
}

/// `Removal` identifies how the last block removes the named object's captured entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// `Invalidated` selects the REMOVE of an INVALIDATE that A acknowledged; the store's coverage page holds
    /// the key's entry.
    Invalidated,
    /// `Evicted` selects an eviction's REMOVE, which leaves coverage unchanged.
    Evicted,
    /// `Replaced` selects the REPLACE of the key's second publication.
    Replaced,
}

/// `Tail` identifies the bytes the last block's unit holds at rest when the successor reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    /// `Whole` keeps the block as A's log sealed it.
    Whole,
    /// `HeaderFailed` inverts the block's first sector, which fails the header check.
    HeaderFailed,
    /// `ChunkFailed` inverts the block's last sector, which fails the chunk checksum.
    ChunkFailed,
}

/// `Returned` identifies the bytes one read of a suffix block returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Returned {
    /// `Rest` returns the block's bytes at rest.
    Rest,
    /// `Misread` returns the block's bytes at rest with every byte XORed with `0x5A`.
    Misread,
    /// `Other` returns a whole block of the same owner, LSN and sequence number that holds the REMOVE of
    /// [`OTHER`]'s entry.
    Other,
}

/// `History` describes the owner's suffix and the bytes the device returns for its blocks.
#[derive(Clone, Copy)]
struct History {
    /// `later` adds a third block, which holds the REMOVE of [`LATER`]'s entry.
    later: bool,
    /// `certified` is the count of blocks from [`START`] the owner certified.
    certified: Option<u64>,
    /// `buffer` is the least byte length of the standby's maintenance buffers, which bounds one suffix read.
    buffer: u32,
    /// `returned(lsn, issue)` names the bytes the block's zero-based read `issue` returns.
    returned: fn(u64, usize) -> Returned,
    torn: bool,
    joined: bool,
    /// `parted` makes the suffix one command of six blocks, three parts of two blocks each, whose middle part
    /// never landed: blocks 0 and 1 hold the REMOVEs of [`BYSTANDER`] and [`OTHER`], blocks 2 and 3 those of
    /// objects 2 and 4, block 4 the row's [`Removal`] and block 5 the REMOVE of [`LATER`].
    parted: bool,
    run: Option<u64>,
    kind: Option<crate::bind::DeviceKind>,
}

/// `AT_REST` is the uncertified suffix of two blocks whose every read returns the bytes at rest.
const AT_REST: History = History {
    later: false,
    certified: None,
    buffer: 0,
    returned: |_, _| Returned::Rest,
    torn: false,
    joined: false,
    parted: false,
    run: None,
    kind: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Bytes(Vec<u8>),
    Missing,
    Other(String),
}

/// `Seen` holds one takeover's observations.
#[derive(Debug)]
struct Seen {
    reserved: bool,
    sealed: Vec<u64>,
    /// `certified` is the certified end of the owner's suffix in the record C took over.
    certified: Option<u64>,
    /// `holes[0]` and `holes[1]` record [`hole`] results for the last block under C's reader session before attach
    /// and after load, respectively.
    holes: [Option<BlockHole>; 2],
    reads: usize,
    /// `issues[n]` counts the read submissions that held block `START + n`.
    issues: Vec<usize>,
    fenced: bool,
    covers: bool,
    admits: bool,
    /// `late` holds `covers` and `admits` as the fencing answers after the load.
    late: (bool, bool),
    outcome: MetadataOutcome,
    damage: u32,
    behind: u64,
    tails: u32,
    unread: u64,
    omitted: u64,
    installed: u64,
    /// `named` is true when the post-load manifest matches the manifest captured at takeover.
    named: bool,
    live: bool,
    answers: Vec<(u8, Answer)>,
    /// When `outcome` differs from `MetadataOutcome::Open`, `next` records a fresh host's start on the same media.
    /// Each suffix read by that host returns the bytes at rest.
    next: Option<Box<Seen>>,
}

/// `hole` reports the replay's `open` error for suffix block `(session, lsn)` on `media` under reader session
/// `reader`, or `None` on success.
fn hole(media: &Media, (session, lsn): (u64, u64), reader: u64) -> Option<BlockHole> {
    let at = block_unit(lsn) as usize * IO_UNIT;
    let mut unit = media.borrow()[at..at + IO_UNIT].to_vec();
    let block = Block {
        shard: shard(),
        session,
        lsn,
    };
    let opened = open(
        Crc32c::detect(),
        BlockWrite::Atomic,
        block,
        reader,
        &mut unit,
        Vec::new(),
    );
    opened.err()
}

/// `reads_of` counts read submissions captured by `control` whose byte range contains the start of block `lsn`'s
/// unit.
fn reads_of(control: &SimControl, lsn: u64) -> usize {
    let at = u64::from(block_unit(lsn)) * IO_UNIT as u64;
    let covers = |event: &&Captured| match event {
        Captured::Submitted {
            operation: Operation::Read,
            device,
            ..
        } => device.start() <= at && at < device.end(),
        _ => false,
    };
    control.capture().events.iter().filter(covers).count()
}

fn recovered(removal: Removal, tail: Tail) -> Seen {
    recovered_under(removal, tail, AT_REST)
}

fn recovered_under(removal: Removal, tail: Tail, history: History) -> Seen {
    let replaced = (removal == Removal::Replaced).then(|| (NAMED, second()));
    let (a, replacement) = tenure_replacing(predecessor_session(), COUNT, content, replaced);
    let records = shard_store(a.named, false);
    let captured = |n: u8| {
        let entry = a.entries.iter().find(|entry| entry.key == object_key(n));
        entry.expect("premise: tenure A captured the object")
    };
    let last = match removal {
        Removal::Invalidated => invalidation_of(captured(NAMED)),
        Removal::Evicted => removal_of(captured(NAMED)),
        Removal::Replaced => replacement.expect("premise: the replacement's record"),
    };
    let mut suffix = vec![removal_of(captured(BYSTANDER)), last];
    if history.later {
        suffix.push(removal_of(captured(LATER)));
    }
    if history.parted {
        let last = suffix.remove(1);
        suffix.extend([OTHER, 2, 4].map(|n| removal_of(captured(n))));
        suffix.extend([last, removal_of(captured(LATER))]);
    }
    if history.run.is_some() {
        suffix = run_of_16::removals(captured, suffix.remove(1));
    }
    let written = (START, BlockWrite::Atomic);
    let appended = append_suffix_to(&records, written, &suffix, history.certified);
    for (lsn, bytes) in &appended.blocks {
        let at = block_unit(*lsn) as usize * IO_UNIT;
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
    }
    if history.torn {
        let at = block_unit(START) as usize * IO_UNIT;
        a.media.borrow_mut()[at..at + IO_UNIT].fill(0);
    }
    if history.parted {
        let session = shard_now(&records).ancestry.as_slice()[0].session;
        for lsn in START..START + suffix.len() as u64 {
            let at = block_unit(lsn) as usize * IO_UNIT;
            let block = Block {
                shard: shard(),
                session,
                lsn,
            };
            let named = renamed(block, START, &a.media.borrow()[at..at + IO_UNIT]);
            let mut medium = a.media.borrow_mut();
            match (lsn - START) / 2 {
                1 => medium[at..at + IO_UNIT].fill(0),
                _ => medium[at..at + IO_UNIT].copy_from_slice(&named[..]),
            }
        }
    }
    if let Some(missing) = history.run {
        run_of_16::land(
            &a.media,
            shard_now(&records).ancestry.as_slice()[0].session,
            missing,
        );
    }
    if removal == Removal::Invalidated {
        acknowledged_invalidation(&records, object_key(NAMED));
    }
    let sector = match tail {
        Tail::Whole => None,
        Tail::HeaderFailed => Some(0),
        Tail::ChunkFailed => Some(IO_UNIT / SECTOR - 1),
    };
    if let Some(sector) = sector {
        let at = block_unit(LAST) as usize * IO_UNIT + sector * SECTOR;
        let mut medium = a.media.borrow_mut();
        let inverted = &mut medium[at..at + SECTOR];
        inverted.iter_mut().for_each(|byte| *byte = !*byte);
    }
    let recorded = shard_now(&records).ancestry.as_slice().first().copied();
    let owner = recorded.expect("premise: the record names the owner's suffix");
    if history.joined {
        let at = block_unit(LAST) as usize * IO_UNIT;
        let block = Block {
            shard: shard(),
            session: owner.session,
            lsn: LAST,
        };
        let named = renamed(block, START, &a.media.borrow()[at..at + IO_UNIT]);
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&named[..]);
    }

    let unit_at = |lsn: u64| block_unit(lsn) as usize * IO_UNIT;
    let lsns = START..START + suffix.len() as u64;
    let rest: Vec<Vec<u8>> = lsns
        .clone()
        .map(|lsn| a.media.borrow()[unit_at(lsn)..unit_at(lsn) + IO_UNIT].to_vec())
        .collect();
    let start = |taken: Restarted, returned: fn(u64, usize) -> Returned| {
        let own = taken.fenced().own();
        let taken_over = manifest(&records);
        let (authority, fencing) =
            ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
        let reader = authority.session().get();
        let (named, version) = (object_key(NAMED), CacheVersion(0));
        let fenced = fencing.coverage().is_some();
        let covers = fencing
            .coverage()
            .is_some_and(|coverage| coverage.covers(&named, version));
        let admits = fencing.admits(&named, version);
        let before = hole(&a.media, (owner.session, LAST), reader);

        let storage = storage(1);
        MAINTENANCE_LEN.with(|len| len.set(history.buffer));
        let buffers = arena_with(4, 9);
        MAINTENANCE_LEN.with(|len| len.set(0));
        let _kind = history.kind.map(|kind| {
            let set: fn(&mut crate::storage::AttachFacts) = match kind {
                crate::bind::DeviceKind::Hdd => |facts| facts.kind = crate::bind::DeviceKind::Hdd,
                crate::bind::DeviceKind::Ebs => |facts| facts.kind = crate::bind::DeviceKind::Ebs,
                crate::bind::DeviceKind::Nvme => |facts| facts.kind = crate::bind::DeviceKind::Nvme,
            };
            OfKind::hold(set)
        });
        let (mut volume, control, _) =
            attach_successor(&storage, &buffers, &a.media, authority, own);
        let image = |lsn: u64, issue: usize| match returned(lsn, issue) {
            Returned::Rest => rest[(lsn - START) as usize].clone(),
            Returned::Misread => (rest[(lsn - START) as usize].iter())
                .map(|byte| byte ^ 0x5A)
                .collect(),
            Returned::Other => {
                let block = Block {
                    shard: shard(),
                    session: owner.session,
                    lsn,
                };
                packed_at(block, [(lsn, &removal_of(captured(OTHER)))])[0].to_vec()
            }
        };
        PARK.with(|park| park.set(true));
        for _ in 0..128 {
            if !volume.readiness().initializing() {
                break;
            }
            for lsn in lsns.clone() {
                if let Some(issue) = reads_of(&control, lsn).checked_sub(1) {
                    a.media.borrow_mut()[unit_at(lsn)..unit_at(lsn) + IO_UNIT]
                        .copy_from_slice(&image(lsn, issue));
                }
            }
            tick(&mut volume, &control);
        }
        for lsn in lsns.clone() {
            a.media.borrow_mut()[unit_at(lsn)..unit_at(lsn) + IO_UNIT]
                .copy_from_slice(&rest[(lsn - START) as usize]);
        }
        let outcome = volume.metadata_outcome();
        let warm = volume.recovery_report().warm;
        let reads = reads_of(&control, LAST);
        let issues = lsns.clone().map(|lsn| reads_of(&control, lsn)).collect();
        let covered = fencing.coverage();
        let late = (
            covered.is_some_and(|coverage| coverage.covers(&named, version)),
            fencing.admits(&named, version),
        );
        let after = hole(&a.media, (owner.session, LAST), reader);
        let live = outcome == MetadataOutcome::Open
            && match volume.begin_replay(storage.feed_contract(), 0) {
                Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
                began => began == Ok(Readiness::Live),
            };
        let mut answers = Vec::new();
        if live {
            let mut reader = storage.register().expect("a registration");
            for n in 1..=COUNT {
                let answer = match lookup(&mut reader, &object_key(n), 4) {
                    Ok(lease) => {
                        let delivered = read_back(&mut volume, &control, &lease);
                        match delivered.status {
                            ReadStatus::Complete => Answer::Bytes(delivered.bytes),
                            other => Answer::Other(format!("{other:?}")),
                        }
                    }
                    Err(LookupError::Missing) => Answer::Missing,
                    Err(other) => Answer::Other(format!("{other:?}")),
                };
                answers.push((n, answer));
            }
        }
        PARK.with(|park| park.set(false));
        Seen {
            reserved: appended.unreserved.is_none(),
            sealed: appended.blocks.iter().map(|(lsn, _)| *lsn).collect(),
            certified: Some(owner.certified),
            holes: [before, after],
            reads,
            issues,
            fenced,
            covers,
            admits,
            late,
            outcome,
            damage: warm.suffix_damage,
            behind: warm.suffix_behind,
            tails: warm.suffix_tails,
            unread: warm.suffix_unread,
            omitted: warm.omitted,
            installed: warm.installed,
            named: manifest(&records) == taken_over,
            live,
            answers,
            next: None,
        }
    };
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let mut seen = start(taken, history.returned);
    if seen.outcome != MetadataOutcome::Open {
        let fresh = designate_fresh_host(&records);
        let mut card = Card::new(fresh.pair(), &reservation);
        fence_owner(&records);
        let taken = takeover_of(&records, d_host())
            .run(&mut client(&records), &Stored(Ok(fresh)), &mut card)
            .expect("the fresh host's takeover");
        seen.next = Some(Box::new(start(taken, |_, _| Returned::Rest)));
    }
    seen
}

struct Expected {
    covers: bool,
    tails: u32,
    omitted: u64,
    installed: u64,
    named: Answer,
}

fn expected(removal: Removal, tail: Tail) -> Expected {
    use Removal::{Evicted, Invalidated, Replaced};
    let failed = tail != Tail::Whole;
    let covers = removal == Invalidated;
    let named = match (removal, failed) {
        (Invalidated, _) | (Evicted, false) => Answer::Missing,
        (Evicted | Replaced, true) => Answer::Bytes(content(NAMED)),
        (Replaced, false) => Answer::Bytes(second()),
    };
    Expected {
        covers,
        tails: u32::from(failed),
        omitted: u64::from(covers && failed),
        // The base count of four excludes `BYSTANDER` and `NAMED`; `NAMED` contributes one when its answer
        // contains bytes.
        installed: 4 + u64::from(named != Answer::Missing),
        named,
    }
}

/// The load counts a header or chunk failure in block 1 as one tail and zero damage. After a block 1 failure,
/// `Invalidated` yields `Missing` with `admits == false`; `Evicted` and `Replaced` yield `Bytes(content(NAMED))`.
/// With block 1 whole, `Invalidated` and `Evicted` yield `Missing` and `Replaced` yields `Bytes(second())`.
#[test]
fn a_failed_last_suffix_block_revives_no_invalidated_key_and_restores_an_evicted_or_replaced_entry()
{
    let mut failures = Vec::new();
    for removal in [Removal::Invalidated, Removal::Evicted, Removal::Replaced] {
        for tail in [Tail::HeaderFailed, Tail::ChunkFailed, Tail::Whole] {
            let seen = recovered(removal, tail);
            assert!(
                seen.reserved && seen.sealed == [START, LAST] && seen.certified == Some(START),
                "premise, {removal:?} {tail:?}: the owner's uncertified suffix holds sealed blocks 0 and 1: {seen:?}"
            );
            let read_as = match (tail, seen.holes) {
                (Tail::Whole, [None, None]) => true,
                (Tail::HeaderFailed, [Some(BlockHole::Header(before)), after]) => {
                    after == Some(BlockHole::Header(before))
                }
                (Tail::ChunkFailed, holes) => holes == [Some(BlockHole::Chunk); 2],
                _ => false,
            };
            assert!(
                read_as && seen.reads >= 1,
                "premise, {removal:?} {tail:?}: the load read block 1's unit, whose bytes give the row's check \
                 before the attach and after the load: {seen:?}"
            );
            assert!(
                seen.fenced && seen.outcome == MetadataOutcome::Open && seen.live,
                "premise, {removal:?} {tail:?}: C fenced every page, its load ends open and it goes live: {seen:?}"
            );
            let want = expected(removal, tail);
            let answers: Vec<_> = (1..=COUNT)
                .map(|n| match n {
                    NAMED => (n, want.named.clone()),
                    BYSTANDER => (n, Answer::Missing),
                    _ => (n, Answer::Bytes(content(n))),
                })
                .collect();
            let load = (seen.damage, seen.tails, seen.omitted, seen.installed);
            if (seen.covers, seen.admits, load, &seen.answers)
                != (
                    want.covers,
                    !want.covers,
                    (0, want.tails, want.omitted, want.installed),
                    &answers,
                )
            {
                failures.push(format!("{removal:?} {tail:?}: {seen:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_command_of_two_blocks_whose_first_never_landed_is_the_tail_and_a_lost_block_under_a_later_command_is_damage_on_every_kind()
 {
    use crate::bind::DeviceKind;
    for removal in [Removal::Invalidated, Removal::Evicted, Removal::Replaced] {
        for kind in [DeviceKind::Hdd, DeviceKind::Ebs, DeviceKind::Nvme] {
            let gone = |joined: bool| {
                let history = History {
                    torn: true,
                    joined,
                    kind: Some(kind),
                    ..AT_REST
                };
                recovered_under(removal, Tail::Whole, history)
            };
            let torn = gone(true);
            assert!(
                torn.reserved && torn.sealed == [START, LAST] && torn.certified == Some(START),
                "premise, {removal:?} {kind}: the owner's uncertified suffix holds sealed blocks 0 and 1: {torn:?}"
            );
            assert!(
                torn.holes == [None, None] && torn.fenced,
                "premise, {removal:?} {kind}: block 1 passes its checks and C fenced every page: {torn:?}"
            );
            assert!(
                torn.outcome == MetadataOutcome::Open && torn.live,
                "{removal:?} {kind}: {torn:?}"
            );
            assert_eq!(
                (torn.damage, torn.tails, torn.behind),
                (0, 1, 1),
                "{removal:?} {kind}: {torn:?}"
            );
            let named = match removal {
                Removal::Invalidated => Answer::Missing,
                Removal::Evicted | Removal::Replaced => Answer::Bytes(content(NAMED)),
            };
            let answers: Vec<_> = (1..=COUNT)
                .map(|n| match n {
                    NAMED => (n, named.clone()),
                    _ => (n, Answer::Bytes(content(n))),
                })
                .collect();
            assert_eq!(torn.answers, answers, "{removal:?} {kind}");
            assert_eq!(
                (torn.omitted, torn.covers),
                (
                    u64::from(removal == Removal::Invalidated),
                    removal == Removal::Invalidated
                ),
                "{removal:?} {kind}: {torn:?}"
            );
            let lost = gone(false);
            assert_eq!(
                (lost.damage, lost.tails, lost.behind),
                (1, 0, 0),
                "{removal:?} {kind}: {lost:?}"
            );
            assert!(
                lost.outcome != MetadataOutcome::Open && !lost.live,
                "{removal:?} {kind}: {lost:?}"
            );
        }
    }
}

#[test]
fn a_second_read_that_differs_holds_the_load_behind_a_torn_command_on_hdd() {
    use crate::bind::DeviceKind;
    use crate::storage::LoadRefusal;
    let hole: fn(u64, usize) -> Returned = |lsn, issue| match (lsn, issue) {
        (START, 1) => Returned::Misread,
        _ => Returned::Rest,
    };
    let behind: fn(u64, usize) -> Returned = |lsn, issue| match (lsn, issue) {
        (LAST, 1) => Returned::Misread,
        _ => Returned::Rest,
    };
    let differing = [
        ("the hole's second read", hole),
        ("the second read of the block behind the hole", behind),
    ];
    for (read, returned) in differing {
        let history = History {
            torn: true,
            joined: true,
            kind: Some(DeviceKind::Hdd),
            returned,
            ..AT_REST
        };
        let seen = recovered_under(Removal::Evicted, Tail::Whole, history);
        assert_eq!(
            seen.issues,
            [2, 2],
            "{read}: the hole and the block behind it are each read twice: {seen:?}"
        );
        assert_eq!(
            seen.outcome,
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            "{read}: {seen:?}"
        );
        assert!(!seen.live, "{read}: {seen:?}");
    }
}

/// A lost owner's last command carried six blocks in three parts, and its middle part never landed. Block 4, in
/// the part behind the hole, holds the REMOVE of an acknowledged INVALIDATE. The standby's load reads the tail at
/// block 2: the removals of blocks 0 and 1 apply, the objects of blocks 2, 3 and 5 serve their published bytes,
/// and the invalidated key answers `Missing` by C's fenced coverage, which also refuses a FILL of its version.
#[test]
fn a_takeover_behind_a_command_whose_middle_part_never_landed_keeps_an_acknowledged_invalidate_s_version_out_and_refuses_its_late_fill()
 {
    use crate::bind::DeviceKind;
    for kind in [DeviceKind::Hdd, DeviceKind::Ebs] {
        let history = History {
            parted: true,
            kind: Some(kind),
            ..AT_REST
        };
        let seen = recovered_under(Removal::Invalidated, Tail::Whole, history);
        let sealed: Vec<u64> = (START..START + 6).collect();
        assert!(
            seen.reserved && seen.sealed == sealed && seen.certified == Some(START),
            "premise, {kind}: the owner's uncertified suffix holds six sealed blocks: {seen:?}"
        );
        assert!(
            seen.holes == [None, None] && seen.fenced,
            "premise, {kind}: block 1 passes its checks and C fenced every page: {seen:?}"
        );
        assert!(
            seen.outcome == MetadataOutcome::Open && seen.live,
            "{kind}: {seen:?}"
        );
        assert_eq!(
            (seen.damage, seen.tails, seen.behind, seen.unread),
            (0, 1, 2, 0),
            "{kind}: the tail at the first block of the missing part, two landed blocks behind it: {seen:?}"
        );
        assert_eq!(
            (seen.covers, seen.admits, seen.late, seen.omitted),
            (true, false, (true, false), 1),
            "{kind}: the coverage holds the invalidated version before and behind the load: {seen:?}"
        );
        let answers: Vec<_> = (1..=COUNT)
            .map(|n| match n {
                NAMED | BYSTANDER | OTHER => (n, Answer::Missing),
                _ => (n, Answer::Bytes(content(n))),
            })
            .collect();
        assert_eq!(seen.answers, answers, "{kind}");
    }
}
