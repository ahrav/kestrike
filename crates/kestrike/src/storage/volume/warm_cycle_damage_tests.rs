//! A load over a unit that was damaged at rest: the warm cycle's own two tenures, with four bytes of one unit
//! overwritten between tenure one's close, which returned every command, and tenure two's attach.
//!
//! Four [`Arm`]s fix the workload and the unit. Two damage a journal block, below the suffix's certified end and above
//! it with a later command's whole block behind it, and the load refuses whole. Two damage a data unit of the named
//! checkpoint slot: with a whole entry left on another unit the load installs the rest, but the covered object's
//! entry, and reports the unit, and with none left it refuses whole. Each damaged [`Cycle`] inverts bytes 128 to 131
//! of its unit, behind the unit's record header, which stays whole; its control takes the same steps over the same
//! unit and writes the same bytes back.
//!
//! What a cycle's load owes, [`Owed`], and with it every object that may miss, follows from the arm, the seed and the
//! fixed lists [`ROWS`] and [`ONE_OF_TWO_UNITS`] alone: no count read from the volume and nothing that tenure two
//! served enters it. Ahead of the damage [`Ahead`] reads the named slot and the journal from the cut back from the
//! volume by commands of their own and picks the unit by the arm's rule. It holds every row of the slot, as the
//! product's slot reader lists them, and every record of the journal's commands to the workload and to what tenure
//! one's writers report, and the order of the rows also to the places of their keys in the units' bytes, which no
//! decoder reads. Behind the overwrite the cycle holds the same units to their bytes ahead of it, but for the four.
//! [`judged`] then holds the load to what it owes, and behind a refusal [`Found`] holds each unit to its bytes ahead of
//! the load.
//!
//! Behind each refusal that is owed the cycle takes the damage back: it writes the unit's bytes from before the damage
//! at rest, and a third tenure loads the same record. That load owes what a control owes, so the refusal followed from
//! the four bytes and from nothing that stood on the volume or in the record ahead of them, which would refuse again.
//! No start of the product repairs a unit so.
//!
//! The checks ahead of the damage and the load read a unit by one decoder, the slot reader's for the slot and the
//! journal's for a block. A fault of that decoder can stand on both sides, where no cycle shows it.
//!
//! Who wrote what: tenure one's unit commands wrote the slot and the product's journal writer the blocks from the cut
//! to the head, each group of four INSERT records in one command. The harness, in a store's place, set the cut, the
//! suffix's certified end and the volume's, and it built the shard record and the coverage copy, as for every warm
//! cycle. The rows stand in the order of the product's capture pass.
//!
//! The cases here run over the simulated device. A pass shows the load alone: no clear of the record, no start behind
//! a refusal, no restart sequence and no reservation, and neither an unread unit nor a torn write. Behind a refusal
//! the storage is closed: each lookup, the registration of one more reader and one fill reservation are asked, and the
//! cycle holds each denial to the reason its call gives, the closed admission. No hit there shows that no byte is
//! handed out and nothing of the load's own judgement, which its refusal, its cause, its count of installed entries and
//! its account show. The refusal's class is held to what the arm owes, and no cycle shows the rule by which the load
//! chose it. The cut lies at LSN 0, so no cycle shows what a load does with a block below the cut.
//!
//! [`AtRest`] is what a rig adds to run a cycle, so the cycles name no device, and [`Run`] is what one case over a
//! bound volume makes. The controls plant five wrong recoveries in what the simulated rig gives tenure two, and each
//! serves the objects that its control states and fails by the rule of its own name.

use std::rc::Rc;

use super::super::sim_tests::{block_unit, layout, suffix_block_on};
use super::{
    Damage, Fault, Load, Owed, Retained, Rig, Simulated, Treatment, Workload, Wrote, arena_on,
    failure, judged, recorded, recovered, wait, wrote,
};
use crate::failover::records::{Ancestry, NamedCheckpoint, ShardRecord, Suffix};
use crate::storage::checkpoint::tests::Inline;
use crate::storage::checkpoint::{SlotReader, WINDOWS};
use crate::storage::device::sim::{SimDisk, sim_attached};
use crate::storage::device::{
    BlockWrite, CommandTable, CommandToken, DeviceRange, PoolKind, Rejected, Terminal,
};
use crate::storage::geometry::EXTENT_LIMIT;
use crate::storage::ledger::EngineBudget;
use crate::storage::portable::recovery::{absent, malformed};
use crate::storage::publish_tests::key;
use crate::storage::record::Crc32c;
use crate::storage::recovery::checkpoint::{Checkpoint, Loaded, UnitDamage, encode};
use crate::storage::recovery::delta::{
    self, Block, BlockHole, Cause, Identity, Record, identity_of,
};
use crate::storage::recovery::delta_replay::replayed;
use crate::storage::recovery::{CaptureEntry, LoadCause, LoadLimits, LoadRefusal, session_at};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::report::WarmReport;
use crate::storage::volume_fixture::{BUFFER, DEPTH, config_for, facts};
use crate::storage::{
    BufferArena, IO_UNIT, LookupError, MetadataOutcome, RegisterError, ReserveError,
    ServingAuthority,
};

/// The bytes of a unit that a damaged cycle inverts.
const DAMAGED: std::ops::Range<usize> = 128..132;

fn invert(unit: &mut [u8]) {
    unit[DAMAGED].iter_mut().for_each(|byte| *byte ^= 0xFF);
}

/// A [`Rig`] whose media a cycle also reaches while no volume is attached. Its fault ends tenure one by a close that
/// returned every command, so no command of that tenure lands behind the overwrite.
pub(crate) trait AtRest<'a>: Rig<'a> {
    fn arena(&self) -> &'a BufferArena<TestPlatform>;

    /// A command table over a fresh driver of the rig's media.
    fn table(&mut self) -> CommandTable<'a, Self::Disk>;

    /// Runs the device once and then takes the commands that ended.
    fn poll(&mut self, table: &mut CommandTable<'a, Self::Disk>, out: &mut Vec<Terminal<'a>>);

    /// Ends the driver of `table`, which holds no command.
    fn end(&mut self, table: CommandTable<'a, Self::Disk>);

    /// Whether the product's admission of the volume ran ahead of the rig's latest attach. A rig that attaches past it
    /// gives `false`.
    fn admitted(&self) -> bool;
}

impl<'a> AtRest<'a> for Simulated<'a> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.arena
    }

    fn table(&mut self) -> CommandTable<'a, SimDisk> {
        let (disk, control) = sim_attached(config_for(7), Rc::clone(&self.media), facts(BUFFER));
        self.control = Some(control);
        CommandTable::new(disk, self.arena, DEPTH, &mut EngineBudget::unlimited())
            .map_err(|(error, _)| error)
            .expect("a command table over the media at rest")
    }

    fn poll(&mut self, table: &mut CommandTable<'a, SimDisk>, out: &mut Vec<Terminal<'a>>) {
        self.control.as_ref().expect("an attached disk").tick(64);
        table.poll(out);
        let wrote = |ended: &Terminal<'a>| matches!(ended, Terminal::Written { .. });
        if let Some(unit) = self.stray.filter(|_| out.iter().any(wrote)) {
            self.media.borrow_mut()[unit as usize * IO_UNIT + DAMAGED.start] ^= 0xFF;
        }
        self.at_rest += out.len();
        if let Some((_, [one, other])) =
            (self.crossed).filter(|(ends, _)| !out.is_empty() && ends.contains(&self.at_rest))
        {
            let mut media = self.media.borrow_mut();
            for byte in 0..IO_UNIT {
                media.swap(
                    one as usize * IO_UNIT + byte,
                    other as usize * IO_UNIT + byte,
                );
            }
        }
    }

    fn end(&mut self, table: CommandTable<'a, SimDisk>) {
        drop(table);
        self.control = None;
    }

    fn admitted(&self) -> bool {
        false
    }
}

/// The rig's media between two tenures, reached by commands of one unit each.
struct Resting<'r, 'a, R: AtRest<'a>> {
    rig: &'r mut R,
    table: CommandTable<'a, R::Disk>,
}

impl<'r, 'a, R: AtRest<'a>> Resting<'r, 'a, R> {
    fn over(rig: &'r mut R) -> Self {
        let table = rig.table();
        Self { rig, table }
    }

    /// The bytes of prefix unit `unit`.
    fn read(&mut self, unit: u64) -> Vec<u8> {
        let buffer = self.rig.arena().acquire(PoolKind::Maintenance);
        let buffer = buffer.expect("a free maintenance buffer");
        let read = self.table.submit_read(buffer, range(unit));
        match self.ended(read) {
            Terminal::Read { done, .. } => done.bytes().to_vec(),
            other => panic!("the read of unit {unit} ended {other:?}"),
        }
    }

    /// Writes `bytes` over prefix unit `unit`.
    fn write(&mut self, unit: u64, bytes: &[u8]) {
        let buffer = self.rig.arena().acquire(PoolKind::Maintenance);
        let mut buffer = buffer.expect("a free maintenance buffer");
        buffer.bytes_mut()[..IO_UNIT].copy_from_slice(bytes);
        let written = self.table.submit_write(buffer, range(unit));
        let ended = self.ended(written);
        assert!(
            matches!(ended, Terminal::Written { .. }),
            "the write of unit {unit} ended {ended:?}"
        );
    }

    /// Writes `bytes` over prefix unit `unit` once and returns the unit's bytes as another command reads them, which
    /// are `bytes`.
    fn rewritten(&mut self, unit: u64, bytes: &[u8]) -> Vec<u8> {
        self.write(unit, bytes);
        let read = self.read(unit);
        assert!(read == bytes, "unit {unit} reads back as it was written");
        read
    }

    /// The bytes of each of `places`, in their order.
    fn image(&mut self, places: &[(Place, u64)]) -> Vec<Vec<u8>> {
        places.iter().map(|&(_, unit)| self.read(unit)).collect()
    }

    fn ended(&mut self, submitted: Result<CommandToken, Rejected<'a>>) -> Terminal<'a> {
        let token = submitted.map_err(|rejected| rejected.refusal);
        let token = token.expect("the table takes a command over one unit");
        let mut out = Vec::with_capacity(1);
        wait(R::PATIENCE, "a command over the media at rest", || {
            self.rig.poll(&mut self.table, &mut out);
            out.pop()
                .filter(|ended: &Terminal<'a>| ended.token() == token)
        })
    }

    fn end(self) {
        self.rig.end(self.table);
    }
}

/// Prefix unit `unit` as a device range.
fn range(unit: u64) -> DeviceRange {
    DeviceRange::new(unit * IO_UNIT as u64, IO_UNIT as u32).expect("a unit of the metadata prefix")
}

/// A unit that a warm load reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// A unit of the named slot, unit 0 first and the data units behind it.
    Slot(u32),
    /// The journal block of this LSN.
    Block(u64),
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Slot(unit) => write!(f, "slot-unit-{unit}"),
            Self::Block(lsn) => write!(f, "block-{lsn}"),
        }
    }
}

/// Every unit the load of `record` reads behind its root probes, with its prefix unit: the named slot's units and
/// then each journal block its replay reads from the cut on.
fn places(record: &ShardRecord) -> Vec<(Place, u64)> {
    let (named, layout) = (named(record), layout());
    let slot = (0..named.units).map(|unit| {
        let prefix = layout.prefix_unit(named.slot, unit);
        (Place::Slot(unit), prefix.expect("a unit of the named slot"))
    });
    let replayed = replayed(record.ancestry.as_slice(), record.cut, &layout).flatten();
    let blocks = replayed.map(|lsn| (Place::Block(lsn), u64::from(block_unit(lsn))));
    slot.chain(blocks).collect()
}

fn named(record: &ShardRecord) -> NamedCheckpoint {
    record.checkpoint.expect("the record names a checkpoint")
}

/// The form of the damage, and with it the workload and the rule that picks the unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arm {
    /// A: the lowest journal block at or above the cut and below the certified end that holds a whole INSERT.
    CertifiedBlock,
    /// B1: one of the slot's two data units, unit 1 under an odd seed and unit 2 under an even one.
    OneOfTwoUnits,
    /// B2: the slot's only data unit.
    OnlyUnit,
    /// C: the lowest whole journal block at or above the certified end behind which a block of a later command
    /// passes its checks.
    UncertifiedBlock,
}

/// The arms of each run, in the runs' order. A run is one unbroken series over one volume.
pub(crate) const RUNS: [&[Arm]; 3] = [
    &[Arm::CertifiedBlock],
    &[Arm::OneOfTwoUnits, Arm::OnlyUnit],
    &[Arm::UncertifiedBlock],
];

/// The SHA-256 of the text that fixes the runs, their order, the seeds, the damage and every outcome.
const SHEET: &str = "403ee09bc99bfd082956d9315d253c2f43ca581464dcfc2dd22e3ef23ea16e01";

/// What one case runs over a volume, in one unbroken series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run {
    /// The order of the rows for each seed of [`ROWS`], with no damage and no load.
    Rows,
    /// The cycles of the arms at this index of [`RUNS`].
    Arms(usize),
}

impl Run {
    fn name(self) -> String {
        match self {
            Self::Rows => "rows".to_owned(),
            Self::Arms(run) => format!("run-{}", run + 1),
        }
    }

    /// How many cycles the run holds; the order of the rows counts one a seed.
    fn count(self) -> usize {
        match self {
            Self::Rows => ROWS.len(),
            Self::Arms(run) => cycles(RUNS[run]).count(),
        }
    }

    /// How many authorities the run draws: two a cycle, and a third one where the cycle owes a refusal.
    pub(crate) fn authorities(self) -> usize {
        match self {
            Self::Rows => 2 * ROWS.len(),
            Self::Arms(run) => cycles(RUNS[run])
                .map(|cycle| 2 + usize::from(cycle.owes().refuses))
                .sum(),
        }
    }

    /// Makes the run over the rig's one volume, each tenure under the next authority of `authority`, whose sessions
    /// ascend. Gives `say` the run's first line ahead of its first cycle and its last line behind its last one, so a
    /// run that ends ahead of its last cycle has no last line. Both name the run, [`SHEET`], the count of cycles, the
    /// volume's capacity as a driver at rest reads it, and whether the product's admission of the volume ran.
    ///
    /// # Panics
    ///
    /// Ahead of the first line, when the driver at rest gives no table of the rig's depth or states that its blocks
    /// are sealed: tenure one writes its checkpoint in the other form. At the first cycle that breaks a rule, and
    /// where the rows of a seed stand in another order than the fixed one.
    pub(crate) fn over<'a, R: AtRest<'a>>(
        self,
        rig: &mut R,
        authority: impl FnMut() -> ServingAuthority,
        mut say: impl FnMut(String),
    ) {
        let table = rig.table();
        let capacity = table.geometry().capacity();
        let form = table.attach_facts().map(|facts| facts.block_write);
        rig.end(table);
        assert_eq!(
            form,
            Some(BlockWrite::Atomic),
            "the volume takes the blocks of the checkpoint that the cycle writes"
        );
        let admission = if rig.admitted() { "ran" } else { "passed-by" };
        let line = |at: &str, cycles: usize| {
            format!(
                "damage-run {at} name {} sheet {SHEET} cycles {cycles} capacity {capacity} admission {admission}",
                self.name()
            )
        };
        say(line("first", self.count()));
        let held = match self {
            Self::Rows => ordered(rig, &ROWS, authority),
            Self::Arms(run) => series(rig, RUNS[run], authority),
        };
        say(line("last", held));
    }
}

/// The cycles of `arms`, each arm's in its own order.
fn cycles(arms: &[Arm]) -> impl Iterator<Item = Cycle> {
    arms.iter().flat_map(|arm| arm.order())
}

/// The damaged cycles of [`Arm::OneOfTwoUnits`] by seed from 1, each worked by hand from its list of [`ROWS`] and 41
/// rows a data unit: the damaged unit, the covered object, its row, the entries the load omits for the INVALIDATE,
/// the objects that hit, which are the entries it installs, and the objects that miss.
const ONE_OF_TWO_UNITS: [(u32, u8, usize, u64, usize, usize); 12] = [
    (1, 6, 14, 0, 13, 41),
    (2, 11, 19, 1, 40, 14),
    (1, 16, 42, 1, 12, 42),
    (2, 21, 4, 1, 40, 14),
    (1, 2, 49, 1, 12, 42),
    (2, 7, 50, 0, 41, 13),
    (1, 12, 35, 0, 13, 41),
    (2, 17, 24, 1, 40, 14),
    (1, 22, 15, 0, 13, 41),
    (2, 3, 7, 1, 40, 14),
    (1, 8, 37, 0, 13, 41),
    (2, 13, 0, 1, 40, 14),
];

/// The objects of [`Arm::OneOfTwoUnits`] in the order of the checkpoint's rows, by seed from 1. The capture pass walks
/// the slots in ascending order, and a fill takes the lowest free slot of the window its key's fingerprint prefers,
/// or one outside it once that is full. So the order follows from the keys, the order of the fills and the hash pair
/// that the warm fixture installs in each new storage. It is an input, and a volume whose rows differ from it fails
/// its cycle ahead of the damage.
const ROWS: [[u8; 54]; 12] = [
    [
        13, 35, 49, 24, 3, 21, 28, 43, 20, 37, 50, 52, 30, 33, 6, 10, 22, 51, 25, 1, 11, 14, 23,
        15, 17, 26, 40, 8, 27, 31, 44, 45, 47, 48, 53, 12, 42, 54, 2, 4, 5, 18, 16, 29, 36, 38, 9,
        32, 39, 41, 7, 19, 34, 46,
    ],
    [
        13, 35, 49, 24, 3, 21, 28, 43, 20, 37, 50, 52, 30, 33, 6, 10, 22, 51, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 2, 4, 5, 18, 16, 29, 36, 38, 9,
        32, 39, 41, 7, 19, 34, 46,
    ],
    [
        13, 35, 49, 24, 3, 21, 28, 43, 20, 37, 50, 52, 30, 33, 6, 10, 22, 51, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 4, 5, 18, 29, 16, 36, 38, 39, 9,
        32, 41, 46, 7, 19, 34, 2,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 6, 10, 22, 51, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 4, 5, 18, 29, 16, 36, 38, 39, 9,
        32, 41, 46, 7, 19, 34, 2,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 6, 10, 22, 51, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 5, 18, 29, 36, 16, 38, 39, 46, 9,
        32, 41, 2, 7, 19, 34, 4,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 6, 10, 22, 51, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 18, 29, 36, 38, 16, 39, 46, 2, 9,
        32, 41, 4, 7, 19, 34, 5,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 10, 22, 51, 6, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 18, 29, 36, 38, 16, 39, 46, 2, 9,
        32, 41, 4, 7, 19, 34, 5,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 10, 22, 51, 6, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 8, 27, 31, 44, 45, 47, 53, 54, 12, 42, 1, 18, 29, 36, 38, 16, 39, 46, 2, 9,
        32, 41, 4, 19, 34, 5, 7,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 10, 22, 51, 6, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 27, 31, 44, 47, 45, 53, 54, 1, 12, 42, 8, 18, 29, 36, 38, 16, 39, 46, 2, 9,
        32, 41, 4, 19, 34, 5, 7,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 10, 22, 51, 6, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 27, 31, 44, 47, 45, 53, 54, 1, 12, 42, 8, 18, 29, 36, 38, 16, 39, 46, 2,
        32, 41, 4, 5, 19, 34, 7, 9,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 22, 51, 6, 10, 25, 11, 14, 23, 26,
        15, 17, 40, 48, 27, 31, 44, 47, 45, 53, 54, 1, 12, 42, 8, 18, 29, 36, 38, 16, 39, 46, 2,
        32, 41, 4, 5, 19, 34, 7, 9,
    ],
    [
        13, 35, 49, 24, 21, 28, 43, 3, 20, 37, 50, 52, 30, 33, 22, 51, 6, 10, 25, 14, 23, 26, 40,
        15, 17, 48, 54, 27, 31, 44, 47, 45, 53, 1, 8, 12, 42, 11, 18, 29, 36, 38, 16, 39, 46, 2,
        32, 41, 4, 5, 19, 34, 7, 9,
    ],
];

impl Arm {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::CertifiedBlock => "A",
            Self::OneOfTwoUnits => "B1",
            Self::OnlyUnit => "B2",
            Self::UncertifiedBlock => "C",
        }
    }

    /// The rows of each data unit of the named slot. A volume whose slot is laid otherwise fails its cycle ahead of the
    /// damage and turns nothing of what the load owes.
    const fn data_units(self) -> &'static [usize] {
        match self {
            Self::OneOfTwoUnits => &[41, 13],
            Self::CertifiedBlock | Self::OnlyUnit | Self::UncertifiedBlock => &[24],
        }
    }

    const fn damaged_cycles(self) -> u8 {
        match self {
            Self::CertifiedBlock | Self::OneOfTwoUnits | Self::OnlyUnit => 12,
            Self::UncertifiedBlock => 10,
        }
    }

    /// The arm's cycles in their fixed order: a control ahead of each damaged cycle under the same seed, the seeds
    /// ascending from 1, and one more control of seed 1 behind the last.
    pub(crate) fn order(self) -> Vec<Cycle> {
        (1..=self.damaged_cycles())
            .flat_map(|seed| [self.cycle(seed, false), self.cycle(seed, true)])
            .chain([self.cycle(1, false)])
            .collect()
    }

    const fn cycle(self, seed: u8, damages: bool) -> Cycle {
        Cycle {
            arm: self,
            seed,
            damages,
        }
    }

    /// The workload of seed `seed`, which sets the covered object and the object of the first fill and, in
    /// [`OneOfTwoUnits`](Self::OneOfTwoUnits), the damaged unit.
    pub(crate) fn workload(self, seed: u8) -> Workload {
        let captured = match self {
            Self::OneOfTwoUnits => 54,
            Self::CertifiedBlock | Self::OnlyUnit | Self::UncertifiedBlock => 24,
        };
        let certified = match self {
            Self::CertifiedBlock => Some(3),
            Self::UncertifiedBlock => Some(1),
            Self::OneOfTwoUnits | Self::OnlyUnit => None,
        };
        let groups = [25..=28, 29..=32, 33..=36].map(Iterator::collect);
        Workload {
            captured: (0..captured)
                .map(|fill| (fill + seed - 1) % captured + 1)
                .collect(),
            journaled: certified.map_or_else(Vec::new, |_| groups.to_vec()),
            certified: certified.unwrap_or(0),
            covered: 1 + 5 * seed % 24,
        }
    }
}

/// One cycle of an arm. Its control writes the unit's own bytes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cycle {
    pub(crate) arm: Arm,
    pub(crate) seed: u8,
    pub(crate) damages: bool,
}

impl std::fmt::Display for Cycle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = if self.damages { "damaged" } else { "control" };
        write!(f, "arm {} kind {kind} seed {}", self.arm.label(), self.seed)
    }
}

/// The units of [`places`] as the volume held them at one moment.
struct Image {
    places: Vec<(Place, u64)>,
    units: Vec<Vec<u8>>,
}

impl Image {
    /// Reads every unit that the load of `record` reads.
    fn of<'a, R: AtRest<'a>>(record: &ShardRecord, resting: &mut Resting<'_, 'a, R>) -> Self {
        let places = places(record);
        Self {
            units: resting.image(&places),
            places,
        }
    }

    fn at(&self, place: Place) -> &[u8] {
        &self.units[self.position(place)]
    }

    fn position(&self, place: Place) -> usize {
        let at = self.places.iter().position(|&(of, _)| of == place);
        at.unwrap_or_else(|| panic!("the load reads no {place}"))
    }

    /// The bytes of prefix unit `unit`.
    fn unit(&self, unit: u64) -> &[u8] {
        let place = self.places.iter().find(|&&(_, of)| of == unit);
        self.at(place.expect("a unit that the load reads").0)
    }

    /// Lays `bytes` over the unit at `place`.
    fn lay(&mut self, place: Place, bytes: &[u8]) {
        let at = self.position(place);
        self.units[at].copy_from_slice(bytes);
    }

    /// The units as the overwrite owes them: with the four bytes of `damaged` inverted, or as they are for `None`.
    fn overwritten(&self, damaged: Option<Place>) -> Vec<Vec<u8>> {
        let mut units = self.units.clone();
        if let Some(place) = damaged {
            invert(&mut units[self.position(place)]);
        }
        units
    }

    /// The places whose bytes in `is` differ from those in `was`, each in the order of the places.
    fn changed(&self, was: &[Vec<u8>], is: &[Vec<u8>]) -> Vec<Place> {
        let both = self.places.iter().zip(was.iter().zip(is));
        let changed = both.filter(|(_, (was, is))| was != is);
        changed.map(|(&(place, _), _)| place).collect()
    }

    /// What each record of journal block `lsn` inserts, as [`inserts`] states it.
    fn inserts(
        &self,
        record: &ShardRecord,
        lsn: u64,
    ) -> Result<Vec<Option<CaptureEntry>>, BlockHole> {
        inserts(record, lsn, self.at(Place::Block(lsn)))
    }
}

/// The entry that each record of `bytes` inserts, with `bytes` read as journal block `lsn` of `record`'s one suffix, or
/// `None` for a record that is anything but one whole INSERT.
///
/// # Errors
///
/// The check that refuses the block.
fn inserts(
    record: &ShardRecord,
    lsn: u64,
    bytes: &[u8],
) -> Result<Vec<Option<CaptureEntry>>, BlockHole> {
    let session = record.ancestry.as_slice()[0].session;
    let block = Block {
        shard: record.shard,
        session,
        lsn,
    };
    let parts = delta::decode(Crc32c::detect(), block, session, bytes, Vec::new())?;
    let inserted = parts.iter().map(|(head, body)| {
        let halves = delta::halves(head.kind, body, session).filter(|_| head.count == 1);
        match halves? {
            (None, Some(new)) if new.place.is_none() => Some(new.entry()),
            _ => None,
        }
    });
    Ok(inserted.collect())
}

/// The object whose [`key`] is `of`.
fn object(of: &[u8; 32]) -> u8 {
    assert_eq!(*of, key(of[0]), "a key of the workload");
    of[0]
}

/// The object of `entry`, which lies in one extent and has a well-formed pair of expiry times: a load leaves an entry
/// with no pair out and counts it beside those that the INVALIDATE names.
fn stored(entry: &CaptureEntry) -> u8 {
    let object = object(&entry.key);
    let pair = (entry.deadline_ns, entry.lifetime_ms);
    assert!(
        entry.extents.len() == 1 && !absent(pair) && !malformed(pair),
        "object {object} lies in one extent with a pair of expiry times: {entry:?}"
    );
    object
}

/// What a cycle fixed before tenure two attached.
pub(crate) struct Ahead {
    pub(crate) cycle: Cycle,
    pub(crate) workload: Workload,
    pub(crate) wrote: Wrote,
    /// The captured objects in the order of their rows, by data unit, as the volume holds them.
    rows: Vec<Vec<u8>>,
    /// The overwritten place, its prefix unit, and that unit's bytes as the cycle read them ahead of its overwrite
    /// and behind it.
    place: Place,
    unit: u64,
    bytes: [Vec<u8>; 2],
    /// How many units the load reads behind its root probes.
    reads: usize,
    /// The later block whose passed checks make a hole at or above the certified end damage.
    witness: Option<u64>,
    pub(crate) owed: Owed,
}

impl Ahead {
    /// Picks the cycle's place on `image`, the volume ahead of the overwrite, and states what its load owes.
    ///
    /// # Panics
    ///
    /// When the volume, `record` or the order of the rows differs from what the arm's workload gives.
    fn of(
        cycle: Cycle,
        workload: Workload,
        wrote: Wrote,
        record: &ShardRecord,
        image: &Image,
    ) -> Self {
        let rows = cycle.slot_holds(
            &rows_read(record, image),
            &wrote.entries,
            &keys_on(record, &workload, image),
        );
        let pass = rows.concat();
        let suffix = record.ancestry.as_slice().first();
        assert_eq!(
            suffix,
            wrote.suffix.as_ref(),
            "the record's suffix is the log's"
        );
        if let Some(suffix) = suffix {
            journal_stands(record, suffix, (&workload, &wrote), image);
        }
        let (place, witness) = cycle.picks(record, image);
        let owed = cycle.owes();
        if let Some(suffix) = suffix {
            assert!(
                workload
                    .journaled
                    .iter()
                    .flatten()
                    .all(|n| !pass.contains(n)),
                "each journaled object has its entry in the journal alone"
            );
            let (first, last) = (&wrote.commands[0], &wrote.commands[2]);
            let ruled = match cycle.arm {
                Arm::UncertifiedBlock => (Place::Block(suffix.certified), Some(last.start)),
                _ => (Place::Block(first.start), None),
            };
            assert_eq!(
                (place, witness),
                ruled,
                "the rule picks the command's first block"
            );
        }
        if cycle.arm == Arm::OneOfTwoUnits {
            let seed = usize::from(cycle.seed) - 1;
            let (unit, covered, row, omitted, hits, misses) = ONE_OF_TWO_UNITS[seed];
            assert_eq!((workload.covered, pass[row]), (covered, covered));
            for data in &rows {
                assert!(
                    data.iter().any(|&n| n != covered),
                    "each unit holds another object"
                );
            }
            assert_eq!(place, Place::Slot(unit));
            if cycle.damages {
                let served = owed.hits(&workload).len();
                let owes = (owed.omitted(&workload), served, pass.len() - served);
                assert_eq!(owes, (omitted, hits, misses), "the outcome worked by hand");
            }
        }
        let unit = image.places.iter().find(|&&(of, _)| of == place);
        Self {
            cycle,
            workload,
            wrote,
            rows,
            place,
            unit: unit.expect("the load reads the picked place").1,
            bytes: Default::default(),
            reads: image.places.len(),
            witness,
            owed,
        }
    }

    /// The two lines a cycle prints before tenure two attaches: what it fixed, with who wrote or set each part, and
    /// the overwritten unit's bytes ahead of the overwrite and behind it. Of the journal blocks that the load reads,
    /// tenure one's journal writer wrote those from the cut to the head, and the line calls the others blocks of no
    /// writer of this tenure.
    fn lines(&self) -> [String; 2] {
        let Self { cycle, wrote, .. } = self;
        let named = wrote.captured.named;
        let mut line = format!(
            "damage-ahead {cycle} objects {} covered {} slot {} session {:#x} data-units {} slot-writer tenure-one place {} unit {}",
            self.workload.objects().len(),
            self.workload.covered,
            named.slot,
            named.session,
            named.units - 1,
            self.place,
            self.unit,
        );
        match wrote.suffix {
            Some(suffix) => {
                let head = wrote.commands.last().map_or(suffix.start, |last| last.end);
                line.push_str(&format!(
                    " witness {} blocks {}..{head} journal-writer product blocks {head}..{} journal-writer none-of-this-tenure cut {} harness certified {} harness volume-certified {} harness head {head} tenure-one end {} harness",
                    self.witness.map_or_else(|| "-".to_owned(), |lsn| format!("block-{lsn}")),
                    suffix.start,
                    suffix.end,
                    suffix.start,
                    suffix.certified,
                    wrote.certified_to,
                    suffix.end,
                ));
            }
            None => line.push_str(" journal-writer none cut 0 harness"),
        }
        for (data, rows) in self.rows.iter().enumerate() {
            line.push_str(&format!(" rows-{} {}", data + 1, list(rows)));
        }
        line.push_str(&format!(
            " may-miss {}",
            list(&self.owed.misses(&self.workload))
        ));
        let hex =
            |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
        let [ahead, behind] = &self.bytes;
        let bytes = format!(
            "damage-bytes {cycle} unit {} ahead {} behind {}",
            self.unit,
            hex(ahead),
            hex(behind)
        );
        [line, bytes]
    }
}

/// `objects` with commas between them, or `-` for none.
fn list(objects: &[u8]) -> String {
    match objects {
        [] => "-".to_owned(),
        _ => objects
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// The captured objects whose keys stand on each data unit of the named slot, in the order of their places in the
/// unit's bytes as `image` holds them. No decoder reads them.
fn keys_on(record: &ShardRecord, workload: &Workload, image: &Image) -> Vec<Vec<u8>> {
    let on = |unit: u32| {
        let bytes = image.at(Place::Slot(unit));
        let at = |n: u8| bytes.windows(32).position(|window| *window == key(n));
        let held = workload.captured.iter().filter_map(|&n| Some((at(n)?, n)));
        let mut rows: Vec<(usize, u8)> = held.collect();
        rows.sort_unstable();
        rows.into_iter().map(|(_, n)| n).collect()
    };
    (1..named(record).units).map(on).collect()
}

/// The rows of each data unit of the named slot as `image` holds them, each in its place and whatever its key, once
/// every unit of the slot passed its checks. The product's slot reader checks and lists them, one unit a read, and it is
/// the reader of the load as well: a fault of its decoder can stand on both sides.
fn rows_read(record: &ShardRecord, image: &Image) -> Vec<Vec<CaptureEntry>> {
    let (storage, layout, named) = (super::storage(1), layout(), named(record));
    let pool = storage.pool().descriptor();
    let limits = LoadLimits {
        payload_start: 0,
        payload_end: pool.geometry.payload_units(),
        reserve_units: 0,
        slot_count: pool.slot_count,
        n_max: layout.entries as usize,
        record_chunk_len: storage.record.chunk_len(),
        extents: EXTENT_LIMIT as usize,
        tails: false,
    };
    // One destination takes every row, so each chunk of the load holds the rows of one read in their order.
    let hasher = storage.index().expect("an indexed storage").hasher.clone();
    let reader = SlotReader::with_read_len(
        (Crc32c::detect(), BlockWrite::Atomic),
        &layout,
        record.shard,
        (named, 0, &[]),
        named.session,
        (limits, &EngineBudget::unlimited()),
        (hasher, 1),
        (IO_UNIT as u64, WINDOWS),
    );
    let mut reader = reader.expect("a reader of the named slot");
    while !reader.done() {
        let range = reader.next_read().expect("the next unit of the slot");
        reader.complete(range, image.unit(range.start() / IO_UNIT as u64));
    }
    let load = reader.load();
    assert_eq!(
        (load.damage, load.verdict, load.cause),
        (None, Ok(()), None),
        "each unit of the named slot passes its checks"
    );
    let row = |(_, row, extents): (usize, &Loaded, &[u64])| CaptureEntry {
        key: row.identity.key,
        allocation: row.identity.allocation,
        session: row.identity.session,
        version: row.identity.version,
        deadline_ns: row.deadline_ns,
        lifetime_ms: row.lifetime_ms,
        tail: row.tail(),
        extents: extents.to_vec(),
    };
    let units = load.shards.iter().flatten();
    let rows: Vec<Vec<_>> = units.map(|unit| unit.placed().map(row).collect()).collect();
    let listed = rows.iter().map(Vec::len).sum::<usize>();
    assert_eq!(listed as u64, load.slot_found, "the list holds every row");
    rows
}

/// Holds the journal on the volume to `suffix` and to the writer: the blocks of one command, which names its own
/// start, hold one whole INSERT of each object of its group, in the group's order, and no other record; the first
/// command begins at the cut; the record's and the volume's certified ends lie where the last certified command ends
/// and the next one begins; and the load reads past the last command.
fn journal_stands(
    record: &ShardRecord,
    suffix: &Suffix,
    (workload, wrote): (&Workload, &Wrote),
    image: &Image,
) {
    let commands = &wrote.commands;
    assert_eq!(
        commands.len(),
        workload.journaled.len(),
        "one command a group"
    );
    assert_eq!(
        record.cut, commands[0].start,
        "the cut is where the first command begins"
    );
    for (command, group) in commands.iter().zip(&workload.journaled) {
        let mut held = Vec::new();
        for lsn in command.clone() {
            let names = delta::command(lsn, image.at(Place::Block(lsn)));
            assert_eq!(names, command.start, "block {lsn} names its command");
            held.extend(image.inserts(record, lsn).expect("a whole block"));
        }
        let held: Vec<Option<u8>> = held.iter().map(|new| new.as_ref().map(stored)).collect();
        let owed: Vec<Option<u8>> = group.iter().copied().map(Some).collect();
        assert_eq!(
            held, owed,
            "the command from {} holds one whole INSERT of each object of its group alone",
            command.start
        );
    }
    let certified = commands[workload.certified - 1].end;
    let next = commands.get(workload.certified);
    assert_eq!(
        next.map_or(certified, |next| next.start),
        certified,
        "the command behind the last certified one begins where it ends"
    );
    assert_eq!(
        (suffix.certified, wrote.certified_to),
        (certified, certified)
    );
    let head = commands.last().map(|last| last.end);
    assert!(
        head < Some(suffix.end),
        "the last command ends below the journal's end"
    );
}

impl Cycle {
    /// The place the arm's rule picks on the volume `image` holds, and the block that makes a hole there damage
    /// where the certified end does not.
    fn picks(self, record: &ShardRecord, image: &Image) -> (Place, Option<u64>) {
        let suffix = record
            .ancestry
            .as_slice()
            .first()
            .copied()
            .unwrap_or_default();
        let whole = |lsn: &u64| image.inserts(record, *lsn).is_ok();
        let behind = |lsn: u64| {
            let later = (lsn + 1..suffix.end).filter(whole);
            later
                .into_iter()
                .find(|&later| delta::command(later, image.at(Place::Block(later))) > lsn)
        };
        match self.arm {
            Arm::OneOfTwoUnits => (Place::Slot(2 - u32::from(self.seed % 2)), None),
            Arm::OnlyUnit => (Place::Slot(1), None),
            Arm::CertifiedBlock => {
                let holds = |lsn: &u64| {
                    image
                        .inserts(record, *lsn)
                        .is_ok_and(|held| held.iter().any(Option::is_some))
                };
                let lowest = (record.cut..suffix.certified).find(holds);
                (
                    Place::Block(lowest.expect("a certified block with a whole INSERT")),
                    None,
                )
            }
            Arm::UncertifiedBlock => {
                let mut above = (suffix.certified..suffix.end).filter(whole);
                let found = above.find_map(|lsn| Some((lsn, behind(lsn)?)));
                let (lsn, later) = found.expect("a whole block with a later command behind it");
                (Place::Block(lsn), Some(later))
            }
        }
    }

    /// The objects with a row on each data unit of the named slot, once `rows`, as [`rows_read`] lists them, hold what
    /// the arm's workload and seed put there: the captured objects and no other, in the order of [`ROWS`] where the
    /// slot has two data units, on the units of [`Arm::data_units`], each row whole as `pass` gave it to tenure one's
    /// writer, and in the order of `keys`, as [`keys_on`] finds them in the units' bytes.
    ///
    /// # Panics
    ///
    /// When a row differs.
    fn slot_holds(
        self,
        rows: &[Vec<CaptureEntry>],
        pass: &[CaptureEntry],
        keys: &[Vec<u8>],
    ) -> Vec<Vec<u8>> {
        let units: Vec<Vec<u8>> = (rows.iter())
            .map(|unit| unit.iter().map(stored).collect())
            .collect();
        let mut held = units.concat();
        let owed: Vec<u8> = match self.arm {
            Arm::OneOfTwoUnits => ROWS[usize::from(self.seed) - 1].to_vec(),
            Arm::CertifiedBlock | Arm::OnlyUnit | Arm::UncertifiedBlock => {
                held.sort_unstable();
                (1..=24).collect()
            }
        };
        assert_eq!(
            held, owed,
            "{self}: the slot holds a row of each captured object and no other"
        );
        assert_eq!(
            units.iter().map(Vec::len).collect::<Vec<_>>(),
            self.arm.data_units(),
            "{self}: the rows of each data unit"
        );
        assert_eq!(
            rows.concat(),
            pass,
            "{self}: the rows are the pass's entries in its order"
        );
        assert_eq!(
            keys, units,
            "{self}: the keys stand in the units' bytes in the order of the rows"
        );
        units
    }

    /// What the load owes, by the arm, the seed and the fixed lists alone. A control owes a whole load.
    fn owes(self) -> Owed {
        if !self.damages {
            return Owed::default();
        }
        match self.arm {
            Arm::CertifiedBlock | Arm::UncertifiedBlock => Owed {
                refuses: true,
                damaged_suffixes: 1,
                ..Owed::default()
            },
            Arm::OnlyUnit => Owed {
                refuses: true,
                failed_unit: Some(1),
                ..Owed::default()
            },
            Arm::OneOfTwoUnits => {
                let seed = usize::from(self.seed) - 1;
                let (unit, ..) = ONE_OF_TWO_UNITS[seed];
                let (first, second) = ROWS[seed].split_at(self.arm.data_units()[0]);
                let mut lost = if unit == 1 { first } else { second }.to_vec();
                lost.sort_unstable();
                Owed {
                    failed_unit: Some(unit),
                    lost,
                    ..Owed::default()
                }
            }
        }
    }

    /// Runs the cycle: tenure one under the next authority of `authority`, whose sessions ascend, and then
    /// [`loads`](Self::loads).
    pub(crate) fn run<'a, R: AtRest<'a>>(
        self,
        rig: &mut R,
        authority: &mut impl FnMut() -> ServingAuthority,
        given: impl FnOnce(&mut R, &Ahead, &mut ShardRecord) -> Treatment,
    ) -> Found {
        let workload = self.arm.workload(self.seed);
        let wrote = wrote(rig, authority(), &workload);
        self.loads(rig, (workload, wrote), authority, given)
    }

    /// The cycle behind the close of tenure one, which filled the workload and `wrote` what its writers report: the
    /// overwrite, and tenure two under the next authority. `given` is called between the overwrite and tenure two's
    /// attach and names tenure two's treatment; a control plants a wrong recovery there, in the volume or the record
    /// that tenure two is given. Prints [`Ahead::lines`] ahead of that attach.
    ///
    /// Behind a load that did not open the cycle reads the units of the load again, [`Behind`]. Where the cycle owes
    /// that refusal it then writes the unit's bytes from before the damage back, and tenure three, under the next
    /// authority, loads the same record by the same treatment. Tenure three meets the volume from before the damage,
    /// since a refused load wrote nothing: a warm bootstrap submits reads alone and commits with no write of the prefix,
    /// a volume submits a journal block, a checkpoint unit or a fill only once it opened, and the refusal closes
    /// admission, so no fill is reserved. Of the units that the load reads, [`Behind`] shows it. It is the case's way to
    /// ask the load again and no road of the product: no start repairs a unit.
    ///
    /// # Panics
    ///
    /// When the volume ahead of the overwrite differs from the workload, when one of the unit's own reads differs from
    /// the image read beside it, when the overwrite changed a byte beside its four, or a control's any byte, when the
    /// unit does not read back as it was written, or when a command over the media at rest fails.
    fn loads<'a, R: AtRest<'a>>(
        self,
        rig: &mut R,
        (workload, wrote): (Workload, Wrote),
        authority: &mut impl FnMut() -> ServingAuthority,
        given: impl FnOnce(&mut R, &Ahead, &mut ShardRecord) -> Treatment,
    ) -> Found {
        let second = authority();
        let mut record = recorded(second.session(), wrote.captured, wrote.suffix);
        let mut resting = Resting::over(rig);
        let image = Image::of(&record, &mut resting);
        let mut ahead = Ahead::of(self, workload, wrote, &record, &image);
        let read = resting.read(ahead.unit);
        assert!(
            read == image.at(ahead.place),
            "{self}: the unit reads as the image ahead of the write holds it"
        );
        let mut bytes = read.clone();
        if self.damages {
            invert(&mut bytes);
        }
        let second_read = resting.rewritten(ahead.unit, &bytes);
        if let (true, Place::Block(lsn)) = (self.damages, ahead.place) {
            let hole = inserts(&record, lsn, &second_read);
            assert_eq!(
                hole,
                Err(BlockHole::Chunk),
                "the block's header stays whole"
            );
        }
        let saved = resting.image(&image.places);
        resting.end();
        assert!(
            second_read == saved[image.position(ahead.place)],
            "{self}: the unit reads back as the saved image holds it"
        );
        ahead.bytes = [read, second_read];
        let owed = image.overwritten(self.damages.then_some(ahead.place));
        assert_eq!(
            image.changed(&owed, &saved),
            [],
            "{self}: the overwrite changes its four bytes alone"
        );
        for line in ahead.lines() {
            eprintln!("{line}");
        }
        let treatment = given(rig, &ahead, &mut record);
        let retained = recovered(rig, second, (&record, &ahead.workload), treatment);
        let behind = (retained.load.outcome != MetadataOutcome::Open).then(|| {
            let mut resting = Resting::over(rig);
            let units = resting.image(&image.places);
            resting.end();
            Behind {
                units: units.len(),
                changed: image.changed(&saved, &units),
                named: record.checkpoint == Some(ahead.wrote.captured.named),
            }
        });
        let third = (ahead.owed.refuses && behind.is_some()).then(|| {
            let mut resting = Resting::over(rig);
            resting.rewritten(ahead.unit, image.at(ahead.place));
            resting.end();
            recovered(rig, authority(), (&record, &ahead.workload), treatment)
        });
        Found {
            ahead,
            retained,
            behind,
            third,
        }
    }
}

/// What the case read behind a load that did not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Behind {
    /// The units of the slot and of the journal it read again, and those that differ from their bytes ahead of the
    /// load.
    units: usize,
    changed: Vec<Place>,
    /// Whether the fixture's record still names the checkpoint. The record is a value and no store holds it.
    named: bool,
}

/// A cycle's outcome.
pub(crate) struct Found {
    pub(crate) ahead: Ahead,
    pub(crate) retained: Retained,
    pub(crate) behind: Option<Behind>,
    /// What tenure three served over the volume with the damage taken back, behind a refusal that is owed alone.
    pub(crate) third: Option<Retained>,
}

impl Found {
    /// The rule of [`judged`] the cycle broke; where it owes an open also `OpenReadsNothingAgain` for units read again
    /// or a third load behind it. Behind a refusal that is owed also `RefusalReadsAgain` where the case did not read
    /// each unit of the load again, `RefusalKeepsTheVolume` for a unit the load changed, `RecordNamesTheCheckpoint` for
    /// a record that lost it, and `RefusalStandsOnTheDamage` where tenure three did not end as a control of the
    /// workload owes: the volume or the record then refuses, or loses an entry, for another reason than the damage.
    pub(crate) fn verdict(&self) -> Result<(), &'static str> {
        judged(&self.retained, &self.ahead.workload, &self.ahead.owed)?;
        if !self.ahead.owed.refuses {
            return match (&self.behind, &self.third) {
                (None, None) => Ok(()),
                _ => Err("OpenReadsNothingAgain"),
            };
        }
        let again = self.behind.as_ref();
        match again.filter(|behind| behind.units == self.ahead.reads) {
            None => Err("RefusalReadsAgain"),
            Some(behind) if !behind.changed.is_empty() => Err("RefusalKeepsTheVolume"),
            Some(behind) if !behind.named => Err("RecordNamesTheCheckpoint"),
            Some(_) if self.whole() != Some(Ok(())) => Err("RefusalStandsOnTheDamage"),
            Some(_) => Ok(()),
        }
    }

    /// Tenure three held to what a control of the workload owes, or `None` where the cycle ran none.
    fn whole(&self) -> Option<Result<(), &'static str>> {
        let third = self.third.as_ref()?;
        Some(judged(third, &self.ahead.workload, &Owed::default()))
    }

    /// The cycle's one line. A field the cycle does not ask reads `-`. An object whose read returned other bytes stands
    /// under `wrong` alone, and one whose lookup gave no object under `no-hit`.
    ///
    /// `slot-withheld` is the slot's count alone. The report gives no count of the journal's withheld entries, and the
    /// line of a refusal says so, `journal-withheld not-exposed`. Behind a refusal the third load, whose words end the
    /// line, shows that no journal entry was withheld ahead of the damage: a load that withholds one refuses. On an open
    /// the exact list of hits shows it.
    pub(crate) fn line(&self) -> String {
        let Self {
            ahead,
            retained,
            behind,
            third,
        } = self;
        let mut line = format!(
            "damage-cycle {} session {:#x} over {:#x} place {} unit {} {} unchanged {} record {} rule {}",
            ahead.cycle,
            retained.session,
            retained.checkpoint_session,
            ahead.place,
            ahead.unit,
            words(retained, ""),
            behind.as_ref().map_or_else(
                || "-".to_owned(),
                |behind| format!("{}/{}", behind.units - behind.changed.len(), behind.units)
            ),
            behind
                .as_ref()
                .map_or("-", |behind| if behind.named { "names" } else { "lost" }),
            self.verdict().err().unwrap_or("held"),
        );
        if matches!(retained.load.outcome, MetadataOutcome::Unloadable(_)) {
            line.push_str(" journal-withheld not-exposed");
        }
        if let (Some(third), Some(whole)) = (third, self.whole()) {
            line.push_str(&format!(
                " third-session {:#x} {} third-rule {}",
                third.session,
                words(third, "third-"),
                whole.err().unwrap_or("held"),
            ));
        }
        line
    }
}

/// The words of one load in its cycle's line, each field's name behind `of`.
fn words(retained: &Retained, of: &str) -> String {
    let Load { outcome, report } = retained.load;
    let (end, refusal) = match outcome {
        MetadataOutcome::Open => ("live", "-".to_owned()),
        MetadataOutcome::Unloadable(refusal) => ("refused", format!("{refusal:?}")),
        _ => ("other", "-".to_owned()),
    };
    let omitted = match outcome {
        MetadataOutcome::Open => retained.omitted.to_string(),
        _ => "-".to_owned(),
    };
    let damage = match report.first_damage {
        None => "-".to_owned(),
        Some(UnitDamage::Chunk { unit }) => format!("chunk@{unit}"),
        Some(_) => "other".to_owned(),
    };
    let cause = report.cause;
    let cause = cause.map_or_else(|| "-".to_owned(), |cause| format!("{cause:?}"));
    let missed: Vec<u8> = retained.missed.iter().map(|&(n, _)| n).collect();
    let wrong: Vec<u8> = retained.wrong.iter().map(|&(n, _)| n).collect();
    let fields = [
        ("end", end.to_owned()),
        ("refusal", refusal),
        ("cause", cause),
        ("installed", retained.installed.to_string()),
        ("omitted", omitted),
        ("failed-units", report.failed_units.to_string()),
        ("first-damage", damage),
        ("damaged-suffixes", report.suffix_damage.to_string()),
        ("unread-units", report.unread_units.to_string()),
        ("unread-blocks", report.suffix_unread.to_string()),
        ("slot-withheld", report.slot_withheld.to_string()),
        ("hits", list(&retained.served)),
        ("no-hit", list(&missed)),
        ("wrong", list(&wrong)),
    ];
    fields
        .map(|(name, value)| format!("{of}{name} {value}"))
        .join(" ")
}

/// Runs every cycle of `arms` in the fixed order over the rig's one volume, each tenure under the next authority of
/// `authority`, whose sessions ascend, and prints each cycle's line.
///
/// # Panics
///
/// At the first cycle that breaks a rule, with the rule and the cycle's line.
pub(crate) fn series<'a, R: AtRest<'a>>(
    rig: &mut R,
    arms: &[Arm],
    mut authority: impl FnMut() -> ServingAuthority,
) -> usize {
    let mut held = 0;
    for cycle in cycles(arms) {
        let found = cycle.run(rig, &mut authority, |_, _, _| Treatment::Warm);
        eprintln!("{}", found.line());
        if let Err(rule) = found.verdict() {
            panic!("{rule}: {}", found.line());
        }
        held += 1;
    }
    held
}

/// Reads the order of the rows once a seed with no damage behind it: tenure one of each seed of
/// [`Arm::OneOfTwoUnits`] and, once it closed, the two data units of its checkpoint by commands of their own. Prints
/// one line a seed, and returns the seeds whose order differs from `rows`, which are [`ROWS`]. No tenure loads what it
/// wrote.
pub(crate) fn orders<'a, R: AtRest<'a>>(
    rig: &mut R,
    rows: &[[u8; 54]],
    mut authority: impl FnMut() -> ServingAuthority,
) -> Vec<u8> {
    let mut differ = Vec::new();
    for (seed, fixed) in (1..).zip(rows) {
        let workload = Arm::OneOfTwoUnits.workload(seed);
        let (first, next) = (authority(), authority());
        let wrote = wrote(rig, first, &workload);
        let record = recorded(next.session(), wrote.captured, None);
        let mut resting = Resting::over(rig);
        let image = Image::of(&record, &mut resting);
        resting.end();
        let held: Vec<Vec<u8>> = (rows_read(&record, &image).iter())
            .map(|rows| rows.iter().map(stored).collect())
            .collect();
        let lens: Vec<usize> = held.iter().map(Vec::len).collect();
        let stands = held.concat() == fixed && lens == Arm::OneOfTwoUnits.data_units();
        let units: Vec<String> = held.iter().map(|rows| list(rows)).collect();
        let word = if stands { "fixed" } else { "differs" };
        eprintln!(
            "damage-rows seed {seed} order {word} rows {}",
            units.join(" ")
        );
        if !stands {
            differ.push(seed);
        }
    }
    differ
}

/// Holds the rows of each seed to `rows` by [`orders`] and returns how many seeds held.
///
/// # Panics
///
/// Behind the lines of every seed, where the order of one differs.
fn ordered<'a, R: AtRest<'a>>(
    rig: &mut R,
    rows: &[[u8; 54]],
    authority: impl FnMut() -> ServingAuthority,
) -> usize {
    let differ = orders(rig, rows, authority);
    assert!(
        differ.is_empty(),
        "the rows of the seeds {differ:?} stand in another order than the fixed one"
    );
    rows.len()
}

/// Fixture authorities of ascending sessions, from the one the package cases' first tenure serves under.
fn authorities() -> impl FnMut() -> ServingAuthority {
    let mut attempts = 1;
    move || {
        attempts += 1;
        ServingAuthority::fixture_under(session_at(3, attempts))
    }
}

/// Runs [`RUNS`]' run `run` over one simulated medium and returns how many cycles it held.
fn simulated(run: usize) -> usize {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    series(&mut rig, RUNS[run], authorities())
}

/// A load whose journal below the certified end holds a damaged block refuses whole, and each control beside it
/// serves the journaled objects by their records alone.
#[test]
fn a_damaged_block_below_the_certified_end_refuses_the_whole_load() {
    assert_eq!(simulated(0), 25);
}

/// A load over a damaged data unit installs every entry of the other unit but the covered object's and reports the one
/// unit; where the slot has no other data unit it refuses whole.
#[test]
fn a_damaged_data_unit_costs_its_rows_alone_or_the_load_where_no_whole_entry_is_left() {
    assert_eq!(simulated(1), 50);
}

/// A load refuses whole over a damaged block at or above the certified end when a later command's block behind it
/// passes its checks.
#[test]
fn a_damaged_block_above_the_certified_end_with_a_later_command_behind_it_refuses_the_whole_load() {
    assert_eq!(simulated(2), 21);
}

/// The capture pass gives the rows of each seed in the order the arm fixes, read back with no damage.
#[test]
fn the_capture_pass_orders_the_rows_of_each_seed_as_fixed() {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    assert_eq!(orders(&mut rig, &ROWS, authorities()), Vec::<u8>::new());
}

/// The run of the rows fails where one seed's rows stand in another order than the fixed one, and names that seed: here
/// the fixed rows of seed 3 name two objects in each other's place.
#[test]
fn a_seed_whose_rows_stand_in_another_order_fails_the_run_of_the_rows() {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    let mut rows = ROWS;
    rows[2].swap(40, 41);
    let message = failure(|| ordered(&mut rig, &rows, authorities()));
    assert!(
        message.contains("the rows of the seeds [3] stand"),
        "{message}"
    );
}

/// Each run names itself, its sheet, its cycles and its volume ahead of its first cycle and behind its last one. A run
/// that fails in a cycle gives the first of the two lines alone: here every write at rest also turns a byte of another
/// unit that the load reads, a blank journal block or, where the workload has no journal, data unit 2.
#[test]
fn a_run_gives_its_last_line_behind_its_last_cycle_alone() {
    let lines = |run: Run, stray: Option<u64>| {
        let arena = arena_on(TestPlatform::heap(4096));
        let mut rig = Simulated::new(&arena, Fault::ControllerReset);
        rig.stray = stray;
        let mut lines = Vec::new();
        let ran = std::panic::AssertUnwindSafe(|| {
            run.over(&mut rig, authorities(), |line| lines.push(line));
        });
        (std::panic::catch_unwind(ran).is_ok(), lines)
    };
    let blank = Some(u64::from(block_unit(10)));
    for (run, name, cycles, stray) in [
        (Run::Rows, "rows", 12, None),
        (Run::Arms(0), "run-1", 25, blank),
        (Run::Arms(1), "run-2", 50, Some(11)),
        (Run::Arms(2), "run-3", 21, blank),
    ] {
        let [first, last] = ["first", "last"].map(|at| {
            format!("damage-run {at} name {name} sheet 403ee09bc99bfd082956d9315d253c2f43ca581464dcfc2dd22e3ef23ea16e01 cycles {cycles} capacity 4194304 admission passed-by")
        });
        assert_eq!(lines(run, None), (true, vec![first.clone(), last]));
        if stray.is_some() {
            assert_eq!(lines(run, stray), (false, vec![first]), "{name}");
        }
    }
}

/// A cycle's line states each quantity in its own place, for the damaged cycle of two data units under seed 2: unit 2
/// of slot 0 is prefix unit 11, and the objects without a hit are that unit's rows and the covered object, 11. An
/// object whose read returns other bytes stands under `wrong` and is no object without a hit, for a control of the
/// slot's only data unit in which object 7's record was replaced between the tenures. A refusal's line ends with what
/// its report does not give and with the words of the third load.
#[test]
fn a_cycle_prints_one_line_in_a_fixed_form() {
    let found = planted(Arm::OneOfTwoUnits, 2, |_, _, _| Treatment::Warm);
    assert_eq!(
        found.line(),
        "damage-cycle arm B1 kind damaged seed 2 session 0x300000008 over 0x300000006 place slot-unit-2 unit 11 end live refusal - cause - installed 40 omitted 1 failed-units 1 first-damage chunk@2 damaged-suffixes 0 unread-units 0 unread-blocks 0 slot-withheld 0 hits 1,2,3,4,5,6,8,10,12,13,14,15,17,20,21,22,23,24,25,26,27,28,30,31,33,35,37,40,42,43,44,45,47,48,49,50,51,52,53,54 no-hit 7,9,11,16,18,19,29,32,34,36,38,39,41,46 wrong - unchanged - record - rule held"
    );
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    rig.damage = Some(Damage::Body(7));
    let found = ran(&mut rig, Arm::OnlyUnit.cycle(1, false), |_, _, _| {
        Treatment::Warm
    });
    assert!(
        found
            .line()
            .contains(" no-hit 6 wrong 7 unchanged - record - rule ExactBytes"),
        "{}",
        found.line()
    );
    let found = planted(Arm::OnlyUnit, 1, |_, _, _| Treatment::Warm);
    assert_eq!(
        found.line(),
        "damage-cycle arm B2 kind damaged seed 1 session 0x300000008 over 0x300000006 place slot-unit-1 unit 10 end refused refusal StaleWrite cause Saved installed 0 omitted - failed-units 1 first-damage chunk@1 damaged-suffixes 0 unread-units 0 unread-blocks 0 slot-withheld 0 hits - no-hit 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24 wrong - unchanged 2/2 record names rule held journal-withheld not-exposed third-session 0x30000000a third-end live third-refusal - third-cause - third-installed 23 third-omitted 1 third-failed-units 0 third-first-damage - third-damaged-suffixes 0 third-unread-units 0 third-unread-blocks 0 third-slot-withheld 0 third-hits 1,2,3,4,5,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24 third-no-hit 6 third-wrong - third-rule held"
    );
}

/// One cycle over `rig`'s medium whose tenure two is given what `plant` leaves.
fn ran<'a>(
    rig: &mut Simulated<'a>,
    cycle: Cycle,
    plant: impl FnOnce(&mut Simulated<'a>, &Ahead, &mut ShardRecord) -> Treatment,
) -> Found {
    let found = cycle.run(rig, &mut authorities(), plant);
    eprintln!("{}", found.line());
    found
}

/// One damaged cycle of `arm` whose tenure two is given what `plant` leaves, over a medium of its own.
fn planted(
    arm: Arm,
    seed: u8,
    plant: impl FnOnce(&mut Simulated<'_>, &Ahead, &mut ShardRecord) -> Treatment,
) -> Found {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    ran(&mut rig, arm.cycle(seed, true), plant)
}

/// What the damaged cycle of `arm` under seed 1 fixes ahead of its overwrite, over the image of its tenure one's
/// volume as `edit` leaves it.
fn fixed_over(arm: Arm, edit: impl FnOnce(&ShardRecord, &Wrote, &mut Image)) -> Ahead {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    let mut authority = authorities();
    let workload = arm.workload(1);
    let wrote = wrote(&mut rig, authority(), &workload);
    let record = recorded(authority().session(), wrote.captured, wrote.suffix);
    let mut resting = Resting::over(&mut rig);
    let mut image = Image::of(&record, &mut resting);
    resting.end();
    edit(&record, &wrote, &mut image);
    Ahead::of(arm.cycle(1, true), workload, wrote, &record, &image)
}

/// The entries that the whole INSERTs of journal block `lsn` name.
fn journaled(record: &ShardRecord, image: &Image, lsn: u64) -> Vec<CaptureEntry> {
    let entries = image.inserts(record, lsn).expect("a whole block");
    entries.into_iter().flatten().collect()
}

/// Lays `entries` over the named slot of `image` as the units of its checkpoint.
fn lay_slot(record: &ShardRecord, image: &mut Image, entries: &[CaptureEntry]) {
    let NamedCheckpoint {
        session, capture, ..
    } = named(record);
    let checkpoint = Checkpoint {
        shard: record.shard,
        session,
        capture,
    };
    let units = encode(Crc32c::detect(), checkpoint, entries, layout().slot_units);
    for (unit, bytes) in (0..).zip(units.expect("the slot holds the rows")) {
        image.lay(Place::Slot(unit), &bytes[..]);
    }
}

/// A checkpoint that also holds the journaled objects fails its cycle ahead of the damage: a control over it would
/// serve each of them from the slot and show nothing of the journal.
#[test]
fn a_slot_with_a_row_beside_the_captured_objects_fails_ahead_of_the_damage() {
    let message = failure(|| {
        fixed_over(Arm::CertifiedBlock, |record, wrote, image| {
            let mut entries = wrote.entries.clone();
            entries.extend((0..3).flat_map(|lsn| journaled(record, image, lsn)));
            lay_slot(record, image, &entries);
        })
    });
    assert!(
        message.contains("the slot holds a row of each captured object and no other"),
        "{message}"
    );
}

/// A data unit that fails its checks ahead of the damage fails its cycle there: the load would lose that unit's rows
/// whether or not the overwrite damaged it. The changed byte is the unit's last, behind its rows, so each key still
/// stands on the unit.
#[test]
fn a_data_unit_that_fails_its_checks_already_fails_ahead_of_the_damage() {
    let message = failure(|| {
        fixed_over(Arm::OneOfTwoUnits, |_, _, image| {
            let at = image.position(Place::Slot(1));
            image.units[at][IO_UNIT - 1] ^= 0xFF;
        })
    });
    assert!(
        message.contains("each unit of the named slot passes its checks"),
        "{message}"
    );
}

/// A command whose block holds anything beside one whole INSERT of each object of its group fails its cycle ahead of
/// the damage: four REPLACEs that insert the group's own entries, or a REMOVE behind the four INSERTs.
#[test]
fn a_journal_block_with_another_record_than_its_group_s_inserts_fails_ahead_of_the_damage() {
    let absent = |entry: &CaptureEntry| Identity {
        allocation: entry.allocation + 1,
        ..identity_of(entry)
    };
    let replaces = |new: CaptureEntry| Record::Replace {
        old: absent(&new),
        cause: Cause::Evict,
        new,
    };
    type Wrong<'f> = &'f dyn Fn(Vec<CaptureEntry>) -> Vec<Record>;
    let wrong: [Wrong<'_>; 2] = [
        &|entries| entries.into_iter().map(replaces).collect(),
        &|entries| {
            let remove = Record::Remove {
                identity: absent(&entries[3]),
                cause: Cause::Evict,
            };
            let inserts = entries.into_iter().map(Record::Insert);
            inserts.chain([remove]).collect()
        },
    ];
    for records in wrong {
        let message = failure(|| {
            fixed_over(Arm::CertifiedBlock, |record, _, image| {
                let records = records(journaled(record, image, 0));
                let session = named(record).session;
                let block = suffix_block_on(record.shard, session, 0, &records);
                image.lay(Place::Block(0), &block);
            })
        });
        assert!(
            message.contains("holds one whole INSERT of each object of its group alone"),
            "{message}"
        );
    }
}

/// The rows of the one-unit slot's only data unit, the entries that the pass gave, and the keys on that unit.
fn only_unit() -> (Vec<Vec<CaptureEntry>>, Vec<CaptureEntry>, Vec<Vec<u8>>) {
    let mut listed = Default::default();
    fixed_over(Arm::OnlyUnit, |record, wrote, image| {
        let keys = keys_on(record, &Arm::OnlyUnit.workload(1), image);
        listed = (rows_read(record, image), wrote.entries.clone(), keys);
    });
    listed
}

/// A slot whose rows stand on other data units than the arm fixes fails its cycle, and the load's outcome follows the
/// arm and not the units that were read: the captured objects of the one-unit slot on two units would otherwise owe an
/// open that loses half of them.
#[test]
fn a_slot_of_other_data_units_than_its_arm_s_fails_ahead_of_the_damage() {
    let cycle = Arm::OnlyUnit.cycle(1, true);
    assert!(cycle.owes().refuses);
    let (mut rows, pass, mut keys) = only_unit();
    let behind = rows[0].split_off(12);
    rows.push(behind);
    let behind = keys[0].split_off(12);
    keys.push(behind);
    let message = failure(|| cycle.slot_holds(&rows, &pass, &keys));
    assert!(message.contains("the rows of each data unit"), "{message}");
}

/// A unit in whose bytes two rows stand in each other's place fails its cycle ahead of the damage where the slot reader
/// lists its rows in the fixed order all the same, as one that sorts them by their slot would: here the list is the one
/// of the unit as the writer left it.
#[test]
fn a_unit_with_two_rows_in_each_other_s_place_fails_whatever_order_the_slot_reader_gives() {
    let cycle = Arm::OneOfTwoUnits.cycle(1, true);
    let mut listed = Default::default();
    fixed_over(cycle.arm, |record, wrote, image| {
        let rows = rows_read(record, image);
        let mut swapped = wrote.entries.clone();
        swapped.swap(0, 1);
        let mut other = Image {
            places: image.places.clone(),
            units: image.units.clone(),
        };
        lay_slot(record, &mut other, &swapped);
        let keys = keys_on(record, &cycle.arm.workload(1), &other);
        assert_eq!((keys[0][0], keys[0][1]), (ROWS[0][1], ROWS[0][0]));
        listed = (rows, wrote.entries.clone(), keys);
    });
    let (rows, pass, keys) = listed;
    let message = failure(|| cycle.slot_holds(&rows, &pass, &keys));
    assert!(
        message.contains("the keys stand in the units' bytes in the order of the rows"),
        "{message}"
    );
}

/// A captured entry with no pair of expiry times fails its cycle ahead of the damage: the load leaves it out, and the
/// covered object's would give the count that the INVALIDATE owes with no INVALIDATE applied.
#[test]
fn a_captured_entry_with_no_expiry_times_fails_ahead_of_the_damage() {
    let cycle = Arm::OnlyUnit.cycle(1, false);
    let (mut rows, mut pass, keys) = only_unit();
    for entry in rows[0].iter_mut().chain(&mut pass) {
        if entry.key == key(6) {
            (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
        }
    }
    let message = failure(|| cycle.slot_holds(&rows, &pass, &keys));
    assert!(
        message.contains("object 6 lies in one extent with a pair of expiry times"),
        "{message}"
    );
}

/// An overwrite that changes a unit beside the picked one fails its cycle, a control's among them. The other unit is
/// a blank block behind the journal's head, which turns nothing of what the load serves.
#[test]
fn an_overwrite_that_changes_another_unit_fails_ahead_of_tenure_two() {
    for damages in [false, true] {
        let arena = arena_on(TestPlatform::heap(4096));
        let mut rig = Simulated::new(&arena, Fault::ControllerReset);
        rig.stray = Some(u64::from(block_unit(10)));
        let cycle = Arm::CertifiedBlock.cycle(1, damages);
        let message = failure(|| ran(&mut rig, cycle, |_, _, _| Treatment::Warm));
        assert!(
            message.contains("the overwrite changes its four bytes alone"),
            "{message}"
        );
    }
}

/// A cycle of seed 1 of the certified block in which, from the end of command `from` at rest to the end of the unit's
/// second read, the picked block and a blank one behind the journal's head stand in each other's place: a command of
/// that span reaches the other unit. `from` counts behind the cycle's image. Returns the message of its failure.
fn crossed(damages: bool, from: usize) -> String {
    let reads = fixed_over(Arm::CertifiedBlock, |_, _, _| {}).reads;
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    let units = [block_unit(0), block_unit(10)].map(u64::from);
    rig.crossed = Some(([reads + from, reads + 3], units));
    let cycle = Arm::CertifiedBlock.cycle(1, damages);
    failure(|| ran(&mut rig, cycle, |_, _, _| Treatment::Warm))
}

/// A control whose own two reads and write reach another unit than the image's place writes back what it read, leaves
/// every byte as it was and prints the other unit's bytes: it fails ahead of its write.
#[test]
fn a_unit_whose_first_read_differs_from_the_image_fails_ahead_of_the_write() {
    let message = crossed(false, 0);
    assert!(
        message.contains("the unit reads as the image ahead of the write holds it"),
        "{message}"
    );
}

/// A damaged cycle whose write and second read reach another unit than its first read reads back what it wrote, and
/// fails against the saved image, which holds the picked unit whole.
#[test]
fn a_unit_whose_second_read_differs_from_the_saved_image_fails_ahead_of_tenure_two() {
    let message = crossed(true, 1);
    assert!(
        message.contains("the unit reads back as the saved image holds it"),
        "{message}"
    );
}

/// A volume that the load refuses whether or not the cycle damaged a unit fails its damaged cycle by the third load's
/// rule alone: the refusal itself, its account and the units behind it are those that the damage owes. The first
/// command's block, below the certified end, is whole and holds one INSERT of each object of its group. In the first
/// volume its first INSERT names incarnation 0 of its slot, which no allocation carries; in the second one two INSERTs
/// name one extent, and the load withholds both.
#[test]
fn a_volume_that_refuses_ahead_of_the_damage_fails_by_its_third_load() {
    type Edit = fn(&mut [CaptureEntry]);
    let unissued: Edit = |entries| entries[0].allocation &= !u64::from(u32::MAX);
    let shared: Edit = |entries| entries[1].extents = entries[0].extents.clone();
    for (edit, refusal) in [
        (unissued, LoadRefusal::StaleWrite),
        (shared, LoadRefusal::Unrestorable),
    ] {
        let arena = arena_on(TestPlatform::heap(4096));
        let mut rig = Simulated::new(&arena, Fault::ControllerReset);
        let mut authority = authorities();
        let cycle = Arm::UncertifiedBlock.cycle(1, true);
        let workload = cycle.arm.workload(cycle.seed);
        let wrote = wrote(&mut rig, authority(), &workload);
        let record = recorded(authority().session(), wrote.captured, wrote.suffix);
        let mut resting = Resting::over(&mut rig);
        let unit = u64::from(block_unit(0));
        let entries = inserts(&record, 0, &resting.read(unit)).expect("a whole block");
        let mut entries: Vec<CaptureEntry> = entries.into_iter().flatten().collect();
        edit(&mut entries);
        let records: Vec<Record> = entries.into_iter().map(Record::Insert).collect();
        let session = named(&record).session;
        let block = suffix_block_on(record.shard, session, 0, &records);
        resting.rewritten(unit, &block);
        resting.end();
        let given = |_: &mut Simulated<'_>, _: &Ahead, _: &mut ShardRecord| Treatment::Warm;
        let found = cycle.loads(&mut rig, (workload, wrote), &mut authority, given);
        eprintln!("{}", found.line());
        let (ahead, third) = (&found.ahead, found.third.as_ref());
        assert_eq!(
            judged(&found.retained, &ahead.workload, &ahead.owed),
            Ok(())
        );
        let third = third.expect("a third load behind the refusal").load.outcome;
        assert_eq!(third, MetadataOutcome::Unloadable(refusal));
        assert_eq!(found.verdict(), Err("RefusalStandsOnTheDamage"));
    }
}

/// Each open that a cycle owes, a control's of each arm and the damaged one of two data units, breaks a rule by name
/// once it reports a refusal's cause, lacks the account of its slot, lists no object without a hit, or stands beside
/// what the cycle reads and loads behind a refusal alone.
#[test]
fn an_open_that_reports_a_cause_or_lacks_its_slot_s_account_fails_in_each_arm() {
    for (arm, damages) in [
        (Arm::CertifiedBlock, false),
        (Arm::OneOfTwoUnits, false),
        (Arm::OneOfTwoUnits, true),
        (Arm::OnlyUnit, false),
        (Arm::UncertifiedBlock, false),
    ] {
        let arena = arena_on(TestPlatform::heap(4096));
        let mut rig = Simulated::new(&arena, Fault::ControllerReset);
        let cycle = arm.cycle(1, damages);
        let mut found = ran(&mut rig, cycle, |_, _, _| Treatment::Warm);
        assert_eq!(found.verdict(), Ok(()), "{cycle}");
        found.retained.load.report.cause = Some(LoadCause::Saved);
        assert_eq!(found.verdict(), Err("OpenReportsNoCause"), "{cycle}");
        found.retained.load.report.cause = None;
        let version = found.retained.load.report.slot_version.take();
        assert_eq!(found.verdict(), Err("AccountStands"), "{cycle}");
        found.retained.load.report.slot_version = version;
        let missed = std::mem::take(&mut found.retained.missed);
        assert_eq!(found.verdict(), Err("MissesStand"), "{cycle}");
        found.retained.missed = missed;
        found.behind = Some(Behind {
            units: found.ahead.reads,
            changed: vec![Place::Slot(0)],
            named: false,
        });
        assert_eq!(found.verdict(), Err("OpenReadsNothingAgain"), "{cycle}");
        found.behind = None;
        found.third = Some(found.retained.clone());
        assert_eq!(found.verdict(), Err("OpenReadsNothingAgain"), "{cycle}");
    }
}

/// A cycle that held breaks each rule by that rule's name once its account differs in that rule's quantity alone.
#[test]
fn the_verdict_names_each_rule_an_account_behind_damage_breaks() {
    use MetadataOutcome::Unloadable;
    type Edit = fn(&mut Found);
    let broken: [(Arm, &str, Edit); 26] = [
        (Arm::OnlyUnit, "RefusalClass", |found| {
            found.retained.load.outcome = Unloadable(LoadRefusal::Unreadable);
        }),
        (Arm::OnlyUnit, "RefusalClass", |found| {
            found.retained.load.report.cause = Some(LoadCause::Limit);
        }),
        (Arm::OnlyUnit, "RefusedLoadServes", |found| {
            found.retained.served.push(1);
        }),
        (Arm::OnlyUnit, "RefusedLoadInstalls", |found| {
            found.retained.installed = 1;
        }),
        (Arm::OnlyUnit, "RefusedLoadAdmits", |found| {
            found.retained.reader = Ok(());
        }),
        (Arm::OnlyUnit, "RefusedLoadAdmits", |found| {
            found.retained.reserved = 1;
        }),
        (Arm::OnlyUnit, "RefusedLoadAdmits", |found| {
            found.retained.reader = Err(RegisterError::ReaderLimit);
        }),
        (Arm::OnlyUnit, "RefusedLoadAdmits", |found| {
            found.retained.unreserved = ReserveError::PayloadFull;
        }),
        (Arm::OnlyUnit, "MissesStand", |found| {
            found.retained.missed.pop();
        }),
        (Arm::OnlyUnit, "MissesStand", |found| {
            found.retained.missed[0].1 = LookupError::Missing;
        }),
        (Arm::OnlyUnit, "AccountStands", |found| {
            found.retained.load.report.slot_version = None;
        }),
        (Arm::OnlyUnit, "FailedUnits", |found| {
            found.retained.load.report.failed_units = 0;
        }),
        (Arm::OneOfTwoUnits, "FailedUnits", |found| {
            found.retained.load.report.first_damage = Some(UnitDamage::Chunk { unit: 2 });
        }),
        (Arm::CertifiedBlock, "DamagedSuffixes", |found| {
            found.retained.load.report.suffix_damage = 0;
        }),
        (Arm::UncertifiedBlock, "NothingWithheld", |found| {
            found.retained.load.report.suffix_unread = 1;
        }),
        (Arm::OneOfTwoUnits, "NothingWithheld", |found| {
            found.retained.load.report.expired = 1;
        }),
        (Arm::OnlyUnit, "ResidualsZero", |found| {
            found.retained.residuals.resident_slots = 1;
        }),
        (Arm::OnlyUnit, "RefusalReadsAgain", |found| {
            found.behind = None;
        }),
        (Arm::CertifiedBlock, "RefusalReadsAgain", |found| {
            found.behind.as_mut().unwrap().units -= 1;
        }),
        (Arm::OnlyUnit, "RefusalKeepsTheVolume", |found| {
            found.behind.as_mut().unwrap().changed.push(Place::Slot(0));
        }),
        (Arm::OnlyUnit, "RecordNamesTheCheckpoint", |found| {
            found.behind.as_mut().unwrap().named = false;
        }),
        (Arm::OnlyUnit, "RefusalStandsOnTheDamage", |found| {
            found.third = None;
        }),
        (Arm::CertifiedBlock, "RefusalStandsOnTheDamage", |found| {
            found.third.as_mut().unwrap().load.outcome = Unloadable(LoadRefusal::StaleWrite);
        }),
        (Arm::UncertifiedBlock, "RefusalStandsOnTheDamage", |found| {
            found.third.as_mut().unwrap().load.report.slot_withheld = 1;
        }),
        (Arm::OneOfTwoUnits, "LoadOpens", |found| {
            found.retained.load.outcome = Unloadable(LoadRefusal::StaleWrite);
        }),
        (Arm::OneOfTwoUnits, "LoadCounts", |found| {
            found.retained.omitted = 1;
        }),
    ];
    for (arm, rule, edit) in broken {
        let mut found = planted(arm, 1, |_, _, _| Treatment::Warm);
        assert_eq!(found.verdict(), Ok(()), "{rule}");
        edit(&mut found);
        assert_eq!(found.verdict(), Err(rule));
    }
}

/// Lays `bytes` over prefix unit `unit` of the medium.
fn lay(rig: &Simulated<'_>, unit: u64, bytes: &[u8]) {
    let start = unit as usize * IO_UNIT;
    rig.media.borrow_mut()[start..start + IO_UNIT].copy_from_slice(bytes);
}

/// A recovery that takes the damaged unit as whole: it reads the unit as it stood ahead of the damage.
fn takes_as_whole(rig: &mut Simulated<'_>, ahead: &Ahead, _: &mut ShardRecord) -> Treatment {
    lay(rig, ahead.unit, &ahead.bytes[0]);
    Treatment::Warm
}

/// A recovery that replays one record no tenure wrote beside the slot, `told`.
fn replays(
    rig: &Simulated<'_>,
    ahead: &Ahead,
    record: &mut ShardRecord,
    told: Record,
) -> Treatment {
    let session = ahead.wrote.captured.named.session;
    let block = suffix_block_on(record.shard, session, 0, &[told]);
    lay(rig, u64::from(block_unit(0)), &block);
    let suffix = Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    };
    record.ancestry = Ancestry::new(&[suffix]).unwrap();
    Treatment::Warm
}

/// The loss that an open of a planted recovery reports: `omitted` entries for the INVALIDATE, and, for a recovery that
/// reports the failed unit, data unit 1.
fn loss(omitted: u64, failed: bool) -> WarmReport {
    WarmReport {
        failed_units: u32::from(failed),
        first_damage: failed.then_some(UnitDamage::Chunk { unit: 1 }),
        slot_version: Some(0),
        omitted,
        ..WarmReport::default()
    }
}

/// Holds `found`, a cycle with a planted recovery, to the objects that the recovery serves, `serves` in key order, a
/// miss of every other one and no wrong byte, to its whole account, which is `loss`, one installed entry for each of
/// `serves` and the journal's tail where the workload has one, and then to `rule`, the name by which the cycle fails.
/// The account leaves out how the recovery read: its second reads, what ended the tail and the cold decision.
fn fails_by(found: &Found, serves: &[u8], loss: WarmReport, rule: &str) {
    let workload = &found.ahead.workload;
    let mut misses = workload.objects();
    misses.retain(|n| !serves.contains(n));
    let retained = &found.retained;
    let missed: Vec<u8> = retained.missed.iter().map(|&(n, _)| n).collect();
    assert_eq!(
        (&retained.served[..], &missed, &retained.wrong[..]),
        (serves, &misses, &[][..]),
        "{rule}: the objects that the planted recovery serves, misses and serves wrong"
    );
    let report = retained.load.report;
    let account = WarmReport {
        installed: serves.len() as u64,
        suffix_tails: u32::from(!workload.journaled.is_empty()),
        suffix_ends: report.suffix_ends,
        second_reads: report.second_reads,
        cold_root: report.cold_root,
        ..loss
    };
    assert_eq!(
        report, account,
        "{rule}: the whole account of the planted recovery"
    );
    assert_eq!(found.verdict(), Err(rule));
}

/// The objects `of` but the covered one of seed 1, object 6.
fn but_covered(of: impl Iterator<Item = u8>) -> Vec<u8> {
    of.filter(|&n| n != 6).collect()
}

/// Control: a recovery that takes the damaged certified block as whole opens with every entry that the workload leaves
/// it, each object's but the covered one's.
#[test]
fn control_a_recovery_that_takes_a_damaged_certified_block_as_whole_fails_by_name() {
    let found = planted(Arm::CertifiedBlock, 1, takes_as_whole);
    fails_by(
        &found,
        &but_covered(1..=36),
        loss(1, false),
        "DamageTakenAsWhole",
    );
}

/// Control: a recovery that installs one entry of the failed unit, and reports the unit as failed, serves an object
/// that owes a miss, 13, beside the 13 of the other unit.
#[test]
fn control_a_recovery_that_installs_an_entry_of_the_failed_unit_fails_by_name() {
    let found = planted(Arm::OneOfTwoUnits, 1, |rig, ahead, record| {
        let lost = &ahead.wrote.entries[0];
        assert!(ahead.owed.lost.contains(&object(&lost.key)));
        replays(rig, ahead, record, Record::Insert(lost.clone()))
    });
    assert_eq!(found.retained.load.report.failed_units, 1);
    let serves = [7, 9, 13, 16, 18, 19, 29, 32, 34, 36, 38, 39, 41, 46];
    fails_by(&found, &serves, loss(0, true), "FailedUnitEntryInstalled");
}

/// Control: a recovery that leaves one untouched entry out, object 46's, and names it in no count of its report fails
/// retention.
#[test]
fn control_a_recovery_that_leaves_an_untouched_entry_out_unreported_fails_by_name() {
    let found = planted(Arm::OneOfTwoUnits, 1, |rig, ahead, record| {
        let kept = ahead.wrote.entries.last().expect("a row on the other unit");
        assert!(
            ahead
                .owed
                .hits(&ahead.workload)
                .contains(&object(&kept.key))
        );
        let told = Record::Remove {
            identity: identity_of(kept),
            cause: Cause::Evict,
        };
        replays(rig, ahead, record, told)
    });
    let report = found.retained.load.report;
    let named = (report.failed_units, report.omitted, report.slot_withheld);
    assert_eq!(
        named,
        (1, 0, 0),
        "the report names the failed unit and no other loss"
    );
    let serves = [7, 9, 16, 18, 19, 29, 32, 34, 36, 38, 39, 41];
    fails_by(&found, &serves, loss(0, true), "RetainedSetServed");
}

/// A planted recovery earns its rule's name behind its whole account: one that restores object 46's entry with a
/// deadline long past serves and misses the objects of the control that leaves the entry out, breaks the same rule and
/// reports the same failed unit, no omitted and no withheld entry, and it counts the entry as expired.
#[test]
fn a_planted_recovery_that_reports_an_expired_entry_earns_no_name() {
    let found = planted(Arm::OneOfTwoUnits, 1, |rig, ahead, record| {
        let kept = ahead.wrote.entries.last().expect("a row on the other unit");
        let told = Record::Replace {
            old: identity_of(kept),
            cause: Cause::Evict,
            new: CaptureEntry {
                allocation: kept.allocation + 1,
                deadline_ns: 1_000_001,
                lifetime_ms: 1,
                ..kept.clone()
            },
        };
        replays(rig, ahead, record, told)
    });
    let report = found.retained.load.report;
    let named = (report.failed_units, report.omitted, report.slot_withheld);
    assert_eq!((named, report.expired), ((1, 0, 0), 1));
    assert_eq!(found.verdict(), Err("RetainedSetServed"));
    let serves = [7, 9, 16, 18, 19, 29, 32, 34, 36, 38, 39, 41];
    let message = failure(|| fails_by(&found, &serves, loss(0, true), "RetainedSetServed"));
    assert!(
        message.contains("the whole account of the planted recovery"),
        "{message}"
    );
}

/// Control: a recovery that takes the slot's only data unit as whole opens with every entry that the workload leaves
/// it, each object's but the covered one's.
#[test]
fn control_a_recovery_that_takes_the_only_data_unit_as_whole_fails_by_name() {
    let found = planted(Arm::OnlyUnit, 1, takes_as_whole);
    fails_by(
        &found,
        &but_covered(1..=24),
        loss(1, false),
        "DamageTakenAsWhole",
    );
}

/// Control: a recovery that opens cold where the load owes a refusal serves nothing, as a refusal does, gives no
/// account of a load, and fails.
#[test]
fn control_a_recovery_that_opens_with_nothing_installed_fails_by_name() {
    let found = planted(Arm::OnlyUnit, 1, |_, _, _| Treatment::Cold);
    fails_by(
        &found,
        &[],
        WarmReport::default(),
        "OpensWithNothingInstalled",
    );
}

/// Control: a recovery that takes the damaged uncertified block as whole opens with every entry that the workload
/// leaves it, each object's but the covered one's.
#[test]
fn control_a_recovery_that_takes_a_damaged_uncertified_block_as_whole_fails_by_name() {
    let found = planted(Arm::UncertifiedBlock, 1, takes_as_whole);
    fails_by(
        &found,
        &but_covered(1..=36),
        loss(1, false),
        "DamageTakenAsWhole",
    );
}

/// A recovery that reads no block behind the damaged one: the later command's block, its witness, reads blank.
fn reads_no_witness(rig: &Simulated<'_>, ahead: &Ahead) {
    let witness = ahead.witness.expect("a later command's block");
    lay(rig, u64::from(block_unit(witness)), &[0; IO_UNIT]);
}

/// Control: a recovery that reads no block behind the damaged one takes it as the unflushed tail, and opens with the
/// checkpoint's entries, but the covered object's, and those of the command ahead of it, objects 25 to 28.
#[test]
fn control_a_recovery_that_takes_the_damaged_block_as_the_tail_fails_by_name() {
    let found = planted(Arm::UncertifiedBlock, 1, |rig, ahead, _| {
        reads_no_witness(rig, ahead);
        Treatment::Warm
    });
    assert_eq!(found.retained.installed, 23 + 4);
    fails_by(
        &found,
        &but_covered(1..=28),
        loss(1, false),
        "DamageTakenAsTail",
    );
}

/// A planted recovery earns its rule's name by the objects it serves and not by their count: one that installs the
/// damaged command's four entries in the place of the command ahead of it installs as many as the control of the tail
/// and breaks the same rule, and fails as that control.
#[test]
fn a_planted_recovery_that_serves_as_many_other_objects_earns_no_name() {
    let found = planted(Arm::UncertifiedBlock, 1, |rig, ahead, record| {
        reads_no_witness(rig, ahead);
        let Place::Block(damaged) = ahead.place else {
            panic!("the arm damages a block");
        };
        let entries = inserts(record, damaged, &ahead.bytes[0]).expect("a whole block");
        let entries = entries.into_iter().flatten();
        let records: Vec<Record> = entries.map(Record::Insert).collect();
        let session = named(record).session;
        let block = suffix_block_on(record.shard, session, 0, &records);
        lay(rig, u64::from(block_unit(0)), &block);
        Treatment::Warm
    });
    assert_eq!(found.retained.installed, 23 + 4);
    assert_eq!(found.verdict(), Err("DamageTakenAsTail"));
    let serves = but_covered(1..=28);
    let message = failure(|| fails_by(&found, &serves, loss(1, false), "DamageTakenAsTail"));
    assert!(
        message.contains("the objects that the planted recovery serves"),
        "{message}"
    );
}
