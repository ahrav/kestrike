use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::super::cell::channel::Call;
use super::super::cell::commands::{self, Seen, own_euid};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Class, Op, key_bytes};
use super::super::cell::owner::{Opened, Shape};

use super::super::cell::pattern::Pattern as Acts;
use super::super::cell::rules::Opening;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::units::{Live, Units};
use super::commands_tests::Lingering;
use super::crash::{checking, filled};
use super::crash_tests::{Changing, Cycle, check, fill, tagged, tenure};
use super::damage::{Account, Damage, Kind, UNACCOUNTED, Volume, damage_command, damaging};
use super::hold_tests::Scratch;
use super::instants::{Given, line, recorded};
use super::owner::Tenured;
use super::owner_tests::{Doubled, shape};
use crate::bind::OwnerLock;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::{Media, media};
use crate::storage::owner_fixture::TestPlatform;

const MARKER: &str = "marker-of-the-case";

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
}

impl Laid {
    fn over(cycle: Cycle) -> Self {
        Self {
            media: media(cycle.shape.bytes + IO_UNIT as u64),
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

    /// The volume file, over the medium's bytes as they stand, with `last` in its last block.
    fn volume(&self, last: &[u8]) -> PathBuf {
        const CHUNK: usize = 1 << 20;
        let path = self.scratch.path().join("volume");
        let file = std::fs::File::create(&path).unwrap();
        let bytes = self.cycle.base().bytes;
        file.set_len(bytes + IO_UNIT as u64).unwrap();
        for (at, chunk) in self.media.borrow().chunks(CHUNK).enumerate() {
            if chunk.iter().any(|byte| *byte != 0) {
                file.write_all_at(chunk, (at * CHUNK) as u64).unwrap();
            }
        }
        file.write_all_at(last, bytes).unwrap();
        path
    }

    /// `damage` runs the command over the volume file at `path` with `units` active, and returns its exit and its
    /// output.
    fn damage(&mut self, path: &PathBuf, of: (Kind, &str), units: &mut dyn Units) -> (i32, String) {
        self.cycle.setup.lock = OwnerLock::acquire(self.scratch.path()).unwrap();
        let open = |namespace: &str, serial: &str| {
            let identity = super::super::cell::exercise::identity_serial;
            let own = identity(self.cycle.dir(), self.cycle.base()).unwrap();
            assert_eq!((namespace, serial), ("nvme1n1", own.as_str()));
            let mut options = std::fs::OpenOptions::new();
            let file = options.read(true).write(true).open(path);
            Ok(Volume::over(file.unwrap()))
        };
        let mut out = Vec::new();
        let over = (units, &mut clock_us as &mut dyn FnMut() -> Option<u64>);
        let exit = damaging(&self.cycle.exercise, own_euid(), of, over, open, &mut out);
        self.cycle.setup.relock();
        (exit, String::from_utf8(out).unwrap())
    }

    /// `land` puts the bytes of the volume file at `path` back on the medium.
    fn land(&self, path: &PathBuf) {
        let file = std::fs::File::open(path).unwrap();
        file.read_exact_at(&mut self.media.borrow_mut(), 0).unwrap();
    }

    /// The bytes of the volume file at `path` that a command could reach: the medium's, and the last block.
    fn bytes(&self, path: &PathBuf) -> Vec<u8> {
        let file = std::fs::File::open(path).unwrap();
        let len = self.media.borrow().len();
        let mut bytes = vec![0; len + IO_UNIT];
        file.read_exact_at(&mut bytes[..len], 0).unwrap();
        let last = self.cycle.base().bytes;
        file.read_exact_at(&mut bytes[len..], last).unwrap();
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
    Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: String::new(),
    }
}

/// `check` with other bytes in the hit of `other`.
fn check_changed(exercise: &Exercise, other: u64) -> (i32, String) {
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Changing {
            call,
            miss: None,
            other: Some(other),
            sent: None,
        })
    };
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let (seams, mut out) = ((commands::answering, connect), Vec::new());
    let exercise = exercise.clone();
    let exit = checking(exercise, own_euid(), &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// The keys whose bytes stand in `unit`: the encodings of a checkpoint row and of a journal record both hold a key
/// whole, so this reads the keys on a unit with none of the product's decoders.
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
    assert_eq!(
        written.len(),
        44,
        "premise: three entries past one unit's 41"
    );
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
    let units = |bytes: &[u8]| {
        bytes
            .chunks(IO_UNIT)
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>()
    };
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
    let on = keys_in(was, laid.cycle.exercise.keys);
    assert!(!on.is_empty(), "premise: the unit holds a key");
    assert_eq!(record.keys, Vec::from_iter(on), "{kind:?}");
    let name = record_name("damage", ordinal);
    std::fs::remove_file(laid.cycle.dir().join(name)).unwrap();
    record
}
