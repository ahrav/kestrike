//! Histories of a start over the suffix of a lost owner C, by what the shard record holds behind that suffix.
//!
//! C takes the shard over from A, publishes a fill in block 0 and certifies its suffix to [`END`]. One block at or
//! above the end then holds C's changes: a fill, the REMOVE of an INVALIDATE that C acknowledged on its coverage
//! page, and a REPLACE. Each block beside it holds one fill. D's tenure follows as the arm's [`Behind`] names, and
//! the judged start reads the arm's block whole, unreadable or with two different images. A client's GETs of every
//! object show what the start serves.
//!
//! | The block | Behind the suffix | The start | Case |
//! |---|---|---|---|
//! | at the end or two above it, in each state | D's suffix, opened warm | opens, applies nothing of it | [`a_later_start_serves_nothing_at_or_above_the_end_another_session_closed`] |
//! | at the end, in each state | D's suffix, opened cold, or with no block | opens, applies nothing of it | [`a_later_start_serves_nothing_at_or_above_the_end_another_session_closed`] |
//! | just below the end, unreadable or disputed | D's suffix | holds | [`a_later_start_holds_on_a_block_below_the_end_another_session_closed`] |
//! | at the end, unreadable | C's own extension, D's held start, D's start with no suffix | holds | [`a_start_holds_on_an_unreadable_block_at_an_end_no_other_session_closed`] |
//! | at the end or just below it, unreadable in a command of two blocks | D's start with no suffix | holds on both blocks of the command | [`control_over_a_suffix_no_other_session_closed_one_read_holds_the_blocks_below_and_at_the_end`] |
//! | at the end, unwritten or disputed | nothing | the unwritten tail opens, the disputed block holds | [`a_start_over_the_last_suffix_takes_an_unwritten_block_for_the_tail_and_holds_on_a_disputed_one`] |
//! | at the end, whole, written by the deposed C while nobody holds | D's suffix, opened warm | opens, applies nothing of it | [`a_later_start_applies_no_block_a_deposed_owner_wrote_at_the_end_its_successor_closed`] |
//!
//! Each case runs the owner's restart and the standby's takeover. The stage's driver states reservation limits
//! and no single reach, so a kind of single reach has its rows in `storage::volume::suffix_closed_end_tests`, which
//! also names the rows that arise on no volume.

use super::readmitted::{
    Hits, Tenured, fill_as, firsts, hold_to, loaded, read_sweep, relabelled, restart_of, rule_of,
    told,
};
use super::*;
use crate::failover::records::{CoveragePage, SuccessorRule};
use crate::storage::DeviceRange;
use crate::storage::checkpoint::{
    PossiblyNamed, SuffixBounds, WriteRefused, certify, reserve_unbound,
};
use crate::storage::device::sim::Captured;
use crate::storage::store::StoreError;
use crate::storage::store_tests::plant_page;
use crate::storage::volume_fixture::MAINTENANCE_LEN;
use crate::storage::warm_sim::{Manifest, block_unit, layout, manifest};

/// `END` is the certified end of C's suffix, and `BLOCKS` its reserved end.
const END: u64 = 1;
const BLOCKS: u64 = 4;
/// D's suffix reserves `LATER_BLOCKS` blocks behind C's.
const LATER_BLOCKS: u64 = 2;

/// The objects of A's checkpoint: C replaces the first and invalidates the second.
const CUT: u8 = 4;
const REPLACED: u8 = 1;
const INVALIDATED: u8 = 2;
/// C's fill in block 0, its fill beside its other changes, and the fills of the blocks beside those.
const BELOW: u8 = 5;
const FILLED: u8 = 9;
const BESIDE: [u8; 2] = [10, 11];
/// D's fill.
const LATER_FILL: u8 = 6;

/// `Path` names how the judged start takes its tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Path {
    /// The host the record names owner restarts.
    Restart,
    /// A host the reconciler designates standby takes the shard over.
    Takeover,
}

/// `State` names what the reads of one block return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Whole,
    /// The device fails every command that covers the block.
    Unreadable,
    /// The first read returns every byte XORed with `0x5A`, and a later read the block's bytes.
    Disputed,
    /// The block and those behind it hold zeros.
    Unwritten,
}

/// `Behind` names what stands behind C's suffix at the judged start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// D loads warm over the unwritten blocks, certifies C's suffix to `END`, records its suffix and fills.
    Warm,
    /// D attaches cold, records its suffix and fills.
    Cold,
    /// D loads warm as in `Warm` and records a suffix it writes no block of.
    Empty,
    /// C extended its suffix by two blocks, and D never started.
    SameSession,
    /// D's load held on the unreadable block at `END`.
    Held,
    /// D loads warm and records no suffix.
    NoSuffix,
    /// D never started.
    Nothing,
}

/// One arm: the block at `at` reads as `state` at the judged start, whose reads span `buffer` bytes at least.
#[derive(Debug, Clone, Copy)]
struct Arm {
    path: Path,
    behind: Behind,
    at: u64,
    state: State,
    buffer: u32,
}

/// What the judged start shows.
#[derive(Debug)]
struct Shown {
    tenured: Tenured,
    /// `commands` groups LSNs from C's suffix by the start's read commands in submission order.
    commands: Vec<Vec<u64>>,
    /// The device's write commands and the store's write requests from the tenure's fence to the load's end.
    wrote: (usize, u64),
    /// The record's manifest and the media's metadata prefix at the tenure's fence and behind the load.
    evidence: [(Manifest, Vec<u8>); 2],
}

/// The history an arm ran.
struct Ran {
    world: World,
    shown: Shown,
    /// The cut's objects and C's first fill whose slot or payload unit D's fill took.
    displaced: Vec<u8>,
}

/// The slot and the device unit of object `n`'s entry in the tenure's index.
pub(super) fn placed(serving: &Serving<'_>, n: u8) -> Option<(usize, u64)> {
    let (_, _, fingerprint) = serving.storage.fingerprint_of(&object_key(n))?;
    let mut facts = Vec::new();
    (serving.storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    let mut slots = facts.iter().enumerate();
    let found = slots.find(|(_, fact)| fact.resident && fact.fingerprint == fingerprint);
    found.map(|(slot, fact)| (slot, fact.device_unit))
}

fn holds_block(read: &DeviceRange, lsn: u64) -> bool {
    let unit = u64::from(block_unit(lsn)) * IO_UNIT as u64;
    read.start() <= unit && unit < read.end()
}

fn lands(world: &World, from: u64, blocks: &[Vec<u8>]) {
    for (lsn, bytes) in (from..).zip(blocks) {
        world.land(block_unit(lsn), bytes);
    }
}

/// The tenure's records so far fill one block, which ends at `end`.
pub(super) fn seals(c: &mut Serving<'_>, end: u64) {
    c.capture_pass();
    c.run_until_quiet();
    let durable = c.storage.with_suffix(|log| log.durable());
    assert_eq!(durable, Ok(end), "premise: C's records fill one block");
}

/// C certifies its suffix to `END`, or extends it to `end` blocks when `end` is given.
pub(super) fn rewrites_suffix(world: &World, c: &Serving<'_>, end: Option<u64>) {
    let mut client = store_client(&world.records);
    let key = crate::storage::store::Key::Shard(c.shard);
    let read = (client.read::<ShardRecord>(key)).expect("premise: the record reads");
    let session = crate::net::ownership::session_of(c.tenure.g as u32, c.tenure.a as u32);
    let mut possible = PossiblyNamed::new((c.shard, session), layout(), read.value().checkpoint);
    let own = crate::failover::retire::Target::of(read.value());
    let written = match end {
        None => certify(&mut client, &mut possible, (&read, own), END),
        Some(end) => {
            let suffix = *(read.value().ancestry.as_slice().last()).expect("premise: C's suffix");
            let longer = crate::failover::records::Suffix { end, ..suffix };
            reserve_unbound(&mut client, &mut possible, (&read, own), longer)
        }
    };
    written.expect("premise: the store takes C's write of its suffix");
}

/// C's fill, its acknowledged INVALIDATE and its REPLACE.
fn changes(world: &mut World, c: &mut Serving<'_>) {
    assert!(c.fill(world, FILLED), "premise: C publishes the fill");
    let held = hold_to(c, INVALIDATED, 0);
    assert_eq!(held, Ok(true), "premise: C holds the INVALIDATE");
    let mut client = store_client(&world.records);
    let acknowledged = publish(world, c, INVALIDATED, &mut client);
    assert!(acknowledged, "premise: C acknowledges the INVALIDATE");
    let label = relabelled(REPLACED, 1);
    let replaced = fill_as(world, c, REPLACED, 1, label);
    assert!(replaced, "premise: C publishes the replacement");
}

/// C loads warm, records a suffix of `BLOCKS` blocks and fills `BELOW` in block 0. Returns that fill's place.
fn opens(world: &mut World, c: &mut Serving<'_>, outcome: MetadataOutcome) -> (usize, u64) {
    assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
    let bounds = SuffixBounds {
        step: BLOCKS,
        ..suffix_bounds()
    };
    let opened = c.open_suffix_under_refused_bounds(&world.records, bounds);
    assert!(opened, "premise: C's suffix opens");
    assert!(c.fill(world, BELOW), "premise: C publishes its first fill");
    seals(c, END);
    assert!(
        world.join_fill(c, BELOW),
        "premise: the first fill is resident"
    );
    assert_eq!(
        c.read_all(world),
        [1, 2, 3, 4, BELOW],
        "premise: C serves the cut and its first fill"
    );
    placed(c, BELOW).expect("premise: the first fill has its place")
}

/// The reads of one of C's blocks at a start's bootstrap.
struct Reads {
    at: u64,
    state: State,
    rest: Vec<u8>,
    /// The count of the device's captured events whose reads already took their fault.
    faulted: usize,
}

impl Reads {
    fn of(world: &World, at: u64, state: State) -> Self {
        Self {
            at,
            state,
            rest: world.unit(block_unit(at)),
            faulted: 0,
        }
    }

    /// One round of `serving`'s bootstrap, with what the submitted reads of the block return set ahead of it. The
    /// media hold the block's bytes again behind it.
    fn round(&mut self, world: &World, serving: &mut Serving<'_>) {
        let events = serving.control.capture().events;
        let covers = |event: &Captured| match event {
            Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } => holds_block(device, self.at).then_some(*token),
            _ => None,
        };
        match self.state {
            State::Whole | State::Unwritten => {}
            State::Unreadable => {
                for token in events[self.faulted..].iter().filter_map(covers) {
                    let failed = Fault::Status(DeviceStatus::Kernel(-5));
                    serving.control.fault(token, failed);
                }
                self.faulted = events.len();
            }
            State::Disputed if events.iter().filter_map(covers).count() == 1 => {
                let wrong: Vec<u8> = self.rest.iter().map(|byte| byte ^ 0x5A).collect();
                world.land(block_unit(self.at), &wrong);
            }
            State::Disputed => {}
        }
        serving.step();
        world.land(block_unit(self.at), &self.rest);
    }
}

/// `serve` with the bootstrap's reads of the block at `at` returning `state`.
fn serve_reading<R>(
    world: &mut World,
    (taken, source): (Restarted, Source),
    (at, state): (u64, State),
    body: impl for<'w> FnOnce(&mut World, &mut Serving<'w>, MetadataOutcome) -> R,
) -> R {
    let mut reads = Reads::of(world, at, state);
    let round = |world: &mut World, serving: &mut Serving<'_>| reads.round(world, serving);
    serve_rounds(world, taken, source, round, body)
}

/// The next owner's tenure: `host` restarts where the record names it owner, and takes the shard over otherwise.
pub(super) fn tenure(world: &World, host: Host) -> Restarted {
    if restart_tests::shard_now(&world.records).owner == host {
        let (restarted, _) = restart_of(world, host);
        return restarted.unwrap_or_else(|refused| panic!("premise: the restart: {refused:?}"));
    }
    let (taken, _) = world.takeover(host);
    taken.unwrap_or_else(|refused| panic!("premise: the takeover: {refused:?}"))
}

impl Arm {
    /// The record's ancestry the judged start reads, as `(certified, end)` of each suffix.
    fn recorded(self) -> &'static [(u64, u64)] {
        match self.behind {
            Behind::Warm | Behind::Cold | Behind::Empty => {
                &[(END, BLOCKS), (BLOCKS, BLOCKS + LATER_BLOCKS)]
            }
            Behind::SameSession => &[(END, BLOCKS + 2)],
            Behind::Held | Behind::NoSuffix | Behind::Nothing => &[(END, BLOCKS)],
        }
    }

    /// C's tenure. Returns its blocks from `END` on and the place of its first fill.
    fn predecessor(self, world: &mut World) -> (Vec<Vec<u8>>, (usize, u64)) {
        let taken = tenure(world, c_host());
        let place = serve(world, taken, Source::Named, |world, c, outcome| {
            let place = opens(world, c, outcome);
            if !matches!(self.behind, Behind::Warm | Behind::Empty) {
                rewrites_suffix(world, c, None);
            }
            let mut beside = BESIDE.into_iter();
            for lsn in END..BLOCKS {
                if lsn == self.at.max(END) {
                    changes(world, c);
                } else {
                    let n = beside.next().expect("two blocks stand beside the changes");
                    assert!(c.fill(world, n), "premise: C publishes fill {n}");
                }
                seals(c, lsn + 1);
            }
            if self.behind == Behind::SameSession {
                rewrites_suffix(world, c, Some(BLOCKS + 2));
            }
            place
        });
        let blocks = (END..BLOCKS).map(|lsn| world.unit(block_unit(lsn)));
        (blocks.collect(), place)
    }

    /// D's tenure. Returns the place of D's fill.
    fn successor(self, world: &mut World) -> Option<(usize, u64)> {
        let (source, state) = match self.behind {
            Behind::Cold => (Source::Cold, State::Whole),
            Behind::Held => (Source::Named, State::Unreadable),
            _ => (Source::Named, State::Whole),
        };
        world.designate_fresh();
        let taken = tenure(world, d_host());
        serve_reading(world, (taken, source), (END, state), |world, d, outcome| {
            let held = MetadataOutcome::Unloadable(LoadRefusal::Unreadable);
            let ended = if self.behind == Behind::Held {
                held
            } else {
                MetadataOutcome::Open
            };
            assert_eq!(outcome, ended, "premise, {self:?}: D's load");
            if self.behind == Behind::Held {
                return None;
            }
            d.read_all(world);
            if self.behind == Behind::NoSuffix {
                return None;
            }
            let bounds = SuffixBounds {
                step: LATER_BLOCKS,
                ..suffix_bounds()
            };
            let opened = match self.behind {
                Behind::Cold => {
                    let ends = d.planted_ends(&world.records);
                    d.opened(&world.records, bounds, &ends, false).unwrap()
                }
                _ => d.open_suffix_under_refused_bounds(&world.records, bounds),
            };
            assert!(opened, "premise, {self:?}: D's suffix opens");
            if self.behind == Behind::Empty {
                return None;
            }
            assert!(
                d.fill(world, LATER_FILL),
                "premise, {self:?}: D publishes its fill"
            );
            seals(d, BLOCKS + 1);
            assert!(
                world.join_fill(d, LATER_FILL),
                "premise, {self:?}: D's fill is resident"
            );
            placed(d, LATER_FILL)
        })
    }
}

/// The judged start's tenure by `path`, and its sweep of GETs where its load opens.
fn judged_start(world: &mut World, path: Path, (at, state): (u64, State), buffer: u32) -> Shown {
    let owner = restart_tests::shard_now(&world.records).owner;
    let host = match (path, owner == c_host()) {
        (Path::Restart, _) => owner,
        (Path::Takeover, true) => {
            world.designate_fresh();
            d_host()
        }
        (Path::Takeover, false) => {
            let host = restart_tests::host();
            super::cycles::readmit(world, host);
            crate::failover::takeover::tests::designate(&world.records, Some(host));
            host
        }
    };
    let taken = tenure(world, host);
    let requests = restart_tests::writes(&world.records);
    let fenced = world.evidence();
    MAINTENANCE_LEN.with(|len| len.set(buffer));
    let start = (taken, Source::Named);
    let shown = serve_reading(world, start, (at, state), |world, serving, outcome| {
        let reads = serving.control.capture().events.into_iter();
        let reads = reads.filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => Some(device),
            _ => None,
        });
        let reads: Vec<DeviceRange> = reads.collect();
        let asked = buffer.max(IO_UNIT as u32);
        assert_eq!(
            reads.iter().map(DeviceRange::byte_len).max(),
            Some(asked),
            "premise: the start's widest read"
        );
        let held = |read| (0..BLOCKS).filter(|lsn| holds_block(read, *lsn)).collect();
        let commands = reads.iter().map(held);
        let commands = commands.filter(|blocks: &Vec<u64>| !blocks.is_empty());
        let commands = commands.collect();
        let wrote = (
            serving.control.accepted(Operation::Write),
            restart_tests::writes(&world.records) - requests,
        );
        let evidence = [fenced, world.evidence()];
        let mut tenured = loaded(serving, outcome);
        if outcome == MetadataOutcome::Open {
            read_sweep(world, serving, &mut tenured);
        }
        Shown {
            tenured,
            commands,
            wrote,
            evidence,
        }
    });
    MAINTENANCE_LEN.with(|len| len.set(0));
    shown
}

impl Arm {
    fn run(self) -> Ran {
        let mut world = World::new(CUT, false);
        let (blocks, below) = self.predecessor(&mut world);
        let zeros = vec![vec![0; IO_UNIT]; blocks.len()];
        let unwritten = self.state == State::Unwritten;
        if unwritten || matches!(self.behind, Behind::Warm | Behind::Empty) {
            lands(&world, END, &zeros);
        }
        let taken = match self.behind {
            Behind::SameSession | Behind::Nothing => None,
            _ => self.successor(&mut world),
        };
        if !unwritten {
            lands(&world, END, &blocks);
        }
        let recorded = restart_tests::shard_now(&world.records).ancestry;
        let recorded: Vec<(u64, u64)> = (recorded.as_slice().iter())
            .map(|suffix| (suffix.certified, suffix.end))
            .collect();
        assert_eq!(
            recorded,
            self.recorded(),
            "premise, {self:?}: the suffixes the judged start reads"
        );
        let cut = world.a.entries.iter().map(|entry| {
            let n = (1..=CUT).find(|n| object_key(*n) == entry.key);
            let place = (entry.slot(), u64::from(payload_unit(entry)));
            (n.expect("an object of the cut"), place)
        });
        let places = cut.chain([(BELOW, below)]);
        let shares = |place: (usize, u64)| {
            taken.is_some_and(|taken| taken.0 == place.0 || taken.1 == place.1)
        };
        let displaced = (places.filter(|(_, place)| shares(*place))).map(|(n, _)| n);
        let displaced = displaced.collect();
        let shown = judged_start(&mut world, self.path, (self.at, self.state), self.buffer);
        Ran {
            world,
            shown,
            displaced,
        }
    }

    fn opens_without_them(self, stops: (u32, u32)) -> Result<(), String> {
        let ran = self.run();
        let mut served = vec![REPLACED, 3, 4, BELOW];
        if matches!(self.behind, Behind::Warm | Behind::Cold) {
            served.push(LATER_FILL);
        }
        served.retain(|n| !ran.displaced.contains(n));
        let told = |why: &str| {
            let (displaced, start) = (&ran.displaced, told(&ran.shown.tenured));
            format!("{self:?}, displaced {displaced:?}: {why}: {start}")
        };
        opened(&ran.world, &ran.shown, stops, &served).map_err(told)?;
        self.ends_its_reads(&ran.shown).map_err(told)?;
        // The history's rules refuse the cold start itself, over the cut the record still names.
        let ruled = match self.behind {
            Behind::Cold => Err("host loss replaced a retained cut with a cold start".to_string()),
            _ => Ok(()),
        };
        let judged = rule_of(ran.world.judged()).map(drop);
        (judged == ruled)
            .then_some(())
            .ok_or_else(|| told(&format!("the history's rules: {judged:?}")))
    }

    /// A later suffix in the record makes `END` the exclusive upper bound of the start's read commands over C's suffix.
    /// When C's suffix is last in the record and `buffer == TWO_BLOCKS`, the start reads `END - 1` and `END` in one
    /// command.
    fn ends_its_reads(self, shown: &Shown) -> Result<(), &'static str> {
        let at_end = || shown.commands.iter().any(|blocks| blocks.contains(&END));
        let across = || (shown.commands.iter()).any(|blocks| blocks.starts_with(&[END - 1, END]));
        match (self.recorded().len() > 1, self.buffer == TWO_BLOCKS) {
            (true, _) if at_end() => Err("a read command holds the block at the closed end"),
            (false, true) if !across() => {
                Err("no read command holds the blocks below and at the end")
            }
            _ => Ok(()),
        }
    }

    fn holds(self) -> Result<(), String> {
        let Ran { world, shown, .. } = self.run();
        let named = world.checkpoint_named();
        // For a closed suffix, only `END - 1` counts as unread. When C's suffix is last in the record, every block in
        // the failed command counts as unread.
        let blocks = match self.recorded().len() > 1 {
            true => 1,
            false => 1.max(u64::from(self.buffer) / IO_UNIT as u64),
        };
        held(&shown, (blocks, u64::from(self.state == State::Disputed)))
            .and_then(|()| self.ends_its_reads(&shown))
            .and_then(|()| match named == Some(world.a.named) {
                true => Ok(()),
                false => Err("the record names the cut"),
            })
            .map_err(|why| format!("{self:?}: {why}: {}", told(&shown.tenured)))
    }
}

/// Whether the start opened warm with `stops` tails and closed suffixes in its report and no block unread, and its
/// GETs hit `served` under their first labels and miss every other object the history knows.
fn opened(
    world: &World,
    shown: &Shown,
    stops: (u32, u32),
    served: &[u8],
) -> Result<(), &'static str> {
    let warm = shown.tenured.report.warm;
    let checks = [
        (shown.tenured.outcome == MetadataOutcome::Open, "it opens"),
        (
            (warm.suffix_tails, warm.suffix_closed, warm.suffix_damage) == (stops.0, stops.1, 0),
            "its report counts each stop",
        ),
        (
            (warm.suffix_unread, warm.suffix_missed, warm.disputed_blocks) == (0, 0, 0),
            "no block counts unread",
        ),
        (
            warm.installed == served.len() as u64,
            "it installs the served entries",
        ),
        (
            serves(world, &shown.tenured, served),
            "its GETs answer the served objects alone",
        ),
    ];
    let failed = checks.into_iter().find(|(passes, _)| !passes);
    failed.map_or(Ok(()), |(_, why)| Err(why))
}

fn serves(world: &World, tenured: &Tenured, served: &[u8]) -> bool {
    let mut hits: Hits = firsts(served);
    hits.sort_unstable();
    let known = world.objects.iter().map(|object| object.n);
    let mut missed: Vec<u8> = known.filter(|n| !served.contains(n)).collect();
    missed.sort_unstable();
    let [sweep] = tenured.sweeps.as_slice() else {
        return false;
    };
    sweep.hits == hits && sweep.missed == missed && sweep.inexact.is_empty()
}

/// Whether the start held on unread blocks of one command of `blocks` blocks, `disputed` of them by two images, with
/// the record's manifest and the media's prefix kept and no write to the device or the store.
fn held(shown: &Shown, (blocks, disputed): (u64, u64)) -> Result<(), &'static str> {
    let warm = shown.tenured.report.warm;
    let unread = warm.suffix_unread;
    let checks = [
        (
            shown.tenured.outcome == MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            "it ends unreadable",
        ),
        (
            (unread, warm.suffix_missed, warm.disputed_blocks) == (blocks, blocks, disputed),
            "the command's blocks alone count unread",
        ),
        (
            (warm.cause, warm.installed) == (None, 0),
            "it gives no verdict on the saved state and installs nothing",
        ),
        (
            shown.evidence[0] == shown.evidence[1],
            "the record and the prefix keep their bytes",
        ),
        (shown.wrote == (0, 0), "it writes nothing"),
    ];
    let failed = checks.into_iter().find(|(passes, _)| !passes);
    failed.map_or(Ok(()), |(_, why)| Err(why))
}

const PATHS: [Path; 2] = [Path::Restart, Path::Takeover];

/// Maintenance buffers of two units put D's blocks 4 and 5 in one command. A closed suffix's run ends at its
/// certified end, so the start reads C's block 0 alone.
const TWO_BLOCKS: u32 = 2 * IO_UNIT as u32;

/// Runs `judge` over each arm on each path and fails with every arm that `judge` refuses.
fn each(arms: &[(Behind, u64, State, u32)], judge: impl Fn(Arm) -> Result<(), String>) {
    let mut failures = Vec::new();
    for path in PATHS {
        for &(behind, at, state, buffer) in arms {
            let arm = Arm {
                path,
                behind,
                at,
                state,
                buffer,
            };
            failures.extend(judge(arm).err());
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// D's own suffix ends in one block it never wrote, so each load counts that tail beside C's closed suffix.
#[test]
fn a_later_start_serves_nothing_at_or_above_the_end_another_session_closed() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "each arm's later start installs the entries of tenures that reused no slot",
    );
    let mut arms = Vec::new();
    for state in [State::Unreadable, State::Whole, State::Disputed] {
        for (behind, at) in [
            (Behind::Warm, END),
            (Behind::Warm, END + 2),
            (Behind::Cold, END),
            (Behind::Empty, END),
        ] {
            arms.push((behind, at, state, 0));
        }
    }
    arms.push((Behind::Warm, END, State::Unreadable, TWO_BLOCKS));
    each(&arms, |arm| arm.opens_without_them((1, 1)));
}

#[test]
fn a_later_start_holds_on_a_block_below_the_end_another_session_closed() {
    let arms = [
        (Behind::Warm, END - 1, State::Unreadable, 0),
        (Behind::Warm, END - 1, State::Disputed, 0),
        (Behind::Warm, END - 1, State::Unreadable, TWO_BLOCKS),
    ];
    each(&arms, Arm::holds);
}

#[test]
fn a_start_holds_on_an_unreadable_block_at_an_end_no_other_session_closed() {
    let arms = [Behind::SameSession, Behind::Held, Behind::NoSuffix]
        .map(|behind| (behind, END, State::Unreadable, 0));
    each(&arms, Arm::holds);
}

/// C's suffix is last in the record, so the start reads it to its reserved end. With `TWO_BLOCKS`, one command reads
/// `END - 1` and `END`, and its failure leaves both unread.
#[test]
fn control_over_a_suffix_no_other_session_closed_one_read_holds_the_blocks_below_and_at_the_end() {
    let arms = [END - 1, END].map(|at| (Behind::NoSuffix, at, State::Unreadable, TWO_BLOCKS));
    each(&arms, Arm::holds);
}

#[test]
fn a_start_over_the_last_suffix_takes_an_unwritten_block_for_the_tail_and_holds_on_a_disputed_one()
{
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "each arm's later start installs the entries of tenures that reused no slot",
    );
    let unwritten = (Behind::Nothing, END, State::Unwritten, 0);
    each(&[unwritten], |arm| arm.opens_without_them((1, 0)));
    let disputed = (Behind::Nothing, END, State::Disputed, 0);
    each(&[disputed], Arm::holds);
}

/// C stays attached through D's tenure with one fill's record in its open block. D's registration then leaves the
/// shared table with the type at 0, and C's owner removes an object D serves and writes that block at the end D
/// certified. D's pair holds again ahead of the start.
#[test]
fn a_later_start_applies_no_block_a_deposed_owner_wrote_at_the_end_its_successor_closed() {
    let mut failures = Vec::new();
    for path in PATHS {
        let arm = Arm {
            path,
            behind: Behind::Warm,
            at: END,
            state: State::Whole,
            buffer: 0,
        };
        let mut world = World::new(CUT, false);
        let taken = tenure(&world, c_host());
        serve(&mut world, taken, Source::Named, |world, c, outcome| {
            opens(world, c, outcome);
            assert!(c.fill(world, FILLED), "premise: C publishes a fill");
            c.idle_device();
            arm.successor(world);
            let pair = world.fresh.as_ref().expect("D's record").pair();
            let holds = |world: &World, holds: bool| {
                let mut reservation = world.reservation.borrow_mut();
                reservation.entries.retain(|entry| entry.pair != pair);
                if holds {
                    let holder = crate::failover::fresh::tests::registrant(pair, 9, true);
                    reservation.entries.push(holder);
                }
                reservation.rtype = if holds { 2 } else { 0 };
            };
            holds(world, false);
            (c.scripts_conflict, c.detaches) = (false, false);
            let before = world.unit(block_unit(END));
            let held = hold_to(c, REPLACED, 0);
            assert_eq!(held, Ok(true), "premise: C removes an object D serves");
            c.capture_pass();
            c.run_until_quiet();
            assert_ne!(
                world.unit(block_unit(END)),
                before,
                "premise: C's block lands at the end D certified"
            );
            c.scripts_conflict = true;
            holds(world, true);
        });
        let shown = judged_start(&mut world, path, (END, State::Whole), 0);
        let served = [REPLACED, INVALIDATED, 3, 4, BELOW, LATER_FILL];
        let told = |why: &str| format!("{arm:?}: {why}: {}", told(&shown.tenured));
        failures.extend(opened(&world, &shown, (1, 1), &served).map_err(told).err());
        failures.extend(
            rule_of(world.judged_history())
                .map_err(|rule| told(&rule))
                .err(),
        );
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

fn invalidated_above_a_closed_end() -> World {
    let arm = Arm {
        path: Path::Takeover,
        behind: Behind::Empty,
        at: END,
        state: State::Whole,
        buffer: 0,
    };
    let mut world = World::new(CUT, false);
    let (blocks, _) = arm.predecessor(&mut world);
    lands(&world, END, &vec![vec![0; IO_UNIT]; blocks.len()]);
    arm.successor(&mut world);
    lands(&world, END, &blocks);
    world
}

fn start_behind(world: &mut World, path: Path) -> (bool, u64, String) {
    let shown = judged_start(world, path, (END, State::Whole), 0).tenured;
    let warm = shown.report.warm;
    let start = format!("{path:?}: {}", told(&shown));
    let closed = (shown.outcome, warm.suffix_closed);
    assert_eq!(closed, (MetadataOutcome::Open, 1), "premise, {start}");
    let [sweep] = shown.sweeps.as_slice() else {
        panic!("premise, {start}");
    };
    let hit = sweep.hits.iter().any(|(n, _)| *n == INVALIDATED);
    assert_ne!(hit, sweep.missed.contains(&INVALIDATED), "{start}");
    (hit, warm.omitted, start)
}

fn cleared(world: &World) -> (crate::storage::store::Read<CoveragePage>, CoveragePage) {
    let mut client = store_client(&world.records);
    let page = client.read::<CoveragePage>(world.page_key(INVALIDATED));
    let page = page.expect("premise: the coverage page reads");
    let cleared = CoveragePage {
        entries: Vec::new(),
        ..page.value().clone()
    };
    (page, cleared)
}

#[test]
fn an_invalidate_recorded_above_a_closed_end_misses_across_a_restart_and_a_takeover() {
    let mut world = invalidated_above_a_closed_end();
    for path in PATHS {
        let (hit, omitted, start) = start_behind(&mut world, path);
        assert!(!hit, "a GET of the invalidated object misses: {start}");
        assert_eq!(omitted, 1, "the page alone keeps its entry out: {start}");
        let (page, cleared) = cleared(&world);
        let refused = store_client(&world.records).replace(&page, cleared);
        let blocked = StoreError::Successor(SuccessorRule::Blocked);
        assert_eq!(refused.map(drop), Err(blocked), "a write that clears it");
    }
}

#[test]
fn control_with_the_page_cleared_in_the_store_a_start_serves_the_object_an_invalidate_covered() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the start serves the invalidated object from a payload unit that no tenure returned",
    );
    for path in PATHS {
        let mut standing = invalidated_above_a_closed_end();
        let (hit, omitted, start) = start_behind(&mut standing, path);
        assert_eq!(
            (hit, omitted),
            (false, 1),
            "premise: with the page standing the same history misses the invalidated object: {start}"
        );
        let mut world = invalidated_above_a_closed_end();
        let key = world.page_key(INVALIDATED);
        let (_, cleared) = cleared(&world);
        plant_page(&world.records, key, &cleared);
        let (hit, omitted, start) = start_behind(&mut world, path);
        assert_eq!(
            (hit, omitted),
            (true, 0),
            "with the page cleared in the store the invalidated object is served: {start}"
        );
    }
}

#[test]
fn a_successor_that_opens_with_its_predecessors_ends_is_refused_and_opens_with_its_own() {
    let arm = Arm {
        path: Path::Takeover,
        behind: Behind::Warm,
        at: END,
        state: State::Whole,
        buffer: 0,
    };
    let mut world = World::new(CUT, false);
    let (blocks, _) = arm.predecessor(&mut world);
    lands(&world, END, &vec![vec![0; IO_UNIT]; blocks.len()]);
    world.designate_fresh();
    let taken = tenure(&world, d_host());
    let of_d = serve(&mut world, taken, Source::Named, |_, d, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        (d.owner.certified()).expect("premise: D's attach committed")
    });
    assert_eq!(of_d.as_slice().len(), 1, "premise: D's load raises C's end");
    super::cycles::readmit(&mut world, restart_tests::host());
    let host = Some(restart_tests::host());
    crate::failover::takeover::tests::designate(&world.records, host);
    let taken = tenure(&world, restart_tests::host());
    serve(&mut world, taken, Source::Named, |world, e, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: E loads warm");
        let own = (e.owner.certified()).expect("premise: E's attach committed");
        assert_eq!(
            own.as_slice(),
            of_d.as_slice(),
            "premise: both loads raise the same end"
        );
        let before = restart_tests::shard_now(&world.records);
        let writes = restart_tests::writes(&world.records);
        assert_eq!(
            e.open_certifying(&world.records, suffix_bounds(), &of_d),
            Err(WriteRefused::Tenure)
        );
        assert_eq!(restart_tests::shard_now(&world.records), before);
        assert_eq!(restart_tests::writes(&world.records), writes);
        assert!(e.open_suffix(&world.records), "E opens with its own ends");
        let behind = restart_tests::shard_now(&world.records).ancestry;
        let ends: Vec<u64> = (behind.as_slice().iter())
            .map(|suffix| suffix.certified)
            .collect();
        assert_eq!(
            ends[0], END,
            "E certified C's suffix to what its load applied"
        );
    });
}
