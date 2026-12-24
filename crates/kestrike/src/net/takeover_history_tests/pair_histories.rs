//! A's record names a checkpoint of six objects and a suffix whose first block A certified. Block 0 holds the
//! REMOVE of object 5, block 1 the INVALIDATE's REMOVE of object 3, and in a three-block row block 2 holds the
//! REMOVE of object 6. A acknowledged the INVALIDATE on its coverage page and is lost. C takes the shard over, and
//! the device answers each bootstrap read of a suffix block by the count of that block's reads ([`Returned`]); the
//! media hold A's blocks before and after the load. C's owner holds the fencing of its takeover.
//!
//! - A block that the load read twice returns two different images: the load holds. The attach ends
//!   `Unloadable(Unreadable)`, nothing installs, the record's manifest stays, and no block is read a third time.
//! - Block 1 returns the same failing bytes on both of its reads and block 0 its bytes at rest: the replay takes
//!   block 1 for the tail, and the load installs without the INVALIDATE's record.
//! - Block 1's one read returns a whole block with another record: the replay applies that record.
//!
//! Behind each load that opens, the conversion omits object 3's captured entry, its GET misses,
//! `Owner::receive_fill` refuses a FILL of its key at version 0 with `Revoked` and `Owner::publish_fill` with
//! `Superseded`, and the GET behind the FILL misses. A FILL of the evicted object 5, whose key the coverage leaves
//! out, publishes and is served.

use super::*;
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::Captured;
use crate::storage::warm_sim::{append_suffix_to, block_unit, invalidation_of, removal_of};
use crate::storage::{FillPublishError, ReceiveError};

const COUNT: u8 = 6;
const NAMED: u8 = 3;
const BYSTANDER: u8 = 5;
const LATER: u8 = 6;
const OTHER: u8 = 1;

/// `Returned` identifies the bytes one read of a suffix block returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Returned {
    Rest,
    /// `Misread` returns the block's bytes at rest with every byte XORed with `0x5A`.
    Misread,
    /// `Other` returns a whole block of the same owner, LSN and sequence number that holds the REMOVE of
    /// [`OTHER`]'s entry.
    Other,
}

/// What a load that opened shows.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// `issues[n]` counts the bootstrap's read submissions that held block `n`.
    issues: Vec<usize>,
    tails: u32,
    damage: u32,
    omitted: u64,
    installed: u64,
    /// `misses` counts the GETs of [`NAMED`] that answered `Missing`: one ahead of the FILL and one behind it.
    misses: usize,
    received: Result<usize, ReceiveError>,
    published: Option<FillPublishError>,
    /// `bystander` holds whether the FILL of [`BYSTANDER`] published and whether its GET completed.
    bystander: (bool, bool),
}

/// What a load that did not open shows.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    outcome: MetadataOutcome,
    installed: u64,
    /// `named` is true when the record's manifest after the load equals its manifest behind the takeover.
    named: bool,
    /// `thrice` is true when the bootstrap submitted a third read of a block.
    thrice: bool,
    /// `next` holds a fresh host's start over the same media, each read returning the bytes at rest: its
    /// outcome, its tails, its omitted and installed entries, and whether its GET of [`NAMED`] missed.
    next: Option<(MetadataOutcome, u32, u64, u64, bool)>,
}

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

fn misses(world: &World) -> usize {
    let missed = |event: &&Event| matches!(event, Event::Read { n, answer: Answer::Missing, .. } if *n == NAMED);
    world.events.iter().filter(missed).count()
}

fn filled_behind(later: bool, returned: fn(u64, usize) -> Returned) -> Result<Seen, Held> {
    let mut world = World::new(COUNT, false);
    let captured = |n: u8| {
        let entry = world
            .a
            .entries
            .iter()
            .find(|entry| entry.key == object_key(n));
        entry
            .expect("premise: tenure A captured the object")
            .clone()
    };
    let mut suffix = vec![
        removal_of(&captured(BYSTANDER)),
        invalidation_of(&captured(NAMED)),
    ];
    if later {
        suffix.push(removal_of(&captured(LATER)));
    }
    let written = (0, BlockWrite::Atomic);
    let appended = append_suffix_to(&world.records, written, &suffix, Some(1));
    assert!(
        appended.unreserved.is_none() && appended.blocks.len() == suffix.len(),
        "premise: the owner's suffix holds a sealed block for each record"
    );
    let rest: Vec<Vec<u8>> = (appended.blocks.iter())
        .map(|(_, bytes)| bytes.clone())
        .collect();
    // A second log over an equal record seals the same owner's block 1 around another record.
    let others = [
        removal_of(&captured(BYSTANDER)),
        removal_of(&captured(OTHER)),
    ];
    let twin = shard_store(world.a.named, false);
    let other = append_suffix_to(&twin, written, &others, None)
        .blocks
        .remove(1)
        .1;
    for (lsn, bytes) in (0..).zip(&rest) {
        world.land(block_unit(lsn), bytes);
    }
    world.invalidate(NAMED);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    let taken_over = world.evidence().0;
    let round = |world: &mut World, serving: &mut Serving<'_>| {
        for (lsn, rest) in (0..).zip(&rest) {
            let Some(issue) = reads_of(&serving.control, lsn).checked_sub(1) else {
                continue;
            };
            match returned(lsn, issue) {
                Returned::Rest => world.land(block_unit(lsn), rest),
                Returned::Misread => {
                    let misread: Vec<u8> = rest.iter().map(|byte| byte ^ 0x5A).collect();
                    world.land(block_unit(lsn), &misread);
                }
                Returned::Other => world.land(block_unit(lsn), &other),
            }
        }
        serving.step();
        for (lsn, rest) in (0..).zip(&rest) {
            world.land(block_unit(lsn), rest);
        }
    };
    let seen = serve_rounds(
        &mut world,
        taken,
        Source::Named,
        round,
        |world, serving, outcome| {
            let warm = serving.owner.recovery_report().warm;
            let issues = (0..rest.len() as u64).map(|lsn| reads_of(&serving.control, lsn));
            let issues: Vec<usize> = issues.collect();
            if outcome != MetadataOutcome::Open {
                return Err(Held {
                    outcome,
                    installed: warm.installed,
                    named: world.evidence().0 == taken_over,
                    thrice: issues.iter().any(|issues| *issues > 2),
                    next: None,
                });
            }
            assert!(
                serving.open_suffix(&world.records, &[]),
                "premise: C's suffix opens, so a publication's record has its log"
            );
            assert!(
                !serving.read(world, NAMED, &[first(NAMED)]),
                "the GET ahead of the FILL completes"
            );
            let key = object_key(NAMED);
            let sizes = (METADATA as usize, BODY as usize);
            let reserved = crate::storage::owner_fixture::reserve_at(
                serving.storage,
                &key,
                CacheVersion(0),
                sizes.0,
                sizes.1,
            );
            let mut fill = reserved.expect("premise: the storage reserves the fill");
            let bytes = content(NAMED, first(NAMED));
            let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
            let received = serving.owner.receive_fill(&mut fill, &bytes, &mut budget);
            let mut budget = WorkBudget::new(1024);
            let published = (serving.owner.publish_fill(fill, u64::MAX, 2, &mut budget)).err();
            assert!(
                !serving.read(world, NAMED, &[first(NAMED)]),
                "the GET behind the FILL completes"
            );
            let filled = serving.fill(world, BYSTANDER);
            let served = serving.read(world, BYSTANDER, &[first(BYSTANDER)]);
            Ok(Seen {
                issues,
                tails: warm.suffix_tails,
                damage: warm.suffix_damage,
                omitted: warm.omitted,
                installed: warm.installed,
                misses: misses(world),
                received,
                published,
                bystander: (filled, served),
            })
        },
    );
    seen.map_err(|held| {
        world.designate_fresh();
        let next = serve_taken(&mut world, d_host(), |world, serving, outcome| {
            let warm = serving.owner.recovery_report().warm;
            let open = outcome == MetadataOutcome::Open;
            let missed = open && !serving.read(world, NAMED, &[first(NAMED)]);
            (
                outcome,
                warm.suffix_tails,
                warm.omitted,
                warm.installed,
                missed,
            )
        });
        Held {
            next: Some(next),
            ..held
        }
    })
}

/// `refused` is the row of a load that opens: no damage, both GETs miss, the FILL is refused at its receive and at
/// its publication, and the uncovered FILL publishes and is served.
fn refused(issues: &[usize], tails: u32, omitted: u64, installed: u64) -> Result<Seen, Held> {
    Ok(Seen {
        issues: issues.to_vec(),
        tails,
        damage: 0,
        omitted,
        installed,
        misses: 2,
        received: Err(ReceiveError::Revoked),
        published: Some(FillPublishError::Superseded),
        bystander: (true, true),
    })
}

/// `held` is the row of a load that holds and whose next start installs `installed` entries.
fn held(installed: u64) -> Result<Seen, Held> {
    Err(Held {
        outcome: MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
        installed: 0,
        named: true,
        thrice: false,
        next: Some((MetadataOutcome::Open, 0, 0, installed, true)),
    })
}

/// A history's name, whether a third block stands, the bytes each read returns, and the row it shows.
type Row = (
    &'static str,
    bool,
    fn(u64, usize) -> Returned,
    Result<Seen, Held>,
);

#[test]
fn a_block_read_twice_with_two_images_holds_and_a_lost_invalidate_s_fill_is_refused() {
    let rows: [Row; 8] = [
        (
            "block 1 misread alike twice, block 0 misread once",
            false,
            |lsn, issue| match (lsn, issue) {
                (0, 0) | (1, 0 | 1) => Returned::Misread,
                _ => Returned::Rest,
            },
            held(4),
        ),
        (
            "block 1 misread alike twice, block 0 right",
            false,
            |lsn, issue| match (lsn, issue) {
                (1, 0 | 1) => Returned::Misread,
                _ => Returned::Rest,
            },
            refused(&[1, 2], 1, 1, 4),
        ),
        (
            "the last block misread once",
            false,
            |lsn, issue| match (lsn, issue) {
                (1, 0) => Returned::Misread,
                _ => Returned::Rest,
            },
            held(4),
        ),
        (
            "block 1 fails, then returns another record",
            true,
            |lsn, issue| match (lsn, issue) {
                (1, 0) => Returned::Misread,
                (1, 1) => Returned::Other,
                _ => Returned::Rest,
            },
            held(3),
        ),
        (
            "block 1 fails, then returns another record on every later read",
            true,
            |lsn, issue| match (lsn, issue) {
                (1, 0) => Returned::Misread,
                (1, _) => Returned::Other,
                _ => Returned::Rest,
            },
            held(3),
        ),
        (
            "block 1 returns another record on its one read",
            true,
            |lsn, issue| match (lsn, issue) {
                (1, 0) => Returned::Other,
                _ => Returned::Rest,
            },
            refused(&[1, 1, 1], 0, 1, 2),
        ),
        (
            "control, two blocks",
            false,
            |_, _| Returned::Rest,
            refused(&[1, 1], 0, 0, 4),
        ),
        (
            "control, three blocks",
            true,
            |_, _| Returned::Rest,
            refused(&[1, 1, 1], 0, 0, 3),
        ),
    ];
    let mut failures = Vec::new();
    for (what, later, returned, wanted) in rows {
        let seen = filled_behind(later, returned);
        if seen != wanted {
            failures.push(format!("{what}: {seen:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
