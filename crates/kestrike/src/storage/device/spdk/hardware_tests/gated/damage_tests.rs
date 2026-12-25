use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, Seen, last_open, own_euid};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::ledger::Book;
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::ops::{Class, Op, Request, key_bytes};
use super::super::cell::owner::{Opened, Shape};
use super::super::cell::pattern::Pattern as Acts;
use super::super::cell::rules::Opening;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::units::{Live, Units};
use super::commands_tests::Lingering;
use super::crash::{checking, filled};
use super::crash_tests::{Cycle, check, fill, tagged, tenure};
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
            let start = OwnerLock::acquire(self.cycle.dir());
            assert!(start.is_err(), "the command holds a start off the volume");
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

/// A connection that answers each read of `key` with other bytes: a hit's with its first byte flipped, and in the
/// place of a miss a hit of one byte.
struct Changed<C> {
    call: C,
    key: u64,
}

impl<C: Call> Call for Changed<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut reply = self.call.call(request)?;
        if (request.op, request.key) == (Op::Get, self.key) {
            match &mut reply.replied {
                Replied::Hit { bytes, .. } => bytes[0] ^= 0xff,
                replied => {
                    *replied = Replied::Hit {
                        version: 1,
                        bytes: vec![0],
                        at_us: None,
                        judged_error: false,
                    };
                }
            }
        }
        Ok(reply)
    }
}

/// `check` over a connection that answers the reads of `key` with other bytes.
fn check_changed(exercise: &Exercise, key: u64) -> (i32, String) {
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        let call = commands::remote(exercise, acts, opening)?;
        Ok(Changed { call, key })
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

#[test]
fn damage_leaves_the_volume_and_the_records_as_they_stood_at_each_refusal() {
    let words = |word: &'static str| {
        move |name: &str| (name == "KESTRIKE_CELL_INSTANT").then(|| word.into())
    };
    for word in ["", "streaming", "suffix-write", "checkpoint-unit"] {
        assert_eq!(damage_command(&words(word)), 2, "{word:?} is no kind");
    }
    assert_eq!(damage_command(&|_| None), 2, "no word");
    let mut laid = Laid::small();
    let plain = Given::default();
    let exercise = laid.cycle.exercise.clone();
    let (_, filled) = laid.start((1, &plain), |_| fill(&exercise, &plain));
    assert_eq!(filled.0, 0);
    let refused = |laid: &mut Laid, last: &[u8], kind, units: &mut dyn Units, why: &str| {
        let path = laid.volume(last);
        let ahead = laid.bytes(&path);
        let (exit, out) = laid.damage(&path, (kind, MARKER), units);
        assert_eq!((exit, out.as_str()), (1, ""), "{why}");
        assert!(laid.bytes(&path) == ahead, "{why}: the volume changed");
    };
    let good = marker(MARKER);
    let (unit, block) = (Kind::UnitHeader, Kind::BlockHeader);
    let mut live = Lingering {
        ran: vec![Vec::new()],
        ..idle()
    };
    refused(&mut laid, &good, block, &mut live, "an active unit");
    refused(&mut laid, &good, unit, &mut idle(), "unit 0 alone is named");
    let mut trailing = good.clone();
    trailing[IO_UNIT - 1] = b'x';
    let unnamed = b"CELL-MARKER 1\n{\"cell\":\"cell-a\",\"slot\":3}";
    let headless = &good["CELL-MARKER 1\n".len()..];
    let blocks: [(&[u8], &str); 5] = [
        (&[0; IO_UNIT], "no marker"),
        (&marker("another"), "another marker"),
        (&trailing, "bytes behind the object"),
        (unnamed, "an object with no marker"),
        (headless, "no first line"),
    ];
    for (last, why) in blocks {
        refused(&mut laid, last, block, &mut idle(), why);
    }
    assert_eq!(laid.record(1), None, "no refusal leaves a record");
    // A unit that already fails its reader: the run ahead damaged it, and its record is gone.
    laid.damaged(block);
    refused(
        &mut laid,
        &good,
        block,
        &mut idle(),
        "a second run behind one start",
    );
    let name = laid.cycle.dir().join(record_name("damage", 1));
    std::fs::remove_file(name).unwrap();
    refused(
        &mut laid,
        &good,
        block,
        &mut idle(),
        "a block that fails its reader",
    );
    assert_eq!(laid.record(1), None);
}

/// `ruled` holds the `RESULT` of a `check` that exits 0 to `ok`, the kind of its open and its reason code.
fn ruled((exit, out): (i32, String), (ok, open): (bool, &str), code: &str) {
    let result = tagged(&out, "RESULT").unwrap_or_default();
    let read = (exit, &result["ok"], &result["open"], &result["reason_code"]);
    assert_eq!(read, (0, &json!(ok), &json!(open), &json!(code)), "{out}");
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
        ruled(check_changed(&exercise, 0), (false, "cold"), "check:1");
        (filled, check(&exercise))
    });
    assert_eq!(filled, (0, String::new()));
    assert_eq!(unmade, (1, String::new()), "a kind and no damage record");
    let why = laid.cycle.report(1)["no_result"].clone();
    assert!(why.as_str().unwrap().contains("no damage record"), "{why}");
    assert_eq!(laid.start((2, &given), |_| ()).0.open, Opened::Warm);
    let kept = laid.account(2);
    let counts = kept.counts.expect("the counts of an accepted open");
    assert_eq!(
        (counts.installed, counts.failed_units, &kept.first),
        (44, 0, &None)
    );
    laid.damaged(Kind::UnitHeader);
    let record = laid.record(2).unwrap();
    let name = laid.cycle.dir().join(record_name("damage", 2));
    let served = *(laid.filled().iter())
        .find(|key| !record.keys.contains(key))
        .unwrap();
    let (third, ()) = laid.start((3, &given), |_| {
        ruled(check(&exercise), (true, "warm"), "opened warm");
        let mut fewer = record.clone();
        fewer.keys.remove(0);
        std::fs::write(&name, line(&fewer)).unwrap();
        ruled(check(&exercise), (false, "warm"), UNACCOUNTED);
        std::fs::write(&name, line(&record)).unwrap();
        ruled(check_changed(&exercise, served), (false, "warm"), "check:1");
        ruled(check(&exercise), (true, "warm"), "opened warm");
        let records = |kind| exercise.base.state.join(record_name(kind, 2));
        std::fs::rename(records("end"), records("ended")).unwrap();
        assert_eq!(
            check(&exercise),
            (1, String::new()),
            "behind an interrupted start"
        );
        std::fs::rename(records("ended"), records("end")).unwrap();
        ruled(check(&exercise), (true, "warm"), "opened warm");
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

#[test]
fn a_damaged_journal_block_gives_a_refused_open_and_a_cold_one_that_its_account_covers() {
    let mut laid = Laid::small();
    let given = given(Kind::BlockChunk);
    let exercise = laid.cycle.exercise.clone();
    let (_, filled) = laid.start((1, &given), |_| fill(&exercise, &given));
    assert_eq!(filled.0, 0);
    laid.damaged(Kind::BlockChunk);
    let (second, ()) = laid.start((2, &given), |_| ());
    assert_eq!(second.open, Opened::Refused, "{second:?}");
    let account = laid.account(2);
    let counts = account.counts.expect("the counts of a refused load");
    assert_eq!((counts.installed, counts.suffix_damage), (0, 1));
    let code = "LoadRefusal::StaleWrite cause=Saved";
    let stated = [&account.refusal, &account.cause, &account.fallback].map(Option::as_deref);
    assert_eq!(stated, [Some(code), Some("Saved"), Some("dropped")]);
    ruled(check(&exercise), (true, "refused"), code);
    assert_eq!(laid.cycle.report(2)["damage"]["fallback"], "dropped");
    // The fall back dropped the checkpoint and its suffix, so no unit of either kind is left to damage.
    let path = laid.volume(&marker(MARKER));
    for kind in [Kind::UnitChunk, Kind::BlockChunk] {
        let refused = laid.damage(&path, (kind, MARKER), &mut idle());
        assert_eq!(refused, (1, String::new()), "{kind:?}");
    }
    let lost = *laid.filled().first().unwrap();
    let name = laid.cycle.dir().join(record_name("account", 2));
    let mut uncounted = account.clone();
    uncounted.counts = None;
    std::fs::write(&name, line(&uncounted)).unwrap();
    ruled(check(&exercise), (false, "refused"), UNACCOUNTED);
    let (third, ()) = laid.start((3, &given), |_| {
        ruled(check(&exercise), (false, "cold"), UNACCOUNTED);
        std::fs::write(&name, line(&account)).unwrap();
        ruled(check(&exercise), (true, "cold"), "opened cold");
        ruled(check_changed(&exercise, lost), (false, "cold"), "check:1");
    });
    assert_eq!(third.open, Opened::Cold);
}

#[test]
fn damage_opens_no_file_but_the_volume_s_block_node() {
    let scratch = Scratch::new();
    let mappings = crate::bind::mappings_tests::sample(None);
    let root = scratch.path().join("host");
    let host = Host::rooted(&root, &mappings.instance, &mappings.boot);
    std::fs::create_dir_all(host.dev()).unwrap();
    let refused = |why: &str| {
        let opened = Volume::opened(&host, "nvme1n1", "vol0").err().unwrap();
        assert!(opened.contains(why), "{opened}");
    };
    refused("NotFound");
    std::fs::write(host.dev().join("target"), [7; IO_UNIT]).unwrap();
    std::os::unix::fs::symlink(host.dev().join("target"), host.dev().join("nvme1n1")).unwrap();
    refused("errno 40");
    std::fs::rename(host.dev().join("target"), host.dev().join("nvme1n1")).unwrap();
    refused("no block device");
}
