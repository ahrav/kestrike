use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, Put, Seen, last_open, own_euid, put};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::ledger::Book;
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Class, Op, Request, key_bytes};
use super::super::cell::owner::{Opened, Shape};
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::rules::{Composition, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::units::{Live, Units};
use super::commands::{counted, watched};
use super::commands_tests::Lingering;
use super::crash::{Reused, checking, filled};
use super::crash_tests::{Cycle, SESSION, Stale, check, fill, rows_of, tagged, tenure};
use super::damage::{
    Account, Behind, Damage, First, Kind, Place, UNACCOUNTED, Volume, chosen, damage_command,
    damaging, lost_on, owing, refused, served,
};
use super::hold_tests::Scratch;
use super::instants::{Given, Watch, line, recorded};
use super::owner::{Publisher, Tenured};
use super::owner_tests::{Doubled, Run, shape, shard_read, tenured_by};
use super::reading::{Found, Open, node};
use crate::bind::OwnerLock;
use crate::failover::records::{Ancestry, Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::host::incarnation::SHORT;
use crate::storage::checkpoint::UnitDamage;
use crate::storage::device::sim::{Media, media};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::record::HeaderMismatch;
use crate::storage::store::Key;
use crate::storage::{IO_UNIT, RecoveryReport};

const MARKER: &str = "marker-of-the-case";
/// The bytes between the exercise's bytes and the marker's block.
const LAST: u64 = 2 * IO_UNIT as u64;

fn given(kind: Kind) -> Given {
    Given {
        kind: Some(kind),
        ..Given::default()
    }
}

/// A cycle over one simulated medium that its tenures share, and the volume file that `damage` runs over: the
/// medium's bytes, sparse up to the exercise's bytes, and one block more that holds the marker.
struct Laid {
    cycle: Cycle,
    media: Media,
    doubled: Doubled,
    scratch: Scratch,
    /// The byte of the volume file at which its last whole block starts, the marker's: two units above the
    /// exercise's bytes unless a case moves it.
    marked: u64,
    /// Whether `damage` opens the volume file to append. Linux then puts each positioned write at the file's end,
    /// so a run writes and syncs its unit and reads the unit it aimed at back whole.
    appends: bool,
}

impl Laid {
    fn over(mut cycle: Cycle) -> Self {
        // The first tenure's one checkpoint is then the cold open's, whose cut lies below every act of the fill.
        cycle.ceiling_ns = super::owner_tests::LIMIT_S * 1_000_000_000;
        Self {
            media: media(cycle.shape.bytes + IO_UNIT as u64),
            marked: cycle.base().bytes + LAST,
            appends: false,
            cycle,
            doubled: Doubled::new(),
            scratch: Scratch::new(),
        }
    }

    /// Eight keys, whose named checkpoint holds one data unit.
    fn small() -> Self {
        Self::over(Cycle::new())
    }

    /// Sixty-four keys, of which the seed's pattern leaves 44 filled: three entries past the 41 that one unit
    /// holds, so the named checkpoint holds two data units.
    fn wide() -> Self {
        let (small, large) = (4096, 240_000);
        let workload = include_str!("../cell/fixtures/workload.json");
        let mut stated: Value = serde_json::from_str(workload).unwrap();
        stated["sizes"]["object_bytes"] = json!([small, large]);
        stated["sizes"]["large_object_bytes"] = large.into();
        stated["sizes"]["population_objects"] = 64.into();
        let scratch = Scratch::new();
        let path = scratch.path().join("workload.json");
        std::fs::write(&path, stated.to_string()).unwrap();
        let class = |metadata, body| Class { metadata, body };
        let wide = Shape {
            bytes: 256 << 20,
            keys: 128,
            classes: vec![class(64, small), class(256, large)],
            ..shape()
        };
        let mut laid = Self::over(Cycle::over(path, 64, wide));
        laid.scratch = scratch;
        laid
    }

    /// `start` runs the tenure of start `ordinal` over the medium with `commands` beside it, and writes the end
    /// record of one that stopped clean behind an accepted open.
    fn start<T: Send>(
        &mut self,
        (ordinal, given): (u64, &Given),
        commands: impl FnOnce(&AtomicBool) -> T + Send,
    ) -> (Tenured, T) {
        let arena = self.cycle.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self.cycle.shape.bytes);
        rig.media = Rc::clone(&self.media);
        let over = (&mut rig, &mut self.doubled);
        let (tenured, done, _) = tenure(&self.cycle, over, (ordinal, given), commands);
        if tenured.open != Opened::Refused {
            assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
            self.cycle.ended(ordinal);
        }
        (tenured, done)
    }

    /// `killed` runs the tenure of start `ordinal` over the medium with `commands` beside it and a kill behind them,
    /// and writes no end record.
    fn killed<T: Send>(
        &mut self,
        of: (u64, &Given),
        commands: impl FnOnce() -> T + Send,
    ) -> (Tenured, T) {
        let arena = self.cycle.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self.cycle.shape.bytes);
        rig.media = Rc::clone(&self.media);
        let over = (&mut rig, &mut self.doubled);
        let (tenured, done, _) = tenure(&self.cycle, over, of, |kill| {
            let done = commands();
            kill.store(true, std::sync::atomic::Ordering::Release);
            done
        });
        (tenured, done)
    }

    /// `tenured` runs the tenure of start `ordinal` over the medium up to its open, where it stops, with `publish`
    /// as the publisher of its records.
    fn tenured(&mut self, (ordinal, given): (u64, &Given), publish: &Publisher<'_>) -> Tenured {
        self.cycle.started(ordinal, given);
        let arena = self.cycle.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self.cycle.shape.bytes);
        rig.media = Rc::clone(&self.media);
        let (base, keys) = (self.cycle.base(), self.cycle.exercise.keys);
        let park = Box::new(|| ());
        let watch = Watch::of(self.cycle.dir(), base, (ordinal, keys), given.instant, park);
        let _watching = watched((base, ordinal), given, watch.unwrap());
        let run = Run {
            pattern: counted(&self.cycle.acts),
            keys,
            shape: self.cycle.shape.clone(),
            publish,
            ..Run::of(ordinal)
        };
        tenured_by(&mut rig, &mut self.doubled, &self.cycle.setup, run)
    }

    /// The volume file, over the medium's bytes as they stand, with `last` in its last whole block, which starts at
    /// [`Laid::marked`], and a part of a block behind it.
    fn volume(&self, last: &[u8]) -> PathBuf {
        const CHUNK: usize = 1 << 20;
        let path = self.scratch.path().join("volume");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(self.marked + IO_UNIT as u64 + 512).unwrap();
        for (at, chunk) in self.media.borrow().chunks(CHUNK).enumerate() {
            if chunk.iter().any(|byte| *byte != 0) {
                file.write_all_at(chunk, (at * CHUNK) as u64).unwrap();
            }
        }
        file.write_all_at(last, self.marked).unwrap();
        path
    }

    /// `damage` runs the command over the volume file at `path` with `units` active, and returns its exit and its
    /// output.
    fn damage(&mut self, path: &PathBuf, of: (Kind, &str), units: &mut dyn Units) -> (i32, String) {
        // The cycle's setup holds the state directory's owner lock: another directory's in its place frees it for
        // the command, and `relock` takes it back.
        self.cycle.setup.lock = OwnerLock::acquire(self.scratch.path()).unwrap();
        let open = |namespace: &str, serial: &str| {
            let identity = super::super::cell::exercise::identity_serial;
            let own = identity(self.cycle.dir(), self.cycle.base()).unwrap();
            assert_eq!((namespace, serial), ("nvme1n1", own.as_str()));
            let start = OwnerLock::acquire(self.cycle.dir());
            assert!(start.is_err(), "the command holds a start off the volume");
            let other = commands::lifecycle(self.cycle.dir());
            assert!(other.is_err(), "the command holds the lifecycle lock");
            let mut options = std::fs::OpenOptions::new();
            let options = options.read(true).write(true).append(self.appends);
            Ok(Volume::over(options.open(path).unwrap()))
        };
        let mut out = Vec::new();
        let over = (units, &mut clock_us as &mut dyn FnMut() -> Option<u64>);
        let exit = damaging(&self.cycle.exercise, own_euid(), of, over, open, &mut out);
        self.cycle.setup.relock();
        (exit, String::from_utf8(out).unwrap())
    }

    /// `damaged` runs `damage` with `kind` over the medium's bytes and puts the volume's bytes back on it.
    fn damaged(&mut self, kind: Kind) {
        let path = self.volume(&marker(MARKER));
        let (exit, _) = self.damage(&path, (kind, MARKER), &mut idle());
        assert_eq!(exit, 0, "{kind:?}");
        self.land(&path);
    }

    /// `land` puts the bytes of the volume file at `path` back on the medium.
    fn land(&self, path: &PathBuf) {
        let file = std::fs::File::open(path).unwrap();
        file.read_exact_at(&mut self.media.borrow_mut(), 0).unwrap();
    }

    /// `land_damage` puts `wrote`, a unit that a run wrote as a chunk kind's damage, on the unit of the medium that
    /// it is the damage of: the one with the same bytes but for the first behind its record header.
    fn land_damage(&self, wrote: &[u8; IO_UNIT]) {
        let mut whole = *wrote;
        whole[116] ^= 0xff;
        let mut media = self.media.borrow_mut();
        let aimed = |at: &usize| media[*at..*at + IO_UNIT] == whole;
        let aimed: Vec<usize> = (0..media.len()).step_by(IO_UNIT).filter(aimed).collect();
        let [at] = aimed[..] else {
            panic!("premise: the run aimed its write at one unit, of {aimed:?}");
        };
        media[at..at + IO_UNIT].copy_from_slice(wrote);
    }

    /// The bytes of the volume file at `path` that a command could reach: the medium's, and the last block.
    fn bytes(&self, path: &PathBuf) -> Vec<u8> {
        let file = std::fs::File::open(path).unwrap();
        let len = self.media.borrow().len();
        let mut bytes = vec![0; len + IO_UNIT];
        file.read_exact_at(&mut bytes[..len], 0).unwrap();
        file.read_exact_at(&mut bytes[len..], self.marked).unwrap();
        bytes
    }

    fn record(&self, ordinal: u64) -> Option<Damage> {
        recorded(self.cycle.dir(), "damage", ordinal, self.cycle.base()).unwrap()
    }

    fn account(&self, ordinal: u64) -> Account {
        let account = Account::read(self.cycle.dir(), self.cycle.base(), ordinal);
        account.unwrap().expect("the start's account")
    }

    /// The keys whose last ledger row is a fill.
    fn filled(&self) -> BTreeSet<u64> {
        let keys = filled(&self.cycle.ledger()).into_iter().map(|(key, _)| key);
        keys.collect()
    }
}

/// The marker's block as the cell writes it.
fn marker(text: &str) -> Vec<u8> {
    let object = json!({"cell": "cell-a", "marker": text, "slot": 3});
    let mut block = format!("CELL-MARKER 1\n{object}").into_bytes();
    block.resize(IO_UNIT, 0);
    block
}

/// The units of a cycle with no unit active.
fn idle() -> Lingering {
    Lingering::default()
}

/// `check` over a connection that answers the reads of `key` with a hit of `bytes`, whatever the owner answers.
fn check_hitting(exercise: &Exercise, key: u64, bytes: Vec<u8>) -> (i32, String) {
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        let hit = Some((key, bytes));
        Ok(Stale { call, hit })
    };
    check_over(exercise, (commands::answering, connect))
}

/// `check` over `seams`: whether an owner listens, and the connection to it.
fn check_over<C: Call>(
    exercise: &Exercise,
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Acts, &Opening) -> Result<C, String>,
    ),
) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let (exercise, mut out) = (exercise.clone(), Vec::new());
    let exit = checking(exercise, own_euid(), &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// The keys whose bytes stand in `unit`: the encodings of a checkpoint row and of a journal record both hold a key
/// whole, so this reads the keys on a unit with none of the product's decoders. A journal record that spans blocks
/// holds its key in the first, so this names no key of a record whose later part alone lies in the unit.
fn keys_in(unit: &[u8], keys: u64) -> BTreeSet<u64> {
    let holds = |key: &u64| unit.windows(32).any(|bytes| *bytes == key_bytes(*key));
    (0..keys).filter(holds).collect()
}

#[test]
fn each_kind_damages_one_unit_that_the_product_s_reader_then_fails_and_names_the_keys_on_it() {
    let mut laid = Laid::wide();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    let (first, filled) = laid.start((1, &plain), |_| fill(&exercise, &plain));
    assert_eq!((first.open, filled), (Opened::Cold, (0, String::new())));
    let written = laid.filled();
    assert_eq!(written.len(), 44, "three entries past one unit's 41");
    // Behind the fill's own stop the journal holds the pattern's blocks, and behind a clean restart the named
    // checkpoint holds the pattern's entries.
    let blocks = laid.volume(&marker(MARKER));
    let cases = [
        (Kind::BlockHeader, "block-header", 1, blocks.clone()),
        (Kind::BlockChunk, "block-chunk", 1, blocks),
    ];
    for (kind, row, ordinal, path) in cases {
        damaged_as(&mut laid, (kind, row), ordinal, &path);
        laid.volume(&marker(MARKER));
    }
    let (second, ()) = laid.start((2, &plain), |_| ());
    assert_eq!(second.open, Opened::Warm);
    for (kind, row) in [
        (Kind::UnitHeader, "unit-header"),
        (Kind::UnitChunk, "unit-chunk"),
    ] {
        let path = laid.volume(&marker(MARKER));
        let record = damaged_as(&mut laid, (kind, row), 2, &path);
        assert_eq!((record.unit, record.units), (Some(2), Some(3)));
        assert_eq!(record.keys.len(), 3, "the entries of the last unit");
        assert!(record.keys.iter().all(|key| written.contains(key)));
    }
    // A block that holds the record of an invalidation names its key. The eight keys' fill writes one act a block,
    // so with each of them certified the middle block is the ninth act's, the first invalidation.
    let mut small = Laid::small();
    let exercise = small.cycle.exercise.clone();
    assert_eq!(small.start((1, &plain), |_| fill(&exercise, &plain)).1.0, 0);
    let acts = small.cycle.acts.acts();
    certified_at(&small, acts.len() as u64);
    let path = small.volume(&marker(MARKER));
    let record = damaged_as(&mut small, (Kind::BlockChunk, "block-chunk"), 1, &path);
    let gone = acts[acts.len() / 2];
    let named = (gone.op, record.blocks, record.keys);
    assert_eq!(named, (Op::Invalidate, vec![8], vec![gone.key]));
}

/// `damaged_as` runs `damage` over the volume file at `path` and holds what it did to `kind`: one unit changed, as
/// the kind states, and a record whose verdict is `row` and whose keys are those whose bytes stood in the unit. It
/// removes the record, so the next kind can run behind the same start.
fn damaged_as(laid: &mut Laid, (kind, row): (Kind, &str), ordinal: u64, path: &PathBuf) -> Damage {
    let ahead = laid.bytes(path);
    let (exit, out) = laid.damage(path, (kind, MARKER), &mut idle());
    assert_eq!(exit, 0, "{kind:?}");
    let record = laid.record(ordinal).expect("the damage record");
    assert_eq!(out, format!("\nDAMAGE {}\n", line(&record).trim_end()));
    let behind = laid.bytes(path);
    let units = |bytes: &[u8]| Vec::from_iter(bytes.chunks(IO_UNIT).map(<[u8]>::to_vec));
    let (was, is) = (units(&ahead), units(&behind));
    let changed: Vec<usize> = (0..was.len()).filter(|at| was[*at] != is[*at]).collect();
    let at = usize::try_from(record.offset).unwrap() / IO_UNIT;
    assert_eq!(changed, [at], "{kind:?}: one unit, at the record's offset");
    let (was, is) = (&was[at], &is[at]);
    let differ: Vec<usize> = (0..IO_UNIT).filter(|at| was[*at] != is[*at]).collect();
    match kind {
        Kind::UnitHeader | Kind::BlockHeader => assert!(is.iter().all(|byte| *byte == 0)),
        Kind::UnitChunk | Kind::BlockChunk => {
            assert!(matches!(differ[..], [at] if at >= 116), "{differ:?}");
        }
    }
    assert_eq!((record.kind, record.ahead.as_str()), (kind, "whole"));
    assert_eq!(record.behind, row);
    let stored = shard_read(&laid.cycle.setup);
    let (stored, read) = (stored.value(), record.suffix.unwrap());
    let last = stored.ancestry.as_slice().last().unwrap();
    let stated = [read.session, read.start, read.certified, read.end];
    assert_eq!(stated, [last.session, last.start, last.certified, last.end]);
    let of_slot = kind.word().starts_with("checkpoint");
    let slot = of_slot.then(|| stored.checkpoint.unwrap().slot);
    let placed = (record.slot, record.blocks.len(), record.cut);
    assert_eq!(placed, (slot, usize::from(!of_slot), stored.cut));
    let on = keys_in(was, laid.cycle.exercise.keys);
    assert!(!on.is_empty(), "premise: the unit holds a key");
    assert_eq!(record.keys, Vec::from_iter(on), "{kind:?}");
    std::fs::remove_file(laid.cycle.dir().join(record_name("damage", ordinal))).unwrap();
    let again = laid.damage(path, (kind, MARKER), &mut idle());
    assert_eq!(again, none(), "{kind:?}: the unit fails its reader");
    assert!(laid.bytes(path) == behind && laid.record(ordinal).is_none());
    record
}

/// The place of each kind's unit by the volume's own arithmetic: unit `u` of slot `k` is prefix unit
/// `9 + k*S + u`, and journal block `L` is prefix unit `9 + K*S + L mod J`. The layout has `K` 2, `S` 4 and `J` 16.
#[test]
fn each_kind_takes_the_unit_at_its_place_and_inside_the_exercise_s_bytes() {
    let mut laid = Laid::small();
    laid.start((1, &Given::default()), |_| ());
    let read = shard_read(&laid.cycle.setup);
    let layout = Layout {
        units: 9 + 2 * 4 + 16,
        slots: 2,
        slot_units: 4,
        entries: 100,
    };
    let record = |(start, cut, certified): (u64, u64, u64), units: Option<u32>| {
        let suffix = Suffix {
            session: 9,
            start,
            certified,
            end: certified + 5,
        };
        let named = |units| NamedCheckpoint {
            slot: 1,
            session: 9,
            capture: 1,
            units,
        };
        ShardRecord {
            ancestry: Ancestry::new(&[suffix]).unwrap(),
            checkpoint: units.map(named),
            cut,
            ..*read.value()
        }
    };
    let taken = |kind, record: &ShardRecord, cap: u64| {
        let (place, offset) = chosen(kind, (record, &layout), cap * 4096).ok()?;
        let number = match place {
            Place::Unit { unit, .. } => unit.into(),
            Place::Block { lsn, .. } => lsn,
        };
        Some((number, offset))
    };
    let (block, unit) = (Kind::BlockHeader, Kind::UnitChunk);
    let rows = [
        // Blocks 8 to 14: the cut is the later of the start and the cut, and block 15 is not certified.
        (block, (4, 8, 15), None, 33, Some((11, (9 + 8 + 11) * 4096))),
        // Blocks 30 to 34: block 32 lies at the region's first place again.
        (block, (30, 8, 35), None, 33, Some((32, (9 + 8) * 4096))),
        (block, (4, 15, 15), None, 33, None),
        (unit, (4, 8, 15), Some(3), 33, Some((2, (9 + 4 + 2) * 4096))),
        (unit, (4, 8, 15), Some(1), 33, None),
        (unit, (4, 8, 15), None, 33, None),
        // Unit 15 of the prefix ends at 16 units, the exercise's last byte, and one unit past 15.
        (unit, (4, 8, 15), Some(3), 16, Some((2, 15 * 4096))),
        (unit, (4, 8, 15), Some(3), 15, None),
    ];
    for (kind, suffix, units, cap, place) in rows {
        let taken = taken(kind, &record(suffix, units), cap);
        assert_eq!(taken, place, "{kind:?}: {suffix:?}, {units:?}, {cap}");
    }
}

#[test]
fn damage_leaves_the_volume_and_the_records_as_they_stood_at_each_refusal() {
    // The command reads the kind first, so a word that is no kind ends it at that read.
    let words = |word: Option<&'static str>| {
        move |name: &str| {
            assert_eq!(name, "KESTRIKE_CELL_INSTANT", "{word:?} was admitted");
            word.map(Into::into)
        }
    };
    for word in ["", "streaming", "suffix-write", "checkpoint-unit"] {
        assert_eq!(damage_command(&words(Some(word))), 2, "{word:?}");
    }
    assert_eq!(damage_command(&words(None)), 2, "no word");
    let mut laid = Laid::small();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &plain), |_| fill(&exercise, &plain)).1.0, 0);
    let refused = |laid: &mut Laid, last: &[u8], kind, units: &mut dyn Units, why: &str| {
        let path = laid.volume(last);
        let ahead = laid.bytes(&path);
        let (exit, out) = laid.damage(&path, (kind, MARKER), units);
        assert_eq!((exit, out.as_str()), (1, ""), "{why}");
        assert!(laid.bytes(&path) == ahead, "{why}: the volume changed");
    };
    let good = marker(MARKER);
    let block = Kind::BlockHeader;
    let mut live = Lingering {
        ran: vec![Vec::new()],
        ..idle()
    };
    refused(&mut laid, &good, block, &mut live, "an active unit");
    let mut trailing = good.clone();
    trailing[IO_UNIT - 1] = b'x';
    let unnamed = b"CELL-MARKER 1\n{\"cell\":\"cell-a\",\"slot\":3}";
    let spare = json!({"cell": "cell-a", "marker": MARKER, "slot": 3, "spare": 0});
    let spare = format!("CELL-MARKER 1\n{spare}");
    let headless = &good["CELL-MARKER 1\n".len()..];
    let blocks: [(&[u8], &str); 6] = [
        (&[0; IO_UNIT], "no marker"),
        (&marker("another"), "another marker"),
        (&trailing, "bytes behind the object"),
        (unnamed, "an object with no marker"),
        (spare.as_bytes(), "an object with a fourth member"),
        (headless, "no first line"),
    ];
    for (last, why) in blocks {
        refused(&mut laid, last, block, &mut idle(), why);
    }
    // The marker's block lies above the exercise's bytes: one inside them is refused though it holds the marker,
    // and one that starts where they end is the volume's.
    let bytes = laid.cycle.base().bytes;
    laid.marked = bytes - IO_UNIT as u64;
    let inside = "a marker inside the exercise's bytes";
    refused(&mut laid, &good, block, &mut idle(), inside);
    laid.marked = bytes;
    // An entry at the record's staging name refuses the run ahead of its trace, and so ahead of its write.
    let staging = laid.cycle.dir().join("cell-damage.1.tmp");
    std::fs::write(&staging, "").unwrap();
    let staged = "an entry at the record's staging name";
    refused(&mut laid, &good, block, &mut idle(), staged);
    std::fs::remove_file(&staging).unwrap();
    let record = record_name("damage", 1);
    let lodged = laid.cycle.dir().join(record).exists();
    assert!(!lodged, "no refusal leaves a record or a trace");
    // The medium keeps its bytes, so the unit that a second run would take passes its reader.
    let path = laid.volume(&good);
    assert_eq!(laid.damage(&path, (block, MARKER), &mut idle()).0, 0);
    refused(&mut laid, &good, block, &mut idle(), "behind a record");
}

/// `refill` fills each of `keys` again through the owner of the last start, at the version of its last row, and
/// writes the ledger's row of each.
fn refill(exercise: &Exercise, acts: &Acts, keys: &[u64]) {
    let (_, opening) = last_open(exercise, &exercise.snapshot().unwrap()).unwrap();
    let mut call = commands::remote(exercise, acts, &opening).unwrap();
    let book = Book::open(&exercise.base.state, &exercise.header());
    let (ledger, mut book) = book.unwrap().unwrap();
    for &key in keys {
        let (op, version) = (Op::Fill, ledger.last(key).unwrap().version);
        let class = acts.class(key);
        let request = Request {
            op,
            key,
            version,
            class,
        };
        let reply = call.call(request).unwrap();
        assert_eq!(reply.replied, Replied::Acked, "the fill of key {key}");
        book.append(op, key, version, reply.session).unwrap();
    }
}

/// What a cycle reads behind a run that failed behind its write: the `check` of the next start, whether the run
/// left a trace that is no record, and a second run behind the same start with the bytes it added to the volume
/// file.
///
/// One damage record stands, of the wide checkpoint's second data unit, and a clean warm start behind it. The
/// checkpoint then holds the one data unit that was left, whose loss has the next open refused. With `refilled`
/// that start fills the lost keys again and one more start stops clean behind it, whose checkpoint holds two data
/// units again, and the loss of the second leaves the first to a warm open. The run's volume file is opened to
/// append, so it takes the write at its end: the run writes and syncs its unit, reads the unit it aimed at back
/// whole and fails. The case then lands the written unit where the run aimed it, as a volume holds a write that its
/// writer did not read back.
fn failed_behind_its_write(refilled: bool) -> Unrecorded {
    let mut laid = Laid::wide();
    let given = given(Kind::UnitChunk);
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &given), |_| fill(&exercise, &given)).1.0, 0);
    assert_eq!(laid.start((2, &given), |_| ()).0.open, Opened::Warm);
    laid.damaged(Kind::UnitChunk);
    let (named, acts) = (laid.record(2).unwrap().keys, laid.cycle.acts.clone());
    let (third, judged) = laid.start((3, &given), |_| {
        let judged = check(&exercise);
        if refilled {
            refill(&exercise, &acts, &named);
        }
        judged
    });
    assert_eq!(third.open, Opened::Warm);
    ruled(judged, (true, "warm"), "opened warm");
    let (last, next) = match refilled {
        true => (4, Opened::Warm),
        false => (3, Opened::Refused),
    };
    if refilled {
        assert_eq!(laid.start((last, &given), |_| ()).0.open, Opened::Warm);
    }
    let path = laid.volume(&marker(MARKER));
    let len = |path: &PathBuf| std::fs::metadata(path).unwrap().len();
    let (end, ahead) = (len(&path), laid.bytes(&path));
    let chunk = (Kind::UnitChunk, MARKER);
    laid.appends = true;
    assert_eq!(laid.damage(&path, chunk, &mut idle()), none());
    assert_eq!(len(&path) - end, IO_UNIT as u64, "premise: the run wrote");
    assert!(laid.bytes(&path) == ahead, "premise: the unit reads whole");
    let trace = recorded::<Damage>(laid.cycle.dir(), "damage", last, laid.cycle.base());
    let again = laid.damage(&path, chunk, &mut idle());
    let again = (again, len(&path) - end - IO_UNIT as u64);
    let mut wrote = [0; IO_UNIT];
    let file = std::fs::File::open(&path).unwrap();
    file.read_exact_at(&mut wrote, end).unwrap();
    laid.land_damage(&wrote);
    // A warm open's `check` runs beside its owner, and a refused open's behind the start.
    let judging = |_: &AtomicBool| refilled.then(|| check(&exercise));
    let (opened, inside) = laid.start((last + 1, &given), judging);
    assert_eq!(opened.open, next, "refilled: {refilled}");
    let judged = inside.unwrap_or_else(|| check(&exercise));
    (judged, trace.is_err(), again)
}

/// The `check` behind a run, whether the run left a trace, and a second run with the bytes it added.
type Unrecorded = ((i32, String), bool, ((i32, String), u64));

/// Behind a refused next start and behind a warm one, the trace of the run that failed has `check` give no verdict.
/// With no trace it credits the refused open by that start's account beside the earlier record, and fails the warm
/// one for the keys that no record names.
#[test]
fn a_run_that_fails_behind_its_write_leaves_a_trace_that_a_second_run_and_the_check_refuse() {
    let read = [false, true].map(failed_behind_its_write);
    let judged = read.each_ref().map(|(judged, ..)| judged.clone());
    assert_eq!(judged, [none(), none()], "a verdict behind the run");
    for (_, traced, again) in read {
        assert!(traced, "the run left no trace, or a record");
        assert_eq!(again, (none(), 0), "a run behind the trace");
    }
}

/// The state directory's entries by name, each regular file with its bytes.
fn entries(dir: &Path) -> Vec<(std::ffi::OsString, Option<Vec<u8>>)> {
    let entry = |entry: std::io::Result<std::fs::DirEntry>| {
        let entry = entry.unwrap();
        let regular = entry.file_type().unwrap().is_file();
        let bytes = regular.then(|| std::fs::read(entry.path()).unwrap());
        (entry.file_name(), bytes)
    };
    let mut entries = Vec::from_iter(std::fs::read_dir(dir).unwrap().map(entry));
    entries.sort();
    entries
}

/// A start holds the lifecycle lock while it binds the volume, with the owner lock free and no unit active yet.
/// `damage` takes the lifecycle lock first: while another command holds it, the run ends as a start, a fill or a
/// check does there, and writes nothing.
#[test]
fn damage_is_busy_and_writes_nothing_while_another_command_holds_the_lifecycle_lock() {
    let mut laid = Laid::small();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &plain), |_| fill(&exercise, &plain)).1.0, 0);
    let path = laid.volume(&marker(MARKER));
    let block = (Kind::BlockHeader, MARKER);
    let other = commands::lifecycle(laid.cycle.dir()).unwrap();
    let ahead = (laid.bytes(&path), entries(laid.cycle.dir()));
    assert_eq!(laid.damage(&path, block, &mut idle()), (2, String::new()));
    let behind = (laid.bytes(&path), entries(laid.cycle.dir()));
    assert!(behind == ahead, "a busy run wrote");
    drop(other);
    assert_eq!(laid.damage(&path, block, &mut idle()).0, 0);
}

/// The keys that a checkpoint unit's record names stood in the unit's bytes ahead of the write. Of a made loss of
/// every filled key, those of the intact unit beside the damaged unit's, the record's keys are the damaged unit's
/// alone: a reader that loses an entry of an intact unit has its key named by no record.
#[test]
fn a_checkpoint_unit_s_record_names_no_key_that_its_reader_lost_from_an_intact_unit() {
    let mut laid = Laid::wide();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &plain), |_| fill(&exercise, &plain)).1.0, 0);
    assert_eq!(laid.start((2, &plain), |_| ()).0.open, Opened::Warm);
    let path = laid.volume(&marker(MARKER));
    let ahead = laid.bytes(&path);
    let chunk = (Kind::UnitChunk, MARKER);
    assert_eq!(laid.damage(&path, chunk, &mut idle()).0, 0);
    let at = usize::try_from(laid.record(2).unwrap().offset).unwrap();
    let unit: &[u8; IO_UNIT] = ahead[at..at + IO_UNIT].try_into().unwrap();
    let (filled, on) = (laid.filled(), keys_in(unit, exercise.keys));
    assert!((1..filled.len()).contains(&on.len()), "premise: {on:?}");
    let lost = filled.iter().map(|key| key_bytes(*key)).collect();
    let named = lost_on(unit, &lost);
    let named: BTreeSet<u64> = (0..exercise.keys)
        .filter(|key| named.contains(&key_bytes(*key)))
        .collect();
    assert_eq!(named, on);
}

/// A run whose reader loses the entries of both data units behind the write of one: the other unit is damaged between
/// the reader's two passes, where the run lodges its trace. The record names the keys of the unit that the run wrote
/// and none of the other's.
#[test]
fn a_run_whose_reader_loses_the_keys_of_two_units_records_those_of_the_unit_it_wrote_alone() {
    let mut laid = Laid::wide();
    let given = given(Kind::UnitChunk);
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &given), |_| fill(&exercise, &given)).1.0, 0);
    assert_eq!(laid.start((2, &given), |_| ()).0.open, Opened::Warm);
    // A first run gives the place of the unit. Its record is removed and the volume file is made again.
    let chunk = (Kind::UnitChunk, MARKER);
    let path = laid.volume(&marker(MARKER));
    assert_eq!(laid.damage(&path, chunk, &mut idle()).0, 0);
    let at = usize::try_from(laid.record(2).unwrap().offset).unwrap();
    std::fs::remove_file(laid.cycle.dir().join(record_name("damage", 2))).unwrap();
    let path = laid.volume(&marker(MARKER));
    let ahead = laid.bytes(&path);
    let unit = |at: usize| &ahead[at..at + IO_UNIT];
    // The data unit ahead of the last one.
    let other = at - IO_UNIT;
    let [wrote, beside] = [at, other].map(|at| keys_in(unit(at), exercise.keys));
    assert_eq!((wrote.len(), beside.len()), (3, 41), "premise");
    assert!(wrote.is_disjoint(&beside), "premise");
    let (volume, mut failing) = (path.clone(), unit(other).to_vec());
    failing[116] ^= 0xff;
    state::PLACING.set(Some(Box::new(move || {
        let file = std::fs::OpenOptions::new().write(true).open(volume);
        file.unwrap().write_all_at(&failing, other as u64).unwrap();
    })));
    assert_eq!(laid.damage(&path, chunk, &mut idle()).0, 0);
    assert_eq!(laid.record(2).unwrap().keys, Vec::from_iter(wrote));
    // Premise: the product's load of that volume fails both units and keeps no entry.
    laid.land(&path);
    assert_eq!(laid.start((3, &given), |_| ()).0.open, Opened::Refused);
    let counts = laid.account(3).counts.unwrap();
    assert_eq!((counts.installed, counts.failed_units), (0, 2));
}

/// `ruled` holds the `RESULT` of a `check` that exits 0 to `ok`, the kind of its open and its reason code.
fn ruled((exit, out): (i32, String), (ok, open): (bool, &str), code: &str) {
    let result = tagged(&out, "RESULT").unwrap_or_default();
    let read = (exit, &result["ok"], &result["open"], &result["reason_code"]);
    assert_eq!(read, (0, &json!(ok), &json!(open), &json!(code)), "{out}");
}

/// The exit and the output of a command that refuses or fails.
fn none() -> (i32, String) {
    (1, String::new())
}

#[test]
fn a_damaged_data_unit_gives_a_warm_open_whose_misses_pass_named_and_fail_unnamed() {
    let mut laid = Laid::wide();
    let given = given(Kind::UnitHeader);
    let exercise = laid.cycle.exercise.clone();
    // The word arms no hold: the fill ends as one with no instant does. Ahead of the damage a check is no result,
    // but for a changed byte.
    let (_, (filled, unmade)) = laid.start((1, &given), |_| {
        let filled = fill(&exercise, &given);
        let changed = check_hitting(&exercise, 0, vec![0]);
        ruled(changed, (false, "cold"), "check:1");
        (filled, check(&exercise))
    });
    assert_eq!(filled, (0, String::new()));
    assert_eq!(unmade, none(), "a kind and no damage record");
    let why = laid.cycle.report(1)["no_result"].clone();
    assert!(why.as_str().unwrap().contains("no damage record"), "{why}");
    assert_eq!(laid.start((2, &given), |_| ()).0.open, Opened::Warm);
    let kept = laid.account(2);
    let counts = kept.counts.expect("the counts of an accepted open");
    let read = (counts.installed, counts.failed_units, &kept.first);
    assert_eq!(read, (44, 0, &None));
    laid.damaged(Kind::UnitHeader);
    let record = laid.record(2).unwrap();
    let name = laid.cycle.dir().join(record_name("damage", 2));
    let filled = laid.filled();
    let served = *filled
        .iter()
        .find(|key| !record.keys.contains(key))
        .unwrap();
    let acts = laid.cycle.acts.clone();
    let gone = (0..acts.keys).find(|key| acts.fate(*key) == Fate::Invalidated);
    let gone = gone.expect("a key that the pattern leaves invalidated");
    let (third, ()) = laid.start((3, &given), |_| {
        let warm = |ok| (ok, "warm");
        let mut fewer = record.clone();
        fewer.keys.remove(0);
        std::fs::write(&name, line(&fewer)).unwrap();
        ruled(check(&exercise), warm(false), UNACCOUNTED);
        std::fs::write(&name, "{}\n").unwrap();
        assert_eq!(check(&exercise), none(), "a damage record that is none");
        let changed = check_hitting(&exercise, served, vec![0]);
        ruled(changed, warm(false), "check:1");
        std::fs::write(&name, line(&record)).unwrap();
        let changed = check_hitting(&exercise, served, vec![0]);
        ruled(changed, warm(false), "check:1");
        let intact = check_hitting(&exercise, gone, acts.content(gone, acts.issued(gone)));
        ruled(intact, warm(false), "check:2");
        // A hit with other bytes that a reuse of this recovery read fails the cycle as one of the check's own.
        let reused = json!({
            "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 3, "earlier": null, "read": 1,
            "keys": [served], "exact": 0, "other": [served], "missed": [], "ranges": 0, "covered": 0,
        });
        let reused = line(&serde_json::from_value::<Reused>(reused).unwrap());
        let reuse = exercise.base.state.join(record_name("reuse", 3));
        std::fs::write(&reuse, reused).unwrap();
        ruled(check(&exercise), warm(false), "check:1");
        std::fs::remove_file(&reuse).unwrap();
        let mut cut = exercise.clone();
        cut.event = Event::Cut;
        assert_eq!(check(&cut), none(), "a cycle of an event");
        let records = |kind| exercise.base.state.join(record_name(kind, 2));
        std::fs::rename(records("end"), records("ended")).unwrap();
        assert_eq!(check(&exercise), none(), "behind an interrupted start");
        std::fs::rename(records("ended"), records("end")).unwrap();
        ruled(check(&exercise), warm(true), "opened warm");
    });
    assert_eq!(third.open, Opened::Warm);
    let report = laid.cycle.report(3)["damage"].clone();
    let (named, unnamed) = (json!(record.keys), json!([]));
    assert_eq!((&report["named"], &report["unnamed"]), (&named, &unnamed));
    assert_eq!(report["open"], "warm");
    let lost = laid.account(3);
    let counts = lost.counts.unwrap();
    assert_eq!((counts.installed, counts.failed_units), (41, 1));
    let first = json!({"unit": 2, "row": "unit-header"});
    assert_eq!(serde_json::to_value(&lost.first).unwrap(), first);
    assert_eq!((lost.refusal, lost.cause), (None, None));
    // A fill of a named key that a later session acknowledged is no loss of the damage.
    let refilled = laid.start((4, &given), |_| {
        let (_, opening) = last_open(&exercise, &exercise.snapshot().unwrap()).unwrap();
        let book = Book::open(&exercise.base.state, &exercise.header());
        let (ledger, mut book) = book.unwrap().unwrap();
        let row = *ledger.last(record.keys[0]).unwrap();
        let refill = book.append(Op::Fill, row.key, row.version, opening.session.unwrap());
        refill.unwrap();
        drop(book);
        ruled(check(&exercise), (false, "warm"), UNACCOUNTED);
    });
    assert_eq!(refilled.0.open, Opened::Warm);
}

/// `owing_a_miss` runs the first two tenures of a cycle. Start 1 fills and is killed with every act owed, and the reuse
/// of start 2 records a miss of one filled key, which the owner serves from then on. Start 2 stops clean.
fn owing_a_miss(laid: &mut Laid, given: &Given) {
    let exercise = laid.cycle.exercise.clone();
    let (_, sent) = laid.killed((1, given), || fill(&exercise, given));
    assert_eq!(sent, (0, String::new()));
    let key = *laid.filled().first().unwrap();
    let missing = |_: &AtomicBool| super::crash_tests::reuse_missing(&exercise, Some(key));
    let (second, reused) = laid.start((2, given), missing);
    assert_eq!((second.open, reused), (Opened::Warm, 0));
    let tally = Reused::read(&exercise, 2).unwrap().unwrap();
    assert_eq!((tally.earlier, tally.missed), (Some(1), vec![key]));
}

/// `missed_ahead` holds `judged`, a `check` of start `ordinal` behind an open of the kind `open`, to a failure on the
/// one carried miss, which its report counts, and returns the report's member `damage`.
fn missed_ahead(exercise: &Exercise, ordinal: u64, judged: (i32, String), open: &str) -> Value {
    ruled(judged, (false, open), "check:missed-fill");
    let text = state::read(&exercise.base.state, &record_name("check", ordinal)).unwrap();
    let report: Value = serde_json::from_str(text.unwrap().trim_end()).unwrap();
    let stated = [&report["missed_carried"], &report["no_result"]];
    assert_eq!(stated, [&json!(1), &Value::Null], "{report}");
    assert_eq!(report["result"]["reason_code"], "check:missed-fill");
    report["damage"].clone()
}

/// The owner behind the damage serves every key once the lost ones are filled again, so the standing check prints a
/// verdict that holds, and no record of the damage gives a cause to a miss of the recovery ahead of it. The cycle
/// fails on that miss, in a cycle of an event as well, a served invalidation stands ahead of it, and the same recorded
/// miss fails no cycle where start 1 owed no act. The reuse record is of the start that the damage stands behind, and a
/// `reuse` behind the damage leaves it.
#[test]
fn a_miss_that_the_recovery_ahead_of_the_damage_owed_fails_a_check_that_holds() {
    let mut laid = Laid::wide();
    let given = given(Kind::UnitChunk);
    let exercise = laid.cycle.exercise.clone();
    owing_a_miss(&mut laid, &given);
    laid.damaged(Kind::UnitChunk);
    let dir = exercise.base.state.clone();
    let recorded = || std::fs::read(dir.join(record_name("reuse", 2))).unwrap();
    let stood = recorded();
    assert_eq!(super::crash_tests::reuse_missing(&exercise, None), 1);
    assert!(recorded() == stood, "a record written behind the damage");
    let acts = laid.cycle.acts.clone();
    let gone = (0..acts.keys).find(|key| acts.fate(*key) == Fate::Invalidated);
    let gone = gone.expect("a key that the pattern leaves invalidated");
    let answer = super::instants::Record::read(&dir, &exercise.base, 1);
    let mut unowed = answer.unwrap().expect("the answer to the fill's ask");
    unowed.owed = 0;
    let named = laid.record(2).unwrap().keys;
    let (third, ()) = laid.start((3, &given), |_| {
        refill(&exercise, &acts, &named);
        let damage = missed_ahead(&exercise, 3, check(&exercise), "warm");
        let lost = [&damage["named"], &damage["unnamed"]];
        assert_eq!(lost, [&json!([]), &json!([])], "premise: no key misses");
        let mut cut = exercise.clone();
        cut.event = Event::Cut;
        missed_ahead(&exercise, 3, check(&cut), "warm");
        let intact = check_hitting(&exercise, gone, acts.content(gone, acts.issued(gone)));
        ruled(intact, (false, "warm"), "check:2");
        std::fs::write(dir.join(record_name("instant", 1)), line(&unowed)).unwrap();
        ruled(check(&exercise), (true, "warm"), "opened warm");
    });
    assert_eq!(third.open, Opened::Warm);
}

/// The records of the damage lift the standing check's failure on the keys that the damage lost, by their names behind
/// a warm open and by the account behind a refused one. The cycle fails on the miss of the recovery ahead of the damage
/// there too.
#[test]
fn a_miss_that_a_recovery_ahead_of_the_damage_owed_fails_a_check_whose_failure_the_damage_lifts() {
    let given = given(Kind::UnitChunk);
    let mut laid = Laid::wide();
    let exercise = laid.cycle.exercise.clone();
    owing_a_miss(&mut laid, &given);
    // The journal of start 2 holds its refills. Behind one more clean stop the checkpoint alone holds them.
    assert_eq!(laid.start((3, &given), |_| ()).0.open, Opened::Warm);
    laid.damaged(Kind::UnitChunk);
    let judged = laid.start((4, &given), |_| check(&exercise)).1;
    let damage = missed_ahead(&exercise, 4, judged, "warm");
    let named = laid.record(3).unwrap().keys;
    assert!(!named.is_empty(), "premise: the damage costs a key");
    assert_eq!(damage["named"], json!(named));
    let mut laid = Laid::small();
    let exercise = laid.cycle.exercise.clone();
    owing_a_miss(&mut laid, &given);
    laid.damaged(Kind::UnitChunk);
    assert_eq!(laid.start((3, &given), |_| ()).0.open, Opened::Refused);
    let damage = missed_ahead(&exercise, 3, check(&exercise), "refused");
    assert_eq!(damage["account"]["counts"]["failed-units"], 1);
}

/// The reuse of the start next behind the damage names as missed the keys that the damage lost. No later check judges
/// those misses: the cycle is no result, also where the owner of the judged start serves every key again.
#[test]
fn a_miss_that_the_reuse_next_behind_the_damage_recorded_gives_no_result() {
    let mut laid = Laid::wide();
    let given = given(Kind::UnitChunk);
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &given), |_| fill(&exercise, &given)).1.0, 0);
    assert_eq!(laid.start((2, &given), |_| ()).0.open, Opened::Warm);
    assert_eq!(laid.killed((3, &given), || ()).0.open, Opened::Warm);
    laid.damaged(Kind::UnitChunk);
    let (named, acts) = (laid.record(3).unwrap().keys, laid.cycle.acts.clone());
    let (fourth, reused) = laid.start((4, &given), |_| {
        let reused = super::crash_tests::reuse_missing(&exercise, None);
        refill(&exercise, &acts, &named);
        reused
    });
    assert_eq!((fourth.open, reused), (Opened::Warm, 0));
    let missed = Reused::read(&exercise, 4).unwrap().unwrap().missed;
    let missed = Vec::from_iter(BTreeSet::from_iter(missed));
    assert!(!missed.is_empty() && missed == named, "premise: {missed:?}");
    let judged = laid.start((5, &given), |_| check(&exercise)).1;
    assert_eq!(judged, none());
    let why = laid.cycle.report(5)["no_result"].clone();
    let stated = |record| why.as_str().is_some_and(|why| why.contains(record));
    assert!(stated("cell-reuse.4") && stated("cell-damage.3"), "{why}");
}

/// Behind a damage a start that was given an instant of a crash and stands behind no interrupted start gives no result,
/// as it gives none in a cycle with no damage, and a changed byte stands ahead of that. A start that was given a kind of
/// damage leaves no armed record and is judged.
#[test]
fn a_start_that_was_given_an_instant_of_a_crash_gives_no_result_behind_a_damage() {
    use super::instants::Instant::{PayloadWrite, Streaming, SuffixWrite};
    let mut laid = Laid::wide();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &plain), |_| fill(&exercise, &plain)).1.0, 0);
    assert_eq!(laid.start((2, &plain), |_| ()).0.open, Opened::Warm);
    laid.damaged(Kind::UnitChunk);
    let (filled, named) = (laid.filled(), laid.record(2).unwrap().keys);
    let served = *filled.iter().find(|key| !named.contains(key)).unwrap();
    let given_at = |instant| Given {
        instant: Some(instant),
        ..plain
    };
    // The tenure is given the first instant. The armed record of each takes the place of the last one's: the owner of a
    // streaming start needs more bytes than the volume has.
    let (third, ()) = laid.start((3, &given_at(PayloadWrite)), |_| {
        for instant in [PayloadWrite, SuffixWrite, Streaming] {
            std::fs::remove_file(exercise.base.state.join(record_name("armed", 3))).unwrap();
            assert_eq!(super::commands::armed(&exercise, &given_at(instant)), 0);
            let changed = check_hitting(&exercise, served, vec![0]);
            ruled(changed, (false, "warm"), "check:1");
            assert_eq!(check(&exercise), none(), "{instant:?}");
            let text = state::read(&exercise.base.state, &record_name("check", 3)).unwrap();
            let report: Value = serde_json::from_str(text.unwrap().trim_end()).unwrap();
            assert_eq!(report.get("result"), Some(&Value::Null), "{report}");
            let why = report["no_result"].as_str().unwrap();
            assert!(why.contains(instant.word()), "{why}");
        }
    });
    assert_eq!(third.open, Opened::Warm);
    let kinded = given(Kind::UnitChunk);
    let judged = laid.start((4, &kinded), |_| check(&exercise)).1;
    ruled(judged, (true, "warm"), "opened warm");
}

/// An owner of no start, which answers every request with a miss.
struct Stray;

impl Call for Stray {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        let (session, replied) = (1, Replied::Miss);
        Ok(Reply { session, replied })
    }
}

/// The eight keys' named checkpoint holds unit 0 and one data unit, whose loss leaves no entry to install, so the
/// damage of either unit has the next open refused. Its account alone gives the cause, by the journal's count for
/// a block and by the slot's for a data unit. It covers that start and the next accepted open, past a start between
/// them that was refused and whose account gives no cause, and no later one.
#[test]
fn a_damaged_block_or_lone_data_unit_gives_a_refused_open_whose_account_covers_it_and_the_next_accepted_one()
 {
    let unit = json!({"unit": 1, "row": "unit-chunk"});
    let cases = [
        (Kind::BlockChunk, 1, (0, 1), Value::Null),
        (Kind::UnitChunk, 2, (1, 0), unit),
    ];
    let code = "LoadRefusal::StaleWrite cause=Saved";
    for (kind, held, (failed, damaged), first) in cases {
        let mut laid = Laid::small();
        let given = given(kind);
        let exercise = laid.cycle.exercise.clone();
        assert_eq!(laid.start((1, &given), |_| fill(&exercise, &given)).1.0, 0);
        let mut last = 1;
        if kind == Kind::UnitChunk {
            last = 2;
            assert_eq!(laid.start((last, &given), |_| ()).0.open, Opened::Warm);
        }
        laid.damaged(kind);
        let units = laid.record(last).unwrap().units;
        assert_eq!(units, Some(held), "unit 0 and the data units");
        let (refused, ()) = laid.start((last + 1, &given), |_| ());
        assert_eq!(refused.open, Opened::Refused, "{refused:?}");
        let account = laid.account(last + 1);
        let counts = account.counts.expect("the counts of a refused load");
        let read = (counts.installed, counts.failed_units, counts.suffix_damage);
        assert_eq!(read, (0, failed, damaged), "{kind:?}");
        assert_eq!(serde_json::to_value(&account.first).unwrap(), first);
        let stated = [&account.refusal, &account.cause, &account.fallback].map(Option::as_deref);
        assert_eq!(stated, [code, "Saved", "dropped"].map(Some));
        ruled(check(&exercise), (true, "refused"), code);
        assert_eq!(laid.cycle.report(last + 1)["damage"]["open"], "refused");
        let stray = |_: &Exercise, _: &Acts, _: &Opening| Ok(Stray);
        let answered = check_over(&exercise, (|_: &Path| Ok(true), stray));
        assert_eq!(answered, none(), "{kind:?}: an owner that answers");
        // The fall back dropped the checkpoint and its suffix, so no unit of either kind is left to damage.
        let path = laid.volume(&marker(MARKER));
        let again = laid.damage(&path, (kind, MARKER), &mut idle());
        assert_eq!(again, none(), "{kind:?}");
        let name = laid.cycle.dir().join(record_name("account", last + 1));
        let mut undamaged = account.clone();
        let zeroed = undamaged.counts.as_mut().unwrap();
        (zeroed.failed_units, zeroed.suffix_damage) = (0, 0);
        undamaged.first = None;
        std::fs::write(&name, line(&undamaged)).unwrap();
        ruled(check(&exercise), (false, "refused"), UNACCOUNTED);
        // A damage beside another code than the open record's gives no cause.
        let mut coded = account.clone();
        coded.refusal = Some("LoadRefusal::Limits".to_owned());
        std::fs::write(&name, line(&coded)).unwrap();
        ruled(check(&exercise), (false, "refused"), UNACCOUNTED);
        std::fs::write(&name, line(&undamaged)).unwrap();
        let lost = *laid.filled().first().unwrap();
        for record in ["start", "tenure", "open", "account"] {
            let at = |ordinal| exercise.base.state.join(record_name(record, ordinal));
            let text = std::fs::read_to_string(at(last + 1)).unwrap();
            let [of, by] = [last + 1, last + 2].map(|ordinal| format!("\"ordinal\":{ordinal}"));
            std::fs::write(at(last + 2), text.replace(&of, &by)).unwrap();
        }
        let (cold, ()) = laid.start((last + 3, &given), |_| {
            ruled(check(&exercise), (false, "cold"), UNACCOUNTED);
            std::fs::write(&name, line(&coded)).unwrap();
            ruled(check(&exercise), (false, "cold"), UNACCOUNTED);
            std::fs::write(&name, line(&account)).unwrap();
            ruled(check(&exercise), (true, "cold"), "opened cold");
            let changed = check_hitting(&exercise, lost, vec![0]);
            ruled(changed, (false, "cold"), "check:1");
        });
        assert_eq!(cold.open, Opened::Cold);
        laid.start((last + 4, &given), |_| {
            let open = exercise.base.state.join(record_name("open", last + 4));
            let text = std::fs::read_to_string(&open).unwrap();
            std::fs::write(&open, text.replace("warm", "cold")).unwrap();
            ruled(check(&exercise), (false, "cold"), UNACCOUNTED);
        });
    }
}

#[test]
fn an_account_holds_each_count_of_the_report_and_the_guard_s_drop_ends_it_and_the_plant() {
    let mut report = RecoveryReport::default();
    let warm = &mut report.warm;
    (warm.installed, warm.omitted, warm.failed_units) = (1, 2, 3);
    (warm.unread_units, warm.suffix_damage, warm.suffix_tails) = (4, 5, 6);
    (warm.suffix_dropped, warm.suffix_unread) = (7, 8);
    (warm.slot_superseded, warm.slot_withheld) = (9, 10);
    let counts = json!({
        "installed": 1, "omitted": 2, "failed-units": 3, "unread-units": 4, "suffix-damage": 5,
        "suffix-tails": 6, "suffix-dropped": 7, "suffix-unread": 8, "slot-superseded": 9,
        "slot-withheld": 10,
    });
    let cycle = Cycle::new();
    let put = RefCell::new(Vec::new());
    let publish = |name: &str, bytes: &[u8]| {
        let record: Value = serde_json::from_slice(bytes).unwrap();
        put.borrow_mut().push((name.to_owned(), record));
        Ok(())
    };
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _owes = owing(cycle.base(), 4, Kind::UnitChunk);
        served(|| report, &publish).unwrap();
        served(|| panic!("a second serving turn"), &publish).unwrap();
        refused(("code", Some("dropped")), &publish).unwrap();
        assert_eq!(SHORT.get(), Some(None), "the plant stands");
        panic!("the tenure unwinds");
    }));
    // A failed assertion of the closure unwinds too, with its own message: the payload tells the tenure's panic.
    let payload = unwound.expect_err("the tenure unwinds");
    assert_eq!(payload.downcast_ref(), Some(&"the tenure unwinds"));
    let put = put.into_inner();
    let codes: Vec<_> = put.iter().map(|(_, record)| &record["refusal"]).collect();
    assert_eq!(codes, [&Value::Null, &json!("code")]);
    for (name, record) in &put {
        assert_eq!(
            (name.as_str(), &record["counts"]),
            ("cell-account.4", &counts)
        );
    }
    assert_eq!(SHORT.get(), None, "the plant is gone");
    // The first unit damage under its row of the recovery's corruption table: a count mismatch is unit 0's.
    let mismatch = HeaderMismatch::Magic { found: 0 };
    let (recorded, named) = (6, 7);
    let firsts = [
        (UnitDamage::Header { unit: 3, mismatch }, 3, "unit-header"),
        (UnitDamage::Chunk { unit: 4 }, 4, "unit-chunk"),
        (UnitDamage::Content { unit: 5 }, 5, "unit-content"),
        (UnitDamage::Units { recorded, named }, 0, "unit-count"),
        (UnitDamage::Unread { unit: 8 }, 8, "unit-unread"),
    ];
    for (damage, unit, row) in firsts {
        let first = serde_json::to_value(First::from(&damage)).unwrap();
        assert_eq!(first, json!({"unit": unit, "row": row}));
    }
    let late = |_: &str, _: &[u8]| panic!("an account that no tenure owes");
    served(|| report, &late).unwrap();
    refused(("code", None), &late).unwrap();
}

#[test]
fn damage_follows_no_link_to_the_volume_s_block_node() {
    let scratch = Scratch::new();
    let mappings = crate::bind::mappings_tests::sample(None);
    let root = scratch.path().join("host");
    let host = Host::rooted(&root, &mappings.instance, &mappings.boot);
    std::fs::create_dir_all(host.dev()).unwrap();
    let [target, node] = ["target", "nvme1n1"].map(|name| host.dev().join(name));
    std::fs::write(&target, [7; IO_UNIT]).unwrap();
    std::os::unix::fs::symlink(&target, node).unwrap();
    let refused = Volume::opened(&host, "nvme1n1", "vol0").err().unwrap();
    assert!(refused.contains("FilesystemLoop"), "{refused}");
}

/// A regular file at the node's name is no volume, though the host's entries name the file's numbers under the
/// namespace and the volume's serial under those numbers.
#[test]
fn damage_takes_no_regular_file_at_the_name_of_the_volume_s_block_node() {
    let scratch = Scratch::new();
    let mappings = crate::bind::mappings_tests::sample(None);
    let root = scratch.path().join("host");
    let host = Host::rooted(&root, &mappings.instance, &mappings.boot);
    std::fs::create_dir_all(host.dev()).unwrap();
    std::fs::write(host.dev().join("nvme1n1"), [7; IO_UNIT]).unwrap();
    let named = [
        (host.sys().join("block/nvme1n1"), "dev", "0:0\n"),
        (host.sys().join("dev/block/0:0/device"), "serial", "vol0"),
    ];
    for (dir, name, text) in named {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }
    // Premise: the entries admit a block device of the file's numbers, so the file's kind alone refuses it.
    let block: Open = Arc::new(|_: &Path| {
        Ok(Found {
            rdev: 0,
            block: true,
            read: Box::new(|_, _| Ok(0)),
        })
    });
    assert!(node(&host, "nvme1n1", ("vol0", 0), block).is_ok());
    let refused = Volume::opened(&host, "nvme1n1", "vol0").err();
    let refused = refused.expect("a regular file is no volume");
    assert!(refused.contains("no block device"), "{refused}");
}

/// `certified_at` has the store hold `end` as the certified end of its last suffix, as the lane's step does.
fn certified_at(laid: &Laid, end: u64) {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&laid.cycle.setup.lock).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let mut suffixes = read.value().ancestry.as_slice().to_vec();
    suffixes.last_mut().unwrap().certified = end;
    let next = ShardRecord {
        ancestry: Ancestry::new(&suffixes).unwrap(),
        ..*read.value()
    };
    client.replace(&read, next).unwrap();
}

/// What a cycle's records state of one damage behind start 1, with a stated end of 2, as a rule's case makes them:
/// the record is of `kind` and names `keys`, and no start holds an account.
fn behind(kind: Kind, keys: &[u64]) -> Behind {
    let damage = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "kind": kind, "offset": 0,
        "slot": null, "unit": null, "blocks": [2, 3], "units": null, "cut": 0,
        "suffix": {"session": SESSION, "start": 0, "certified": 2, "end": 16},
        "keys": keys, "ahead": "whole", "behind": "block-header",
    });
    Behind {
        damages: vec![(serde_json::from_value(damage).unwrap(), Some(SESSION))],
        account: None,
        refused: None,
    }
}

/// The open record of the judged start of a rule's case: an open of the kind `open` whose reason code is `reason`.
fn opened_as(open: Opened, reason: &str) -> Opening {
    Opening {
        open,
        reason_code: reason.to_owned(),
        generation: Some(1),
        session: Some(SESSION + 2),
        owner_file: false,
        run: RUN.to_owned(),
        cycle: CYCLE,
        format_version: 1,
        composition: Composition::Cache { named: None },
        clock: super::super::cell::rules::Clock::Scripted,
    }
}

/// Made accounts of one refused start, with no act on a volume: the rule on a refused open and on the cold open
/// behind it. An account gives the loss a cause by the reason code of the refused open beside a failed unit, an
/// unread unit, a damaged suffix or a first unit damage, and by no other code. The report states the account that
/// the rule judged by with its fall back.
#[test]
fn an_account_gives_a_refused_open_a_cause_by_its_code_beside_a_damage_and_the_report_states_it() {
    let code = "LoadRefusal::StaleWrite cause=Saved";
    let made = |count: &str, first: Value, refusal: Option<&str>| -> Account {
        let mut counts = json!({
            "installed": 0, "omitted": 0, "failed-units": 0, "unread-units": 0, "suffix-damage": 0,
            "suffix-tails": 0, "suffix-dropped": 0, "suffix-unread": 0, "slot-superseded": 0,
            "slot-withheld": 0,
        });
        if !count.is_empty() {
            counts[count] = 1.into();
        }
        let account = json!({
            "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 2, "kind": Kind::BlockChunk,
            "counts": counts, "first": first, "cause": "Saved", "refusal": refusal,
            "fallback": refusal.map(|_| "dropped"),
        });
        serde_json::from_value(account).unwrap()
    };
    let unit = json!({"unit": 1, "row": "unit-chunk"});
    let cases = [
        ("failed-units", Value::Null, Some(code), true),
        ("unread-units", Value::Null, Some(code), true),
        ("suffix-damage", Value::Null, Some(code), true),
        ("", unit.clone(), Some(code), true),
        ("", Value::Null, Some(code), false),
        ("suffix-tails", Value::Null, Some(code), false),
        ("installed", Value::Null, Some(code), false),
        ("failed-units", unit, None, false),
        ("failed-units", Value::Null, Some("another code"), false),
    ];
    let ledger = rows_of(&[(Op::Fill, 0, 1, SESSION)]);
    for (count, first, refusal, accounts) in cases {
        let account = made(count, first, refusal);
        let stated = serde_json::to_value(&account).unwrap();
        let judged = |behind: Behind, open: Opened, passed: &str, missed: &[u64]| {
            let mut result = json!({"ok": false, "reason_code": "check:open"});
            let missed = missed.iter().copied().collect();
            let opening = opened_as(open, passed);
            let report = behind.ruled(&opening, (&ledger, &missed), &mut result);
            let code = match accounts {
                true => passed,
                false => UNACCOUNTED,
            };
            let read = (&result["ok"], &result["reason_code"], &report["open"]);
            let word = open.word();
            assert_eq!(
                read,
                (&json!(accounts), &json!(code), &json!(word)),
                "{count}"
            );
            // The report states the account that the rule judged by: behind a cold open none where none gave the
            // refused open a cause.
            let kept = match open == Opened::Refused || accounts {
                true => &stated,
                false => &Value::Null,
            };
            let read = (&report["account"], &report["fallback"]);
            assert_eq!(read, (kept, &kept["fallback"]), "{count}: {word}");
        };
        // Behind the refused open the account is the judged start's own, and no key is read.
        let own = Behind {
            account: Some(account.clone()),
            ..behind(Kind::BlockChunk, &[])
        };
        judged(own, Opened::Refused, code, &[]);
        // Behind the cold open that follows, the judged start's own account holds no refusal, and the records' reader
        // kept the refused start's account only where it gives that start's open a cause.
        let later = Behind {
            account: Some(made("installed", Value::Null, None)),
            refused: accounts.then(|| account.clone()),
            ..behind(Kind::BlockChunk, &[])
        };
        judged(later, Opened::Cold, "opened cold", &[0]);
    }
}

/// A start that was given no kind owes no account. Behind a damaged block its open is refused as any other's, with
/// no account, and its bring-up leaves no report in the plant that only an owed account makes.
#[test]
fn a_start_that_was_given_no_kind_writes_no_account_and_its_short_bring_up_leaves_no_report() {
    let mut laid = Laid::small();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &plain), |_| fill(&exercise, &plain)).1.0, 0);
    laid.damaged(Kind::BlockChunk);
    let (refused, ()) = laid.start((2, &plain), |_| ());
    assert_eq!(refused.open, Opened::Refused, "{refused:?}");
    assert_eq!(SHORT.get(), None, "no account is owed, so none plants");
    let account = Account::read(laid.cycle.dir(), laid.cycle.base(), 2);
    assert_eq!(account, Ok(None));
}

/// The account stands ahead of the open record, at a refused open and at an accepted one. A tenure whose account
/// does not publish serves no turn: its open is recorded as refused, with the failure of the account.
#[test]
fn a_tenure_publishes_its_account_ahead_of_its_open_record_and_serves_no_turn_where_that_fails() {
    let mut laid = Laid::small();
    let given = given(Kind::BlockChunk);
    let exercise = laid.cycle.exercise.clone();
    assert_eq!(laid.start((1, &given), |_| fill(&exercise, &given)).1.0, 0);
    laid.damaged(Kind::BlockChunk);
    let early = Mutex::new(Vec::new());
    let noting = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        if let Some(ordinal) = name.strip_prefix("cell-account.") {
            let open = dir.join(format!("cell-open.{ordinal}"));
            let ahead = !open.exists();
            early.lock().unwrap().push((name.to_owned(), ahead));
        }
        put(dir, name, bytes, form)
    };
    // The one account of start `ordinal`, published where no open record of the start stood.
    let ordered = |ordinal: u64| {
        let put = std::mem::take(&mut *early.lock().unwrap());
        assert_eq!(put, [(record_name("account", ordinal), true)]);
        let open = exercise.base.state.join(record_name("open", ordinal));
        assert!(open.exists(), "the open record of start {ordinal}");
    };
    let refused = laid.tenured((2, &given), &noting);
    assert_eq!(refused.open, Opened::Refused, "{refused:?}");
    ordered(2);
    let cold = laid.tenured((3, &given), &noting);
    assert_eq!(cold.open, Opened::Cold, "{cold:?}");
    ordered(3);
    laid.cycle.ended(3);
    let account = record_name("account", 4);
    let failing = |dir: &Path, name: &str, bytes: &[u8], form: Put| match name == account {
        true => Err(std::io::ErrorKind::StorageFull.into()),
        false => put(dir, name, bytes, form),
    };
    let unserved = laid.tenured((4, &given), &failing);
    assert_eq!(unserved.open, Opened::Refused, "{unserved:?}");
    let ended = unserved.ended.clone().unwrap_or_default();
    assert!(ended.contains(&account), "{unserved:?}");
}
