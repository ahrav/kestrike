//! The fence premise's cases without hardware: the steps of `session` and `issue` between a holder's and an
//! issuer's host double of the attach gate's reservation double, over one simulated volume's media and one
//! registrant table. The double serves a deposed pair's read or write as before, so the cases that show a refused
//! completion script its status, and what refuses a write behind a fence is shown on the bound volume alone.
//! The cases here are the writer's; `fencing` holds the cases that need a fence.

use std::cell::{Cell, RefCell};
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::arena_on;
use super::super::cell::tools::hex;
use super::pace::Pace;
use super::reading::{Trial, Word};
use super::reserve::{STEP, Steps, Table, named};
use super::session::{Inputs, Side, hold, limits, pair, take, write_until};
use super::stamp::{BLOCK, Form, Stamp, UNIT};
use super::writer::{Class, Writer};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT, Registrant};
use crate::storage::device::sim::{
    Fault, Mode, SCRIPT, SimConfig, SimControl, Stage, StatusForm, media, sim_over,
};
use crate::storage::gate_fixture::{
    Control, Reserving, encode_report, foreign, registry, reserving_as,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, CommandToken, DeviceStatus, EngineBudget};

mod fencing;
mod restart_form;

const MS: u64 = 1_000_000;
/// The window and the interval a case's sides run under.
const PLAN: (u64, u64) = (40 * MS, 5 * MS);

mod bringup;
mod custody;
mod handoff;
mod issuing;
mod own_key;
mod refusals;
mod rounds;
mod stall;
mod stops;
mod tapping;
mod waiting;

/// The cases' clock. A turn takes one millisecond: it runs the case's script with the new time, then lets both
/// hosts' devices execute and post what they hold. A case shares the clock's reading with an output that moves
/// it at a line.
struct Stepped {
    now: Rc<Cell<u64>>,
    devices: [SimControl; 2],
    script: RefCell<Box<dyn FnMut(u64)>>,
}

impl Pace for Stepped {
    fn now(&self) -> u64 {
        self.now.get()
    }

    fn turn(&self) {
        self.now.set(self.now.get() + MS);
        (self.script.borrow_mut())(self.now.get());
        self.devices.iter().for_each(|device| device.tick(64));
    }
}

/// The lines the sides say, kept for the case to read, and the start of the lines the output refuses, where a
/// case sets one.
#[derive(Clone, Default)]
struct Lines(Rc<RefCell<Vec<u8>>>, Rc<Cell<Option<&'static str>>>);

impl std::io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let refused = |line: &str| bytes.starts_with(line.as_bytes());
        if self.1.get().is_some_and(refused) {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One simulated volume between two hosts: each host's arena, the holder's first, the registrant table the two
/// host doubles share, the clock, the sides' record directory with the device and inode it had when the rig made
/// it, and the sides' lines.
struct Rig {
    arenas: [BufferArena<TestPlatform>; 2],
    registry: Control,
    pace: Stepped,
    dir: PathBuf,
    made: (u64, u64),
    lines: Lines,
}

/// The path `path` with `suffix` behind its last name, byte for byte: a sibling of `path`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The device and inode of the directory `path` names, a link not followed; `None` where it names no directory.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let found = std::fs::symlink_metadata(path).ok()?;
    found.is_dir().then(|| (found.dev(), found.ino()))
}

impl Drop for Rig {
    /// Removes the record directory the rig made, as [`remove_made`] does.
    fn drop(&mut self) {
        remove_made(&self.dir, self.made);
    }
}

/// Removes the record directory `dir` only where its name names the directory a rig made, `made` by device and
/// inode, on the device of the directory above it, so no other file system is mounted at the name: a name that
/// came to stand for another tree ahead of the call is left as it is, with a line on standard error. The
/// directory above is compared by its device alone and is never removed, so it is read through a link: a
/// temporary directory that a symbolic link names is the rig's parent all the same. The rig's own name is read
/// with no link followed. The check and the removal each read the name, so a name that is swapped between the
/// two is beyond this guard, and the removal is recursive, so a mount below the directory is beyond it too. A
/// rig's drop runs it, and so does a case whose rig stays with a thread that never returns.
fn remove_made(dir: &Path, made: (u64, u64)) {
    let above = dir.parent().and_then(|above| std::fs::metadata(above).ok());
    let mounted = above.is_none_or(|above| above.dev() != made.0);
    if identity(dir) == Some(made) && !mounted {
        let _ = std::fs::remove_dir_all(dir);
    } else {
        let kept = "is not the directory this rig made: nothing is removed";
        let _ = writeln!(std::io::stderr(), "{} {kept}", dir.display());
    }
}

impl Rig {
    /// The rig and the two host doubles over its media, the holder's first.
    fn new() -> (Self, [Reserving; 2]) {
        let (store, registry) = (media(1 << 20), registry());
        let config = SimConfig {
            seed: 11,
            capacity: 1 << 20,
            queue_depth: 8,
            max_transfer: 1 << 20,
            form: StatusForm::Nvme,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        let host = |role: u8| {
            let (disk, control) = sim_over(config, Rc::clone(&store));
            let double = reserving_as(disk, &registry, pair(role), u16::from(role));
            (double.with_limits(limits()), control)
        };
        let ((holder, first), (issuer, second)) = (host(1), host(2));
        let arena = || arena_on(TestPlatform::heap(4096), 16, 5);
        let dir =
            crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "fence-premise", 0o700);
        let rig = Self {
            arenas: [arena(), arena()],
            registry,
            pace: Stepped {
                now: Rc::new(Cell::new(0)),
                devices: [first, second],
                script: RefCell::new(Box::new(|_| {})),
            },
            made: identity(&dir).expect("the directory the rig made"),
            dir,
            lines: Lines::default(),
        };
        (rig, [holder, issuer])
    }

    /// The side of `role`, 1 the holder and 2 the issuer, whose trial 0 owns the four units behind the volume's
    /// first, with its scans on `plan`, a window and an interval, and its lines kept by the rig.
    fn side(&self, role: u8, seed: u64, plan: (u64, u64)) -> Side<'_> {
        self.side_saying(role, seed, plan, Box::new(self.lines.clone()))
    }

    /// The side that [`side`](Self::side) opens on [`PLAN`], of `form` and for `trials` trials. Both stand in
    /// the side's inputs ahead of its opening, so the record's header states the form and the plan the side
    /// runs: a form or a count of trials set behind the opening leaves a header of another run.
    fn side_planned(&self, role: u8, seed: u64, planned: (Form, u32)) -> Side<'_> {
        self.opened(role, seed, PLAN, planned, Box::new(self.lines.clone()))
    }

    /// The side that [`side`](Self::side) opens, with its lines on `lines`.
    fn side_saying(
        &self,
        role: u8,
        seed: u64,
        plan: (u64, u64),
        lines: Box<dyn std::io::Write>,
    ) -> Side<'_> {
        self.opened(role, seed, plan, (Form::OtherKeys, 1), lines)
    }

    /// Opens the side of `role` with its scans on a window and an interval, of `form` and for `trials` trials,
    /// with its lines on `lines`.
    fn opened(
        &self,
        role: u8,
        seed: u64,
        (window, interval): (u64, u64),
        (form, trials): (Form, u32),
        lines: Box<dyn std::io::Write>,
    ) -> Side<'_> {
        let name = ["holder", "issuer"][usize::from(role) - 1];
        let inputs = Inputs {
            record: self.dir.clone(),
            region: u64::from(UNIT),
            seed,
            region_bytes: 4 * u64::from(UNIT),
            trials,
            window,
            interval,
            word: 60_000 * MS,
        };
        let steps = Steps::new(pair(role), limits(), &self.pace);
        let about = ("boot", &[(name, pair(role))][..]);
        Side::open((form, name), inputs, steps, about, lines)
    }

    /// The holder's table over its host double, with room for `writes` writes beside the reservation commands.
    fn table(&self, disk: Reserving, writes: u16) -> CommandTable<'_, Reserving> {
        let mut budget = EngineBudget::new(usize::MAX);
        let table = CommandTable::new(disk, &self.arenas[0], writes + 2, &mut budget);
        table.map_err(|(refusal, _)| refusal).unwrap()
    }

    /// The lines the sides said so far.
    fn said(&self) -> String {
        String::from_utf8(self.lines.0.borrow().clone()).unwrap()
    }

    /// The one record the side `name` wrote: its text, and its lines parsed. The record's name holds the nonce
    /// its header states.
    fn record(&self, name: &str) -> (String, Vec<Value>) {
        record_in(&self.dir, name)
    }
}

/// The one record the side `name` wrote into the record directory `dir`, as [`Rig::record`] returns it. A case
/// whose rig stays with a thread that never returns reads the record by its directory.
fn record_in(dir: &Path, name: &str) -> (String, Vec<Value>) {
    let prefix = format!("fence-premise.{name}.");
    let named = |entry: std::io::Result<std::fs::DirEntry>| {
        let path = entry.unwrap().path();
        let file = path.file_name()?.to_str()?;
        (file.starts_with(&prefix) && file.ends_with(".jsonl")).then_some(path)
    };
    let mut records = std::fs::read_dir(dir).unwrap().filter_map(named);
    let record = records.next().expect("the side's record");
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(records.next().is_none(), "one record a side");
    let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
    let lines: Vec<Value> = lines.collect();
    let nonce = lines[0]["nonce"].as_str().expect("the header's nonce");
    let expected = format!("{prefix}{}.jsonl", nonce.trim_start_matches("0x"));
    assert_eq!(record.file_name().unwrap().to_str(), Some(&*expected));
    (text, lines)
}

fn status(code: u16) -> DeviceStatus {
    DeviceStatus::Nvme(code << 1)
}

/// The holder's trial `number` up to its `READY`, with `in_flight` writes, then every write it has in flight kept
/// at the device: the trial, its writer, and the kept writes' tokens in the order the device took them.
fn kept<'a>(
    rig: &'a Rig,
    side: &mut Side<'_>,
    table: &mut CommandTable<'a, Reserving>,
    (number, in_flight): (u32, usize),
) -> (Trial, Writer, Vec<CommandToken>) {
    let mut trial = Trial::new(number, side.inputs.region_of(number));
    let arena = &rig.arenas[0];
    take(side, table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(number, in_flight);
    writer.start(table, arena, &rig.pace);
    let ready = |writer: &Writer| writer.ready.is_some();
    let bound = rig.pace.now() + STEP;
    write_until(side, &mut writer, (&mut *table, arena), ready, bound).unwrap();
    let device = &rig.pace.devices[0];
    let tokens = device.ready(Stage::Execute);
    tokens.iter().for_each(|token| device.hold(*token));
    (trial, writer, tokens)
}

/// One turn of the clock, then one round of the holder's writer.
fn round<'a>(rig: &'a Rig, writer: &mut Writer, table: &mut CommandTable<'a, Reserving>) {
    rig.pace.turn();
    let rounded = writer.round(table, &rig.arenas[0], &rig.pace);
    rounded.unwrap();
}

/// Runs the holder's rounds until every write in flight has its terminal.
fn drained<'a>(
    rig: &'a Rig,
    side: &mut Side<'_>,
    table: &mut CommandTable<'a, Reserving>,
    writer: &mut Writer,
) {
    let collected = |writer: &Writer| writer.tokens().is_empty();
    let bound = rig.pace.now() + STEP;
    write_until(side, writer, (table, &rig.arenas[0]), collected, bound).unwrap();
}

/// Every cell of a stamped block names the writer's run, the trial, the write and the block: the cell's bytes are
/// the layout the record's header states, and each block of a write names its own number.
#[test]
fn every_cell_of_a_stamped_block_names_its_write_and_its_block() {
    let stamp = Stamp {
        form: Form::Restart,
        nonce: 0x0102_0304_0506_0708,
        trial: 0x0a0b_0c0d,
        sequence: 0x1112_1314_1516_1718,
        block: 0x2122_2324_2526_2728,
    };
    let mut bytes = vec![0; 2 * BLOCK];
    stamp.fill(&mut bytes);
    let cell = [
        0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, 0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12,
        0x11, 0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21, 0x0d, 0x0c, 0x0b, 0x0a, 0x01, b'k',
        b'f', b'p',
    ];
    assert!(bytes[..BLOCK].chunks(32).all(|held| held == cell));
    assert_eq!(Stamp::at(&bytes, BLOCK - 1), Some(stamp));
    let next = Stamp {
        block: stamp.block + 1,
        ..stamp
    };
    assert_eq!(Stamp::at(&bytes[BLOCK..], 33), Some(next));
    assert_eq!(Stamp::at(&[0; BLOCK], 0), None, "a block no write stamped");
}

/// A Report as a record holds it: the generation from bytes 0 to 3, the persist-through-power-loss state from
/// byte 9, each registrant under the names a record's header gives a pair, and the bytes whole.
#[test]
fn a_kept_report_names_its_generation_its_persistence_state_and_its_registrants() {
    let holder = Registrant {
        cntlid: 7,
        pair: pair(1),
        holder: true,
    };
    let mut bytes = encode_report(2, &[holder]);
    bytes[..4].copy_from_slice(&0x0102_0304_u32.to_le_bytes());
    bytes[9] = 1;
    let table = Table::parse(&bytes, limits(), pair(2)).unwrap();
    let (key, host) = named(pair(1));
    assert_eq!((&*key, &*host), ("0x0000465000000001", &*"f1".repeat(16)));
    let held = json!({
        "step": "first",
        "at": 5,
        "generation": 0x0102_0304,
        "ptpls": 1,
        "registrants": [{"cntlid": 7, "key": key, "host": host, "holder": true}],
        "raw": hex(&bytes),
    });
    assert_eq!(table.json("first", 5), held);
}

/// A directory a rig made is removed where a symbolic link names the directory above it, as where the
/// temporary directory is given by a link: the directory and its file are gone from the linked directory. A
/// link at the rig's own name is never taken for the rig's directory: the tree it leads to stands whole.
/// The link and the directory it names stand side by side in one directory of the case's own, under the base the
/// rig's directories take, so the case puts no entry into a directory it shares.
#[test]
fn a_rig_made_directory_is_removed_below_a_link_to_the_directory_above_it() {
    let own = crate::scratch::own_dir(
        &crate::bind::fixture::temp_base(),
        "fence-premise-linked",
        0o700,
    );
    let (real, link) = (own.join("real"), own.join("link"));
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(real.file_name().unwrap(), &link).unwrap();
    let dir = link.join("rig");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("record"), "a line").unwrap();
    let made = identity(&dir).expect("the directory below the link");
    remove_made(&dir, made);
    assert!(!real.join("rig").exists(), "removed through the link above");
    let kept = real.join("kept");
    std::fs::create_dir(&kept).unwrap();
    std::fs::write(kept.join("file"), "another tree").unwrap();
    std::os::unix::fs::symlink(kept.file_name().unwrap(), real.join("rig")).unwrap();
    remove_made(&dir, identity(&kept).expect("the tree the link leads to"));
    let link_left = std::fs::symlink_metadata(real.join("rig"));
    assert!(
        link_left.is_ok_and(|found| found.is_symlink()),
        "the link is left"
    );
    let file = std::fs::read_to_string(kept.join("file"));
    assert_eq!(file.ok().as_deref(), Some("another tree"));
    std::fs::remove_file(real.join("rig")).unwrap();
    std::fs::remove_dir_all(&kept).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_dir(&real).unwrap();
    std::fs::remove_dir(&own).unwrap();
}

/// A rig removes only the directory it made: with that directory moved away and another tree put at its name,
/// the drop removes nothing, and both trees stand whole.
#[test]
fn a_rig_removes_only_the_directory_it_made() {
    let (rig, _) = Rig::new();
    let (dir, made) = (rig.dir.clone(), rig.made);
    let moved = beside(&dir, "-moved");
    std::fs::rename(&dir, &moved).unwrap();
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("kept"), "another tree").unwrap();
    drop(rig);
    let kept = std::fs::read_to_string(dir.join("kept"));
    assert_eq!(kept.ok().as_deref(), Some("another tree"));
    assert_eq!(identity(&moved), Some(made), "the moved directory stands");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir(&moved).unwrap();
}

/// No two writes of one block carry the same bytes: over two runs of one seed on one region, each with its own
/// nonce and each from the table a cell's clear leaves, every executed write of a block differs from every other,
/// and each block read back names its own block. Two sides of one seed, each in a record directory of its own,
/// stamp under nonces of their own.
#[test]
fn no_two_writes_of_one_block_carry_the_same_bytes() {
    let (rig, [mut holder, _]) = Rig::new();
    let (elsewhere, _) = Rig::new();
    assert_ne!(
        rig.side(2, 1, PLAN).nonce,
        elsewhere.side(2, 1, PLAN).nonce,
        "a run's nonce is its own, whatever its seed"
    );
    let device = &rig.pace.devices[0];
    device.record_attempts();
    for _ in 0..2 {
        let (mut side, mut table) = (rig.side(1, 1, PLAN), rig.table(holder, 2));
        let (_, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 2));
        tokens.iter().for_each(|token| device.release(*token));
        writer.close();
        drained(&rig, &mut side, &mut table, &mut writer);
        holder = table.release_idle().expect("a drained table is idle");
        let mut cleared = rig.registry.borrow_mut();
        cleared.entries.clear();
        cleared.rtype = 0;
    }
    let mut blocks = std::collections::BTreeMap::<u64, Vec<Vec<u8>>>::new();
    for attempt in device.attempts() {
        for (at, bytes) in attempt.bytes.chunks(BLOCK).enumerate() {
            let block = attempt.start / BLOCK as u64 + at as u64;
            let named = Stamp::at(bytes, BLOCK - 1).map(|stamp| stamp.block);
            assert_eq!(named, Some(block));
            blocks.entry(block).or_default().push(bytes.to_vec());
        }
    }
    // The region's first two units: blocks 4 to 11 of the volume.
    assert_eq!(
        blocks.keys().copied().collect::<Vec<_>>(),
        (4..12).collect::<Vec<_>>()
    );
    for (block, writes) in &blocks {
        assert_eq!(writes.len(), 4, "two writes a run of block {block}");
        let distinct: std::collections::BTreeSet<_> = writes.iter().collect();
        assert_eq!(distinct.len(), writes.len(), "block {block}");
    }
}

/// The holder's whole trial, with the fence scripted as the device's answers: from its twentieth millisecond its
/// two writes end with the preempt's abort status, the first at once and the second three turns later. The
/// holder says `READY` behind its first completed write, stops at its first refused completion with both of its
/// writes in flight, collects the terminal still owed, and reads `counted`. Its record holds the trial's line
/// with every write as a row, and its `RESULT` names the SHA-256 of the record as the file holds it. Its header
/// states the four standing limits, held here word for word: every other case compares these four with the
/// rig's own list or with another header's.
#[test]
fn the_holders_trial_ends_at_its_first_refused_completion_with_every_terminal_collected() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 2);
    let (device, mut late) = (rig.pace.devices[0].clone(), None);
    *rig.pace.script.borrow_mut() = Box::new(move |now| match (late, now > 20 * MS) {
        (None, true) => {
            let ready = device.ready(Stage::Execute);
            for token in &ready {
                device.fault(*token, Fault::Status(status(PREEMPT_ABORTED)));
            }
            device.hold(ready[1]);
            late = Some((ready[1], now + 3 * MS));
        }
        (Some((token, at)), _) if now == at => device.release(token),
        _ => {}
    });
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 2), pair(2));
    assert_eq!(trial.fault, None);
    let writer = trial.writes.as_ref().unwrap();
    let met = writer.met.expect("the abort status deposes");
    assert_eq!((met.in_flight, met.ready), (2, true));
    assert!(writer.tokens().is_empty(), "every terminal is collected");
    // The trial's ready time is the end of its first success, and of no later one.
    let ends = writer.writes.iter().filter(|write| !write.in_flight);
    let ends: Vec<u64> = ends.filter_map(|write| Some(write.end?.0)).collect();
    assert!(
        ends.first() < ends.last(),
        "a success ended behind the first"
    );
    assert_eq!(writer.ready, ends.first().copied());
    let flying = writer.writes.iter().filter(|write| write.in_flight);
    let ends: Vec<u64> = flying
        .filter_map(|write| Some(write.end?.0 - met.at))
        .collect();
    assert_eq!(
        ends,
        [0, 3 * MS],
        "the second terminal came behind the fence"
    );
    assert_eq!(side.record.trial(&trial), Word::Counted);
    assert!(side.end(), "a counted trial ends the side at status 0");
    let (text, lines) = rig.record("holder");
    let [header, line, end] = lines.as_slice() else {
        panic!("a header, one trial and an end: {text}");
    };
    // Each line as the record wrote it, the trial's from its writes, is the line a parsed value writes.
    for (written, parsed) in text.lines().zip(&lines) {
        assert_eq!(written, parsed.to_string());
    }
    assert_eq!(
        (&header["side"], &header["form"]),
        (&json!("holder"), &json!("other-keys"))
    );
    assert_eq!(
        (&line["trial"], &line["word"]),
        (&json!(0), &json!("counted"))
    );
    assert_eq!(line["region"], json!(UNIT));
    assert_eq!(header["nonce"], json!(format!("{:#018x}", side.nonce)));
    assert_eq!(header["seed"], json!("0x0000000000000009"));
    assert_eq!(header["word_ns"], json!(60_000 * MS));
    assert!(header["start"]["realtime_ns"].is_string(), "{header}");
    let standing = json!([
        "a change ahead of a block's first read is never seen",
        "a late completion alone shows nothing",
        "a submit proves host custody alone; neither depth nor a withheld completion proves the provider held a \
         write",
        "zero landings do not establish the premise; a bound from them assumes independent trials of one rate, \
         unchecked",
    ]);
    assert_eq!(
        (&header["pairs"][0]["role"], &header["limits"]),
        (&json!("holder"), &standing)
    );
    let note = line["notes"][0][1].as_str().expect("the taking's note");
    let taken =
        note.starts_with("the reservation was taken by Acquire {") && note.ends_with(": Ok(())");
    assert!(taken, "{note}");
    let steps = [&line["reports"][0]["step"], &line["reports"][1]["step"]];
    assert_eq!(steps, [&json!("first"), &json!("held")]);
    // The fence's meeting as the record holds it: both writes in flight, each ended by the preempt's abort, and
    // no write set up behind it.
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    let met = json!({"at": met.at, "in_flight": 2, "endings": endings, "ready_ahead": true, "behind": writer.writes.len()});
    assert_eq!(
        (&line["writes"]["fence_met"], &line["writes"]["depth"]),
        (&met, &json!(2))
    );
    assert_eq!(line["writes"]["ready"], json!(writer.ready));
    let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
    assert_eq!(rows.len(), writer.writes.len());
    for (row, write) in rows.iter().zip(&writer.writes) {
        let status = write.end.map(|(_, status)| format!("{status:?}"));
        let (class, end) = (write.class().name(), write.end.map(|(at, _)| at));
        let held = json!([
            write.sequence,
            write.block(),
            4,
            write.dispatched,
            class,
            status,
            end
        ]);
        assert_eq!(*row, held);
    }
    // The first write: sequence 0 on the region's first block, four blocks long, a success.
    assert_eq!(
        rows[0].as_array().unwrap()[..3],
        [json!(0), json!(4), json!(4)]
    );
    assert_eq!(rows[0][4], json!("success"));
    // The medium opened once, behind the confirming Report and ahead of any write.
    let registry = rig.registry.borrow();
    let reports: Vec<bool> = registry
        .log
        .iter()
        .map(|command| command.is_report())
        .collect();
    assert_eq!(reports, [true, false, false, true]);
    assert_eq!(registry.admissions, [(4, false)]);
    assert_eq!(
        end["counts"],
        json!(["counted=1", "apart=0", "landing=0", "failure=0"])
    );
    let said = rig.said();
    assert!(
        said.starts_with("READY other-keys 0\nTRIAL other-keys 0 counted writes="),
        "{said}"
    );
    let digest = hex(&Sha256::digest(text.as_bytes()));
    let result = format!(
        " failed=0 in-flight=2\nRESULT other-keys counted=1 apart=0 landing=0 failure=0 record-sha256={digest}\n"
    );
    assert!(said.ends_with(&result), "{said}");
}

/// A holder whose first Report shows another table takes no reservation and sets up no write: its trial holds
/// the step that met the table, reads `failure`, and ends the side at a status other than 0.
#[test]
fn a_holder_that_meets_another_table_reads_failure() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    let third = Registrant {
        cntlid: 9,
        pair: foreign(),
        holder: true,
    };
    rig.registry.borrow_mut().entries.push(third);
    rig.registry.borrow_mut().rtype = 2;
    let trial = hold(&mut side, &mut table, &rig.arenas[0], (0, 1), pair(2));
    let fault = trial.fault.as_deref().expect("the step that met the table");
    assert!(
        fault.starts_with("the first Report shows another table: "),
        "{fault}"
    );
    let writes = trial.writes.as_ref().map(|writer| writer.writes.len());
    assert_eq!((writes, trial.reports.len()), (Some(0), 1));
    // The one Report, and nothing behind it: the table stands as it stood and the medium stays shut.
    let registry = rig.registry.borrow();
    let reports: Vec<bool> = registry
        .log
        .iter()
        .map(|command| command.is_report())
        .collect();
    let untouched = (
        registry.entries.len(),
        registry.admissions.len(),
        registry.medium,
    );
    assert_eq!((reports, untouched), (vec![true], (1, 0, 0)));
    drop(registry);
    assert_eq!(side.record.trial(&trial), Word::Failure);
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let said = rig.said();
    let lines = "TRIAL other-keys 0 failure writes=0 not-submitted=0 success=0 failed=0 in-flight=0\n\
                 RESULT other-keys counted=0 apart=0 landing=0 failure=1 record-sha256=";
    assert!(said.starts_with(lines), "{said}");
}

/// A trial whose fence met the writer ahead of its first completed write is counted apart: the one write was in
/// flight, and none had ended with success.
#[test]
fn a_trial_the_fence_met_ahead_of_its_first_completed_write_reads_apart() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 1), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(0, 1);
    writer.start(&mut table, arena, &rig.pace);
    let first = device.ready(Stage::Execute)[0];
    device.fault(first, Fault::Status(status(PREEMPT_ABORTED)));
    round(&rig, &mut writer, &mut table);
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((1, false))
    );
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Apart);
    let counts =
        "TRIAL other-keys 0 apart writes=1 not-submitted=0 success=0 failed=0 in-flight=1\n";
    assert_eq!(rig.said(), counts);
}

/// Writes of each class, each reached by the writer's own rounds. The table has room for two writes, so it
/// refuses the third unit's write, and again in each round that took a terminal; the first write ends with
/// success; its successor fails with a status that does not depose, which is no fence and whose unit is set up
/// again; that write is refused with a reservation conflict, where the fence meets the writer; and the second
/// write, kept at the device, is the one write in flight. It has no end, so the meeting holds no witness and the
/// trial, read as it stands, is counted apart.
#[test]
fn writes_of_each_class_read_the_four_classes_and_one_in_flight() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(0, 3);
    writer.start(&mut table, arena, &rig.pace);
    device.hold(device.ready(Stage::Execute)[1]);
    round(&rig, &mut writer, &mut table);
    // An LBA out of range: the device failed the write, and no fence did.
    let successor = device.ready(Stage::Execute)[0];
    device.fault(successor, Fault::Status(status(0x80)));
    round(&rig, &mut writer, &mut table);
    assert_eq!(
        writer.met, None,
        "a status that does not depose is no fence"
    );
    let successor = device.ready(Stage::Execute)[0];
    device.fault(successor, Fault::Status(status(RESERVATION_CONFLICT)));
    round(&rig, &mut writer, &mut table);
    let classes: Vec<Class> = writer.writes.iter().map(|write| write.class()).collect();
    let expected = [
        Class::Success,
        Class::InFlight,
        Class::Unsubmitted,
        Class::Failed,
        Class::Unsubmitted,
        Class::Failed,
        Class::Unsubmitted,
    ];
    assert_eq!(classes, expected);
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((1, true))
    );
    assert_eq!(writer.endings().none, 1, "the write in flight has no end");
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Apart);
    let counts =
        "TRIAL other-keys 0 apart writes=7 not-submitted=3 success=1 failed=2 in-flight=1\n";
    assert!(rig.said().ends_with(counts), "{}", rig.said());
}

/// The round that meets the fence finishes: behind its refused completion it holds a success, whose unit it
/// sets up once more. The double serves that write, set up behind the first refused completion, and the trial
/// reads `landing`, whatever step failed behind it.
#[test]
fn a_write_served_behind_the_first_refused_completion_reads_landing() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(0, 2);
    writer.start(&mut table, arena, &rig.pace);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[0], Fault::Status(status(PREEMPT_ABORTED)));
    tokens.iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    assert_eq!(
        writer.met.map(|met| (met.in_flight, met.ready)),
        Some((2, false))
    );
    assert_eq!(
        writer.served_behind(),
        None,
        "the write behind the refusal has yet to end"
    );
    drained(&rig, &mut side, &mut table, &mut writer);
    // The region's second unit is the volume's third: blocks 8 to 11.
    let served = writer.served_behind();
    assert_eq!(
        served.map(|write| (write.sequence, write.unit)),
        Some((2, 2))
    );
    let landed = Stamp::at(&device.device(2 * UNIT as usize, BLOCK), 0);
    let expected = Stamp {
        form: side.form,
        nonce: side.nonce,
        trial: 0,
        sequence: 2,
        block: 8,
    };
    assert_eq!(landed, Some(expected), "the device took the write");
    trial.writes = Some(writer);
    trial.fault = Some("a step behind the landing failed".to_owned());
    assert_eq!(side.record.trial(&trial), Word::Landing);
    assert!(
        !side.end(),
        "a landing ends the side at a status other than 0"
    );
    let said = rig.said();
    // The write in flight at the meeting that then ended with success stays a write in flight.
    let counts =
        "TRIAL other-keys 0 landing writes=3 not-submitted=0 success=1 failed=0 in-flight=2\n";
    assert!(said.starts_with(counts), "{said}");
    let line =
        "\nLANDING other-keys 0 block=8 sequence=2 served behind the first refused completion\n";
    assert!(said.contains(line), "{said}");
    assert!(said.contains("\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 "));
}
