//! The damage exercise's cases on the fixture rig: a first tenure and its fill, the step over the same medium, the
//! starts behind it, and the check.
//!
//! A case of the check's rules judges its cycle twice over: once by the check beside its serving owner, and then, for
//! each thing that a wrong recovery or a wrong record has to fail, over the records that the owner left with one of them
//! changed, by a connection that answers what the case states ([`Served`]). The case of the step behind a kill judges
//! its last start beside the serving owner alone. The cases of the step read the medium, the records, the exits and the
//! error stream, and judge no recovery. The case of the bind asks its admission on a scratch host. The case of the
//! variable's words ends ahead of every other input, and the case of the guide's pattern reads the pattern and its sizing.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant as Reading};

use serde_json::{Value, json};

use super::super::cell::binding::{HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::commands::{self, Seen, own_euid};
use super::super::cell::exercise::{
    Ended, Exercise, OWNER_LOCK, end_record, last_start, opening, record_name,
};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ledger::{Book, LEDGER};
use super::super::cell::measure::{Steps, clock_us};
use super::super::cell::medium::Medium;
use super::super::cell::ops::{Class, Op, Request, key_bytes};
use super::super::cell::owner::{CellRig, Opened, Shape};
use super::super::cell::pattern::{Act, Pattern as Acts};
use super::super::cell::record::IDENTITY;
use super::super::cell::rules::{Clock, Event, Opening};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Live, Stopped as UnitStopped, Units};
use super::super::io2::tenure_tests::{acquired_once_free, lifecycle_once_free};
use super::commands::counted;
use super::commands_tests::{Raised, SPAN, rebooted};
use super::crash_tests::{Cycle, Hosting, WORKLOAD, tagged, tenure_as, tenure_over, untouched};
use super::damage::{self, Damaged, Found, Stepping, Stored, Struck, Target, Unstruck, Word};
use super::instant_tests::heard;
use super::instants::{Given, line};
use super::owner::{TIME_CEILING_NS, Tenured};
use super::owner_tests::{Doubled, Paced, PacedTicks, Run, SEED, shape, shard_read, tenured_by};
use super::status;
use crate::failover::records::{
    ATTEMPTS_MAX, Ancestry, Layout, Record as _, ShardRecord, Suffix, VolumeId, VolumeRecord,
    delta_blocks,
};
use crate::failover::report::{Damage, Metadata, Phase, Retention, VolumeEntry};
use crate::host::link::Status;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::soak::store::reconciler_client;
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::QuiesceMode;
use crate::storage::{BufferArena, Disk, IO_UNIT, PoolKind};

use crate::storage::owner_fixture::TestPlatform;
use crate::storage::record::Crc32c;
use crate::storage::recovery::checkpoint::{CHUNKS_REFUSED, Checkpoint};
use crate::storage::recovery::compact_unit_tests::compact_slot;
use crate::storage::recovery::delta::{self, Cause, Record, identity_of};
use crate::storage::recovery::delta_tests::{packed_bodies, packed_in, pad_unit, short_body, wide};
use crate::storage::recovery::sealed_tests::magic_alone;
use crate::storage::recovery::{CaptureEntry, FormatId, LoadCause, LoadRefusal, Slot, encode_in};
use crate::storage::store::Key;

/// What the first tenure leaves on the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// A checkpoint of two or more data units, and no record of the pattern behind it that the cases need: the
    /// time ceiling of the gated shape lets a capture pass follow each few acts.
    Slot,
    /// The first checkpoint, which holds no entry, and the whole pattern in the suffix behind it: no ceiling is due
    /// inside the tenure.
    Suffix,
}

impl Left {
    fn of(word: Word) -> Self {
        match word {
            Word::CheckpointUnit | Word::None => Self::Slot,
            Word::JournalCertified | Word::JournalUncertified => Self::Suffix,
        }
    }

    fn keys(self) -> u64 {
        match self {
            Self::Slot => 69,
            Self::Suffix => 40,
        }
    }

    fn ceiling_ns(self) -> u64 {
        match self {
            Self::Slot => TIME_CEILING_NS,
            Self::Suffix => 60_000_000_000,
        }
    }

    fn shape(self) -> Shape {
        let class = |(metadata, body)| Class { metadata, body };
        Shape {
            bytes: 256 << 20,
            keys: 2 * self.keys(),
            classes: [(64, 4096), (256, LARGE as usize)].map(class).into(),
            ..shape()
        }
    }

    fn arena(self) -> BufferArena<TestPlatform> {
        self.shape().arena(TestPlatform::heap(4096))
    }
}

/// The certified end that a case gives the suffix of [`Left::Suffix`], below the last record of its pattern: where
/// the tenure's own last certification lands hangs on its turns.
const CERTIFIED: u64 = 40;

/// The body of the workload's large class: the rig's pool holds slots for the retired objects of the whole pattern of
/// [`Left::Slot`] at this size, and the fixture's 200,000 bytes give it too few.
const LARGE: u64 = 253_600;

/// The fixture's workload with its large class at [`LARGE`].
fn workload() -> String {
    let mut workload: Value = serde_json::from_slice(WORKLOAD).unwrap();
    let sizes = &mut workload["sizes"];
    sizes["object_bytes"][1] = LARGE.into();
    sizes["large_object_bytes"] = LARGE.into();
    workload.to_string()
}

/// A cycle over one simulated medium, from its first tenure on.
struct Cell<'a> {
    cycle: Cycle,
    left: Left,
    rig: Sim<'a>,
    doubled: Doubled,
}

impl<'a> Cell<'a> {
    /// The cycle behind its first tenure, which took the whole pattern and stopped clean.
    fn filled(arena: &'a BufferArena<TestPlatform>, left: Left) -> Self {
        let mut cycle = Cycle::of(left.keys());
        cycle.exercise.workload = cycle.dir().with_extension("workload");
        std::fs::write(&cycle.exercise.workload, workload()).unwrap();
        cycle.acts = cycle.exercise.loaded().unwrap().0;
        let mut cell = Self {
            cycle,
            left,
            rig: Sim::new(arena, left.shape().bytes),
            doubled: Doubled::new(),
        };
        let exercise = cell.cycle.exercise.clone();
        let (first, (exit, out)) = cell.tenured(1, || {
            let mut out = Vec::new();
            let exit = commands::filled_to(&exercise, commands::remote, &mut out);
            if left == Left::Slot {
                let (dir, base) = (&exercise.base.state, &exercise.base);
                let units = |(status, _): (Status, bool)| Some(status.entry?.checkpoint?.units);
                awaited("a checkpoint of two data units", || {
                    status::last(dir, base, 1).ok().and_then(units) > Some(2)
                });
            }
            (exit, String::from_utf8(out).unwrap())
        });
        assert_eq!((first.open, exit), (Opened::Cold, 0), "{first:?}: {out}");
        cell.cycle.ended(1);
        if left == Left::Suffix {
            cell.certified_to(CERTIFIED);
        }
        cell
    }

    /// The tenure of start `ordinal`, with `client` on a thread of its own once the open record stands. The end of
    /// `client` asks for the tenure's clean stop.
    fn tenured<T: Send>(
        &mut self,
        ordinal: u64,
        client: impl FnOnce() -> T + Send,
    ) -> (Tenured, T) {
        self.cycle.started(ordinal, &Given::default());
        let sum = sha256_of(workload().as_bytes());
        commands::readied(self.cycle.base(), ordinal, &sum).unwrap();
        let open = self.cycle.dir().join(record_name("open", ordinal));
        let requested = AtomicBool::new(false);
        std::thread::scope(|threads| {
            let client = threads.spawn(|| {
                let _requested = Raised(&requested);
                awaited("the open record", || open.exists());
                client()
            });
            let turns = PacedTicks::default();
            let run = Run {
                pattern: counted(&self.cycle.acts),
                keys: self.left.keys(),
                requested: Some(&requested),
                stops_at_open: false,
                serving_clock: &Paced::open,
                ticks_ns: &|| turns.read(),
                ceiling_ns: self.left.ceiling_ns(),
                shape: self.left.shape(),
                ..Run::of(ordinal)
            };
            let tenured = tenured_by(&mut self.rig, &mut self.doubled, &self.cycle.setup, run);
            (tenured, client.join().unwrap())
        })
    }

    /// Gives the one suffix of the shard record the certified end `certified`, past the client's rule that none falls.
    fn certified_to(&self, certified: u64) {
        self.restated(|record| {
            let [last] = record.ancestry.as_slice() else {
                panic!("the record names one suffix: {record:?}");
            };
            record.ancestry = Ancestry::new(&[Suffix { certified, ..*last }]).unwrap();
        });
    }

    /// Gives the one suffix of the shard record the range `lsns`, certified to its start, and the record the cut there:
    /// the next load replays that range and nothing else, however much of it the tenure had reserved.
    fn spanning(&self, lsns: std::ops::Range<u64>) {
        self.restated(|record| {
            let [last] = record.ancestry.as_slice() else {
                panic!("the record names one suffix: {record:?}");
            };
            let suffix = Suffix {
                start: lsns.start,
                certified: lsns.start,
                end: lsns.end,
                ..*last
            };
            (record.cut, record.ancestry) = (lsns.start, Ancestry::new(&[suffix]).unwrap());
        });
    }

    /// Writes the shard record as `change` leaves it, past the client's rules.
    fn restated(&self, change: impl FnOnce(&mut ShardRecord)) {
        let read = shard_read(&self.cycle.setup);
        let mut next = *read.value();
        change(&mut next);
        let (lock, key) = (&self.cycle.setup.lock, Key::Shard(next.shard));
        crate::soak::planted(lock, key, read.version(), next.encode());
    }

    fn stored(&self) -> Stored {
        let shard = *shard_read(&self.cycle.setup).value();
        let (mut client, _) = crate::soak::gated_client(&self.cycle.setup.lock).unwrap();
        let volume = client.read::<VolumeRecord>(Key::Volume(shard.active));
        Stored {
            shard,
            layout: volume.unwrap().value().layout,
        }
    }

    /// The device part of the step under `word`. The step's attempt, which names the target and the bytes that the step
    /// then states, stands ahead of its write.
    fn struck(&mut self, word: Word) -> Result<Found, Unstruck> {
        let (stored, ahead, noted) = (self.stored(), self.device(), RefCell::new(None));
        let media = std::rc::Rc::clone(&self.rig.media);
        let attempt = |target: Target, range: [u64; 2]| {
            assert!(
                *media.borrow() == ahead,
                "{word:?}: a write stands ahead of the attempt"
            );
            assert_eq!(noted.replace(Some((target, range))), None, "{word:?}");
            Ok(())
        };
        let found = damage::struck(&mut self.rig, &stored, &self.cycle.acts, word, &attempt);
        let damage = found.as_ref().ok().and_then(|found| found.damage.as_ref());
        assert_eq!(
            noted.into_inner(),
            damage.map(|damage| (damage.target, damage.range)),
            "{word:?}"
        );
        found
    }

    fn device(&self) -> Vec<u8> {
        self.rig.media.borrow().clone()
    }

    /// Writes `unit` over the block of `lsn` of the shard's journal.
    fn placed(&mut self, lsn: u64, unit: &[u8]) {
        let layout = self.stored().layout;
        let blocks = delta_blocks(&layout);
        let at = (layout.units - blocks + lsn % blocks) as usize * IO_UNIT;
        self.rig.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(unit);
    }

    /// Writes each record of `bodies`, a kind and a body, as a block and a command of its own from LSN `first` on.
    fn journaled(&mut self, first: u64, bodies: &[(u8, Vec<u8>)]) {
        let shard = self.stored().shard;
        let session = shard.ancestry.as_slice()[0].session;
        for (seq, body) in (0..).zip(bodies) {
            let block = delta::Block {
                shard: shard.shard,
                session,
                lsn: first + seq,
            };
            let units = packed_bodies(BlockWrite::Atomic, block, [(seq, body.clone())]);
            self.placed(block.lsn, &units[0][..]);
        }
    }

    /// Encodes the root that slot B holds again under another volume's format, so each slot holds a whole root and the
    /// pair is none that an open writes over.
    fn reformatted(&mut self) {
        let units = self.stored().layout.units;
        let mut medium = Medium::over(&mut self.rig).unwrap();
        let area = medium.area(units).unwrap();
        let [_, second] = medium.roots(&area).unwrap();
        medium.ended().unwrap();
        let (_, root) = second.unwrap().unwrap();
        let unit = area.layout().unit as usize;
        let at = Slot::B.block() as usize * unit;
        let block = &mut self.rig.media.borrow_mut()[at..at + unit];
        let other = FormatId([7; 16]);
        encode_in(Crc32c::detect(), &area, other, &root, Slot::B, block);
    }

    /// Runs `body` with the cycle's owner lock free.
    fn freed<T>(&mut self, body: impl FnOnce(&mut Self) -> T) -> T {
        let dir = self.cycle.dir().to_path_buf();
        let aside = dir.with_extension("aside");
        std::fs::create_dir_all(&aside).unwrap();
        let elsewhere = crate::bind::OwnerLock::acquire(&aside).unwrap();
        drop(std::mem::replace(&mut self.cycle.setup.lock, elsewhere));
        // A child process of another case can hold its copy of the released lock until its `exec`.
        drop(acquired_once_free(&dir).unwrap());
        let done = body(self);
        self.cycle.setup.lock = acquired_once_free(&dir).unwrap().0;
        done
    }

    /// Runs the step beside the units `live`, with `device` over the cell's rig in place of a bound device, and
    /// returns its exit with its lines.
    fn stepped(
        &mut self,
        word: Word,
        live: Result<Vec<Live>, String>,
        device: impl FnOnce(&Stepping<'_>, &mut Sim<'a>) -> Result<Found, Unstruck>,
    ) -> (i32, String) {
        self.stepped_over(word, live, (device, || ()))
    }

    /// [`stepped`](Self::stepped), with `drain` in the place of what writes a held log out.
    fn stepped_over(
        &mut self,
        word: Word,
        live: Result<Vec<Live>, String>,
        (device, drain): (
            impl FnOnce(&Stepping<'_>, &mut Sim<'a>) -> Result<Found, Unstruck>,
            impl FnOnce(),
        ),
    ) -> (i32, String) {
        let (exercise, mut out) = (self.cycle.exercise.clone(), Vec::new());
        let (owner, rig) = ((own_euid(), word), &mut self.rig);
        let over = |stepping: &Stepping<'_>, _lock: OwnerLock| device(stepping, rig);
        let acts = (over, drain);
        let exit = damage::stepped(exercise, owner, |_| Listed(live), acts, &mut out);
        (exit, String::from_utf8(out).unwrap())
    }

    /// The step of `word`, which must end with its record.
    fn damaged(&mut self, word: Word) -> Damaged {
        let ahead = last_start(self.cycle.dir()).unwrap();
        let (exit, out) = self.freed(|cell| cell.stepped(word, Ok(Vec::new()), over_the_rig));
        assert_eq!(exit, 0, "{word:?}: {out}");
        let (dir, base, of) = (
            self.cycle.dir(),
            self.cycle.base(),
            (word, &self.cycle.acts),
        );
        let read = Damaged::read(dir, base, ahead + 1, of).unwrap();
        let damage = read.damage.as_ref();
        let said = json!({
            "word": word.word(),
            "target": damage.map(|damage| damage.target),
            "class": damage.map(|_| "chunk"),
        });
        assert_eq!(tagged(&out, "DAMAGE"), Some(said), "{word:?}: {out}");
        read
    }
}

/// The device part of the step over the cell's rig.
fn over_the_rig(stepping: &Stepping<'_>, rig: &mut Sim<'_>) -> Result<Found, Unstruck> {
    let (stored, pattern) = (&stepping.stored, stepping.pattern);
    damage::struck(rig, stored, pattern, stepping.word, stepping.attempt)
}

/// The units that stand beside the step, which stops none and reads no unit's environment.
struct Listed(Result<Vec<Live>, String>);

impl Units for Listed {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.0.clone()
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<UnitStopped, String> {
        panic!("the step stops {unit}")
    }

    fn launched_over(&mut self, unit: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("the step reads the environment of {unit}")
    }
}

/// Waits until `stands` holds. Where it does not inside [`SPAN`] the case ends here and names the publication `what`
/// that did not come, ahead of any act that rests on it.
fn awaited(what: &str, mut stands: impl FnMut() -> bool) {
    let begun = Reading::now();
    while !stands() {
        assert!(
            begun.elapsed() < SPAN,
            "{what} did not come inside {SPAN:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Runs `client` behind `stands`, which tells whether the open record of its start stands.
fn behind_open<T>(stands: impl FnMut() -> bool, client: impl FnOnce() -> T) -> T {
    awaited("the open record", stands);
    client()
}

/// Runs `client` beside the tenure of start `ordinal` once its open record stands. The tenure of the crash cases' rig
/// goes on to its client where that record did not come inside its own wait. The client's failure would then name
/// another cause, and the end of a client that does nothing would ask for the tenure's stop ahead of its open. Each call
/// of a client ends at the exercise's own limit.
fn opened<T>(exercise: &Exercise, ordinal: u64, client: impl FnOnce() -> T) -> T {
    let open = exercise.base.state.join(record_name("open", ordinal));
    behind_open(|| open.exists(), client)
}

/// Whether the last status of start `ordinal` holds the owner's entry of its volume.
fn entered(exercise: &Exercise, ordinal: u64) -> bool {
    let last = status::last(&exercise.base.state, &exercise.base, ordinal);
    last.is_ok_and(|(status, _)| status.entry.is_some())
}

/// What the owner of a judged start answers: the bytes it holds for each key, under its session.
#[derive(Clone)]
struct Served {
    acts: Acts,
    session: u64,
    held: BTreeMap<u64, Vec<u8>>,
    /// A cold start's check fills again what it finds missing.
    refills: bool,
    /// The key whose fill the owner acknowledges and does not hold.
    forgets: Option<u64>,
}

impl Call for Served {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let (key, version) = (request.key, request.version);
        let replied = match request.op {
            Op::Get => match self.held.get(&key) {
                Some(bytes) => Replied::Hit {
                    version: 0,
                    bytes: bytes.clone(),
                    at_us: None,
                    judged_error: false,
                },
                None => Replied::Miss,
            },
            Op::Fill if self.refills => {
                if self.forgets != Some(key) {
                    self.held.insert(key, self.acts.content(key, version));
                }
                Replied::Acked
            }
            other => panic!("the check asks {other:?} of key {key}"),
        };
        Ok(Reply {
            session: self.session,
            replied,
        })
    }
}

/// A connection to the serving owner that keeps each request it hands on and the bytes of each key's first answer.
struct Kept<'k, C> {
    call: C,
    held: &'k RefCell<BTreeMap<u64, Option<Vec<u8>>>>,
    sent: &'k RefCell<BTreeSet<&'static str>>,
}

impl<C: Call> Call for Kept<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.sent.borrow_mut().insert(request.op.word());
        let reply = self.call.call(request)?;
        if request.op == Op::Get {
            let bytes = match &reply.replied {
                Replied::Hit { bytes, .. } => Some(bytes.clone()),
                _ => None,
            };
            self.held.borrow_mut().entry(request.key).or_insert(bytes);
        }
        Ok(reply)
    }
}

fn checked<C: Call>(
    exercise: &Exercise,
    word: Word,
    connect: impl FnOnce(&Exercise, &Acts, &Opening) -> Result<C, String>,
) -> (i32, String) {
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let seams = (commands::answering, connect);
    let (held, mut out) = (exercise.clone(), Vec::new());
    let owner = (own_euid(), word);
    let exit = damage::checking(held, owner, &seen, seams, &mut clock_us, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

/// A cycle whose owners have ended: the records that they, the fill and the step left, and what its last start
/// answered to the check that judged it live.
struct Behind {
    cycle: Cycle,
    word: Word,
    record: Damaged,
    last: u64,
    /// The ledger as it stood ahead of the live check.
    ledger: Vec<u8>,
    /// What the last start's owner held at each key's first read.
    served: Served,
    live: (i32, String),
    /// The acts that the live check sent.
    sent: BTreeSet<&'static str>,
}

/// A record of the cycle, by its kind and ordinal, with its text behind a change: `None` where it is taken away.
type Change<'c> = (&'c str, u64, &'c dyn Fn(&str) -> Option<String>);

impl Behind {
    fn of(left: Left, word: Word) -> Self {
        let arena = left.arena();
        let mut cell = Cell::filled(&arena, left);
        let record = cell.damaged(word);
        let last = if Left::of(word) == Left::Suffix { 3 } else { 2 };
        for ordinal in 2..last {
            let (refused, ()) = cell.tenured(ordinal, || {});
            assert_eq!(refused.open, Opened::Refused, "{word:?}: {refused:?}");
            let end = end_record(cell.cycle.base(), ordinal, Ended::Failed);
            let name = record_name("end", ordinal);
            state::publish(cell.cycle.dir(), &name, end.as_bytes()).unwrap();
        }
        let exercise = cell.cycle.exercise.clone();
        let (tenured, (ledger, live, held, sent)) = cell.tenured(last, || {
            awaited("the last start's entry", || entered(&exercise, last));
            let ledger = std::fs::read(exercise.base.state.join(LEDGER)).unwrap();
            let (held, sent) = (RefCell::default(), RefCell::default());
            let live = checked(&exercise, word, |exercise, acts, opening| {
                Ok(Kept {
                    call: commands::remote(exercise, acts, opening)?,
                    held: &held,
                    sent: &sent,
                })
            });
            (ledger, live, held.into_inner(), sent.into_inner())
        });
        let cycle = cell.cycle;
        let (open, _) = opening(cycle.dir(), last, cycle.base()).unwrap().unwrap();
        let served = Served {
            acts: cycle.acts.clone(),
            session: open.session.unwrap_or_else(|| panic!("{tenured:?}")),
            held: (held.into_iter())
                .filter_map(|(key, bytes)| Some((key, bytes?)))
                .collect(),
            refills: open.open == Opened::Cold,
            forgets: None,
        };
        Self {
            cycle,
            word,
            record,
            last,
            ledger,
            served,
            live,
            sent,
        }
    }

    /// The live check's reason code, which must have ended with 0.
    fn passed(&self) -> String {
        let (exit, out) = &self.live;
        assert_eq!(*exit, 0, "{:?}: {out}", self.word);
        coded(out).expect("a RESULT")
    }

    /// The exit and the reason code of the check under `word` where the owner answers as `served`, over the ledger as
    /// it stood ahead of the live check. A report stands behind it exactly where it gave a verdict.
    fn judged(&self, word: Word, served: &Served) -> (i32, Option<String>) {
        let dir = self.cycle.dir();
        std::fs::write(dir.join(LEDGER), &self.ledger).unwrap();
        let report = dir.join(record_name("check", self.last));
        let _ = std::fs::remove_file(&report);
        let (exit, out) = checked(&self.cycle.exercise, word, |_, _, _| Ok(served.clone()));
        assert_eq!(report.exists(), exit == 0, "{word:?}: {exit} {out}");
        (exit, coded(&out))
    }

    /// [`judged`](Self::judged) under the cycle's own word, over its records with those of `changes` changed.
    fn changed(&self, changes: &[Change<'_>], served: &Served) -> (i32, Option<String>) {
        let place =
            |&(kind, ordinal, _): &Change<'_>| self.cycle.dir().join(record_name(kind, ordinal));
        let texts: Vec<_> = (changes.iter())
            .map(|change| std::fs::read_to_string(place(change)).unwrap())
            .collect();
        for (change, text) in changes.iter().zip(&texts) {
            match change.2(text) {
                Some(text) => std::fs::write(place(change), text).unwrap(),
                None => std::fs::remove_file(place(change)).unwrap(),
            }
        }
        let judged = self.judged(self.word, served);
        for (change, text) in changes.iter().zip(&texts) {
            state::publish(
                self.cycle.dir(),
                &record_name(change.0, change.1),
                text.as_bytes(),
            )
            .unwrap();
        }
        judged
    }

    /// The first fill on the damaged unit that is its key's last row in the ledger and that no record of a suffix makes
    /// again: the owner behind the step misses it, and its bytes are those that a hit has to hold.
    fn victim(&self) -> (u64, u64) {
        let damage = self.record.damage.as_ref().expect("damage");
        let lines = self.cycle.ledger().lines;
        let alone = |&&(key, version): &&(u64, u64)| {
            let last = lines.iter().rfind(|line| line.key == key).unwrap();
            let refilled = damage.refilled.iter().any(|fill| fill.0 == key);
            (last.op, last.version) == (Op::Fill, version) && !refilled
        };
        *damage.takes.iter().find(alone).expect("such a fill")
    }

    /// The text of the status record of start `ordinal` with its status changed by `edit`.
    fn status(&self, ordinal: u64, edit: impl Fn(&mut Status, &mut bool)) -> Option<String> {
        let base = self.cycle.base();
        let (mut status, mut ended) = status::last(self.cycle.dir(), base, ordinal).unwrap();
        edit(&mut status, &mut ended);
        Some(status::kept((&status, ended), (&base.run, base.cycle, ordinal)).unwrap())
    }
}

/// The reason code of the `RESULT` line of `out`.
fn coded(out: &str) -> Option<String> {
    let result = tagged(out, "RESULT")?;
    let code = result["reason_code"].as_str().unwrap().to_owned();
    assert_eq!(result["ok"], !code.starts_with("check:"), "{result}");
    Some(code)
}

/// The text of a record of one JSON object with it changed by `edit`.
fn edited(text: &str, edit: impl Fn(&mut Value)) -> Option<String> {
    let mut value = serde_json::from_str(text.trim_end()).unwrap();
    edit(&mut value);
    Some(format!("{value}\n"))
}

/// The identity that a row of `key` in `unit` states, by a search of its bytes: a row opens with the 32 bytes of its
/// entry's key, and the entry's allocation, session and version follow, each eight bytes little-endian. No decoder reads
/// the unit.
fn row(unit: &[u8], key: u64) -> Option<delta::Identity> {
    let name = key_bytes(key);
    let at = unit.windows(name.len()).position(|bytes| *bytes == name)? + name.len();
    let word = |place: usize| {
        let from = at + 8 * place;
        u64::from_le_bytes(unit[from..from + 8].try_into().unwrap())
    };
    Some(delta::Identity {
        key: name,
        allocation: word(0),
        session: word(1),
        version: word(2),
    })
}

/// The fills of the pattern of `keys` keys with a [`row`] in `unit`.
fn rows(unit: &[u8], keys: u64) -> Vec<(u64, u64)> {
    let fill = |key: u64| Some((key, row(unit, key)?.version));
    (0..keys).filter_map(fill).collect()
}

/// The fills that the acts from the one at `lsn` on insert or remove, in the fixture's journal, where each act is one
/// record in the block of its own LSN: a fill inserts its version and removes the key's standing one, and an
/// invalidation removes that one.
fn mutated(acts: &[Act], lsn: u64) -> Vec<(u64, u64)> {
    let (mut live, mut fills) = (BTreeMap::new(), BTreeSet::new());
    for (at, act) in (0..).zip(acts) {
        let own = (act.op == Op::Fill).then_some((act.key, act.version));
        let gone = match own {
            Some((key, version)) => live.insert(key, version),
            None => live.remove(&act.key),
        };
        if at >= lsn {
            fills.extend(own);
            fills.extend(gone.map(|version| (act.key, version)));
        }
    }
    fills.into_iter().collect()
}

/// P-DM-1. The step changes the four bytes behind the header's bound in one unit, and that unit is the recorded one;
/// the word `none` changes no byte of the device. The damaged unit of the slot is the lowest that holds a row of one
/// fill while another stands on other units, and the step lists the fills with a row there, both as the slot's own
/// bytes show them. For a block of the journal the list is what the pattern's own acts from there on insert or remove.
/// Over a volume record whose prefix ends inside the slot the step refuses, since the slot's later units are payload
/// there. Over two roots of two formats it damages a unit, and the next start opens warm.
///
/// Rejects a step that damages nothing, one that writes outside its target, one that writes past the prefix, one that
/// takes another unit than the lowest, one that lists what a load of the damaged slot loses, and one that leaves out an
/// act behind the damaged block.
#[test]
fn the_step_complements_four_payload_bytes_of_the_recorded_target_and_none_changes_no_byte() {
    let _memory = crate::host::plan::tests::holding_mib(840);
    use Word::{CheckpointUnit, JournalCertified, JournalUncertified};
    for (left, words) in [
        (Left::Slot, vec![CheckpointUnit, Word::None]),
        (
            Left::Suffix,
            vec![JournalCertified, JournalUncertified, Word::None],
        ),
    ] {
        let arena = left.arena();
        let mut cell = Cell::filled(&arena, left);
        let (pristine, Stored { shard, layout }) = (cell.device(), cell.stored());
        let named = shard.checkpoint.expect("a checkpoint");
        for word in words {
            cell.rig.media.borrow_mut().copy_from_slice(&pristine);
            let found = cell.struck(word).unwrap();
            let read = (found.certified, found.units);
            let certified = shard.ancestry.as_slice().last().map(|last| last.certified);
            assert_eq!(read, (certified, named.units), "{left:?} {word:?}");
            let behind = cell.device();
            let changed: Vec<usize> = (0..behind.len())
                .filter(|&at| behind[at] != pristine[at])
                .collect();
            let Some(damage) = found.damage else {
                assert_eq!((word, changed), (Word::None, Vec::new()), "{left:?}");
                continue;
            };
            let blocks = delta_blocks(&layout);
            let unit = match (word, damage.target) {
                (CheckpointUnit, Target::Unit(unit)) => {
                    let place = |unit: u32| layout.prefix_unit(named.slot, unit).unwrap();
                    let held = |unit: u32| {
                        let at = place(unit) as usize * IO_UNIT;
                        rows(&pristine[at..at + IO_UNIT], cell.cycle.acts.keys)
                    };
                    let fills: BTreeSet<_> = (1..named.units).flat_map(held).collect();
                    let splits = |unit: &u32| (1..fills.len()).contains(&held(*unit).len());
                    let lowest = (1..named.units).find(splits).expect("such a unit");
                    assert_eq!((unit, &damage.takes), (lowest, &held(lowest)));
                    place(unit)
                }
                (JournalCertified, Target::Lsn(0)) => layout.units - blocks,
                (JournalUncertified, Target::Lsn(CERTIFIED)) => {
                    layout.units - blocks + CERTIFIED % blocks
                }
                other => panic!("{left:?}: {other:?}"),
            };
            let (start, end) = (unit * IO_UNIT as u64, (unit + 1) * IO_UNIT as u64);
            assert_eq!(damage.range, [start, end], "{word:?}");
            if let Target::Lsn(lsn) = damage.target {
                let acts = mutated(&cell.cycle.acts.acts(), lsn);
                assert_eq!((damage.takes, damage.refilled), (acts, vec![]), "{word:?}");
            }
            let at = start as usize + 128;
            assert_eq!(changed, (at..at + 4).collect::<Vec<_>>(), "{word:?}");
            assert!(
                changed.iter().all(|&at| behind[at] == !pristine[at]),
                "{word:?}"
            );
            let sum = |device: &[u8]| sha256_of(&device[start as usize..end as usize]);
            assert_eq!(
                (damage.before, damage.after),
                (sum(&pristine), sum(&behind)),
                "{word:?}"
            );
        }
        cell.rig.media.borrow_mut().copy_from_slice(&pristine);
        let units = layout.prefix_unit(named.slot, 1).unwrap();
        let short = Stored {
            shard,
            layout: Layout { units, ..layout },
        };
        for word in Word::ALL {
            let attempt = |_, _| panic!("{word:?}: an attempt");
            let found = damage::struck(&mut cell.rig, &short, &cell.cycle.acts, word, &attempt);
            let Err(Unstruck::Refused(why)) = &found else {
                panic!("{left:?} {word:?} over a prefix that ends in the slot: {found:?}");
            };
            assert!(why.contains("BelowFloor"), "{left:?} {word:?}: {why}");
            assert!(cell.device() == pristine, "{left:?} {word:?}");
        }
        if left == Left::Slot {
            cell.reformatted();
            let found = cell.struck(CheckpointUnit).unwrap();
            assert!(found.damage.is_some());
            let (next, ()) = cell.tenured(2, || {});
            assert_eq!(
                next.open,
                Opened::Warm,
                "over two roots of two formats: {next:?}"
            );
        }
    }
}

/// The step runs over a driver that states the reservation limits of the cell's rig, as each driver of that rig does,
/// for the word `none` and for a word of a damage, and leaves the arena's reservation pool as it found it. The
/// driver's queue grants one command beside those of the limits. While each step runs, no buffer of that pool is
/// free: the step's own table keeps one for each command of the limits that its own driver states, and the pool
/// holds as many.
///
/// Rejects a step whose table has a depth that the commands of the limits reach, which the table's own check refuses
/// as `ReservationReserve`, one with a wider depth of its own, which the queue refuses, and one that ends with a
/// buffer of the pool still out, behind which the cell's rig cannot release its arena. Rejects a rig that states
/// the limits to a first driver alone: each step then runs at the depth of a driver with no limits, and its table
/// keeps no buffer of the pool.
#[test]
fn the_step_runs_under_the_reservation_limits_that_the_cell_s_rig_states() {
    let _memory = crate::host::plan::tests::holding_mib(340);
    let arena = Left::Slot.arena();
    let mut cell = Cell::filled(&arena, Left::Slot);
    let limits = super::super::cell::device::limits().unwrap();
    (cell.rig.limits, cell.rig.grant) = (Some(limits), Some(limits.commands() + 1));
    let disk = cell.rig.driver().unwrap();
    assert_eq!(disk.reservation_limits(), Some(limits), "the rig's driver");
    cell.rig.stop_driver(disk).unwrap();
    let reserve = || arena.report(PoolKind::Reservation).free;
    let whole = reserve();
    let mut kept = Vec::new();
    let struck = [Word::None, Word::CheckpointUnit].map(|word| {
        cell.rig.reserve_low = None;
        let found = cell.struck(word).map(|found| found.damage.is_some());
        kept.push(cell.rig.reserve_low);
        (found.map_err(|why| format!("{why:?}")), reserve())
    });
    assert_eq!(struck, [(Ok(false), whole), (Ok(true), whole)]);
    assert_eq!(kept, [Some(0); 2], "free under each step's own table");
}

/// A read of the step that has no terminal inside the rig's patience leaves one command out, and the step's end takes
/// that command's terminal in once the driver proves its stop, in the simulated disk's own form: a reset that drops
/// every command and answers `Stopped`. The step then tells the read's failure and no unproven stop, no table is
/// contained, the reservation pool and the read pool of the arena are whole, and a next step runs over the same arena.
/// The driver states the limits of the cell's rig, under which a contained table keeps both buffers of the
/// reservation pool and so refuses each later table of the arena.
///
/// Rejects an end that gives the table's quiesce a list with no room: the table then makes no pick and delivers no
/// record of the stopped driver, so it never comes to rest, and the step contains it with the driver and tells an
/// unproven stop where the stop was proven.
#[test]
fn a_read_with_no_terminal_ends_the_step_behind_the_driver_s_proven_stop_with_the_arena_whole() {
    let _memory = crate::host::plan::tests::holding_mib(340);
    let arena = Left::Slot.arena();
    let mut cell = Cell::filled(&arena, Left::Slot);
    cell.rig.limits = Some(super::super::cell::device::limits().unwrap());
    let pools = [PoolKind::Reservation, PoolKind::ReadResponse];
    let free = || pools.map(|pool| arena.report(pool).free);
    let whole = free();
    (cell.rig.halted, cell.rig.quiesce) = (true, Some(QuiesceMode::Reset));
    let unread = cell.struck(Word::None).map(|found| found.damage.is_some());
    (cell.rig.halted, cell.rig.quiesce) = (false, None);
    // The step's first read is of root slot A, one block of 4,096 bytes at byte 0.
    let told = Unstruck::Failed("the device: the read of 0+4096: unfinished".to_owned());
    assert_eq!((unread, free(), cell.rig.contained), (Err(told), whole, 0));
    let next = cell.struck(Word::CheckpointUnit);
    let next = next.map(|found| found.damage.is_some());
    assert_eq!((next, free()), (Ok(true), whole), "a next table");
}

/// The step reads what each record of the journal does to the pattern. What fills a key of a damaged unit again
/// is what the cache's replay leaves standing: a removal ends the entry that it names and no newer one of its key,
/// a whole removal of another version under the same allocation and session ends nothing, and an insert of the very
/// entry that an earlier record removed stays out. For a damaged block a removal names its fill by itself where it
/// states the whole identity. One that names no entry leaves that list short, and the step refuses it under a journal
/// word where it can change the target or the list, but an entry of a key that the pattern lacks is known and in no
/// list. The lists hold fills that the pattern makes, as the check asks of a record: the step refuses a version that
/// the pattern does not fill, and a refill older than the fill that it follows. Behind the hole of an unflushed tail
/// a load takes nothing, so a record there refills no key of a damaged unit, and it stands in the list of a damaged
/// block. The list of a damaged unit rests on the rows that a written slot holds a unit, so the step refuses a slot
/// of the compact form, which the cache reads and packs more rows into. The records are written by hand, one a block,
/// and so are the lists. They stand from the checkpoint's cut on, in a range that the case gives the suffix: how much
/// of it the tenure reserved, and the count of the pattern's own records there, hang on the tenure's last capture.
///
/// Rejects a step that takes a late removal for the end of the key's newer fill, one that takes a whole removal by
/// its name alone, one that counts an insert which an earlier removal keeps out, one that leaves out a removal of an
/// entry that it never read, one that refuses such a removal ahead of a target that it cannot change, one that writes
/// for a list which the check then refuses, one that takes a record behind a tail's hole for a refill, and one that
/// writes beside a hole ahead of a later command.
#[test]
fn the_step_lists_what_each_record_of_the_journal_does_to_the_pattern() {
    let _memory = crate::host::plan::tests::holding_mib(1_090);
    use Word::{CheckpointUnit, JournalCertified, JournalUncertified};
    let arena = Left::Slot.arena();
    let mut cell = Cell::filled(&arena, Left::Slot);
    let Stored { shard, layout } = cell.stored();
    let suffix = shard.ancestry.as_slice()[0];
    let first = shard.cut.max(suffix.start);
    let range = first..first + 16;
    cell.spanning(range.clone());
    for lsn in range {
        cell.placed(lsn, &[0; IO_UNIT]);
    }
    let pristine = cell.device();
    let slot = shard.checkpoint.expect("a checkpoint").slot;
    let unit = layout.prefix_unit(slot, 1).unwrap() as usize * IO_UNIT;
    let unit = &pristine[unit..unit + IO_UNIT];
    let taken = rows(unit, cell.cycle.acts.keys);
    // A second round of the pattern gives each key a fill at version 11 and a key of two fills one at version 12.
    let acts = &mut cell.cycle.acts;
    *acts = acts.clone().behind(acts.acts().len(), 11).unwrap();
    let mut twice = taken.iter().filter(|fill| fill.1 == 2);
    let [Some(&(a, _)), Some(&(f, _))] = [twice.next(), twice.next()] else {
        panic!("the unit holds two keys of two fills: {taken:?}");
    };
    let others = taken.iter().filter(|fill| ![a, f].contains(&fill.0));
    let [&(b, b1), &(c, _), &(d, d1), &(e, _), &(g, g1), ..] = others.collect::<Vec<_>>()[..]
    else {
        panic!("the unit holds rows of seven fills: {taken:?}");
    };
    let foreign = cell.cycle.acts.keys;
    let entry = |key: u64, slot: usize, version: u64| CaptureEntry {
        key: key_bytes(key),
        session: suffix.session,
        version,
        ..wide(slot, 8 * slot as u64, 1)
    };
    let insert = |key, slot, version| Record::Insert(entry(key, slot, version));
    let removal = |identity| Record::Remove {
        identity,
        cause: Cause::Evict,
    };
    let remove = |key, slot, version| removal(identity_of(&entry(key, slot, version)));
    let old = |key| removal(row(unit, key).unwrap());
    // The insert of the very entry that the record ahead of it removes: a replay keeps it out, so nothing fills `g` again.
    let back = CaptureEntry {
        allocation: row(unit, g).unwrap().allocation,
        ..entry(g, 238, g1)
    };
    let bodies = [
        insert(a, 230, 11),
        remove(a, 230, 11),
        insert(a, 231, 12),
        insert(b, 232, 11),
        old(b),
        insert(c, 233, 11),
        remove(c, 233, 11),
        old(d),
        remove(e, 234, 11),
        insert(f, 235, 12),
        remove(f, 235, 11),
        insert(foreign, 236, 1),
        remove(foreign, 237, 1),
        old(g),
        Record::Insert(back),
    ]
    .map(|record| record.body().unwrap());
    let forgotten = short_body(&entry(foreign, 236, 1), Cause::Evict, suffix.session, None);
    // The excluded insert stands last: no other record can be why it is in no list of refills.
    let (ahead, excluded) = bodies.split_at(13);
    let bodies = [ahead, &[forgotten], excluded].concat();
    cell.journaled(first, &bodies);
    let damage = cell.struck(CheckpointUnit).unwrap().damage.unwrap();
    assert_eq!(damage.takes, taken);
    let mut refilled = [(a, 12), (b, 11), (f, 12)];
    refilled.sort_unstable();
    assert_eq!(damage.refilled, refilled);

    let restored = |cell: &mut Cell<'_>, bodies: &[(u8, Vec<u8>)]| {
        cell.rig.media.borrow_mut().copy_from_slice(&pristine);
        cell.journaled(first, bodies);
    };
    restored(&mut cell, &bodies);
    cell.certified_to(first + bodies.len() as u64);
    let damage = cell.struck(JournalCertified).unwrap().damage.unwrap();
    assert_eq!(damage.target, Target::Lsn(first));
    let mut listed = [
        (a, 11),
        (a, 12),
        (b, b1),
        (b, 11),
        (c, 11),
        (d, d1),
        (e, 11),
        (f, 11),
        (f, 12),
        (g, g1),
    ];
    listed.sort_unstable();
    assert_eq!(damage.takes, listed);

    let refused = |cell: &mut Cell<'_>, words: &[Word], holds: &str| {
        let ahead = cell.device();
        for &word in words {
            let found = cell.struck(word);
            let Err(Unstruck::Refused(why)) = &found else {
                panic!("{word:?}: {found:?}");
            };
            assert!(why.contains(holds), "{word:?}: {why}");
            assert!(cell.device() == ahead, "{word:?}");
        }
    };
    // The run's own tenure takes its allocations in an order that the case does not know, and a short removal of one that
    // the checkpoint names ends a known entry. So the case takes one that no row of the slot's data units names.
    let data = (1..shard.checkpoint.expect("a checkpoint").units).map(|at| {
        let at = layout.prefix_unit(slot, at).unwrap() as usize * IO_UNIT;
        &pristine[at..at + IO_UNIT]
    });
    let own = data.flat_map(|unit| (0..foreign).filter_map(|key| row(unit, key)));
    let held: BTreeSet<u64> = own.map(|own| own.allocation).collect();
    let mut reused = (0..).map(|slot: u64| slot << 32 | 2);
    let allocation = reused.find(|other| !held.contains(other)).unwrap();
    assert!(
        !held.contains(&allocation),
        "premise: an entry of the run's own tenure stands under the allocation {allocation:#x} that the removal names"
    );
    let gone = CaptureEntry {
        allocation,
        ..entry(e, 234, 11)
    };
    let unnamed = short_body(&gone, Cause::Evict, suffix.session, None);
    restored(&mut cell, &[bodies[0].clone(), unnamed.clone()]);
    cell.certified_to(first + 2);
    let block = first + 1;
    refused(
        &mut cell,
        &[JournalCertified],
        &format!("block {block} removes an entry"),
    );
    assert_eq!(cell.struck(Word::None).unwrap().damage, None);
    let damage = cell.struck(CheckpointUnit).unwrap().damage.unwrap();
    assert_eq!(
        (damage.takes, damage.refilled),
        (taken.clone(), vec![(a, 11)]),
        "a removal of an entry that the slot lacks leaves the unit's lists whole"
    );
    let known = [
        bodies[0].clone(),
        unnamed,
        bodies[3].clone(),
        bodies[5].clone(),
    ];
    restored(&mut cell, &known);
    cell.certified_to(first + 1);
    refused(
        &mut cell,
        &[JournalUncertified],
        &format!("block {block} removes an entry"),
    );
    cell.certified_to(first + 2);
    let damage = cell.struck(JournalUncertified).unwrap().damage.unwrap();
    let mut listed = vec![(b, 11), (c, 11)];
    listed.sort_unstable();
    assert_eq!(
        (damage.target, damage.takes),
        (Target::Lsn(first + 2), listed),
        "a removal of an unread entry ahead of an uncertified target is in neither"
    );

    let other = insert(b, 232, 13).body().unwrap();
    restored(&mut cell, &[bodies[0].clone(), other]);
    let holds = format!("block {block} inserts a key of the pattern at a version");
    refused(&mut cell, &[JournalCertified], &holds);
    let holds = format!("leaves key {b} at version 13, which the pattern does not fill");
    refused(&mut cell, &[CheckpointUnit], &holds);
    let earlier = insert(a, 232, 1).body().unwrap();
    restored(&mut cell, &[earlier]);
    cell.certified_to(first + 1);
    refused(
        &mut cell,
        &[CheckpointUnit],
        "which no cycle of the pattern leaves",
    );

    restored(&mut cell, &bodies[..3]);
    cell.placed(block, &[0; IO_UNIT]);
    cell.certified_to(first);
    let hole = format!("damaged ahead of the step: holes [Hole {{ lsn: {block}");
    refused(&mut cell, &Word::ALL, &hole);

    let own = delta::Block {
        shard: shard.shard,
        session: suffix.session,
        lsn: first + 4,
    };
    let landed = packed_in(first + 3, own, [(0, &insert(b, 232, 11))]);
    let tailed = |cell: &mut Cell<'_>| {
        restored(cell, &bodies[..3]);
        cell.placed(own.lsn, &landed[0][..]);
    };
    cell.certified_to(first + 3);
    tailed(&mut cell);
    let damage = cell.struck(CheckpointUnit).unwrap().damage.unwrap();
    assert_eq!((damage.takes, damage.refilled), (taken, vec![(a, 12)]));
    tailed(&mut cell);
    let damage = cell.struck(JournalCertified).unwrap().damage.unwrap();
    let mut listed = [(a, 11), (a, 12), (b, 11)];
    listed.sort_unstable();
    assert_eq!(damage.takes, listed);

    // A slot of the compact form with 48 rows on its first data unit, more than a written one holds, and one behind.
    let named = shard.checkpoint.expect("a checkpoint");
    let entries: Vec<_> = (0..49)
        .map(|key| entry(key, 100 + key as usize, 1))
        .collect();
    let identity = Checkpoint {
        shard: shard.shard,
        session: named.session,
        capture: named.capture,
    };
    let compact = |cell: &mut Cell<'_>, entries: &[CaptureEntry]| {
        let units = compact_slot(BlockWrite::Atomic, identity, entries, &[(0, 48), (0, 1)]);
        assert_eq!(named.units as usize, units.len(), "premise");
        restored(cell, &[]);
        for (at, bytes) in (0..).zip(&units) {
            let at = layout.prefix_unit(slot, at).unwrap() as usize * IO_UNIT;
            cell.rig.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&bytes[..]);
        }
    };
    compact(&mut cell, &entries);
    cell.certified_to(first);
    let form = "whose rows the step does not place";
    refused(&mut cell, &[CheckpointUnit], form);
    let control = cell.struck(Word::None).unwrap();
    assert_eq!((control.units, control.damage), (3, None));

    // A row that passes the slot's decode can be one that the cache's conversion refuses: the next start then opens
    // nothing, whatever the step does, and the control is no baseline.
    for (what, incarnation, lifetime_ms, taken) in [
        ("a sound row with a deadline", 2, 1_000, true),
        ("a row with a deadline and no incarnation", 0, 1_000, false),
        ("a row with a deadline and no lifetime", 2, 0, false),
    ] {
        let mut entries = entries.clone();
        entries[0].allocation = (100 << 32) | incarnation;
        (entries[0].deadline_ns, entries[0].lifetime_ms) = (1 << 60, lifetime_ms);
        compact(&mut cell, &entries);
        if taken {
            assert_eq!(cell.struck(Word::None).unwrap().damage, None, "{what}");
        } else {
            refused(&mut cell, &[Word::None], "a row that no warm open restores");
        }
    }
}

/// Asserts what the check beside the serving owner printed, sent and published for a cycle that its rule passes, and
/// that the check over the records alone says the same.
fn holds(behind: &Behind, code: &str, account: Value) {
    let word = behind.word;
    assert_eq!(behind.passed(), code, "{word:?}");
    let reads: BTreeSet<_> = [Op::Get.word()].into();
    assert_eq!(behind.sent, reads, "{word:?}: reads alone");
    let again = behind.judged(word, &behind.served);
    assert_eq!(again, (0, Some(code.to_owned())), "{word:?}");
    let report = behind.cycle.report(behind.last);
    let damage = &report["damage"];
    let judgment = json!({"ok": true, "rule": null, "why": null});
    let record = serde_json::to_value(&behind.record).unwrap();
    assert_eq!(
        (&damage["record"], &damage["judgment"], &damage["account"]),
        (&record, &judgment, &account),
        "{word:?}: {report}"
    );
}

fn failed(rule: &str) -> (i32, Option<String>) {
    (0, Some(format!("check:{rule}")))
}

/// P-DM-2. A `checkpoint-unit` cycle passes exactly where the start is warm, its entry states the one failed unit,
/// each fill with a row on it is gone and each other fill is served, a refill of a taken key by a record of the suffix
/// among them. The control is the same cycle under `none`.
///
/// Rejects a check that passes a listed key's hit, another key's miss, an entry with no failed unit or with more
/// damage than the step wrote, an entry whose losses the product opens no warm load over, and a cold or a refused open,
/// and one that asks a miss of a key that the suffix fills again.
#[test]
fn a_damaged_unit_costs_its_own_entries_and_no_other() {
    type Edit = fn(&mut Retention);
    let behind = Behind::of(Left::Slot, Word::CheckpointUnit);
    holds(&behind, "opened warm", Value::Null);
    let damage = behind.record.damage.as_ref().unwrap();
    let (lost, version) = behind.victim();
    assert!(!behind.served.held.contains_key(&lost), "premise: a miss");
    let mut kept = behind.served.clone();
    kept.held.insert(lost, kept.acts.content(lost, version));
    let mut short = behind.served.clone();
    short.held.pop_last().expect("a fill outside the damage");
    assert_eq!(behind.changed(&[], &kept), failed("damage-kept"));
    assert_eq!(behind.changed(&[], &short), failed("damage-lost"));

    // The same unit with the first fill of a key whose second one a record of the suffix makes: the owner serves that one.
    let lines = behind.cycle.ledger().lines;
    let second = |&&(key, version): &&(u64, u64)| {
        let last = lines.iter().rfind(|line| line.key == key).unwrap();
        key != lost && version == 2 && (last.op, last.version) == (Op::Fill, 2)
    };
    let (again, _) = *damage.takes.iter().find(second).expect("a second fill");
    let mut record = behind.record.clone();
    let refilling = record.damage.as_mut().unwrap();
    let taken = refilling.takes.iter_mut().find(|fill| fill.0 == again);
    taken.unwrap().1 = 1;
    refilling.refilled = vec![(again, 2)];
    let refilled = |served: &Served| {
        let record = |_: &str| Some(line(&record));
        behind.changed(&[("damage", 2, &record)], served)
    };
    let mut whole = behind.served.clone();
    whole.held.insert(again, whole.acts.content(again, 2));
    let mut both = whole.clone();
    both.held.insert(lost, both.acts.content(lost, version));
    assert_eq!(refilled(&whole), (0, Some("opened warm".to_owned())));
    assert_eq!(
        refilled(&behind.served),
        failed("damage-lost"),
        "the refill missed"
    );
    assert_eq!(
        refilled(&both),
        failed("damage-kept"),
        "another key of the unit served"
    );

    let retained = |edit: Edit| {
        let status = |_: &str| {
            behind.status(2, |status, _| {
                edit(status.entry.as_mut().unwrap().retention.as_mut().unwrap());
            })
        };
        behind.changed(&[("status", 2, &status)], &behind.served)
    };
    let edits: [(&str, Edit); 8] = [
        ("no failed unit", |kept| {
            (kept.first_damage, kept.failed_units) = (None, 0)
        }),
        ("two failed units", |kept| kept.failed_units = 2),
        ("an unread unit", |kept| kept.unread_units = 1),
        ("a damaged suffix", |kept| kept.suffix_damage = 1),
        ("another class", |kept| {
            kept.first_damage = Some(Damage::Header)
        }),
        ("an unread block", |kept| kept.suffix_unread = 1),
        ("a withheld entry", |kept| kept.slot_withheld = 1),
        ("an insert dropped beside no damaged suffix", |kept| {
            kept.suffix_dropped = 1
        }),
    ];
    for (what, edit) in edits {
        assert_eq!(retained(edit), failed("damage-account"), "{what}");
    }

    let opened = |open: &str, code: &str, session: u64| {
        let edit = |text: &str| {
            edited(text, |record| {
                (record["open"], record["reason_code"]) = (open.into(), code.into());
                record["session"] = ((1_u64 << 32) | session).into();
            })
        };
        let stays = |text: &str| Some(text.to_owned());
        let gated: &dyn Fn(&str) -> _ = match open {
            "refused" => &unpublished,
            _ => &stays,
        };
        behind.changed(&[("open", 2, &edit), ("gated", 2, gated)], &behind.served)
    };
    assert_eq!(opened("cold", "opened cold", 4), failed("damage-open"));
    let refusal = "LoadRefusal::StaleWrite cause=Saved";
    assert_eq!(opened("refused", refusal, 2), failed("open"));
    assert_eq!(
        opened("refused", refusal, 4),
        (2, None),
        "a refused open that names its own tenure as the one ahead of it"
    );
    let unnamed = behind.changed(&[("gated", 2, &naming(false))], &behind.served);
    assert_eq!(
        unnamed,
        failed("damage-open"),
        "a warm start over no checkpoint"
    );

    let control = Behind::of(Left::Slot, Word::None);
    holds(&control, "opened warm", Value::Null);
    let mut short = control.served.clone();
    short
        .held
        .remove(&lost)
        .expect("the control serves the key");
    assert_eq!(control.changed(&[], &short), failed("3"));
    let damaged = |_: &str| {
        control.status(2, |status, _| {
            let kept = status.entry.as_mut().unwrap().retention.as_mut().unwrap();
            (kept.first_damage, kept.failed_units) = (Some(Damage::Chunk), 1);
        })
    };
    let judged = control.changed(&[("status", 2, &damaged)], &control.served);
    assert_eq!(judged, failed("damage-account"));
    let dropped = |_: &str| {
        control.status(2, |status, _| {
            let kept = status.entry.as_mut().unwrap().retention.as_mut().unwrap();
            kept.suffix_dropped = 1;
        })
    };
    let judged = control.changed(&[("status", 2, &dropped)], &control.served);
    assert_eq!(judged, failed("damage-account"));
}

/// P-DM-3, and the check's part of P-DM-4. A journal cycle passes exactly where the start behind the step is refused
/// over the damaged history and its fallback drops the checkpoint, and the next one opens cold and serves no fill of
/// an earlier start. The owner leaves no entry behind a committed drop, so the check reads that refusal from the open
/// record, and the report says so. The control is the same cycle under `none`.
///
/// Rejects a check that passes a warm open that applied the records behind the damaged one, a cold start behind a
/// start that recorded no refusal, any refused open whose status holds no entry, a refused open over a record that
/// named no checkpoint, a cold start that lost a checkpoint which its shard record still named, one that serves or
/// opens under the session of the start ahead of the step, one that serves an earlier start's refill which the step's
/// record does not count, and one that acknowledges a fill of the check and loses it.
#[test]
fn a_damaged_journal_refuses_the_load_drops_the_checkpoint_and_opens_cold() {
    let refused = |change: fn(&mut Value)| move |text: &str| edited(text, change);
    let warm = refused(|open| {
        (open["open"], open["reason_code"]) = ("warm".into(), "opened warm".into());
        open["fallback"] = Value::Null;
    });
    let undropped = refused(|open| open["fallback"] = Value::Null);
    let held = refused(|open| open["fallback"] = "held".into());
    let unknown = refused(|open| open["fallback"] = "unknown".into());
    let unlogged = refused(|open| open["fallback"] = "dropped-log-error".into());
    let limit = refused(|open| open["reason_code"] = "LoadRefusal::StaleWrite cause=Limit".into());
    let unread = refused(|open| open["reason_code"] = "LoadRefusal::Unreadable cause=Saved".into());
    for word in [Word::JournalCertified, Word::JournalUncertified] {
        let behind = Behind::of(Left::Suffix, word);
        holds(&behind, "opened cold", json!("open record, counts unread"));
        let other = match word {
            Word::JournalCertified => Word::JournalUncertified,
            _ => Word::JournalCertified,
        };
        let judged = behind.judged(other, &behind.served);
        assert_eq!(
            judged,
            (2, None),
            "{word:?}: the variable's word is {other:?}"
        );
        let judged = |changes: &[Change<'_>]| behind.changed(changes, &behind.served);
        let own = status::last(behind.cycle.dir(), behind.cycle.base(), 3).unwrap();
        let own = refusing(own.0.entry.expect("the cold start's entry"));
        let stated = |_: &str| behind.status(2, |status, _| owned(status, own));
        // Beside the bare status the open record stands for the entry, so one that states another ending is no evidence of
        // the refusal. Beside an entry it is a failed recovery. Another fallback word than the drop fails beside both.
        let (none, open, fallback) = ((2, None), failed("damage-open"), failed("damage-fallback"));
        for (what, change, bare, entered) in [
            ("another cause", &limit as &dyn Fn(&str) -> _, &none, &open),
            ("another refusal", &unread, &none, &open),
            ("no drop", &undropped, &none, &fallback),
            ("a held checkpoint", &held, &fallback, &fallback),
            ("an unknown drop", &unknown, &fallback, &fallback),
            ("a drop whose log failed", &unlogged, &fallback, &fallback),
        ] {
            let start = judged(&[("open", 2, change)]);
            assert_eq!(start, *bare, "{word:?}: {what} beside the bare status");
            let start = judged(&[("open", 2, change), ("status", 2, &stated)]);
            assert_eq!(start, *entered, "{word:?}: {what} beside an entry");
            let start = judged(&[("open", 2, change), ("status", 2, &|_| None)]);
            assert_eq!(start, (2, None), "{word:?}: {what} beside no status");
        }
        let published = refused(|gated| {
            gated["first_publish"] = json!({"cause": "time-ceiling", "turn_us": 1});
        });
        let first = [
            ("open", 2, &warm as &dyn Fn(&str) -> _),
            ("gated", 2, &published),
        ];
        assert_eq!(
            judged(&first),
            none,
            "{word:?}: a warm first start beside the bare status"
        );
        let opened = |text: &str| {
            edited(&warm(text).unwrap(), |open| {
                open["session"] = ((1_u64 << 32) | 4).into();
            })
        };
        let warmed = |_: &str| {
            let entry = VolumeEntry {
                metadata: Some(Metadata::Open),
                load_refusal: None,
                load_cause: None,
                retention: Some(CLEAN),
                ..own
            };
            behind.status(2, |status, _| owned(status, entry))
        };
        assert_eq!(
            judged(&[
                ("open", 2, &opened),
                ("gated", 2, &published),
                ("status", 2, &warmed)
            ]),
            open,
            "{word:?}: a warm first start and its entry"
        );
        let second = judged(&[("open", 3, &warm)]);
        assert_eq!(
            second,
            failed("damage-open"),
            "{word:?}: a warm second start"
        );
        let both = judged(&[
            ("open", 2, &held),
            ("status", 2, &stated),
            ("open", 3, &warm),
        ]);
        assert_eq!(
            both,
            failed("damage-open"),
            "{word:?}: a warm second start behind a held checkpoint, by the order of the codes"
        );
        // The second start's open record decides ahead of what its entry states and of the first start's bare status.
        let loaded = |_: &str| {
            behind.status(3, |status, _| {
                status.entry.as_mut().unwrap().retention = Some(CLEAN);
            })
        };
        let warm = judged(&[("open", 3, &warm), ("status", 3, &loaded)]);
        assert_eq!(
            warm,
            failed("damage-open"),
            "{word:?}: a warm second start whose entry states the warm load, beside the bare status"
        );
        let again = refused(|open| {
            (open["open"], open["reason_code"]) = (
                "refused".into(),
                "LoadRefusal::StaleWrite cause=Saved".into(),
            );
            open["session"] = ((1_u64 << 32) | 4).into();
        });
        let refusal = |_: &str| {
            behind.status(3, |status, _| {
                let entry = status.entry.as_mut().unwrap();
                (entry.load_refusal, entry.load_cause) = (own.load_refusal, own.load_cause);
            })
        };
        let beside = |ordinal: u64, change: &dyn Fn(&str) -> Option<String>| {
            judged(&[
                ("open", 3, &again),
                ("gated", 3, &unpublished),
                ("status", ordinal, change),
            ])
        };
        assert_eq!(
            beside(3, &refusal),
            failed("open"),
            "{word:?}: a refused second start whose entry states the refusal, beside the bare status"
        );
        let bare = |_: &str| {
            behind.status(3, |status, ended| {
                (status.phase, *ended) = (Phase::Starting, true);
                (status.entry, status.tenure) = (None, None);
                (status.target, status.ended) = (None, None);
            })
        };
        assert_eq!(
            beside(3, &bare),
            failed("open"),
            "{word:?}: a refused second start behind a drop of its own"
        );
        let undecoded = refused(|status| status["status"] = "00".into());
        for ordinal in [2, 3] {
            let foreign = |_: &str| {
                behind.status(ordinal, |status, _| {
                    status.volume = VolumeId::new("vol-0fedcba9876543210").unwrap();
                })
            };
            for (what, change) in [
                ("absent", &(|_: &str| None) as &dyn Fn(&str) -> _),
                ("undecodable", &undecoded),
                ("another volume's", &foreign),
            ] {
                assert_eq!(
                    beside(ordinal, change),
                    (2, None),
                    "{word:?}: a refused second start, where the status of start {ordinal} is {what}"
                );
            }
        }

        let status = |ordinal: u64, edit: fn(&mut Status, &mut bool)| {
            let changed = |_: &str| behind.status(ordinal, edit);
            judged(&[("status", ordinal, &changed)])
        };
        for (what, edit) in [
            (
                "a held phase",
                (|status, _| status.phase = Phase::Held) as fn(&mut Status, &mut _),
            ),
            ("a serving phase", |status, _| status.phase = Phase::Serving),
            ("no end", |_, ended| *ended = false),
            ("another shard", |status, _| {
                status.shard = Shard::new(2).unwrap();
            }),
            ("another volume", |status, _| {
                status.volume = VolumeId::new("vol-0fedcba9876543210").unwrap();
            }),
            ("a tenure", |status, _| status.tenure = tenure(4)),
        ] {
            let start = status(2, edit);
            assert_eq!(start, (2, None), "{word:?}: no entry beside {what}");
        }
        let bare = status(3, |status, _| status.entry = None);
        assert_eq!(bare, (2, None), "{word:?}: a cold start with no entry");
        let kept = status(3, |status, _| {
            status.entry.as_mut().unwrap().retention = Some(CLEAN);
        });
        assert_eq!(
            kept,
            (2, None),
            "{word:?}: a cold start whose entry states a warm load, beside the bare status"
        );
        let restored = status(3, |status, _| {
            let times = &mut status.entry.as_mut().unwrap().times;
            times.retained_us = times.live_us;
        });
        assert_eq!(
            restored,
            failed("damage-account"),
            "{word:?}: bindings that the cold start restored"
        );
        let report = behind.cycle.report(3);
        assert_eq!(report["damage"]["account"], Value::Null, "{report}");
        assert_eq!(
            judged(&[("gated", 3, &naming(true))]),
            failed("damage-open"),
            "{word:?}: a cold start over a checkpoint that the drop left named"
        );
        assert_eq!(
            judged(&[("gated", 2, &naming(false))]),
            failed("damage-open"),
            "{word:?}: a refused load of a checkpoint that its shard record did not name"
        );
        assert_eq!(
            judged(&[("gated", 2, &|_| None)]),
            (0, Some("opened cold".to_owned())),
            "{word:?}: a refused start that ended ahead of its gated record"
        );
        let reseeded = refused(|gated| gated["seed"] = 7.into());
        for (what, change) in [
            (
                "no record",
                &(|_: &str| Some("{}\n".to_owned())) as &dyn Fn(&str) -> _,
            ),
            ("a record of another pattern", &reseeded),
        ] {
            let start = judged(&[("gated", 2, change)]);
            assert_eq!(start, (2, None), "{word:?}: a gated record that is {what}");
        }
        let committed = refused(|gated| {
            gated["first_publish"] = json!({"cause": "time-ceiling", "turn_us": null});
        });
        assert_eq!(
            judged(&[("gated", 2, &committed)]),
            (2, None),
            "{word:?}: a refused load that states a first Publish"
        );
        let recaused = refused(|gated| {
            let first = &mut gated["first_publish"];
            assert_eq!(first["cause"], "cold-open", "premise");
            first["cause"] = "time-ceiling".into();
        });
        assert_eq!(
            judged(&[("gated", 3, &recaused)]),
            (2, None),
            "{word:?}: a cold start whose first Publish has the cause of a start with a checkpoint"
        );

        let mut revived = behind.served.clone();
        let last = behind
            .cycle
            .ledger()
            .lines
            .into_iter()
            .rfind(|line| line.op == Op::Fill);
        let last = last.expect("a fill");
        revived
            .held
            .insert(last.key, revived.acts.content(last.key, last.version));
        let served = behind.changed(&[], &revived);
        assert_eq!(served, failed("damage-revived"), "{word:?}");
        let report = behind.cycle.report(3);
        assert_eq!(report["damage"]["account"], Value::Null, "{report}");
        let killed = |served: &Served| behind.changed(&[("end", 1, &|_| None)], served);
        let forgetting = Served {
            forgets: Some(last.key),
            ..behind.served.clone()
        };
        assert_eq!(
            (killed(&behind.served), killed(&forgetting)),
            ((0, Some("opened cold".to_owned())), failed("damage-refill")),
            "{word:?}: a key that the check fills again behind a kill, held and forgotten"
        );
        let under = |epoch: u32, served: &Served| {
            let session = (1 << 32) | u64::from(epoch);
            let served = Served {
                session,
                ..served.clone()
            };
            let opened = |text: &str| edited(text, |open| open["session"] = session.into());
            let entered = |_: &str| {
                behind.status(3, |status, _| {
                    let entry = status.entry.unwrap();
                    let tenure = tenure(epoch);
                    owned(status, VolumeEntry { tenure, ..entry });
                })
            };
            let changes: [Change<'_>; 2] = [("open", 3, &opened), ("status", 3, &entered)];
            behind.changed(&changes, &served)
        };
        assert_eq!(
            under(2, &revived),
            failed("damage-revived"),
            "{word:?}: a fill ahead of the step under the session that the cold start took again"
        );
        assert_eq!(
            under(2, &behind.served),
            failed("damage-session"),
            "{word:?}: a cold start under the session of the start ahead of the step"
        );
        assert_eq!(
            under(4, &behind.served),
            failed("damage-session"),
            "{word:?}: a cold start under the session of the refused start ahead of it"
        );
        let elsewhere = refused(|open| open["session"] = ((1_u64 << 32) | 4).into());
        assert_eq!(
            judged(&[("open", 2, &elsewhere)]),
            (2, None),
            "{word:?}: a refused start behind another tenure than the one that the step followed"
        );
        let unwitnessed = refused(|open| {
            (open["generation"], open["session"]) = (Value::Null, Value::Null);
        });
        assert_eq!(
            judged(&[("open", 2, &unwitnessed)]),
            (2, None),
            "{word:?}: a refused load that names no tenure ahead of it"
        );
        let early = refused(|open| {
            (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
            (open["generation"], open["session"]) = (Value::Null, Value::Null);
        });
        assert_eq!(
            judged(&[("open", 3, &early), ("gated", 3, &unpublished)]),
            failed("open"),
            "{word:?}: control: a second start that was refused ahead of the store's survey"
        );
        let unrecorded = refused(|open| {
            (open["open"], open["reason_code"]) = ("refused".into(), "Exit::Fault".into());
            open["session"] = ((1_u64 << 32) | 4).into();
        });
        let gated = behind.cycle.dir().join(record_name("gated", 3));
        let gated: Value =
            serde_json::from_str(std::fs::read_to_string(gated).unwrap().trim_end()).unwrap();
        assert!(
            gated["first_publish"]["turn_us"].is_u64(),
            "premise: {gated}"
        );
        assert_eq!(
            judged(&[("open", 3, &unrecorded)]),
            failed("open"),
            "{word:?}: a second start that published and then failed to record its open"
        );
        assert_eq!(
            under(8, &behind.served),
            (2, None),
            "{word:?}: a cold start that leaves two tenures behind the step for the one refused start"
        );
        let former = status(3, |status, _| status.tenure = tenure(2));
        assert_eq!(
            former,
            (2, None),
            "{word:?}: a cold start's status under the tenure ahead of the step, with its own entry"
        );

        let mut behind = behind;
        let place = behind.cycle.dir().join(LEDGER);
        std::fs::write(&place, &behind.ledger).unwrap();
        let held = Book::open(behind.cycle.dir(), &behind.cycle.exercise.header());
        let (_, mut book) = held.unwrap().expect("a ledger");
        let (key, version, session) = (last.key, last.version, last.session);
        book.append(Op::Fill, key, version, session).unwrap();
        drop(book);
        behind.ledger = std::fs::read(&place).unwrap();
        let own = behind.record.lines;
        let counting = |rows: u64, served: &Served| {
            let count = |text: &str| {
                let [from, to] = [own, rows].map(|rows| format!("\"lines\":{rows},"));
                assert_eq!(text.matches(&from).count(), 1, "{text}");
                Some(text.replacen(&from, &to, 1))
            };
            behind.changed(&[("damage", 2, &count)], served)
        };
        assert_eq!(
            counting(own, &revived),
            (2, None),
            "{word:?}: a count that leaves out a refill of the start ahead of the step"
        );
        assert_eq!(
            (
                counting(own + 1, &revived),
                counting(own + 1, &behind.served)
            ),
            (
                failed("damage-revived"),
                (0, Some("opened cold".to_owned()))
            ),
            "{word:?}: a count that holds it, over a hit of that refill and over none"
        );
    }
    let control = Behind::of(Left::Suffix, Word::None);
    holds(&control, "opened warm", Value::Null);
}

/// The gated record of a start changed to state whether the shard record named a checkpoint as the start began.
/// Gives a gated record the note `named` on the checkpoint. A first Publish that the record states takes its cause from
/// that note.
fn naming(named: bool) -> impl Fn(&str) -> Option<String> {
    move |text| {
        edited(text, |gated| {
            gated["checkpoint_named"] = named.into();
            if let Some(first) = gated["first_publish"].as_object_mut() {
                let cause = if named { "time-ceiling" } else { "cold-open" };
                first.insert("cause".to_owned(), cause.into());
            }
        })
    }
}

/// Takes the first Publish out of a gated record, as a start whose load is refused leaves it.
fn unpublished(text: &str) -> Option<String> {
    edited(text, |gated| gated["first_publish"] = Value::Null)
}

/// The tenure of `epoch` in the shard's one generation: the starts of a cycle take the epochs 2, 4 and 6 in their order.
fn tenure(epoch: u32) -> Option<(ShardGeneration, ActivatedEpoch)> {
    ShardGeneration::new(1).zip(ActivatedEpoch::new(epoch))
}

/// Makes `status` one of the owner that `entry` names, with that entry. An entry of no tenure leaves the status's.
fn owned(status: &mut Status, entry: VolumeEntry) {
    (status.shard, status.volume) = (entry.shard, entry.volume);
    status.tenure = entry.tenure.or(status.tenure);
    status.entry = Some(entry);
}

/// The entry that a start behind the step of a journal word gives of its refused load, from the entry `own` of the start
/// behind it. The product publishes none behind a committed drop.
fn refusing(own: VolumeEntry) -> VolumeEntry {
    VolumeEntry {
        tenure: tenure(4),
        metadata: Some(Metadata::Unloadable),
        load_refusal: Some(LoadRefusal::StaleWrite),
        load_cause: Some(LoadCause::Saved),
        retention: Some(Retention {
            installed: Some(0),
            held_units: 0,
            suffix_damage: 1,
            suffix_tails: 0,
            suffix_dropped: 3,
            ..CLEAN
        }),
        ..own
    }
}

/// A change of one member of an entry.
type Changed = fn(&mut VolumeEntry);

/// The changes that make a judged start's entry another owner's.
const OTHERS: [(&str, Changed); 5] = [
    ("another shard", |entry| {
        entry.shard = Shard::new(2).unwrap()
    }),
    ("another volume", |entry| {
        entry.volume = VolumeId::new("vol-0fedcba9876543210").unwrap();
    }),
    ("the tenure ahead of the step", |entry| {
        entry.tenure = tenure(2)
    }),
    ("a tenure behind the last start", |entry| {
        entry.tenure = tenure(8)
    }),
    ("no tenure", |entry| entry.tenure = None),
];

/// The account of a warm load that met no damage.
const CLEAN: Retention = Retention {
    first_damage: None,
    installed: Some(1),
    omitted: Some(0),
    expired: Some(0),
    held_units: 1,
    failed_units: 0,
    unread_units: 0,
    disputed_units: Some(0),
    disputed_blocks: Some(0),
    suffix_damage: 0,
    suffix_tails: 1,
    suffix_dropped: 0,
    suffix_unread: 0,
    suffix_wide: Some(0),
    slot_superseded: 0,
    slot_withheld: 0,
};

/// Where the refused start's status holds an entry, that entry is its account: it states the refusal, its cause and
/// the one damaged suffix, and the cold start's entry states the fallback. Each entry is of its own start's tenure, in a
/// status of that tenure.
///
/// Rejects a check that reads the open record alone beside an entry that says otherwise, one that takes the entry
/// of another start, shard or volume for the judged owner's, one that takes an entry out of a status that is of
/// another tenure, and one that passes an entry whose refused load installed entries or restored units.
#[test]
fn an_entry_of_the_refused_start_is_held_to_the_refusal_and_its_one_damaged_suffix() {
    let behind = Behind::of(Left::Suffix, Word::JournalCertified);
    let own = status::last(behind.cycle.dir(), behind.cycle.base(), 3).unwrap();
    let own = own.0.entry.expect("the cold start's entry");
    let refused = refusing(own);
    let fell = VolumeEntry {
        load_refusal: refused.load_refusal,
        load_cause: refused.load_cause,
        ..own
    };
    assert!(fell.fell_back().is_some(), "{fell:?}");
    let judged = |first: VolumeEntry, second: VolumeEntry| {
        let first = |_: &str| behind.status(2, |status, _| owned(status, first));
        let second = |_: &str| behind.status(3, |status, _| owned(status, second));
        behind.changed(
            &[("status", 2, &first), ("status", 3, &second)],
            &behind.served,
        )
    };
    let passed = judged(refused, fell);
    assert_eq!(passed, (0, Some("opened cold".to_owned())));
    let report = behind.cycle.report(3);
    assert_eq!(report["damage"]["account"], Value::Null, "{report}");

    let edited = |entry: VolumeEntry, edit: fn(&mut VolumeEntry)| {
        let mut entry = entry;
        edit(&mut entry);
        entry
    };
    for (what, edit) in OTHERS {
        let first = judged(edited(refused, edit), fell);
        assert_eq!(first, (2, None), "the refused start's entry is of {what}");
        let second = judged(refused, edited(fell, edit));
        assert_eq!(second, (2, None), "the cold start's entry is of {what}");
    }
    let second = judged(edited(refused, |entry| entry.tenure = tenure(6)), fell);
    assert_eq!(
        second,
        (2, None),
        "the entry of the second start as the first's"
    );
    let unowned = |_: &str| behind.status(2, |status, _| status.entry = Some(refused));
    let second = |_: &str| behind.status(3, |status, _| owned(status, fell));
    let first = behind.changed(
        &[("status", 2, &unowned), ("status", 3, &second)],
        &behind.served,
    );
    assert_eq!(
        first,
        (2, None),
        "the refused start's entry in a status that names no tenure"
    );

    let kept = |edit: fn(&mut Retention)| {
        let mut entry = refused;
        edit(entry.retention.as_mut().unwrap());
        entry
    };
    let unstated = VolumeEntry {
        load_refusal: None,
        load_cause: None,
        ..refused
    };
    let later = VolumeEntry {
        load_cause: Some(LoadCause::Limit),
        ..refused
    };
    let warm = VolumeEntry {
        metadata: own.metadata,
        retention: Some(CLEAN),
        ..unstated
    };
    let open = VolumeEntry {
        metadata: own.metadata,
        ..refused
    };
    assert!(open.fell_back().is_some(), "{open:?}");
    let restored = VolumeEntry {
        retention: Some(CLEAN),
        ..fell
    };
    let mut live = fell;
    live.times.retained_us = live.times.live_us;
    for (what, first, second) in [
        ("bindings that the second start restored", refused, live),
        ("no cold fallback", refused, own),
        ("a warm load", warm, fell),
        ("the counts beside open metadata, a fallback's", open, fell),
        ("a warm load of the second start", refused, restored),
        ("an unread block", kept(|kept| kept.suffix_unread = 1), fell),
        (
            "entries that the refused load installed",
            kept(|kept| kept.installed = Some(1)),
            fell,
        ),
        (
            "a unit that the refused load restored",
            kept(|kept| kept.held_units = 1),
            fell,
        ),
        ("no refusal", unstated, fell),
        ("another cause", later, fell),
        (
            "no damaged suffix",
            kept(|kept| kept.suffix_damage = 0),
            fell,
        ),
        (
            "two damaged suffixes",
            kept(|kept| kept.suffix_damage = 2),
            fell,
        ),
        (
            "a failed unit",
            kept(|kept| (kept.first_damage, kept.failed_units) = (Some(Damage::Chunk), 1)),
            fell,
        ),
        (
            "an unread unit",
            kept(|kept| (kept.first_damage, kept.unread_units) = (Some(Damage::Unread), 1)),
            fell,
        ),
    ] {
        assert_eq!(judged(first, second), failed("damage-account"), "{what}");
    }
}

/// P-DM-4, the step's part, with the refusals of the other two targets. The step takes a block above the certified
/// end only where a block of a later command stands behind it, and refuses with the device as it stood. A later block of
/// the target's own command is none, and a target needs no record of the pattern at or behind it. Under a journal word
/// the step refuses a root pair of two formats too, over which no cold open can follow a drop, and it takes that
/// pair under the control, which drops nothing. Over a pair that bars a warm attach from its load it refuses each
/// word. Ahead of its driver it refuses a shard record whose counters leave the starts behind it no attempt.
///
/// Under every word it refuses a journal that the next load does not install whole ahead of the step: a hole below the
/// certified end with no block behind it, and a block that passes its checks and holds an invalid record ahead of a
/// removal. A recovery that ignores the step's damage and refuses that one would pass. An unflushed tail is no damage,
/// also where a block of the hole's own command landed.
///
/// Rejects a step that damages the suffix's last command under the word `journal-uncertified`, one that takes any
/// later block for a later command's, one that counts whole roots alone, one that writes beside damage that stood
/// ahead of it, and one that takes a tail for damage.
#[test]
fn the_step_refuses_a_device_that_holds_no_target_and_states_what_it_holds() {
    let _memory = crate::host::plan::tests::holding_mib(1_090);
    let arena = Left::Suffix.arena();
    let mut cell = Cell::filled(&arena, Left::Suffix);
    let refused = |cell: &mut Cell<'_>, word: Word, holds: &str| {
        let ahead = cell.device();
        let found = cell.struck(word);
        let Err(Unstruck::Refused(why)) = &found else {
            panic!("{word:?}: {found:?}");
        };
        assert!(why.contains(holds), "{word:?}: {why}");
        assert!(
            cell.device() == ahead,
            "{word:?}: the device stands as it stood"
        );
        let (exit, out) = cell.freed(|cell| cell.stepped(word, Ok(Vec::new()), over_the_rig));
        assert_eq!((exit, out.as_str()), (2, ""), "{word:?}");
        assert!(!cell.cycle.dir().join("cell-damage.2").exists(), "{word:?}");
    };
    refused(
        &mut cell,
        Word::CheckpointUnit,
        "the slot holds 0 data units",
    );

    let head = cell.cycle.acts.acts().len() as u64;
    let whole = |certified: u64| {
        format!("reads whole from LSN 0 to {head} and is certified to {certified}")
    };
    cell.certified_to(0);
    refused(&mut cell, Word::JournalCertified, &whole(0));
    cell.certified_to(head - 1);
    refused(&mut cell, Word::JournalUncertified, &whole(head - 1));
    cell.certified_to(head - 2);
    let pristine = cell.device();
    let found = cell.struck(Word::JournalUncertified).unwrap();
    let target = found.damage.unwrap().target;
    assert_eq!(
        target,
        Target::Lsn(head - 2),
        "control: one later command stands behind it"
    );

    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    let layout = cell.stored().layout;
    let blocks = delta_blocks(&layout);
    let last = (layout.units - blocks + (head - 1) % blocks) as usize * IO_UNIT;
    cell.rig.media.borrow_mut()[last..last + IO_UNIT].fill(0);
    let holds = format!("reads whole from LSN 0 to {} and is certified", head - 1);
    refused(&mut cell, Word::JournalUncertified, &holds);
    cell.certified_to(head);
    for word in Word::ALL {
        let holds = format!(
            "damaged ahead of the step: holes [Hole {{ lsn: {}",
            head - 1
        );
        refused(&mut cell, word, &holds);
    }

    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    let shard = cell.stored().shard;
    let block = |lsn: u64| delta::Block {
        shard: shard.shard,
        session: shard.ancestry.as_slice()[0].session,
        lsn,
    };
    let pad = |lsn: u64, distance: u64| pad_unit(BlockWrite::Atomic, block(lsn), distance, |_| {});
    let (kind, body) = Record::Remove {
        identity: identity_of(&wide(230, 1840, 1)),
        cause: Cause::Evict,
    }
    .body()
    .unwrap();
    let bodies = [(kind, body[1..].to_vec()), (kind, body)];
    let units = packed_bodies(BlockWrite::Atomic, block(head), (0..).zip(bodies));
    cell.placed(head, &units[0][..]);
    for word in Word::ALL {
        let holds = format!("damaged ahead of the step: holes [Hole {{ lsn: {head}");
        refused(&mut cell, word, &holds);
    }

    cell.placed(head, &[0; IO_UNIT]);
    cell.placed(head + 1, &pad(head + 1, 1)[..]);
    let lacks = "no whole block at or above that end has a block of a later command";
    refused(&mut cell, Word::JournalUncertified, lacks);
    let found = cell.struck(Word::JournalCertified).unwrap();
    assert_eq!(
        found.damage.unwrap().target,
        Target::Lsn(0),
        "control: a block of the hole's own command leaves the hole the end of a tail"
    );

    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    cell.placed(head, &pad(head, 0)[..]);
    cell.placed(head + 1, &pad(head + 1, 1)[..]);
    refused(&mut cell, Word::JournalUncertified, lacks);
    cell.placed(head + 1, &pad(head + 1, 0)[..]);
    let found = cell.struck(Word::JournalUncertified).unwrap();
    let damage = found.damage.unwrap();
    assert_eq!(
        (damage.target, damage.takes),
        (Target::Lsn(head), Vec::new()),
        "control: the second pad is a command of its own, and no record stands behind the first"
    );

    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    let Stored { shard, layout } = cell.stored();
    let attempt = |_, _| panic!("an attempt");
    for (word, left) in [(Word::None, 0), (Word::JournalCertified, 1)] {
        let attempts = ATTEMPTS_MAX - left;
        let spent = Stored {
            shard: ShardRecord { attempts, ..shard },
            layout,
        };
        let stops = cell.rig.stops;
        let found = damage::struck(&mut cell.rig, &spent, &cell.cycle.acts, word, &attempt);
        let Err(Unstruck::Refused(why)) = &found else {
            panic!("{word:?} with {left} attempts left: {found:?}");
        };
        assert!(why.contains("further starts"), "{word:?}: {why}");
        assert_eq!(cell.rig.stops, stops, "{word:?}: no driver started");
    }
    assert!(cell.device() == pristine);

    cell.reformatted();
    let control = cell.struck(Word::None).unwrap();
    assert_eq!(control.damage, None, "the control drops and resets nothing");
    for word in [Word::JournalCertified, Word::JournalUncertified] {
        refused(&mut cell, word, "Refused(FormatMismatch)");
    }
    // A whole root of an earlier version in each slot, over which no warm attach reaches its load.
    let former = include_bytes!("../../../../../sim/fixtures/root-empty-range.block");
    for slot in [Slot::A, Slot::B] {
        let at = slot.block() as usize * former.len();
        cell.rig.media.borrow_mut()[at..at + former.len()].copy_from_slice(former);
    }
    for word in Word::ALL {
        refused(&mut cell, word, "ForeignFormat");
    }
}

/// P-DM-5. The check gives no verdict, exits 2 and publishes no report where the damage is not shown for the starts it
/// judges: a record that is absent, malformed, of another run, cycle or start, or of another word than the
/// variable's, a second record, a start ahead of the step that opened nothing, and a judged start with no entry or
/// with another owner's. A cycle with no step's record is the standing check's to judge (P-DM-7).
///
/// Rejects a verdict on a cycle whose damage is the check's assumption.
#[test]
fn a_cycle_whose_damage_no_record_shows_gets_no_verdict() {
    let behind = Behind::of(Left::Slot, Word::CheckpointUnit);
    holds(&behind, "opened warm", Value::Null);
    let record = behind.cycle.dir().join("cell-damage.2");
    let text = std::fs::read_to_string(&record).unwrap();
    let member = |from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 1, "{from}: {text}");
        Some(text.replacen(from, to, 1))
    };
    let start = behind.record.damage.as_ref().unwrap().range[0];
    let ranged = format!("\"range\":[{start},");
    let shown = format!("\"range\":[{},", start + 1);
    for (what, changed) in [
        ("absent", None),
        ("empty", Some(String::new())),
        ("cut", Some(text[..text.len() / 2].to_owned())),
        ("padded", Some(format!("{text}\n"))),
        (
            "of another run",
            member("\"run\":\"simulated\"", "\"run\":\"other\""),
        ),
        ("of another cycle", member("\"cycle\":1", "\"cycle\":2")),
        ("of another start", member("\"ordinal\":2", "\"ordinal\":3")),
        (
            "of the word none beside damage",
            member("\"checkpoint-unit\"", "\"none\""),
        ),
        (
            "of a journal word beside a unit",
            member("\"checkpoint-unit\"", "\"journal-certified\""),
        ),
        (
            "with no byte changed",
            member("\"changed\":4", "\"changed\":0"),
        ),
        ("with another range than one unit", member(&ranged, &shown)),
        (
            "with a unit past the slot",
            member("\"units\":3", "\"units\":1"),
        ),
        (
            "of more rows than the ledger holds",
            member("\"lines\":125", "\"lines\":126"),
        ),
        (
            "of rows that lack an act of the pattern",
            member("\"lines\":125", "\"lines\":124"),
        ),
        (
            "with a member more",
            member("\"units\":3", "\"units\":3,\"more\":1"),
        ),
    ] {
        let judged = behind.changed(&[("damage", 2, &|_| changed.clone())], &behind.served);
        assert_eq!(judged, (2, None), "a record that is {what}");
    }
    for word in [Word::None, Word::JournalCertified, Word::JournalUncertified] {
        let judged = behind.judged(word, &behind.served);
        assert_eq!(judged, (2, None), "the variable's word is {word:?}");
    }
    let unentered = |_: &str| behind.status(2, |status, _| status.entry = None);
    let undecoded = |text: &str| edited(text, |status| status["status"] = "00".into());
    for change in [&unentered as &dyn Fn(&str) -> _, &undecoded, &|_| None] {
        let judged = behind.changed(&[("status", 2, change)], &behind.served);
        assert_eq!(judged, (2, None), "a judged start with no entry");
    }
    for (what, edit) in OTHERS {
        let other = |_: &str| {
            behind.status(2, |status, _| {
                let mut entry = status.entry.unwrap();
                edit(&mut entry);
                owned(status, entry);
            })
        };
        let judged = behind.changed(&[("status", 2, &other)], &behind.served);
        assert_eq!(judged, (2, None), "an entry of {what}");
    }
    for kind in ["start", "open"] {
        let judged = behind.changed(&[(kind, 1, &|_| None)], &behind.served);
        assert_eq!(judged, (2, None), "no {kind} record ahead of the step");
    }
    let refused = |text: &str| {
        edited(text, |open| {
            (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
        })
    };
    let judged = behind.changed(&[("open", 1, &refused)], &behind.served);
    assert_eq!(judged, (2, None), "a refused start ahead of the step");
    let untrusted = |text: &str| {
        edited(text, |open| {
            let reason = "UnorderedWriter";
            open["clock"] =
                json!({"provider": "segment", "reading": "untrusted", "reason": reason});
            open["load"] = json!({"installed": 0, "omitted": 7, "cause": null, "reason": null});
        })
    };
    let mark = behind.cycle.dir().join("cell-clock");
    std::fs::write(&mark, Clock::mark()).unwrap();
    let judged = behind.changed(&[("open", 2, &untrusted)], &behind.served);
    assert_eq!(
        judged,
        (2, None),
        "a warm start that holds no entry of an earlier process"
    );
    std::fs::remove_file(&mark).unwrap();

    let second = behind.cycle.dir().join("cell-damage.1");
    std::fs::write(&second, text.replace("\"ordinal\":2", "\"ordinal\":1")).unwrap();
    let judged = behind.judged(behind.word, &behind.served);
    assert_eq!(judged, (2, None), "a second record of the step");
    std::fs::remove_file(&second).unwrap();

    let mut replacing = behind.cycle.exercise.clone();
    replacing.event = Event::Replace;
    let served = |_: &Exercise, _: &Acts, _: &Opening| Ok(behind.served.clone());
    let (exit, out) = checked(&replacing, behind.word, served);
    assert_eq!((exit, out.as_str()), (2, ""), "a cycle with an event");
    for name in ["cell-armed.1", "cell-writes"] {
        let place = behind.cycle.dir().join(name);
        std::fs::write(&place, "").unwrap();
        let judged = behind.judged(behind.word, &behind.served);
        assert_eq!(judged, (2, None), "a cycle that holds {name}");
        std::fs::remove_file(&place).unwrap();
    }
    holds(&behind, "opened warm", Value::Null);
}

/// The last start that a cycle can number is judged as every other: the step's record and the start ahead of it stand
/// below it.
///
/// Rejects a check that counts the starts behind the step past the last ordinal.
#[test]
fn a_cycle_whose_last_start_has_the_last_ordinal_is_judged() {
    let behind = Behind::of(Left::Slot, Word::CheckpointUnit);
    let (dir, served) = (behind.cycle.dir(), behind.served.clone());
    std::fs::remove_file(dir.join(record_name("check", 2))).unwrap();
    std::fs::write(dir.join(LEDGER), &behind.ledger).unwrap();
    for (own, last) in [(1, u64::MAX - 1), (2, u64::MAX)] {
        let ordinal = |ordinal: u64| format!("\"ordinal\":{ordinal}");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let Some(kind) = name.strip_suffix(&format!(".{own}")) else {
                continue;
            };
            let text = std::fs::read_to_string(dir.join(&name)).unwrap();
            let text = text.replacen(&ordinal(own), &ordinal(last), 1);
            std::fs::write(dir.join(format!("{kind}.{last}")), text).unwrap();
            std::fs::remove_file(dir.join(&name)).unwrap();
        }
    }
    // The step's record names the start ahead of it by the SHA-256 of that start's record, which states its ordinal.
    let started = sha256_of(&std::fs::read(dir.join(record_name("start", u64::MAX - 1))).unwrap());
    let place = dir.join(record_name("damage", u64::MAX));
    let text = std::fs::read_to_string(&place).unwrap();
    let restated = text.replacen(&behind.record.started, &started, 1);
    assert_ne!(restated, text);
    std::fs::write(&place, restated).unwrap();
    let connect = |_: &Exercise, _: &Acts, _: &Opening| Ok(served);
    let (exit, out) = checked(&behind.cycle.exercise, behind.word, connect);
    assert_eq!(
        (exit, coded(&out).as_deref()),
        (0, Some("opened warm")),
        "{out}"
    );
}

/// P-DM-5. A record that names the cycle and its start gives no verdict where no step writes its members together, and
/// none where the step's attempt is not the one that such a step leaves: an absent one, one that states nothing, and one
/// of another word, target or range. A record is of the one start that the step went behind, so one that a wipe left
/// and that another launch of the same ordinals meets gives none.
///
/// Rejects a check that takes a record by its rendering, its scope and its word alone, one that takes an attempt by
/// its name, and one that takes the start ahead of the step by its ordinal.
#[test]
fn a_record_that_no_step_writes_gets_no_verdict() {
    type Edit = fn(&mut Struck);
    let unformed = |behind: &Behind, what: &str, edit: &dyn Fn(&mut Damaged)| {
        let mut record = behind.record.clone();
        edit(&mut record);
        assert_ne!(record, behind.record, "premise: {what}");
        let text = line(&record);
        let judged = behind.changed(&[("damage", 2, &|_| Some(text.clone()))], &behind.served);
        assert_eq!(judged, (2, None), "{:?}: {what}", behind.word);
    };
    let unit = Behind::of(Left::Slot, Word::CheckpointUnit);
    holds(&unit, "opened warm", Value::Null);
    let edits: [(&str, Edit); 12] = [
        ("a range between two units", |damage| {
            damage.range = damage.range.map(|at| at + 1);
        }),
        ("a range in the root area", |damage| {
            damage.range = [0, IO_UNIT as u64];
        }),
        ("a sum that is no digest ahead of the write", |damage| {
            damage.before = "before".to_owned();
        }),
        ("a sum of other digits behind the write", |damage| {
            damage.after = "A".repeat(64);
        }),
        ("no fill taken", |damage| damage.takes.clear()),
        ("a key that the pattern lacks", |damage| {
            *damage.takes.last_mut().unwrap() = (1 << 32, 1);
        }),
        ("a version that the pattern lacks", |damage| {
            damage.takes[0].1 = 3;
        }),
        ("fills in another order", |damage| damage.takes.swap(0, 1)),
        ("a fill twice", |damage| damage.takes[1] = damage.takes[0]),
        ("two fills of a key", |damage| {
            damage.takes.pop();
            let twice = damage.takes.iter().position(|fill| fill.1 == 2).unwrap();
            damage.takes.insert(twice, (damage.takes[twice].0, 1));
        }),
        ("a refill of a key that it does not take", |damage| {
            let kept = (0..).find(|key| damage.takes.iter().all(|fill| fill.0 != *key));
            damage.refilled.push((kept.unwrap(), 1));
        }),
        ("a refill older than the fill it takes", |damage| {
            let twice = damage.takes.iter().find(|fill| fill.1 == 2).unwrap();
            damage.refilled.push((twice.0, 1));
        }),
    ];
    for (what, edit) in edits {
        unformed(&unit, what, &|record| edit(record.damage.as_mut().unwrap()));
    }
    let one = &|record: &mut Damaged| record.units = 2;
    let target = unit.record.damage.as_ref().unwrap().target;
    assert_eq!(target, Target::Unit(1), "premise");
    unformed(&unit, "no data unit beside the damaged one", one);
    let (key, version) = unit.victim();
    let mut again = unit.served.clone();
    again.held.insert(key, again.acts.content(key, version));
    let refilled = |certified: Option<u64>| {
        let mut record = unit.record.clone();
        record.certified = certified;
        record.damage.as_mut().unwrap().refilled = vec![(key, version)];
        unit.changed(&[("damage", 2, &|_| Some(line(&record)))], &again)
    };
    assert_eq!(
        refilled(unit.record.certified),
        (0, Some("opened warm".to_owned())),
        "control: a refill by a record of the suffix"
    );
    assert_eq!(refilled(None), (2, None), "a refill beside no suffix");
    let unattempted = unit.changed(&[("struck", 2, &|_| None)], &unit.served);
    assert_eq!(unattempted, (2, None), "damage with no attempt");
    let otherwise = |behind: &Behind, from: &str, to: &str| {
        let other = |text: &str| {
            assert_eq!(text.matches(from).count(), 1, "{from}: {text}");
            Some(text.replacen(from, to, 1))
        };
        let judged = behind.changed(&[("struck", 2, &other)], &behind.served);
        assert_eq!(judged, (2, None), "an attempt of {to} beside {from}");
    };
    let emptied = unit.changed(&[("struck", 2, &|_| Some(String::new()))], &unit.served);
    assert_eq!(emptied, (2, None), "an attempt that states nothing");
    otherwise(&unit, "{\"unit\":1}", "{\"unit\":2}");
    let [start, end] = unit.record.damage.as_ref().unwrap().range;
    let next = [end, end + (end - start)];
    otherwise(
        &unit,
        &format!("[{start},{end}]"),
        &format!("[{},{}]", next[0], next[1]),
    );
    let attempt = unit.cycle.dir().join("cell-struck.2");
    let attempt = std::fs::read_to_string(attempt).unwrap();

    let block = Behind::of(Left::Suffix, Word::JournalUncertified);
    otherwise(&block, "journal-uncertified", "journal-certified");
    for behind in [&unit, &block] {
        let bytes = behind.cycle.base().bytes;
        let [start, end] = behind.record.damage.as_ref().unwrap().range;
        let moved = |text: &str| {
            let own = format!("[{start},{end}]");
            assert_eq!(text.matches(&own).count(), 1, "{text}");
            let beyond = format!("[{bytes},{}]", bytes + (end - start));
            Some(text.replacen(&own, &beyond, 1))
        };
        let both: [Change<'_>; 2] = [("damage", 2, &moved), ("struck", 2, &moved)];
        assert_eq!(
            behind.changed(&both, &behind.served),
            (2, None),
            "{:?}: a record and an attempt that agree on a range behind the volume's end",
            behind.word
        );
    }
    unformed(&block, "a refill", &|record| {
        let damage = record.damage.as_mut().unwrap();
        damage.refilled.push(damage.takes[0]);
    });
    let control = Behind::of(Left::Slot, Word::None);
    unformed(&control, "a slot of no unit", &|record| record.units = 0);
    let again = control.changed(&[("start", 1, &launching)], &control.served);
    assert_eq!(
        again,
        (2, None),
        "a record of the control behind another launch of the start ahead of it"
    );
    let other = VolumeId::new("vol-0fedcba9876543210").unwrap();
    let recorded = |_: &str| {
        let mut record = control.record.clone();
        record.volume = other.as_str().to_owned();
        Some(line(&record))
    };
    let owned = |_: &str| {
        control.status(2, |status, _| {
            let entry = status.entry.unwrap();
            owned(
                status,
                VolumeEntry {
                    volume: other,
                    ..entry
                },
            );
        })
    };
    let foreign = [
        ("damage", 2, &recorded as &dyn Fn(&str) -> _),
        ("status", 2, &owned),
    ];
    assert_eq!(
        control.changed(&foreign, &control.served),
        (2, None),
        "a record and a status that agree on another volume than the cycle's device"
    );
    let place = control.cycle.dir().join("cell-struck.2");
    std::fs::write(&place, &attempt).unwrap();
    let judged = control.judged(Word::None, &control.served);
    assert_eq!(judged, (2, None), "an attempt beside no damage");
    std::fs::remove_file(&place).unwrap();
    holds(&control, "opened warm", Value::Null);

    // The fills of a small pattern fit on one data unit. A record that takes them all leaves no entry that the other
    // units could keep, so a recovery that lost the whole slot would pass.
    let small = Behind::of(Left::Suffix, Word::None);
    let acts = small.cycle.acts.acts();
    let fills: BTreeMap<u64, u64> = acts
        .iter()
        .filter(|act| act.op == Op::Fill)
        .map(|act| (act.key, act.version))
        .collect();
    let survivor = *small.served.held.keys().next().expect("a served key");
    let damaged = |_: &str| {
        small.status(2, |status, _| {
            let kept = status.entry.as_mut().unwrap().retention.as_mut().unwrap();
            (kept.first_damage, kept.failed_units) = (Some(Damage::Chunk), 1);
        })
    };
    let place = |kind: &str| small.cycle.dir().join(record_name(kind, 2));
    let status = std::fs::read_to_string(place("status")).unwrap();
    std::fs::write(place("status"), damaged(&status).unwrap()).unwrap();
    std::fs::write(place("struck"), &attempt).unwrap();
    let taking = |keeps: Option<u64>| {
        let mut record = small.record.clone();
        let mut damage = unit.record.damage.clone().unwrap();
        let taken = fills.iter().filter(|(key, _)| Some(**key) != keeps);
        damage.takes = taken.map(|(&key, &version)| (key, version)).collect();
        damage.refilled = Vec::new();
        (record.word, record.units, record.changed) = (Word::CheckpointUnit, 3, 4);
        record.damage = Some(damage);
        std::fs::write(place("damage"), line(&record)).unwrap();
        let mut served = small.served.clone();
        served.held.retain(|key, _| Some(*key) == keeps);
        small.judged(Word::CheckpointUnit, &served)
    };
    assert_eq!(
        taking(None),
        (2, None),
        "a unit that takes the whole pattern"
    );
    assert_eq!(
        taking(Some(survivor)),
        (0, Some("opened warm".to_owned())),
        "control: a unit that leaves one key for the others"
    );
}

/// P-DM-6. A key that answers other bytes than its last acknowledged fill's fails the cycle under each word, also
/// where a judged start holds no entry; an earlier version of the key is such bytes.
///
/// Rejects a check that counts hits and misses and reads no byte.
#[test]
fn other_bytes_than_the_last_fill_s_fail_a_cycle_of_each_word() {
    for word in Word::ALL {
        let behind = Behind::of(Left::of(word), word);
        let code = behind.passed();
        assert!(
            code.starts_with("opened "),
            "{word:?}: the control fails with {code}"
        );
        let judged = behind.judged(word, &behind.served);
        assert_eq!(
            judged,
            (0, Some(code)),
            "{word:?}: the control over the records"
        );
        let lines = behind.cycle.ledger().lines;
        let filled = |key: u64, version: u64| {
            let last = lines.iter().rfind(|line| line.key == key).unwrap();
            (last.op, last.version) == (Op::Fill, version)
        };
        let twice = (0..behind.served.acts.keys)
            .find(|&key| filled(key, 2))
            .unwrap();
        let own = behind.served.acts.content(twice, 2);
        let mut other = own.clone();
        other[0] ^= 0xff;
        let mut cut = own;
        cut.pop();
        let earlier = behind.served.acts.content(twice, 1);
        for (what, bytes) in [
            ("a changed byte", other),
            ("a byte less", cut),
            ("version 1", earlier),
        ] {
            let mut served = behind.served.clone();
            served.held.insert(twice, bytes);
            let judged = behind.changed(&[], &served);
            assert_eq!(judged, failed("damage-bytes"), "{word:?}: {what}");
            let last = behind.last;
            let unentered = |_: &str| behind.status(last, |status, _| status.entry = None);
            let judged = behind.changed(&[("status", last, &unentered)], &served);
            assert_eq!(
                judged,
                failed("damage-bytes"),
                "{word:?}: {what}, with no entry"
            );
        }
    }
}

/// The step's own refusals and failures. Each leaves no record of the step and no line, and the device part runs in
/// the last ones alone. A step that failed behind its attempt leaves the cycle to no later step, whatever its word.
///
/// Rejects a step that writes a second damage beside one that no record shows, and one that writes behind a control of
/// the same cycle, whose record then bars each verdict. Rejects one that lists what its damage takes by another pattern
/// than the cycle's fill sent, and one ahead of the fill's end, behind which a later start would serve fills of its own
/// as the recovery's. Rejects one that writes the cycle's device and names another volume in its record, one that sizes
/// its rig by a second read of the workload, and one that states its damage without a read behind its write.
#[test]
fn the_step_refuses_a_cycle_in_use_or_with_no_open_and_a_failed_step_leaves_no_record() {
    let _memory = crate::host::plan::tests::holding_mib(840);
    let arena = Left::Suffix.arena();
    let mut cell = Cell::filled(&arena, Left::Suffix);
    let word = Word::JournalCertified;
    let record = cell.cycle.dir().join("cell-damage.2");
    let ahead = |_: &Stepping<'_>, _: &mut Sim<'_>| panic!("the step reaches the device");
    let idle = || Ok(Vec::new());
    let ended = |(exit, out): (i32, String), code: i32, what: &str| {
        assert_eq!((exit, out.as_str()), (code, ""), "{what}");
        assert!(!record.exists(), "{what}: no record");
    };
    ended(cell.stepped(word, idle(), ahead), 2, "a held owner lock");
    let active = Live {
        unit: "simulated-1-1".to_owned(),
        state: Some("active".to_owned()),
        named: true,
    };
    let stepped = |cell: &mut Cell<'_>, live| cell.freed(|cell| cell.stepped(word, live, ahead));
    ended(stepped(&mut cell, Ok(vec![active])), 2, "an active unit");
    let unlisted = Err("the listing failed".to_owned());
    ended(stepped(&mut cell, unlisted), 1, "units that do not list");
    let held = lifecycle_once_free(cell.cycle.dir()).unwrap();
    ended(stepped(&mut cell, idle()), 2, "a held lifecycle lock");
    drop(held);
    let edit = |name: &str, change: &dyn Fn(&str) -> Option<String>| {
        let place = record.with_file_name(name);
        let text = std::fs::read_to_string(&place).unwrap();
        match change(&text) {
            Some(changed) => std::fs::write(&place, changed).unwrap(),
            None => std::fs::remove_file(&place).unwrap(),
        }
        (place, text)
    };
    let refused = |text: &str| {
        edited(text, |open| {
            (open["open"], open["reason_code"]) = ("refused".into(), "custody".into());
        })
    };
    for (what, name, change) in [
        (
            "a refused open",
            "cell-open.1",
            &refused as &dyn Fn(&str) -> _,
        ),
        ("no open record", "cell-open.1", &|_| None),
        ("no start", "cell-start.1", &|_| None),
    ] {
        let (place, text) = edit(name, change);
        ended(stepped(&mut cell, idle()), 2, what);
        std::fs::write(place, text).unwrap();
    }
    std::fs::write(&record, "earlier").unwrap();
    let (exit, out) = stepped(&mut cell, idle());
    assert_eq!((exit, out.as_str()), (2, ""), "a record that stands");
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "earlier");
    std::fs::remove_file(&record).unwrap();
    let earlier = record.with_file_name("cell-damage.1");
    std::fs::write(&earlier, "earlier").unwrap();
    ended(
        stepped(&mut cell, idle()),
        2,
        "a record of a step ahead of an earlier start",
    );
    std::fs::remove_file(&earlier).unwrap();
    let own = cell.cycle.exercise.clone();
    std::fs::write(own.workload.with_extension("respaced"), workload() + " ").unwrap();
    for (what, other) in [
        ("fewer keys", (|own| own.keys -= 1) as fn(&mut Exercise)),
        ("another seed", |own| own.seed += 1),
        ("another workload's bytes", |own| {
            own.workload.set_extension("respaced");
        }),
    ] {
        other(&mut cell.cycle.exercise);
        ended(stepped(&mut cell, idle()), 2, what);
        cell.cycle.exercise = own.clone();
    }
    let (place, text) = edit("cell-pattern", &|_| None);
    ended(stepped(&mut cell, idle()), 2, "no pattern record");
    std::fs::write(place, text).unwrap();
    let unended = |text: &str| Some(text[..text.trim_end().rfind('\n').unwrap() + 1].to_owned());
    for (what, change) in [
        ("no ledger", &(|_: &str| None) as &dyn Fn(&str) -> _),
        ("a fill that did not end", &unended),
    ] {
        let (place, text) = edit(LEDGER, change);
        for word in Word::ALL {
            let early = cell.freed(|cell| cell.stepped(word, idle(), ahead));
            ended(early, 2, what);
        }
        std::fs::write(place, text).unwrap();
    }
    let place = record.with_file_name(LEDGER);
    let rows = std::fs::read(&place).unwrap();
    let ledger = cell.cycle.ledger().lines;
    let last = ledger.iter().rfind(|line| line.op == Op::Fill).unwrap();
    let refilled = |cell: &Cell<'_>, session: u64| {
        std::fs::write(&place, &rows).unwrap();
        let held = Book::open(cell.cycle.dir(), &cell.cycle.exercise.header());
        let (_, mut book) = held.unwrap().expect("a ledger");
        let row = book.append(Op::Fill, last.key, last.version, session);
        row.unwrap();
    };
    refilled(&cell, last.session + 2);
    for word in Word::ALL {
        let later = cell.freed(|cell| cell.stepped(word, idle(), ahead));
        ended(
            later,
            2,
            "a refill of a later session than the last start's",
        );
    }
    refilled(&cell, last.session);
    let reached =
        |_: &Stepping<'_>, _: &mut Sim<'_>| Err(Unstruck::Failed("the device".to_owned()));
    let own = cell.freed(|cell| cell.stepped(word, idle(), reached));
    ended(own, 1, "control: a refill of the last start");
    std::fs::write(&place, &rows).unwrap();
    cell.cycle.exercise.event = Event::Replace;
    ended(stepped(&mut cell, idle()), 2, "a cycle with an event");
    cell.cycle.exercise.event = Event::Plain;
    let other = |text: &str| {
        let own = "vol0123456789abcdef0";
        assert_eq!(text.matches(own).count(), 1, "{text}");
        Some(text.replacen(own, "vol0fedcba9876543210", 1))
    };
    let (place, text) = edit(IDENTITY, &other);
    let what = "a store that names another volume active than the cycle's device";
    ended(stepped(&mut cell, idle()), 2, what);
    std::fs::write(place, text).unwrap();
    let armed = record.with_file_name("cell-armed.1");
    std::fs::write(&armed, "").unwrap();
    ended(stepped(&mut cell, idle()), 2, "a cycle with an instant");
    std::fs::remove_file(&armed).unwrap();

    let pristine = cell.device();
    let attempt = record.with_file_name("cell-struck.2");
    let unattempted = |stepping: &Stepping<'_>, rig: &mut Sim<'_>| {
        let (stored, pattern) = (&stepping.stored, stepping.pattern);
        let failing = |_, _| Err("the attempt".to_owned());
        damage::struck(rig, stored, pattern, stepping.word, &failing)
    };
    let failing = cell.freed(|cell| cell.stepped(word, idle(), unattempted));
    ended(failing, 1, "an attempt that did not stand");
    assert!(cell.device() == pristine, "no write without its attempt");
    let refusing = &crate::storage::recovery::checkpoint::CHUNKS_REFUSED;
    refusing.set(true);
    let failing = cell.freed(|cell| cell.stepped(word, idle(), over_the_rig));
    refusing.set(false);
    ended(
        failing,
        1,
        "a decode of the slot that is refused its memory",
    );
    assert!(!attempt.exists() && cell.device() == pristine);
    cell.rig.stop_refuses = true;
    let uncertified = Word::JournalUncertified;
    let unproven = cell.freed(|cell| cell.stepped(uncertified, idle(), over_the_rig));
    cell.rig.stop_refuses = false;
    let written = cell.device();
    assert!(written != pristine, "premise: the step wrote its damage");
    ended(unproven, 1, "a driver whose stop is refused");
    let held = std::fs::read_to_string(&attempt).unwrap();
    let held: Value = serde_json::from_str(held.trim_end()).unwrap();
    let blocks = delta_blocks(&cell.stored().layout);
    let start = (cell.stored().layout.units - blocks + CERTIFIED % blocks) * IO_UNIT as u64;
    let stated = json!({
        "form": 1,
        "run": "simulated",
        "cycle": 1,
        "ordinal": 2,
        "word": "journal-uncertified",
        "target": {"lsn": CERTIFIED},
        "range": [start, start + IO_UNIT as u64],
    });
    assert_eq!(held, stated);
    for later in [word, Word::None] {
        let again = cell.freed(|cell| cell.stepped(later, idle(), over_the_rig));
        ended(again, 2, "a step behind one that did not end");
        assert!(cell.device() == written, "{later:?}");
    }
    std::fs::remove_file(&attempt).unwrap();
    relaunched(&cell.cycle);
    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    let place = cell.cycle.exercise.workload.clone();
    let device = |stepping: &Stepping<'_>, _: &mut Sim<'_>| {
        let admitted = stepping.shape(None).unwrap();
        std::fs::write(&place, WORKLOAD).unwrap();
        let (_, other) = stepping.exercise.loaded().unwrap();
        let later = stepping.shape(None).unwrap();
        std::fs::write(&place, workload()).unwrap();
        assert_ne!(
            other, admitted,
            "premise: another workload sizes another rig"
        );
        assert_eq!(
            later, admitted,
            "the rig of the workload that the step admitted"
        );
        Err(Unstruck::Failed("the device".to_owned()))
    };
    let failing = cell.freed(|cell| cell.stepped(word, idle(), device));
    ended(failing, 1, "a device step that failed");
    let media = std::rc::Rc::clone(&cell.rig.media);
    let beside = |stepping: &Stepping<'_>, rig: &mut Sim<'_>| {
        // A write that lands in a second place as well: the block behind the target changes with it.
        let attempt = |target: Target, range: [u64; 2]| {
            (stepping.attempt)(target, range)?;
            media.borrow_mut()[range[1] as usize + 200] ^= 1;
            Ok(())
        };
        let (stored, pattern) = (&stepping.stored, stepping.pattern);
        damage::struck(rig, stored, pattern, stepping.word, &attempt)
    };
    let unshown = cell.freed(|cell| cell.stepped(word, idle(), beside));
    assert!(
        attempt.exists(),
        "the attempt stays behind a write that shows another image"
    );
    ended(
        unshown,
        1,
        "a read behind the write that shows another block changed too",
    );
    std::fs::remove_file(&attempt).unwrap();
    relaunched(&cell.cycle);
    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    let noted = RefCell::new(None);
    let kept = |stepping: &Stepping<'_>, rig: &mut Sim<'_>| {
        let found = over_the_rig(stepping, rig);
        noted.replace(Some(found.clone()));
        found
    };
    (cell.rig.halted, cell.rig.quiesce) = (true, Some(QuiesceMode::Unproven));
    let unproven = cell.freed(|cell| cell.stepped(word, idle(), kept));
    (cell.rig.halted, cell.rig.quiesce) = (false, None);
    ended(unproven, 1, "a driver that keeps a command");
    let Some(Err(Unstruck::Failed(why))) = noted.into_inner() else {
        panic!("the device part of a step with an unproven stop");
    };
    assert!(
        why.contains("the command table did not come to rest"),
        "{why}"
    );
    assert_eq!(cell.rig.contained, 1, "the driver stays with its command");
    let read = cell.damaged(word);
    assert_eq!(
        read.damage.map(|damage| damage.target),
        Some(Target::Lsn(0)),
        "control"
    );
}

/// Gives the first start of `cycle` the record of another launch, and the ledger and the store a file and a directory of
/// their own, as the start and the fill behind a whole wipe leave them.
fn relaunched(cycle: &Cycle) {
    let place = cycle.dir().join(record_name("start", 1));
    let text = std::fs::read_to_string(&place).unwrap();
    std::fs::write(place, launching(&text).unwrap()).unwrap();
    for name in [LEDGER, crate::soak::STORE_DIR] {
        renewed(&cycle.dir().join(name));
    }
}

/// Puts another file or directory with the same content at `place`.
fn renewed(place: &Path) {
    let aside = place.with_extension("renewed");
    if place.is_dir() {
        std::fs::create_dir(&aside).unwrap();
        for entry in std::fs::read_dir(place).unwrap() {
            let entry = entry.unwrap();
            std::fs::rename(entry.path(), aside.join(entry.file_name())).unwrap();
        }
        let mode = std::fs::metadata(place).unwrap().permissions();
        std::fs::set_permissions(&aside, mode).unwrap();
        std::fs::remove_dir(place).unwrap();
    } else {
        std::fs::copy(place, &aside).unwrap();
    }
    std::fs::rename(aside, place).unwrap();
}

/// The start record `text` as another launch writes it: of a later reading of the clock.
fn launching(text: &str) -> Option<String> {
    edited(text, |start| {
        let clock = start["monotonic_us"].as_u64().unwrap();
        start["monotonic_us"] = (clock + 1).into();
    })
}

/// A step that failed behind its write leaves the cycle to no later step also where a wipe did not end: it takes the
/// entries of the state directory in no known order, so it can take the attempt and leave the accepted start, the
/// store, the pattern and the ledger. Restarts and refills can then leave another eligible target on the device. Starts
/// behind such a wipe draw the ordinals anew, and one that fails ahead of its tenure draws one as well, so the history
/// can hold as many starts as the store counts tenures. The file of the lifecycle lock keeps the marks of the ledger and
/// the store through a wipe, and either of the two bars the step. Behind a wipe that took both, they bind none. A lock
/// file that holds no text of a step holds no mark, and the next step writes its own over it.
///
/// Rejects a step whose one fence is the attempt, one that knows the struck cycle by the record of its first start, one
/// that counts the starts of the history against the tenures of the store, and one that a lock file with other content
/// bars for good.
#[test]
fn the_step_refuses_a_cycle_that_a_wipe_left_in_part() {
    let _memory = crate::host::plan::tests::holding_mib(840);
    let arena = Left::Suffix.arena();
    let mut cell = Cell::filled(&arena, Left::Suffix);
    let (dir, pristine) = (cell.cycle.dir().to_path_buf(), cell.device());
    let attempt = dir.join("cell-struck.2");
    let word = Word::JournalCertified;
    let stepped =
        |cell: &mut Cell<'_>| cell.freed(|cell| cell.stepped(word, Ok(Vec::new()), over_the_rig));
    cell.rig.stop_refuses = true;
    assert_eq!(stepped(&mut cell), (1, String::new()));
    cell.rig.stop_refuses = false;
    assert!(attempt.exists() && cell.device() != pristine, "premise");
    std::fs::remove_file(&attempt).unwrap();
    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    let refused = |cell: &mut Cell<'_>, taken: &str| {
        assert_eq!(stepped(cell), (2, String::new()), "{taken}");
        assert!(cell.device() == pristine, "{taken}");
    };
    refused(&mut cell, "the attempt");

    let names = |kind: &str| [1, 2].map(|ordinal| dir.join(record_name(kind, ordinal)));
    for kind in ["start", "open"] {
        let [first, second] = names(kind);
        let text = std::fs::read_to_string(&first).unwrap();
        std::fs::write(second, text.replacen("\"ordinal\":1", "\"ordinal\":2", 1)).unwrap();
    }
    let [first, _] = names("start");
    let text = std::fs::read_to_string(&first).unwrap();
    std::fs::remove_file(&first).unwrap();
    refused(&mut cell, "the attempt and the first start");

    std::fs::write(&first, launching(&text).unwrap()).unwrap();
    cell.restated(|record| record.attempts = 2);
    refused(
        &mut cell,
        "the attempt and every start, with as many starts behind it as the store counts tenures",
    );
    let place = |name: &str| dir.join(name);
    renewed(&place(crate::soak::STORE_DIR));
    refused(&mut cell, "all but the ledger");
    let reaches = |cell: &mut Cell<'_>, what: &str| {
        let entered = std::cell::Cell::new(false);
        let device = |_: &Stepping<'_>, _: &mut Sim<'_>| {
            entered.set(true);
            Err(Unstruck::Failed("the device".to_owned()))
        };
        let (exit, _) = cell.freed(|cell| cell.stepped(word, Ok(Vec::new()), device));
        assert_eq!((exit, entered.get()), (1, true), "{what}");
    };
    renewed(&place(LEDGER));
    reaches(&mut cell, "control: the ledger and the store are new");
    for (what, text) in [
        ("no text", vec![0xff; 16]),
        ("longer than a text", vec![b'x'; state::TEXT_LIMIT + 1]),
    ] {
        std::fs::write(place("cell-lifecycle.lock"), &text).unwrap();
        reaches(&mut cell, &format!("a lock file that is {what}"));
    }

    cell.damaged(word);
    for kind in ["struck", "damage"] {
        std::fs::remove_file(place(&record_name(kind, 3))).unwrap();
    }
    cell.rig.media.borrow_mut().copy_from_slice(&pristine);
    renewed(&place(LEDGER));
    refused(&mut cell, "all but the store, which the step marked");
    renewed(&place(crate::soak::STORE_DIR));
    reaches(&mut cell, "control: both are new again");
}

/// A client that is asked ahead of its start's open record runs behind that record. The record comes here only once the
/// client looked for it in vain, or once the client ran without a look, so the order that failed by chance in the case
/// of a kill stands in each run.
///
/// Rejects a client that goes on without the record.
#[test]
fn a_client_asked_ahead_of_the_open_record_runs_behind_it() {
    let (looked, published) = (AtomicBool::new(false), AtomicBool::new(false));
    let stood = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let stands = || {
                let stands = published.load(Ordering::Acquire);
                looked.store(true, Ordering::Release);
                stands
            };
            behind_open(stands, || published.load(Ordering::Acquire))
        });
        awaited("the client's first look", || {
            looked.load(Ordering::Acquire) || client.is_finished()
        });
        published.store(true, Ordering::Release);
        client.join().unwrap()
    });
    assert!(stood, "the client ran ahead of the open record");
}

/// A step whose decode behind its write gives another answer than the failed chunk check ends with no record, also where
/// the second read gave every byte as the step wrote it: the class is what the cache's decoder said and no word of the
/// step's. The attempt stays.
///
/// Rejects a step that compares the second read with what it wrote and states the class unasked.
#[test]
fn a_step_whose_decode_behind_its_write_disagrees_leaves_no_record() {
    let _memory = crate::host::plan::tests::holding_mib(590);
    for (left, word) in [
        (Left::Slot, Word::CheckpointUnit),
        (Left::Suffix, Word::JournalCertified),
    ] {
        let arena = left.arena();
        let mut cell = Cell::filled(&arena, left);
        let pristine = cell.device();
        let device = |stepping: &Stepping<'_>, rig: &mut Sim<'_>| {
            let planted = RefCell::new(None);
            let attempt = |target: Target, range: [u64; 2]| {
                (stepping.attempt)(target, range)?;
                match target {
                    // The decoder's job of the slot ends with no answer.
                    Target::Unit(_) => CHUNKS_REFUSED.set(true),
                    // The decoder of a block admits it unchecked.
                    Target::Lsn(_) => drop(planted.replace(Some(magic_alone()))),
                }
                Ok(())
            };
            let (stored, pattern) = (&stepping.stored, stepping.pattern);
            let found = damage::struck(rig, stored, pattern, stepping.word, &attempt);
            CHUNKS_REFUSED.set(false);
            found
        };
        let ended = cell.freed(|cell| cell.stepped(word, Ok(Vec::new()), device));
        assert_eq!(ended, (1, String::new()), "{word:?}");
        let stands = |name: &str| cell.cycle.dir().join(name).exists();
        assert!(stands("cell-struck.2"), "{word:?}: the attempt");
        assert!(!stands("cell-damage.2"), "{word:?}: a record");
        let (written, mut changed) = (cell.device(), 0);
        for (now, ahead) in written.iter().zip(&pristine) {
            changed += usize::from(now != ahead);
        }
        assert_eq!(
            changed, 4,
            "{word:?}: premise: the step wrote its burst alone"
        );
    }
}

/// The step's bind takes the admission of a gated start's bind ahead of the binder: beside another holder of it, such as
/// a start's reading that may still hold the kernel's node, it refuses with the owner lock untouched, and with the
/// admission free it enters the binder, which finds no device under a scratch root.
///
/// Rejects a step that binds by the cell's binder alone.
#[test]
fn the_step_s_bind_takes_the_admission_of_a_gated_start_s_bind() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let cycle = Cycle::new();
    let place = |name: &str| cycle.dir().with_extension(name);
    let (state, wc, root) = (place("binding"), place("wc"), place("host"));
    std::fs::create_dir(&state).unwrap();
    let private = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    private(&state, 0o700);
    let (config, module) = ("aa".repeat(32), "bb".repeat(32));
    let text = format!(
        "kernel=6.1.0-wc\nconfig_sha256={config}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{module}:4C1D2E3F4A5B6C7D8E9F0A1\n"
    );
    std::fs::write(&wc, text).unwrap();
    private(&wc, 0o600);
    let manifest = Manifest::read(&wc, std::fs::metadata(&wc).unwrap().uid()).unwrap();
    let mappings = crate::bind::mappings_tests::sample(None);
    let bound = || {
        let host = Host::rooted(&root, &mappings.instance, &mappings.boot);
        let bound = damage::binder(host, &state).bind("vol0simulated", &manifest, false);
        let why = bound.expect_err("a scratch host binds nothing").why;
        (
            why.contains("cell-node.lock"),
            state.join(OWNER_LOCK).exists(),
        )
    };
    let held = super::reading::Admission::taken(&state).unwrap();
    assert_eq!(bound(), (true, false), "beside another holder");
    drop(held);
    // A child process of another case can hold its copy of the released lock until its `exec`.
    awaited("a bind with the admission free", || {
        bound() == (false, true)
    });
}

/// Beside a bare status of the refused start the check judges by what stands in the place of its entry, and where a part
/// of that lacks it ends with 2 and no report, as for each other status with no entry. Its line names the status and the
/// part: another refusal or cause of the open record, an open record that states no drop, and a second start that opened
/// cold beside an entry of a refusal or a warm load.
///
/// Rejects a check that publishes a failed verdict there, and one whose line does not tell the three apart.
#[test]
fn a_bare_status_with_a_part_of_its_evidence_missing_gives_no_verdict_and_names_the_part() {
    let id = "storage::device::spdk::hardware_tests::gated::damage_tests::a_bare_status_with_a_part_of_its_evidence_missing_gives_no_verdict_and_names_the_part";
    crate::exact_child::run(id, Duration::from_secs(120), || {
        let behind = Behind::of(Left::Suffix, Word::JournalCertified);
        let ended = |changes: &[Change<'_>], names: &str| {
            let (judged, told) = heard(|| behind.changed(changes, &behind.served));
            assert_eq!(judged, Some((2, None)), "{names}: {told}");
            let last = told.lines().last().unwrap_or_default();
            let lacks = "no verdict: cell-status.2, of phase Starting, holds no entry, and ";
            let line = format!("cell: refused with 2: {lacks}{names}");
            assert!(last.starts_with(&line), "{line}: {last}");
        };
        let opened = |change: fn(&mut Value), names: &str| {
            let change = |text: &str| edited(text, change);
            ended(&[("open", 2, &change)], names);
        };
        let cause = "LoadRefusal::StaleWrite cause=Limit";
        opened(
            |open| open["reason_code"] = "LoadRefusal::StaleWrite cause=Limit".into(),
            &format!("the open record in its place reads refused as {cause}"),
        );
        opened(
            |open| open["fallback"] = Value::Null,
            "the open record in its place reads refused as LoadRefusal::StaleWrite cause=Saved and states no drop",
        );
        let entered = |edit: fn(&mut VolumeEntry), names: &str| {
            let change =
                |_: &str| behind.status(3, |status, _| edit(status.entry.as_mut().unwrap()));
            ended(&[("status", 3, &change)], names);
        };
        entered(
            |entry| entry.retention = Some(CLEAN),
            "start 3 opened cold beside an entry that states ",
        );
        entered(
            |entry| {
                let stale = refusing(*entry);
                (entry.load_refusal, entry.load_cause) = (stale.load_refusal, stale.load_cause);
            },
            "start 3 opened cold beside an entry that states ",
        );
    });
}

/// A step that finds no target on the device ends with the reason first and the closing line last, also where the acts
/// that reached the device queued lines of their own ahead of it and where a held log kept a line of the native code.
///
/// Rejects a step whose first line tells of the environment's startup, and one that writes the held log out behind its
/// closing line.
#[test]
fn a_device_with_no_target_gives_its_reason_ahead_of_what_the_driver_told() {
    let id = "storage::device::spdk::hardware_tests::gated::damage_tests::a_device_with_no_target_gives_its_reason_ahead_of_what_the_driver_told";
    crate::exact_child::run(id, Duration::from_secs(120), || {
        let arena = Left::Suffix.arena();
        let mut cell = Cell::filled(&arena, Left::Suffix);
        let device = |stepping: &Stepping<'_>, rig: &mut Sim<'_>| {
            super::super::cell::device::noted("startup", &"a report");
            let mut id = spdk_sys::spdk_nvme_transport_id::default();
            // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
            let parsed =
                unsafe { spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, c"traddr".as_ptr()) };
            assert_ne!(parsed, 0, "premise: the parse logs its refusal");
            over_the_rig(stepping, rig)
        };
        // SAFETY: this thread is the child's one caller of SPDK.
        let held = unsafe { HeldLog::begin() }.expect("a hold");
        let (ended, told) = heard(|| {
            let acts = (device, move || drop(held));
            cell.freed(|cell| cell.stepped_over(Word::CheckpointUnit, Ok(Vec::new()), acts))
        });
        assert_eq!(ended, Some((2, String::new())), "{told}");
        let reason = "the slot holds 0 data units";
        let lines: Vec<&str> = told.lines().collect();
        let [first, .., last] = lines[..] else {
            panic!("two lines at the least: {told}");
        };
        assert!(first.starts_with(&format!("cell: {reason}")), "{first}");
        let closing = format!("cell: refused with 2: {reason}");
        assert!(last.starts_with(&closing), "{last}");
        assert!(lines.contains(&"measure: startup: \"a report\""), "{told}");
        assert!(told.contains("Failed to parse transport ID"), "{told}");
    });
}

/// The step and the check each read one word of the variable, through the cell's reader, ahead of every other input:
/// an unset variable, an empty word and another word end with 2 and a reason that names the variable. So does a word of
/// an instant's or of a takeover's variable beside it.
#[test]
fn a_word_that_the_variable_does_not_take_ends_the_step_and_the_check_with_2() {
    let id = "storage::device::spdk::hardware_tests::gated::damage_tests::a_word_that_the_variable_does_not_take_ends_the_step_and_the_check_with_2";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        for command in [damage::damage_command, damage::check_command] {
            let read = |word: Option<&str>| {
                let var = |name: &str| {
                    assert_eq!(name, "KESTRIKE_CELL_DAMAGE", "read ahead of the word");
                    word.map(OsString::from)
                };
                let (exit, told) = heard(|| command(&var));
                let last = told.lines().last().unwrap_or_default().to_owned();
                (
                    exit,
                    last.strip_prefix("cell: refused with 2: ")
                        .map(str::to_owned),
                )
            };
            let unset = "KESTRIKE_CELL_DAMAGE is not set".to_owned();
            assert_eq!(read(None), (Some(2), Some(unset)));
            for word in ["", "journal", "NONE", "checkpoint-unit "] {
                let rule = "one of checkpoint-unit, journal-certified, journal-uncertified, none";
                let reason = format!("KESTRIKE_CELL_DAMAGE: {word}: {rule}");
                assert_eq!(read(Some(word)), (Some(2), Some(reason)), "{word:?}");
            }
            for name in ["INSTANT", "POINT", "TAKEOVER"].map(Reader::name) {
                let var = |read: &str| match read {
                    "KESTRIKE_CELL_DAMAGE" => Some(OsString::from("none")),
                    _ => (read == name).then(|| OsString::from("streaming")),
                };
                let (exit, told) = heard(|| command(&var));
                let refused = format!("cell: refused with 2: {name}: ");
                let last = told.lines().last().unwrap_or_default();
                assert_eq!(
                    (exit, last.starts_with(&refused)),
                    (Some(2), true),
                    "{told}"
                );
            }
        }
    });
}

/// Behind a kill the step writes over the medium as the killed owner left it, and the cycle is judged as one behind a
/// stop. The rig that the step runs on holds the killed one's bytes and none of its commands, so the case shows nothing
/// of a write that a killed owner left open.
///
/// The step damages a block below the certified end, which the owner raises by a store request of its own behind the
/// blocks. So the kill waits until the shard record states an end above its suffix's start, and the step reads a
/// record that the killed owner wrote.
#[test]
fn the_step_behind_a_kill_damages_the_journal_that_the_next_start_refuses() {
    let given = Given {
        ceiling_ns: Some(Left::Suffix.ceiling_ns()),
        ..Given::default()
    };
    let cycle = Cycle::new();
    let exercise = cycle.exercise.clone();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut killed = Sim::new(&arena, shape().bytes);
    let mut doubled = Doubled::new();
    let [filled, certified] = [const { AtomicBool::new(false) }; 2];
    // The owner lock stays on the owner's thread, so its turns read the record. They read as the reconciler does: an
    // owner's client syncs its log at each open, and that time would slow the turns that raise the end.
    let turn = || {
        if filled.load(Ordering::Acquire) && !certified.load(Ordering::Acquire) {
            let (mut client, shard) = reconciler_client(&cycle.setup.lock).unwrap();
            let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
            let last = read.value().ancestry.as_slice().last();
            let raised = last.is_some_and(|last| last.certified > last.start);
            certified.store(raised, Ordering::Release);
        }
    };
    let hosting = Hosting {
        turn: &turn,
        ..Hosting::OWN
    };
    let client = |kill: &AtomicBool| {
        let fill = || commands::filled_to(&exercise, commands::remote, &mut Vec::new());
        let exit = opened(&exercise, 1, fill);
        filled.store(true, Ordering::Release);
        awaited("the first certified end", || {
            certified.load(Ordering::Acquire)
        });
        kill.store(true, Ordering::Release);
        exit
    };
    let rigs = (&mut killed, &mut doubled);
    let (first, exit, _) = tenure_as(&cycle, rigs, (1, &given), untouched(), &hosting, client);
    assert_eq!((first.open, exit), (Opened::Cold, 0), "{first:?}");

    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut cell = Cell {
        cycle,
        left: Left::Suffix,
        rig: rebooted(&killed, &fresh),
        doubled,
    };
    let word = Word::JournalCertified;
    cell.damaged(word);
    let rigs = (&mut cell.rig, &mut cell.doubled);
    let (second, (), _) = tenure_over(&cell.cycle, rigs, (2, &given), untouched(), |_| {
        opened(&exercise, 2, || ())
    });
    assert_eq!(second.open, Opened::Refused, "{second:?}");
    let end = end_record(cell.cycle.base(), 2, Ended::Failed);
    state::publish(cell.cycle.dir(), "cell-end.2", end.as_bytes()).unwrap();
    let rigs = (&mut cell.rig, &mut cell.doubled);
    let (third, (exit, out), _) = tenure_over(&cell.cycle, rigs, (3, &given), untouched(), |_| {
        opened(&exercise, 3, || {
            awaited("the third start's entry", || entered(&exercise, 3));
            checked(&exercise, word, commands::remote)
        })
    });
    assert_eq!(third.open, Opened::Cold, "{third:?}");
    assert_eq!(
        (exit, coded(&out).as_deref()),
        (0, Some("opened cold")),
        "{out}"
    );
}

/// The pattern that the guide names for a cycle of `checkpoint-unit`: the committed workload's sizing admits it, and
/// it leaves more filled keys than one data unit holds rows.
#[test]
fn the_guide_s_pattern_passes_the_sizing_and_fills_a_second_data_unit() {
    let cycle = Cycle::new();
    let targets = "../../verification/measurement/targets/workload-ebs.json";
    let workload = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(targets);
    let exercise = Exercise {
        seed: 201,
        keys: 64,
        workload,
        base: Base {
            bytes: 64 << 30,
            ..cycle.base().clone()
        },
        ..cycle.exercise.clone()
    };
    let sum = sha256_of(&std::fs::read(&exercise.workload).unwrap());
    let sized = super::commands::carried(&exercise, &sum, &Given::default(), None);
    assert!(sized.is_ok(), "{sized:?}");
    let (acts, _) = exercise.loaded().unwrap();
    let mut last = BTreeMap::new();
    last.extend(acts.steps().map(|act| (act.key, act.op)));
    let filled = last.values().filter(|&&op| op == Op::Fill).count();
    assert_eq!((acts.steps().count(), filled), (112, 46));
    assert!(filled as u64 > crate::failover::records::UNIT_ENTRIES);
}
