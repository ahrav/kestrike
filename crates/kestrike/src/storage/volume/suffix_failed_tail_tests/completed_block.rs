//! A record whose suffix block the tenure's writer saw completed is found again at every later start, or that start
//! says that the block is missing.
//!
//! Each history runs a cold tenure over the simulated media with its suffix log open. The tenure publishes
//! [`COUNT`] objects, writes a checkpoint of them and then makes one acknowledged [`Change`], to object [`NAMED`]
//! or, for a first publication, to object [`NEW`].
//! The change's record is the one record of block `r`, the last block of the suffix. The store record names the
//! checkpoint at the cut `r` and the tenure's suffix with the certified end `r`, so block `r` is the first block a
//! replay reads and it lies at the certified end.
//!
//! - Under every [`Loss`] but [`Loss::NeverLanded`] the delta writer lands block `r`, the device delivers the
//!   write's completion, and the log's durable prefix and the journal words' prefix word pass `r`. The tenure's
//!   device is then dropped with no quiesce, and every later read of the block's unit gives what the row's
//!   [`Loss`] names.
//! - A start [`told`](Started::told) the loss when its load ends other than `Open` or counts a damaged suffix. A
//!   start that opens with no such word answers for the change's object as the acknowledged record left it
//!   ([`Change::left`]), and each other object answers as the tenure left it.
//! - Under [`Loss::NeverLanded`] the device holds the block's write command unmoved through the loss of the
//!   tenure, the writer takes no completion and the durable prefix stays at `r`. The start opens and [`NAMED`]
//!   answers with its first publication: a record whose block never completed binds no later start.

use std::sync::atomic::Ordering;

use crate::bind::DeviceKind;
use crate::failover::records::{ShardRecord, Suffix};
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target as Own;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::budget::WorkBudget;
use crate::storage::checkpoint::tests::open_loaded;
use crate::storage::checkpoint::{PossiblyNamed, SuffixBounds};
use crate::storage::device::sim::{Captured, Fault, Media, SimControl};
use crate::storage::device::{DeviceStatus, Operation};
use crate::storage::evict::Commit;
use crate::storage::evict_tests::generous;
use crate::storage::layout::SECTOR;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::publication_tests::publish;
use crate::storage::publish_tests::key;
use crate::storage::record::Crc32c;
use crate::storage::recovery::capture_tests::finish;
use crate::storage::recovery::delta::{BlockHole, Record};
use crate::storage::store::Key as StoreKey;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{Device, OfKind, read_back};
use crate::storage::warm_sim::{
    acknowledged_invalidation, attach_successor, block_records_at, block_unit, checkpointed, cold,
    layout, shard_store_with, storage,
};
use crate::storage::{
    AttachFacts, CacheVersion, CommandToken, IO_UNIT, MetadataOutcome, ReadStatus, Readiness,
    ServingAuthority, Storage,
};

use super::super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::super::helpers::PARK;
use super::super::warm_sim::{SUFFIX_LIMITS, first_write, predecessor_session, tick};
use super::{Answer, hole, reads_of};

/// `COUNT` counts the objects the tenure publishes ahead of its checkpoint.
const COUNT: u8 = 4;
/// `NAMED` is the object the acknowledged change names.
const NAMED: u8 = 2;
/// `NEW` is the object whose first publication follows the checkpoint under [`Change::Inserted`].
const NEW: u8 = COUNT + 1;
/// `KINDS` lists the device kinds each history runs on.
const KINDS: [DeviceKind; 3] = [DeviceKind::Hdd, DeviceKind::Ebs, DeviceKind::Nvme];

/// `first` returns object `n`'s first publication as a read delivers it: four metadata bytes, then the body.
fn first(n: u8) -> Vec<u8> {
    [&key(n)[..4], &[n; 40][..]].concat()
}

/// `second` returns the named object's second publication, whose body differs from the first at every byte.
fn second() -> Vec<u8> {
    [&key(NAMED)[..4], &[!NAMED; 40][..]].concat()
}

/// `Change` identifies the acknowledged change whose record block `r` holds alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// A second publication of the key: one REPLACE.
    Replaced,
    /// An eviction of the key's entry: one REMOVE, which leaves coverage unchanged.
    Evicted,
    /// An INVALIDATE of the key whose coverage page is committed: one REMOVE beside the page's interval.
    Invalidated,
    /// A first publication of [`NEW`], which the checkpoint does not hold: one INSERT.
    Inserted,
}

impl Change {
    /// `object` returns the object the change names.
    fn object(self) -> u8 {
        match self {
            Self::Inserted => NEW,
            Self::Replaced | Self::Evicted | Self::Invalidated => NAMED,
        }
    }

    /// `left` returns what the change's object answers once the change's record is applied.
    fn left(self) -> Answer {
        match self {
            Self::Replaced => Answer::Bytes(second()),
            Self::Evicted | Self::Invalidated => Answer::Missing,
            Self::Inserted => Answer::Bytes(first(NEW)),
        }
    }
}

/// `Loss` identifies what becomes of block `r` between the tenure and the starts behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    /// The block's unit holds the bytes its place held ahead of the completed write.
    OlderBytes,
    /// The medium keeps the block whole and the device fails every read of its unit.
    ReadFails,
    /// The block's last sector is inverted at rest, which fails the chunk checksum.
    ChecksumFails,
    /// The device holds the block's write unmoved through the tenure's loss, so no completion exists.
    NeverLanded,
    /// The unit holds its place's older bytes at the first start, whose tenure closes the suffix's end over the
    /// block in the store and records a suffix of its own. The medium then holds the block whole again, and the
    /// device fails every read of its unit at each later start.
    OlderThenUnread,
}

/// `Opening` identifies how a start behind the tenure takes the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opening {
    /// The owner restarts on its own record.
    Restart,
    /// The named standby takes the volume over.
    Takeover,
}

/// `Started` holds what one start behind the tenure showed.
#[derive(Debug)]
struct Started {
    opening: Opening,
    outcome: MetadataOutcome,
    /// `damage`, `tails` and `unread` are the warm report's counts of suffixes whose first hole is damage, of
    /// suffixes whose first hole ends the unflushed tail, and of suffix blocks the load left unread.
    damage: u32,
    tails: u32,
    unread: u64,
    /// `reads` counts the read submissions that held block `r`'s unit.
    reads: usize,
    /// `hole` is the replay's `open` error for the bytes block `r`'s unit holds at rest behind the load.
    hole: Option<BlockHole>,
    /// `admits` is whether the start's fencing admits a FILL of the named key's version 0.
    admits: bool,
    /// `answers` holds each object's lookup and read, and is empty where the start did not go live.
    answers: Vec<(u8, Answer)>,
}

impl Started {
    /// `told` is whether the start said that a block of the suffix is missing.
    fn told(&self) -> bool {
        self.outcome != MetadataOutcome::Open || self.damage > 0
    }

    /// `answered` returns the answer for object `n`, or `None` where the start did not go live.
    fn answered(&self, n: u8) -> Option<&Answer> {
        let found = self.answers.iter().find(|(object, _)| *object == n);
        found.map(|(_, answer)| answer)
    }

    /// `keeps` is whether the start keeps the record of a completed block: it told the loss, or the object of
    /// `change` answers as the change left it, each other published object answers with its first publication
    /// and [`NEW`], where the tenure never published it, answers `Missing`.
    fn keeps(&self, change: Change) -> bool {
        let kept = |n: u8| {
            let left = match n {
                n if n == change.object() => change.left(),
                NEW => Answer::Missing,
                n => Answer::Bytes(first(n)),
            };
            self.answered(n) == Some(&left)
        };
        self.told() || (1..=NEW).all(kept)
    }
}

/// `log_words` returns the suffix log's head LSN, its durable prefix and whether it holds no record.
fn log_words(storage: &Storage<TestPlatform>) -> (u64, u64, bool) {
    let pool = storage.pool();
    let capture = pool
        .capture_lock()
        .expect("the capture mutex is free between ticks");
    let log = &capture.suffix;
    (log.head(), log.durable(), log.idle())
}

/// `settle` ticks until the suffix log holds no record and the journal cell holds no block's command.
fn settle<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>) {
    for _ in 0..256 {
        if log_words(storage).2 && dev.volume.metadata.delta.is_none() {
            return;
        }
        tick(&mut dev.volume, &dev.control);
    }
    panic!("premise: the suffix drains");
}

/// `serve_fills` services both index shards' fill tables, so a departed fill frees its row.
fn serve_fills(storage: &Storage<TestPlatform>) {
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
            .expect("premise: the fill tables are serviced");
    }
}

/// `delivered` is whether the device handed the volume the completion of `token`.
fn delivered(control: &SimControl, token: CommandToken) -> bool {
    let ended = |event: &Captured| matches!(*event, Captured::Delivered { token: ended, .. } if ended == token);
    control.capture().events.iter().any(ended)
}

/// `behind` runs the module's history for `change` and `loss` on a device of `kind` and returns what each of
/// `openings` showed, in order. Each premise is asserted where it forms.
fn behind(change: Change, loss: Loss, kind: DeviceKind, openings: &[Opening]) -> Vec<Started> {
    let set: fn(&mut AttachFacts) = match kind {
        DeviceKind::Hdd => |facts| facts.kind = DeviceKind::Hdd,
        DeviceKind::Ebs => |facts| facts.kind = DeviceKind::Ebs,
        DeviceKind::Nvme => |facts| facts.kind = DeviceKind::Nvme,
    };
    let _kind = OfKind::hold(set);
    let storage = storage(1);
    let buffers = crate::storage::volume_fixture::arena_with(4, 9);
    let mut dev = cold(&storage, &buffers);
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let open = (SUFFIX_LIMITS, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
    let media = dev.control.shared_media();
    let mut id = None;
    for n in 1..=COUNT {
        let lease = publish(&storage, &mut dev, &key(n), &[n; 40])
            .expect("premise: each object's first publication is acknowledged");
        id = id.or((n == NAMED).then(|| lease.id()));
        drop(lease);
        serve_fills(&storage);
        settle(&storage, &mut dev);
    }
    let id = id.expect("the named object is among the published ones");
    let (cut, ..) = log_words(&storage);
    let (dev_volume, dev_control) = (&mut dev.volume, &dev.control);
    let (pass, entries, named) =
        checkpointed(&storage, dev_volume, dev_control, shard(), None, Some(9));
    finish(&storage, pass).expect("premise: the checkpoint's pass ends");
    settle(&storage, &mut dev);
    let (r, durable, idle) = log_words(&storage);
    assert!(
        entries.len() == usize::from(COUNT) && (r, durable, idle) == (cut, cut, true),
        "premise: the checkpoint holds every first publication, its cut is the log's head r, every block below r \
         is durable and block r holds no record: cut {cut}, head {r}, durable {durable}, idle {idle}"
    );
    let certified = Suffix {
        certified: r,
        ..own
    };
    let records = shard_store_with(named, false, 4, (cut, &[certified]));
    let at = block_unit(r) as usize * IO_UNIT;
    let older = media.borrow()[at..at + IO_UNIT].to_vec();

    match change {
        Change::Inserted => {
            let inserted = publish(&storage, &mut dev, &key(NEW), &[NEW; 40]);
            drop(inserted.expect("premise: the first publication is acknowledged"));
            serve_fills(&storage);
        }
        Change::Replaced => {
            let replaced = publish(&storage, &mut dev, &key(NAMED), &[!NAMED; 40]);
            drop(replaced.expect("premise: the second publication is acknowledged"));
            serve_fills(&storage);
        }
        Change::Evicted => {
            // Leases keep the other objects resident, so the hand's victim is the named one.
            let mut reader = storage.register().expect("a registration");
            let held: Vec<_> = (1..=COUNT)
                .filter(|n| *n != NAMED)
                .map(|n| lookup(&mut reader, &key(n), 4).expect("premise: the object is resident"))
                .collect();
            let victim = (0..64).find_map(|_| {
                let step = storage.evict_step(&mut generous(), |_, _| true).unwrap();
                match step.commit {
                    Some(Commit::Evicted { victim, .. }) => Some(victim),
                    _ => None,
                }
            });
            assert_eq!(
                victim,
                Some(id),
                "premise: the eviction takes the named object's entry"
            );
            drop(held);
        }
        Change::Invalidated => {
            let ended = storage.invalidate(&key(NAMED), 4, &mut WorkBudget::new(1 << 20));
            assert_eq!(
                ended.unwrap().removed.map(|(gone, _)| gone),
                Some(id),
                "premise: the storage call of the INVALIDATE takes the named object's entry"
            );
            acknowledged_invalidation(&records, key(NAMED));
        }
    }
    let (head, durable, idle) = log_words(&storage);
    assert!(
        (head, durable, idle) == (r, r, false),
        "premise: the acknowledged change's record stands in the log's open block r, which no command wrote: \
         head {head}, durable {durable}, idle {idle}, r {r}"
    );
    let token = first_write(&mut dev, r).expect("premise: the writer submits block r's write");
    if loss == Loss::NeverLanded {
        dev.control.hold(token);
        for _ in 0..8 {
            tick(&mut dev.volume, &dev.control);
        }
        let (_, durable, _) = log_words(&storage);
        let word = dev.volume.journal_words.prefix.load(Ordering::Acquire);
        let held = dev.control.held();
        let unmoved =
            matches!(held.as_slice(), [command] if command.token == token && !command.moved);
        assert!(
            unmoved && !delivered(&dev.control, token) && (durable, word) == (r, r),
            "premise: at the loss the device holds block r's write unmoved, it delivered no completion of it and \
             the durable prefix and the prefix word stay at r: durable {durable}, word {word}, r {r}, {held:?}"
        );
    } else {
        settle(&storage, &mut dev);
        let (head, durable, idle) = log_words(&storage);
        let word = dev.volume.journal_words.prefix.load(Ordering::Acquire);
        let held = block_records_at(&media.borrow(), block_unit(r) as usize, session, r);
        let recorded = matches!(
            (change, &held[..]),
            (Change::Replaced, [Record::Replace { .. }])
                | (Change::Inserted, [Record::Insert(_)])
                | (
                    Change::Evicted | Change::Invalidated,
                    [Record::Remove { .. }]
                )
        );
        assert!(
            delivered(&dev.control, token)
                && (head, durable, word, idle) == (r + 1, r + 1, r + 1, true)
                && recorded,
            "premise: the device delivered the completion of block r's write, the durable prefix and the prefix \
             word passed r, and block r on the medium holds the change's record alone: head {head}, durable \
             {durable}, word {word}, idle {idle}, r {r}, {held:?}"
        );
        assert!(
            dev.control.held().is_empty(),
            "premise: the device holds no command of the tenure at its loss"
        );
    }

    // The tenure is lost with its host, and the medium then gives what the row's loss names.
    drop(dev);
    let whole = media.borrow()[at..at + IO_UNIT].to_vec();
    {
        let mut medium = media.borrow_mut();
        match loss {
            Loss::OlderBytes | Loss::OlderThenUnread => {
                medium[at..at + IO_UNIT].copy_from_slice(&older);
            }
            Loss::ChecksumFails => {
                let last = &mut medium[at + IO_UNIT - SECTOR..at + IO_UNIT];
                last.iter_mut().for_each(|byte| *byte = !*byte);
            }
            Loss::ReadFails => {}
            Loss::NeverLanded => assert!(
                medium[at..at + IO_UNIT] == older[..],
                "premise: the unit of block r holds the bytes its place held ahead of the write"
            ),
        }
    }
    let block = (session, r);
    let mut starts = Vec::new();
    for (nth, opening) in openings.iter().enumerate() {
        let (fails, closes) = match loss {
            Loss::ReadFails => (true, false),
            Loss::OlderThenUnread if nth == 0 => (false, true),
            Loss::OlderThenUnread => {
                media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&whole);
                (true, false)
            }
            Loss::OlderBytes | Loss::ChecksumFails | Loss::NeverLanded => (false, false),
        };
        starts.push(start(*opening, (&records, &media), block, (fails, closes)));
    }
    starts
}

/// `start` takes the volume as `opening` says over `records` and `media`, loads warm and, where the load ends
/// `Open`, goes live and reads every object. With `fails`, the device fails each read of the unit of `block`,
/// the suffix block of that session and LSN. With `closes`, the start's tenure then certifies the predecessor
/// ends its load raised and records its own suffix behind them in the store, through the checked opening.
fn start(
    opening: Opening,
    (records, media): (&Shared, &Media),
    (session, r): (u64, u64),
    (fails, closes): (bool, bool),
) -> Started {
    let bounds = bounds_of(limits());
    let (own, (authority, fencing)) = match opening {
        Opening::Restart => {
            let mut card = restart_tests::Card::new();
            let taken = restart_tests::restart()
                .run(&mut client(records), &restart_tests::sample(), &mut card)
                .unwrap_or_else(|refused| panic!("premise: the restart: {:?}", refused.check));
            let own = taken.fenced().own();
            let restarted = ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
            (own, restarted)
        }
        Opening::Takeover => {
            let reservation = a_holds_c_registered();
            let mut card = Card::new(c_pair(), &reservation);
            fence_owner(records);
            let taken = takeover_of(records, c_host())
                .run(&mut client(records), &stored_c(), &mut card)
                .expect("premise: the takeover");
            let own = taken.fenced().own();
            let restarted = ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
            (own, restarted)
        }
    };
    let reader = authority.session().get();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, media, authority, own);
    let at = u64::from(block_unit(r)) * IO_UNIT as u64;
    let mut judged = 0;
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        // A read stands submitted from the poll that sends it to the tick that executes it.
        let events = control.capture().events;
        for event in &events[judged..] {
            if let Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } = event
                && fails
                && device.start() <= at
                && at < device.end()
            {
                control.fault(*token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
        }
        judged = events.len();
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let warm = volume.recovery_report().warm;
    let live = outcome == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let mut answers = Vec::new();
    if live {
        let mut registered = storage.register().expect("a registration");
        for n in 1..=NEW {
            let answer = match lookup(&mut registered, &key(n), 4) {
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
    if closes {
        let ends = volume
            .certified()
            .expect("premise: the start's load committed");
        let mut host = client(records);
        let read = host.read::<ShardRecord>(StoreKey::Shard(shard())).unwrap();
        let mut possible = PossiblyNamed::new((shard(), reader), layout(), read.value().checkpoint);
        let step = SuffixBounds::least_region();
        let bounds = SuffixBounds {
            limits: SUFFIX_LIMITS,
            step,
            margin: step - 1,
        };
        let target = Own::of(read.value());
        let log = (&storage, &ends);
        let (read, opened) = open_loaded(&mut host, &mut possible, (read, target), log, bounds)
            .0
            .expect(
                "premise: the start's tenure records its suffix under bounds its admission takes",
            );
        let chain = read.value().ancestry.as_slice();
        let closed = matches!(
            chain,
            [lost, own] if (lost.session, lost.certified) == (session, r) && own.session == reader
        );
        assert!(
            opened && closed,
            "premise: the store record closes the lost tenure's suffix at its certified end r, the block's own \
             LSN, behind a suffix of the start's tenure, whose log opened: r {r}, {chain:?}"
        );
    }
    PARK.with(|park| park.set(false));
    Started {
        opening,
        outcome,
        damage: warm.suffix_damage,
        tails: warm.suffix_tails,
        unread: warm.suffix_unread,
        reads: reads_of(&control, r),
        hole: hole(media, (session, r), reader),
        admits: fencing.admits(&key(NAMED), CacheVersion(0)),
        answers,
    }
}

/// `RESTART` and `TAKEOVER` are the two rows of one start behind the tenure.
const RESTART: &[Opening] = &[Opening::Restart];
const TAKEOVER: &[Opening] = &[Opening::Takeover];

/// `unkept` runs `change` under `loss` on each kind for each row of `rows`, and returns one line for each start
/// that did not keep the record of the completed block ([`Started::keeps`]).
///
/// # Panics
///
/// Where a row's first start did not read block `r`'s unit, or the unit at rest does not give the check the
/// row's loss names.
fn unkept(change: Change, loss: Loss, rows: &[&[Opening]]) -> Vec<String> {
    let mut lines = Vec::new();
    for kind in KINDS {
        for openings in rows {
            let starts = behind(change, loss, kind, openings);
            let read_as = matches!(
                (loss, starts[0].hole),
                (
                    Loss::OlderBytes | Loss::NeverLanded | Loss::OlderThenUnread,
                    Some(BlockHole::Header(_))
                ) | (Loss::ChecksumFails, Some(BlockHole::Chunk))
                    | (Loss::ReadFails, None)
            );
            assert!(
                read_as && starts[0].reads >= 1,
                "premise, {change:?} {loss:?} {kind}: the first start read block r's unit, whose bytes at rest \
                 give the check of the row's loss: {starts:?}"
            );
            for (nth, seen) in starts.iter().enumerate() {
                if !seen.keeps(change) {
                    lines.push(format!(
                        "{kind}, start {} of {openings:?}: the block of the acknowledged {change:?} was completed \
                         and the writer took its completion; behind {loss:?} the start opened with no word of \
                         it and object {} answers {:?}, where the record left {:?}: {seen:?}",
                        nth + 1,
                        change.object(),
                        seen.answered(change.object()),
                        change.left(),
                    ));
                }
            }
        }
    }
    lines
}

#[test]
fn an_acknowledged_replacement_whose_completed_block_reads_as_its_places_older_bytes_is_found_or_told_at_the_next_start()
 {
    let lost = unkept(Change::Replaced, Loss::OlderBytes, &[RESTART, TAKEOVER]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

#[test]
fn an_acknowledged_replacement_whose_completed_block_fails_every_read_is_found_or_told_at_the_next_start()
 {
    let lost = unkept(Change::Replaced, Loss::ReadFails, &[RESTART, TAKEOVER]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

#[test]
fn an_acknowledged_replacement_whose_completed_block_fails_its_checksum_is_found_or_told_at_the_next_start()
 {
    let lost = unkept(Change::Replaced, Loss::ChecksumFails, &[RESTART, TAKEOVER]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

#[test]
fn an_eviction_whose_completed_block_reads_as_its_places_older_bytes_is_found_or_told_at_the_next_start()
 {
    let lost = unkept(Change::Evicted, Loss::OlderBytes, &[RESTART, TAKEOVER]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

/// The REMOVE of an acknowledged INVALIDATE rests on its committed coverage page beside its block: behind the
/// block's loss the key answers `Missing`, and the start's fencing admits no FILL of the covered version.
#[test]
fn an_acknowledged_invalidate_whose_completed_block_reads_as_its_places_older_bytes_keeps_its_version_out_at_the_next_start()
 {
    let rows = [RESTART, TAKEOVER];
    let lost = unkept(Change::Invalidated, Loss::OlderBytes, &rows);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
    for kind in KINDS {
        for openings in rows {
            let starts = behind(Change::Invalidated, Loss::OlderBytes, kind, openings);
            assert!(
                starts.iter().all(|seen| !seen.admits),
                "{kind}: a start behind the lost block admits a FILL of the invalidated version: {starts:?}"
            );
        }
    }
}

/// Two restarts in a row behind the lost block: the second start reads the same record and the same unit, and
/// it keeps the record of the completed block as the first one does.
#[test]
fn an_acknowledged_replacement_whose_completed_block_reads_as_its_places_older_bytes_is_found_or_told_at_two_starts_in_a_row()
 {
    let twice: &[Opening] = &[Opening::Restart, Opening::Restart];
    let lost = unkept(Change::Replaced, Loss::OlderBytes, &[twice]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

#[test]
fn a_first_publication_whose_completed_block_reads_as_its_places_older_bytes_is_found_or_told_at_the_next_start()
 {
    let lost = unkept(Change::Inserted, Loss::OlderBytes, &[RESTART, TAKEOVER]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

/// The first restart takes the block for the tail and its tenure closes the lost tenure's end over it. At the
/// second restart the medium holds the block whole and the device fails every read of its unit: that start, too,
/// finds the record or says that a block is missing.
#[test]
fn an_acknowledged_replacement_whose_completed_block_fails_every_read_behind_a_closed_end_is_found_or_told_at_the_later_start()
 {
    let twice: &[Opening] = &[Opening::Restart, Opening::Restart];
    let lost = unkept(Change::Replaced, Loss::OlderThenUnread, &[twice]);
    assert!(
        lost.is_empty(),
        "the record of a completed block is lost with no word: {lost:#?}"
    );
}

/// The control. The device never moved a byte of block `r`'s write and delivered no completion, so the record
/// binds no start: each start opens with no word of damage, the named key answers with its first publication,
/// and each other object answers with its own.
#[test]
fn an_acknowledged_replacement_whose_block_never_landed_binds_no_start_which_opens_with_the_first_publication()
 {
    for kind in KINDS {
        for openings in [RESTART, TAKEOVER] {
            let starts = behind(Change::Replaced, Loss::NeverLanded, kind, openings);
            let seen = &starts[0];
            assert!(
                seen.reads >= 1 && matches!(seen.hole, Some(BlockHole::Header(_))),
                "premise, {kind}: the start read block r's unit, which holds no block of the suffix: {seen:?}"
            );
            let mut answers: Vec<_> = (1..=COUNT).map(|n| (n, Answer::Bytes(first(n)))).collect();
            answers.push((NEW, Answer::Missing));
            assert!(
                !seen.told() && (seen.tails, seen.unread) == (1, 0) && seen.answers == answers,
                "{kind}: the start behind a block that never landed opens at the tail with every first \
                 publication: {seen:?}"
            );
        }
    }
}
