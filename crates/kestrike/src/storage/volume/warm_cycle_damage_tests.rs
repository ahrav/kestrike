//! A load over a unit that was damaged at rest: the warm cycle's own two tenures, with four bytes of one unit
//! overwritten between tenure one's close, which returned every command, and tenure two's attach.
//!
//! Four [`Arm`]s fix the workload and the unit. Two damage a journal block, below the suffix's certified end and above
//! it with a later command's whole block behind it, and the load refuses whole. Two damage a data unit of the named
//! checkpoint slot: with a whole entry left on another unit the load installs the rest and reports the unit, and with
//! none left it refuses whole. Each damaged [`Cycle`] inverts bytes 128 to 131 of its unit, behind the unit's record
//! header, which stays whole; its control takes the same steps over the same unit and writes the same bytes back.
//!
//! A cycle fixes what its load owes before tenure two attaches: [`Ahead`] reads the named slot and the journal from
//! the cut back from the volume by commands of their own, holds them to the workload and to what tenure one's writers
//! report, picks the unit by the arm's rule, and derives [`Owed`], and with it every object that may miss, from the
//! workload, the seed and the order of the checkpoint's rows. Nothing that tenure two served enters it.
//! [`judged`] then holds the load to it, and behind a refusal [`Found`] holds each unit to its bytes ahead of the load.
//!
//! Who wrote what: tenure one's unit commands wrote the slot and the product's journal writer the blocks, each group
//! of four INSERT records in one command. The harness, in a store's place, set the cut, the suffix's certified end and
//! the volume's, and it built the shard record and the coverage copy, as for every warm cycle. The rows stand in the
//! order of the product's capture pass.
//!
//! The cases here run over the simulated device. A pass shows the load alone: no clear of the record, no start behind
//! a refusal, no restart sequence and no reservation, and neither an unread unit nor a torn write.
//!
//! [`AtRest`] is what a rig adds to run a cycle, so the cycles name no device. The controls plant five wrong
//! recoveries in what the simulated rig gives tenure two, and each fails by the rule of its own name.

use std::rc::Rc;

use super::super::sim_tests::{block_unit, layout, suffix_block_on};
use super::{
    Fault, Load, Owed, Retained, Rig, Simulated, Treatment, Workload, Wrote, arena_on, judged,
    recorded, recovered, wait, wrote,
};
use crate::failover::records::{Ancestry, NamedCheckpoint, ShardRecord, Suffix, UNIT_ENTRIES};
use crate::storage::device::sim::{SimDisk, sim_attached};
use crate::storage::device::{
    CommandTable, CommandToken, DeviceRange, PoolKind, Rejected, Terminal,
};
use crate::storage::ledger::EngineBudget;
use crate::storage::publish_tests::key;
use crate::storage::record::Crc32c;
use crate::storage::recovery::checkpoint::UnitDamage;
use crate::storage::recovery::delta::{self, Block, BlockHole, Cause, Record, identity_of};
use crate::storage::recovery::delta_replay::replayed;
use crate::storage::recovery::{LoadCause, LoadRefusal, session_at};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, DEPTH, config_for, facts};
use crate::storage::{BufferArena, IO_UNIT, MetadataOutcome, ServingAuthority};

/// The bytes of a unit that a damaged cycle inverts.
const DAMAGED: std::ops::Range<usize> = 128..132;

/// A [`Rig`] whose media a cycle also reaches while no volume is attached.
pub(crate) trait AtRest<'a>: Rig<'a> {
    fn arena(&self) -> &'a BufferArena<TestPlatform>;

    /// A command table over a fresh driver of the rig's media.
    fn table(&mut self) -> CommandTable<'a, Self::Disk>;

    /// Runs the device once and then takes the commands that ended.
    fn poll(&mut self, table: &mut CommandTable<'a, Self::Disk>, out: &mut Vec<Terminal<'a>>);

    /// Ends the driver of `table`, which holds no command.
    fn end(&mut self, table: CommandTable<'a, Self::Disk>);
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
    }

    fn end(&mut self, table: CommandTable<'a, SimDisk>) {
        drop(table);
        self.control = None;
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

    const fn damaged_cycles(self) -> u8 {
        match self {
            Self::CertifiedBlock | Self::OneOfTwoUnits | Self::OnlyUnit => 12,
            Self::UncertifiedBlock => 10,
        }
    }

    /// The arm's cycles in their fixed order: a control ahead of each damaged cycle under the same seed, the seeds
    /// ascending from 1, and one more control of seed 1 behind the last.
    pub(crate) fn order(self) -> Vec<Cycle> {
        let cycle = move |seed, damages| Cycle {
            arm: self,
            seed,
            damages,
        };
        (1..=self.damaged_cycles())
            .flat_map(|seed| [cycle(seed, false), cycle(seed, true)])
            .chain([cycle(1, false)])
            .collect()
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
        let at = self.places.iter().position(|&(of, _)| of == place);
        &self.units[at.unwrap_or_else(|| panic!("the load reads no {place}"))]
    }

    /// What a whole INSERT of each record of journal block `lsn` names, or the check that refuses the block.
    fn inserts(&self, record: &ShardRecord, lsn: u64) -> Result<Vec<u8>, BlockHole> {
        inserts(record, lsn, self.at(Place::Block(lsn)))
    }
}

/// The objects whose INSERT `bytes` holds whole as journal block `lsn` of `record`'s one suffix.
///
/// # Errors
///
/// The check that refuses the block.
fn inserts(record: &ShardRecord, lsn: u64, bytes: &[u8]) -> Result<Vec<u8>, BlockHole> {
    let session = record.ancestry.as_slice()[0].session;
    let block = Block {
        shard: record.shard,
        session,
        lsn,
    };
    let parts = delta::decode(Crc32c::detect(), block, session, bytes, Vec::new())?;
    let whole = parts.iter().filter(|(head, _)| head.count == 1);
    let inserted = whole.filter_map(|(head, body)| delta::halves(head.kind, body, session)?.1);
    Ok(inserted.map(|new| object(&new.identity.key)).collect())
}

/// The object whose [`key`] is `of`.
fn object(of: &[u8; 32]) -> u8 {
    assert_eq!(*of, key(of[0]), "a key of the workload");
    of[0]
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
    /// The later block whose passed checks make a hole at or above the certified end damage.
    witness: Option<u64>,
    pub(crate) owed: Owed,
}

impl Ahead {
    /// Picks the cycle's place and derives what its load owes, from `image`, the volume ahead of the overwrite.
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
        let rows = rows_read(record, &workload, image);
        let pass: Vec<u8> = (wrote.entries.iter())
            .map(|entry| object(&entry.key))
            .collect();
        let units: Vec<&[u8]> = pass.chunks(UNIT_ENTRIES as usize).collect();
        assert_eq!(
            rows, units,
            "the units hold the pass's entries in its order"
        );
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
        let owed = cycle.owes(place, &rows);
        if let Some(suffix) = suffix {
            assert!(
                workload.objects().iter().any(|n| !pass.contains(n)),
                "an object has its entry in the journal alone"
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
            assert_eq!(rows.concat(), ROWS[seed], "{cycle}: the order of the rows");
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
            witness,
            owed,
        }
    }

    /// The two lines a cycle prints before tenure two attaches: what it fixed, with who wrote or set each part, and
    /// the overwritten unit's bytes ahead of the overwrite and behind it.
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
            Some(suffix) => line.push_str(&format!(
                " witness {} journal-writer product cut {} harness certified {} harness volume-certified {} harness head {} tenure-one end {} harness",
                self.witness.map_or_else(|| "-".to_owned(), |lsn| format!("block-{lsn}")),
                suffix.start,
                suffix.certified,
                wrote.certified_to,
                wrote.commands.last().map_or(suffix.start, |last| last.end),
                suffix.end,
            )),
            None => line.push_str(" journal-writer none cut 0 harness"),
        }
        for (data, rows) in self.rows.iter().enumerate() {
            line.push_str(&format!(" rows-{} {}", data + 1, list(rows)));
        }
        line.push_str(&format!(" may-miss {}", list(&self.misses())));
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

    /// The objects that owe no hit, in key order.
    fn misses(&self) -> Vec<u8> {
        let hits = self.owed.hits(&self.workload);
        let mut misses = self.workload.objects();
        misses.retain(|n| !hits.contains(n));
        misses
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

/// The captured objects whose keys stand on each data unit of the named slot, in the order of their places there, as
/// `image` holds them.
fn rows_read(record: &ShardRecord, workload: &Workload, image: &Image) -> Vec<Vec<u8>> {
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

/// Holds the journal on the volume to `suffix` and to the writer: each group's INSERTs stand whole in the blocks of
/// one command, which names its own start, the first at the cut; the record's and the volume's certified ends lie
/// where the last certified group ends; and the load reads past the last command.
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
        assert_eq!(
            held, *group,
            "the command from {} holds its group",
            command.start
        );
    }
    let certified = commands[workload.certified - 1].end;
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
                        .is_ok_and(|held| !held.is_empty())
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

    /// What the load owes once `place` is damaged, with the checkpoint's `rows` by data unit. A control owes a whole
    /// load.
    fn owes(self, place: Place, rows: &[Vec<u8>]) -> Owed {
        match place {
            _ if !self.damages => Owed::default(),
            Place::Block(_) => Owed {
                refuses: true,
                damaged_suffixes: 1,
                ..Owed::default()
            },
            Place::Slot(unit) if rows.len() == 1 => Owed {
                refuses: true,
                failed_unit: Some(unit),
                ..Owed::default()
            },
            Place::Slot(unit) => {
                let mut lost = rows[unit as usize - 1].clone();
                lost.sort_unstable();
                Owed {
                    failed_unit: Some(unit),
                    lost,
                    ..Owed::default()
                }
            }
        }
    }

    /// Runs the cycle: tenure one under `first`, the overwrite, and tenure two under `second`, whose session is the
    /// higher one. `given` is called between the overwrite and tenure two's attach and names tenure two's treatment;
    /// a control plants a wrong recovery there, in the volume or the record that tenure two is given. Prints
    /// [`Ahead::lines`] ahead of that attach.
    ///
    /// # Panics
    ///
    /// When the volume ahead of the overwrite differs from the workload, or a command over the media at rest fails.
    pub(crate) fn run<'a, R: AtRest<'a>>(
        self,
        rig: &mut R,
        (first, second): (ServingAuthority, ServingAuthority),
        given: impl FnOnce(&mut R, &Ahead, &mut ShardRecord) -> Treatment,
    ) -> Found {
        let workload = self.arm.workload(self.seed);
        let wrote = wrote(rig, first, &workload);
        let mut record = recorded(second.session(), wrote.captured, wrote.suffix);
        let mut resting = Resting::over(rig);
        let image = Image::of(&record, &mut resting);
        let mut ahead = Ahead::of(self, workload, wrote, &record, &image);
        let read = resting.read(ahead.unit);
        let mut bytes = read.clone();
        if self.damages {
            bytes[DAMAGED].iter_mut().for_each(|byte| *byte ^= 0xFF);
        }
        resting.write(ahead.unit, &bytes);
        let second_read = resting.read(ahead.unit);
        assert!(
            second_read == bytes,
            "{self}: the unit reads back as it was written"
        );
        if let (true, Place::Block(lsn)) = (self.damages, ahead.place) {
            let hole = inserts(&record, lsn, &second_read);
            assert_eq!(
                hole,
                Err(BlockHole::Chunk),
                "the block's header stays whole"
            );
        }
        ahead.bytes = [read, second_read];
        let saved = resting.image(&image.places);
        resting.end();
        for line in ahead.lines() {
            eprintln!("{line}");
        }
        let treatment = given(rig, &ahead, &mut record);
        let retained = recovered(rig, second, (&record, &ahead.workload), treatment);
        let behind = (retained.load.outcome != MetadataOutcome::Open).then(|| {
            let mut resting = Resting::over(rig);
            let units = resting.image(&image.places);
            resting.end();
            let changed = image.places.iter().zip(saved.iter().zip(&units));
            Behind {
                units: units.len(),
                changed: changed
                    .filter(|(_, (was, is))| was != is)
                    .map(|(&(place, _), _)| place)
                    .collect(),
                named: record.checkpoint == Some(ahead.wrote.captured.named),
            }
        });
        Found {
            ahead,
            retained,
            behind,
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
}

impl Found {
    /// The rule of [`judged`] the cycle broke; behind a refusal also `RefusalKeepsTheVolume` for a unit the load
    /// changed and `RecordNamesTheCheckpoint` for a record that lost it.
    pub(crate) fn verdict(&self) -> Result<(), &'static str> {
        judged(&self.retained, &self.ahead.workload, &self.ahead.owed)?;
        match &self.behind {
            Some(behind) if !behind.changed.is_empty() => Err("RefusalKeepsTheVolume"),
            Some(behind) if !behind.named => Err("RecordNamesTheCheckpoint"),
            _ => Ok(()),
        }
    }

    /// The cycle's one line. A field the cycle does not ask reads `-`.
    pub(crate) fn line(&self) -> String {
        let Self {
            ahead,
            retained,
            behind,
        } = self;
        let Load { outcome, report } = retained.load;
        let (end, refusal) = match outcome {
            MetadataOutcome::Open => ("live", "-".to_owned()),
            MetadataOutcome::Unloadable(refusal) => ("refused", format!("{refusal:?}")),
            _ => ("other", "-".to_owned()),
        };
        let open = outcome == MetadataOutcome::Open;
        let damage = match report.first_damage {
            None => "-".to_owned(),
            Some(UnitDamage::Chunk { unit }) => format!("chunk@{unit}"),
            Some(_) => "other".to_owned(),
        };
        let mut missed = ahead.workload.objects();
        missed.retain(|n| !retained.served.contains(n));
        let wrong: Vec<u8> = retained.wrong.iter().map(|&(n, _)| n).collect();
        format!(
            "damage-cycle {} session {:#x} over {:#x} place {} unit {} end {end} refusal {refusal} cause {} installed {} omitted {} failed-units {} first-damage {damage} damaged-suffixes {} unread-units {} unread-blocks {} withheld {} hits {} no-hit {} wrong {} unchanged {} record {} rule {}",
            ahead.cycle,
            retained.session,
            retained.checkpoint_session,
            ahead.place,
            ahead.unit,
            report
                .cause
                .map_or_else(|| "-".to_owned(), |cause| format!("{cause:?}")),
            retained.installed,
            if open {
                retained.omitted.to_string()
            } else {
                "-".to_owned()
            },
            report.failed_units,
            report.suffix_damage,
            report.unread_units,
            report.suffix_unread,
            report.slot_withheld,
            list(&retained.served),
            list(&missed),
            list(&wrong),
            behind.as_ref().map_or_else(
                || "-".to_owned(),
                |behind| format!("{}/{}", behind.units - behind.changed.len(), behind.units)
            ),
            behind
                .as_ref()
                .map_or("-", |behind| if behind.named { "names" } else { "lost" }),
            self.verdict().err().unwrap_or("held"),
        )
    }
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
    let cycles: Vec<Cycle> = arms.iter().flat_map(|arm| arm.order()).collect();
    for cycle in &cycles {
        let tenures = (authority(), authority());
        let found = cycle.run(rig, tenures, |_, _, _| Treatment::Warm);
        eprintln!("{}", found.line());
        if let Err(rule) = found.verdict() {
            panic!("{rule}: {}", found.line());
        }
    }
    cycles.len()
}

/// Reads the order of the rows once a seed with no damage behind it: tenure one of each seed of
/// [`Arm::OneOfTwoUnits`] and, once it closed, the two data units of its checkpoint by commands of their own. Prints
/// one line a seed, and returns the seeds whose order differs from [`ROWS`]. No tenure loads what it wrote.
pub(crate) fn orders<'a, R: AtRest<'a>>(
    rig: &mut R,
    mut authority: impl FnMut() -> ServingAuthority,
) -> Vec<u8> {
    let mut differ = Vec::new();
    for (seed, fixed) in (1..).zip(&ROWS) {
        let workload = Arm::OneOfTwoUnits.workload(seed);
        let (first, next) = (authority(), authority());
        let wrote = wrote(rig, first, &workload);
        let record = recorded(next.session(), wrote.captured, None);
        let mut resting = Resting::over(rig);
        let image = Image::of(&record, &mut resting);
        resting.end();
        let rows = rows_read(&record, &workload, &image);
        let stands = rows.concat() == fixed;
        let units: Vec<String> = rows.iter().map(|rows| list(rows)).collect();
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

/// A load over a damaged data unit installs what the other unit holds and reports the one unit; where the slot has no
/// other data unit it refuses whole.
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
    assert_eq!(orders(&mut rig, authorities()), Vec::<u8>::new());
}

/// A cycle's line states each quantity in its own place, for the damaged cycle of two data units under seed 2: unit 2
/// of slot 0 is prefix unit 11, and the objects without a hit are that unit's rows and the covered object, 11.
#[test]
fn a_cycle_prints_one_line_in_a_fixed_form() {
    let found = planted(Arm::OneOfTwoUnits, 2, |_, _, _| Treatment::Warm);
    assert_eq!(
        found.line(),
        "damage-cycle arm B1 kind damaged seed 2 session 0x300000008 over 0x300000006 place slot-unit-2 unit 11 end live refusal - cause - installed 40 omitted 1 failed-units 1 first-damage chunk@2 damaged-suffixes 0 unread-units 0 unread-blocks 0 withheld 0 hits 1,2,3,4,5,6,8,10,12,13,14,15,17,20,21,22,23,24,25,26,27,28,30,31,33,35,37,40,42,43,44,45,47,48,49,50,51,52,53,54 no-hit 7,9,11,16,18,19,29,32,34,36,38,39,41,46 wrong - unchanged - record - rule held"
    );
}

/// One damaged cycle of `arm` whose tenure two is given what `plant` leaves, over a medium of its own.
fn planted(
    arm: Arm,
    seed: u8,
    plant: impl FnOnce(&mut Simulated<'_>, &Ahead, &mut ShardRecord) -> Treatment,
) -> Found {
    let arena = arena_on(TestPlatform::heap(4096));
    let mut rig = Simulated::new(&arena, Fault::ControllerReset);
    let mut authority = authorities();
    let cycle = Cycle {
        arm,
        seed,
        damages: true,
    };
    let found = cycle.run(&mut rig, (authority(), authority()), plant);
    eprintln!("{}", found.line());
    found
}

/// A cycle that held breaks each rule by that rule's name once its account differs in that rule's quantity alone.
#[test]
fn the_verdict_names_each_rule_an_account_behind_damage_breaks() {
    use MetadataOutcome::Unloadable;
    type Edit = fn(&mut Found);
    let broken: [(Arm, &str, Edit); 15] = [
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
        (Arm::OnlyUnit, "RefusalKeepsTheVolume", |found| {
            found.behind.as_mut().unwrap().changed.push(Place::Slot(0));
        }),
        (Arm::OnlyUnit, "RecordNamesTheCheckpoint", |found| {
            found.behind.as_mut().unwrap().named = false;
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

/// Control: a recovery that takes the damaged certified block as whole opens with every entry.
#[test]
fn control_a_recovery_that_takes_a_damaged_certified_block_as_whole_fails_by_name() {
    let found = planted(Arm::CertifiedBlock, 1, takes_as_whole);
    assert_eq!(found.verdict(), Err("DamageTakenAsWhole"));
}

/// Control: a recovery that installs one entry of the failed unit, and reports the unit as failed, serves an object
/// that owes a miss.
#[test]
fn control_a_recovery_that_installs_an_entry_of_the_failed_unit_fails_by_name() {
    let found = planted(Arm::OneOfTwoUnits, 1, |rig, ahead, record| {
        let lost = &ahead.wrote.entries[0];
        assert!(ahead.owed.lost.contains(&object(&lost.key)));
        replays(rig, ahead, record, Record::Insert(lost.clone()))
    });
    assert_eq!(found.retained.load.report.failed_units, 1);
    assert_eq!(found.verdict(), Err("FailedUnitEntryInstalled"));
}

/// Control: a recovery that leaves one untouched entry out and names it in no count of its report fails retention.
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
    assert_eq!(found.verdict(), Err("RetainedSetServed"));
}

/// Control: a recovery that takes the slot's only data unit as whole opens with every entry.
#[test]
fn control_a_recovery_that_takes_the_only_data_unit_as_whole_fails_by_name() {
    let found = planted(Arm::OnlyUnit, 1, takes_as_whole);
    assert_eq!(found.verdict(), Err("DamageTakenAsWhole"));
}

/// Control: a recovery that opens cold where the load owes a refusal serves nothing, as a refusal does, and fails.
#[test]
fn control_a_recovery_that_opens_with_nothing_installed_fails_by_name() {
    let found = planted(Arm::OnlyUnit, 1, |_, _, _| Treatment::Cold);
    assert!(found.retained.served.is_empty());
    assert_eq!(found.verdict(), Err("OpensWithNothingInstalled"));
}

/// Control: a recovery that takes the damaged uncertified block as whole opens with every entry.
#[test]
fn control_a_recovery_that_takes_a_damaged_uncertified_block_as_whole_fails_by_name() {
    let found = planted(Arm::UncertifiedBlock, 1, takes_as_whole);
    assert_eq!(found.verdict(), Err("DamageTakenAsWhole"));
}

/// Control: a recovery that reads no block behind the damaged one takes it as the unflushed tail, and opens with the
/// checkpoint's entries and those of the command ahead of it.
#[test]
fn control_a_recovery_that_takes_the_damaged_block_as_the_tail_fails_by_name() {
    let found = planted(Arm::UncertifiedBlock, 1, |rig, ahead, _| {
        let witness = ahead.witness.expect("a later command's block");
        lay(rig, u64::from(block_unit(witness)), &[0; IO_UNIT]);
        Treatment::Warm
    });
    assert_eq!(found.retained.installed, 23 + 4);
    assert_eq!(found.verdict(), Err("DamageTakenAsTail"));
}
