macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};

use serde::de::Error;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::IO_UNIT;
use super::checkpoint::tests::{
    Inline, SESSION, certify_predecessor, drive, entry, layout, load_limits, own, read,
};
use super::checkpoint::{
    CaptureEpoch, Checkpoint, PLANT, Plant, PossiblyNamed, SlotReader, StagedCheckpoint,
    WriteRefused, confirm, publish, reserve_unbound, settled_floor, suffix_start,
};
use super::device::BlockWrite;
use super::extent::ExtentLocator;
use super::ledger::EngineBudget;
use super::prefix_replay_tests::{set, tagged};
use super::record::Crc32c;
use super::recovery::checkpoint_tests::routing;
use super::recovery::delta::{self, Cause, Record, identity_of};
use super::recovery::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::recovery::suffix_tests::take;
use super::recovery::{Capture, CaptureEntry, GuardedLoad, JournalWords, LSN_SHIFT, SideCap};
use super::store::sim::{Arm, MemLog, Shared};
use super::store::{Client, Outcome, StoreError};
use super::store_tests::{client, record, shard};
use crate::failover::records::{Host, Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::retire::Target;
use crate::replay_trace::{Trace, edited, fixtures, opened};

const FIXTURES: [(&str, &str); 15] = fixtures![
    "displaced_replay_fixtures";
    "room-at-the-late-success",
    "resend-beside-its-first-attempt",
    "no-resend-behind-a-made-up-end",
    "slot-behind-a-bad-end",
    "slot-behind-an-unanswered-publication",
    "slot-behind-the-write-that-settles",
    "slot-of-a-publication-that-can-land-no-more",
    "writes-with-no-answer-settle-nothing",
    "granted-room-behind-the-bad-end-of-an-earlier-block",
    "granted-room-behind-the-bad-end-of-a-slot",
    "granted-room-over-an-earlier-tenure-s-place",
    "bound-and-roll",
    "block-again-behind-a-takeover",
    "hole-ahead-of-a-whole-block",
    "hole-at-the-tail",
];
const TAKEN: [(&str, usize); 18] = [
    ("abandonPass", 1),
    ("commits", 1),
    ("confirms", 5),
    ("ends", 15),
    ("fails", 7),
    ("hides", 2),
    ("insert", 26),
    ("lands", 4),
    ("opens", 4),
    ("publish", 19),
    ("raises", 1),
    ("remove", 11),
    ("resends", 4),
    ("sendNext", 1),
    ("startFill", 26),
    ("startPass", 21),
    ("starts", 15),
    ("succeeds", 100),
];
const LEFT: [&str; 7] = [
    "init",
    "tick",
    "record",
    "step",
    "certify",
    "invalidate",
    "clears",
];
const MODEL: &[u8] = include_bytes!("../../../../quint/displaced.qnt");
const MODULE: &str = "::displaced::";
const J: u64 = 2;
const SLOTS: i64 = 2;
const UNWRITTEN: u8 = 0xEE;
const STANDBY: u64 = 9;

type Unit = Box<[u8; IO_UNIT]>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    RoomOnTheCutAlone,
    BadEndUntold,
    SetUntold,
    ResendAltered,
    ResendBehindAnyEnd,
    BlockUnlanded,
    AttemptUnlanded,
    EndUnraised,
    PublicationForgotten,
    SettledWithNoAnswer,
    SettlingWriteUnsent,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Entry {
    key: i64,
    version: i64,
    session: i64,
    word: i64,
    unit: i64,
    bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Place {
    area: String,
    at: i64,
    part: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Stored {
    session: i64,
    n: i64,
    kind: String,
    entry: Entry,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Write {
    place: Place,
    send: i64,
    data: Stored,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Attempt {
    of: Write,
    n: i64,
}

#[derive(Debug, Deserialize)]
struct Named {
    slot: i64,
    n: i64,
    session: i64,
    cut: i64,
}

#[derive(Debug, Deserialize)]
struct Earlier {
    session: i64,
    start: i64,
    certified: i64,
    end: i64,
}

#[derive(Debug, Deserialize)]
struct Owner {
    session: i64,
    phase: String,
    start: i64,
}

#[derive(Debug, Deserialize)]
struct Disk {
    #[serde(deserialize_with = "medium")]
    medium: BTreeMap<Place, Stored>,
    #[serde(deserialize_with = "set")]
    flying: BTreeSet<Attempt>,
}

#[derive(Debug, Deserialize)]
struct Log {
    top: i64,
    durable: i64,
    cut: i64,
    given: i64,
    turns: bool,
    queue: Vec<Value>,
    sent: i64,
    again: bool,
}

#[derive(Debug, Deserialize)]
struct Stands {
    named: Named,
    chain: Vec<Earlier>,
    recorded: bool,
    certified: i64,
}

#[derive(Debug, Deserialize)]
struct Work {
    #[serde(deserialize_with = "set")]
    live: BTreeSet<Entry>,
    filling: Entry,
    pass: Named,
    #[serde(deserialize_with = "set")]
    possible: BTreeSet<i64>,
    #[serde(deserialize_with = "set")]
    wrote: BTreeSet<i64>,
    #[serde(rename = "loadedEnd")]
    loaded_end: i64,
}

#[derive(Debug, Deserialize)]
struct State {
    owner: Owner,
    disk: Disk,
    log: Log,
    store: Stands,
    work: Work,
}

fn medium<'de, D: Deserializer<'de>>(itf: D) -> Result<BTreeMap<Place, Stored>, D::Error> {
    let pairs: Vec<(Place, Stored)> = tagged(itf, "#map")?;
    let count = pairs.len();
    let medium = BTreeMap::from_iter(pairs);
    if medium.len() < count {
        return Err(D::Error::custom("the medium repeats a place"));
    }
    Ok(medium)
}

impl State {
    fn read(trace: &Trace, i: usize) -> Result<Self, String> {
        let state = trace.states[i].as_object().ok_or("model state")?;
        let own = |(name, value): (&String, &Value)| {
            let (_, name) = name.split_once(MODULE)?;
            Some((name.to_owned(), value.clone()))
        };
        let variables: serde_json::Map<_, _> = state.iter().filter_map(own).collect();
        serde_json::from_value(variables.into()).map_err(|error| format!("model state: {error}"))
    }

    fn open(&self) -> bool {
        self.owner.phase == "open"
    }

    fn running(&self) -> bool {
        self.open() || self.owner.phase == "closed"
    }

    fn passes(&self) -> bool {
        self.work.pass.slot != 0
    }

    fn reuses(&self, slot: i64) -> bool {
        self.log.turns || !self.work.wrote.contains(&slot)
    }

    fn free(&self) -> BTreeSet<i64> {
        let free = |slot: &i64| !self.work.possible.contains(slot) && self.reuses(*slot);
        (1..=SLOTS)
            .filter(|_| !self.passes())
            .filter(free)
            .collect()
    }

    fn sends(&self) -> bool {
        self.log.again || self.log.sent == 0 && self.log.durable < self.log.top
    }

    fn suffixes(&self) -> Vec<Suffix> {
        let own = Earlier {
            session: self.owner.session,
            start: self.owner.start,
            certified: self.store.certified,
            end: self.log.top,
        };
        let own = self.store.recorded.then_some(&own);
        let recorded = |suffix: &Earlier| Suffix {
            session: session_of(suffix.session),
            start: suffix.start as u64,
            certified: suffix.certified as u64,
            end: suffix.end as u64,
        };
        let suffixes: Vec<Suffix> = self.store.chain.iter().chain(own).map(recorded).collect();
        from_the_cut(&suffixes, self.store.named.cut as u64)
    }
}

fn from_the_cut(suffixes: &[Suffix], cut: u64) -> Vec<Suffix> {
    let from = suffixes.iter().map(|suffix| {
        let start = suffix.start.max(cut);
        Suffix {
            start,
            certified: suffix.certified.max(start),
            ..*suffix
        }
    });
    from.filter(|suffix| suffix.start < suffix.end).collect()
}

fn session_of(session: i64) -> u64 {
    SESSION + 2 * (session as u64 - 1)
}

fn captured(of: &Entry) -> CaptureEntry {
    let unit = of.unit as u64;
    CaptureEntry {
        key: [of.key as u8; 32],
        version: of.version as u64,
        session: session_of(of.session),
        extents: vec![ExtentLocator::new(unit, 1).unwrap().bits()],
        ..entry(unit as usize, of.word as u32, unit)
    }
}

fn change(kind: &str, of: &Entry) -> Record {
    match kind {
        "ins" => Record::Insert(captured(of)),
        _ => Record::Remove {
            identity: identity_of(&captured(of)),
            cause: Cause::Evict,
        },
    }
}

fn reads(bytes: &[u8], stored: &Stored) -> bool {
    let block = delta::Block {
        shard: shard(),
        session: session_of(stored.session),
        lsn: stored.n as u64,
    };
    let (kind, body) = change(&stored.kind, &stored.entry).body().unwrap();
    let (crc, mut bytes) = (Crc32c::detect(), bytes.to_vec());
    let reader = block.session;
    let parts = delta::open(
        crc,
        BlockWrite::Atomic,
        block,
        reader,
        &mut bytes,
        Vec::new(),
    );
    matches!(parts.as_deref(), Ok([(head, read)]) if (head.kind, *read) == (kind, &body[..]))
}

fn torn(whole: &Unit) -> Unit {
    let mut torn = whole.clone();
    torn[IO_UNIT / 2..].fill(UNWRITTEN);
    torn
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Load {
    Whole(u64),
    Tail(u64),
    Damage(u64),
}

struct Driver {
    fault: Fault,
    layout: Layout,
    limits: SuffixLimits,
    store: Shared,
    client: Client<Shared, MemLog>,
    capture: Capture,
    possible: PossiblyNamed,
    words: JournalWords,
    own: Target,
    image: Vec<u8>,
    session: i64,
    puts: Vec<Entry>,
    filling: Option<Entry>,
    live: BTreeSet<Entry>,
    stage: Option<StagedCheckpoint>,
    parts: BTreeSet<i64>,
    stages: Vec<NamedCheckpoint>,
    attempts: BTreeMap<(i64, i64), Vec<(u64, Unit)>>,
    out: Option<i64>,
    shut: bool,
    load: Option<Load>,
    reserves_ahead: bool,
}

impl Driver {
    fn new(fault: Fault, queue_blocks: usize) -> Result<Self, String> {
        let slots = layout(2);
        let layout = Layout {
            units: slots.units + J,
            ..slots
        };
        let store = Shared::new();
        let mut client = client(&store);
        let first = ShardRecord {
            attempts: own().attempts,
            standby: Some(Host::new(STANDBY).unwrap()),
            ..record()
        };
        client.create_shard(first).unwrap();
        let mut driver = Self {
            fault,
            layout,
            limits: SuffixLimits {
                flush_ns: u32::MAX,
                queue_blocks,
                oldest_ns: u64::MAX,
                uncertified: u64::MAX >> 1,
                rest_ns: 0,
            },
            store,
            client,
            capture: Capture::default(),
            possible: PossiblyNamed::new((shard(), SESSION), layout, None).drained(true),
            words: JournalWords::default(),
            own: own(),
            image: vec![UNWRITTEN; layout.units as usize * IO_UNIT],
            session: 1,
            puts: Vec::new(),
            filling: None,
            live: BTreeSet::new(),
            stage: None,
            parts: BTreeSet::new(),
            stages: Vec::new(),
            attempts: BTreeMap::new(),
            out: None,
            shut: false,
            load: None,
            reserves_ahead: false,
        };
        driver.start_pass(1)?;
        driver.part_lands(1)?;
        driver.part_lands(2)?;
        driver.publish()?;
        driver.open()?;
        Ok(driver)
    }

    fn log(&mut self) -> &mut SuffixLog {
        &mut self.capture.suffix
    }

    fn record(&mut self) -> ShardRecord {
        *read(&mut self.client).value()
    }

    fn unit(&mut self, unit: u64) -> &mut [u8] {
        &mut self.image[unit as usize * IO_UNIT..][..IO_UNIT]
    }

    fn fill(&mut self, (unit, key, version): (i64, i64, i64)) {
        let own = self.puts.iter().filter(|put| put.session == self.session);
        let put = Entry {
            key,
            version,
            session: self.session,
            word: own.count() as i64 + 1,
            unit,
            bytes: self.puts.len() as i64 + 1,
        };
        self.puts.push(put.clone());
        self.filling = Some(put);
    }

    fn insert(&mut self) -> Result<(), String> {
        let put = self.filling.take().ok_or("insert of no fill")?;
        self.append(&change("ins", &put))?;
        self.live.insert(put);
        Ok(())
    }

    fn remove(&mut self, of: &Entry) -> Result<(), String> {
        if !self.live.remove(of) {
            return Err("remove of no live entry".into());
        }
        self.append(&change("rem", of))
    }

    fn reserve(&mut self, end: u64) -> Result<(), String> {
        let held = read(&mut self.client);
        let session = session_of(self.session);
        let recorded = self.capture.suffix.recorded();
        let chain = held.value().ancestry.as_slice();
        let continues = !chain.iter().any(|suffix| suffix.session == session);
        let cut = held.value().cut;
        let suffix = match continues {
            true => Suffix {
                session,
                start: cut,
                certified: cut,
                end,
            },
            false => Suffix { end, ..recorded },
        };
        let tenure = (&held, self.own);
        reserve_unbound(&mut self.client, &mut self.possible, tenure, suffix)
            .map_err(|refused| format!("reserve {refused:?}"))?;
        self.log().extend(end);
        if continues {
            self.log().certified(cut);
        }
        Ok(())
    }

    fn append(&mut self, record: &Record) -> Result<(), String> {
        let (head, idle) = (self.log().head(), self.log().idle());
        if self.log().reserved() <= head {
            self.reserve(head + 1)?;
        }
        let frame = self.log().frame(record.change());
        let frame = frame.map_err(|refused| format!("frame {refused:?}"))?;
        let taken = self.log().record(0, record.change(), frame);
        let position = taken.map_err(|refused| format!("record {refused:?}"))?;
        if position >> LSN_SHIFT != head {
            return Err(format!("record at block {}", position >> LSN_SHIFT));
        }
        self.log().seal();
        if idle { self.send() } else { Ok(()) }
    }

    fn send(&mut self) -> Result<(), String> {
        let (lsn, mut bytes) = take(self.log()).ok_or("no block waits for a write")?;
        let unit = self.log().unit(lsn).ok_or("a block with no unit")?;
        let attempts = self.attempts.entry((self.session, lsn as i64)).or_default();
        if self.fault == Fault::ResendAltered && !attempts.is_empty() {
            bytes[IO_UNIT - 1] ^= 1;
        }
        attempts.push((unit, bytes));
        self.out = Some(lsn as i64);
        Ok(())
    }

    fn attempt(&self, of: &Write) -> Option<&(u64, Unit)> {
        let attempts = self.attempts.get(&(of.data.session, of.data.n))?;
        attempts.get(usize::try_from(of.send - 1).ok()?)
    }

    fn lands(&mut self, attempt: &Attempt) -> Result<(), String> {
        let sent = self.attempt(&attempt.of).ok_or("landing of no attempt")?;
        let (unit, bytes) = sent.clone();
        let bytes = match attempt.of.data.kind.as_str() {
            "torn" => torn(&bytes),
            _ => bytes,
        };
        if self.fault != Fault::AttemptUnlanded {
            self.unit(unit).copy_from_slice(&bytes[..]);
        }
        Ok(())
    }

    fn block_succeeds(&mut self) -> Result<(), String> {
        let lsn = self.out.take().ok_or("success of no block")?;
        let sent = self.attempts[&(self.session, lsn)].last();
        let (unit, bytes) = sent.ok_or("success of no attempt")?.clone();
        if self.fault != Fault::BlockUnlanded {
            self.unit(unit).copy_from_slice(&bytes[..]);
        }
        self.log().written(lsn as u64);
        self.cover();
        Ok(())
    }

    fn cover(&mut self) {
        let record = self.record();
        if let Some(floor) = settled_floor(&self.possible, &record) {
            self.log().covered(floor);
        }
    }

    fn strays(&mut self) {
        self.words.stray();
        if self.words.strayed() {
            self.log().strayed();
            if self.fault != Fault::SetUntold {
                self.possible.stray();
            }
        }
    }

    fn block_fails(&mut self, end: &str) -> Result<(), String> {
        let lsn = self.out.take().ok_or("bad end of no block")?;
        if self.fault == Fault::BadEndUntold {
            return Ok(());
        }
        self.strays();
        self.log().failed(lsn as u64);
        self.shut |= end != "error" && self.fault != Fault::ResendBehindAnyEnd;
        Ok(())
    }
}

impl Driver {
    fn start_pass(&mut self, slot: i64) -> Result<(), String> {
        let free = self.possible.free_slot().is_some();
        let cap = SideCap {
            entries: 1,
            words: 1,
        };
        let snapshot = (0, CaptureEpoch::default());
        let started = self.capture.start(snapshot, 1, 0, 1, free, cap);
        let capture = started.map_err(|refused| format!("pass {refused:?}"))?;
        let walked = self.capture.advance(1);
        walked.map_err(|refused| format!("pass {refused:?}"))?;
        let checkpoint = Checkpoint {
            shard: shard(),
            session: session_of(self.session),
            capture,
        };
        let rows: Vec<CaptureEntry> = self.live.iter().map(captured).collect();
        let mut stage = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            &mut self.possible,
            (checkpoint, &rows),
            &EngineBudget::unlimited(),
        )
        .map_err(|refused| format!("stage {refused:?}"))?;
        if i64::from(stage.slot()) + 1 != slot {
            return Err(format!("stage in slot {}", stage.slot()));
        }
        (0..stage.units().len() as u32).for_each(|unit| stage.wrote(unit));
        self.stages.push(stage.named());
        self.stage = Some(stage);
        self.parts = BTreeSet::from([1, 2]);
        Ok(())
    }

    fn part_ends(&mut self, part: i64) -> Result<StagedCheckpoint, String> {
        let mut stage = self.stage.take().ok_or("a part of no stage")?;
        if !self.parts.remove(&part) {
            return Err("a part that is not out".into());
        }
        if self.parts.is_empty() {
            stage.returned();
        }
        Ok(stage)
    }

    fn part_lands(&mut self, part: i64) -> Result<(), String> {
        let mut stage = self.part_ends(part)?;
        let count = stage.units().len() as u32;
        let units = if part == 1 { 0..1 } else { 1..count };
        for at in units {
            let unit = self.layout.prefix_unit(stage.slot(), at);
            let unit = self.unit(unit.ok_or("a stage past its slot")?);
            unit.copy_from_slice(&stage.units()[at as usize][..]);
            stage.read_back((stage.slot(), at), (&*unit).try_into().unwrap());
        }
        self.stage = Some(stage);
        Ok(())
    }

    fn part_fails(&mut self, part: i64) -> Result<(), String> {
        let stage = self.part_ends(part)?;
        self.strays();
        stage.abandon(&mut self.possible);
        self.capture.finish();
        Ok(())
    }

    fn answer(&mut self) -> Result<Result<(), WriteRefused>, String> {
        let epoch = CaptureEpoch::default();
        let tenure = (shard(), session_of(self.session));
        let proof = self.capture.intact(tenure, epoch);
        let proof = proof.map_err(|refused| format!("pass {refused:?}"))?;
        let held = read(&mut self.client);
        let known = held.value().checkpoint;
        let stage = self.stage.as_mut().ok_or("publish of no stage")?;
        let (client, possible) = (&mut self.client, &mut self.possible);
        let pass = (&proof, epoch);
        let answer = publish(client, possible, &held, (self.own, known), pass, stage);
        Ok(answer.map(drop))
    }

    fn publish(&mut self) -> Result<(), String> {
        let answer = self.answer()?;
        answer.map_err(|refused| format!("publish {refused:?}"))?;
        if let Some(lsn) = self.out
            && self.fault == Fault::RoomOnTheCutAlone
        {
            self.log().written(lsn as u64);
        }
        self.cover();
        self.stage = None;
        self.capture.finish();
        Ok(())
    }

    fn unanswered(&mut self, end: &str) -> Result<(), String> {
        if self.reserves_ahead {
            let head = self.log().head();
            self.reserve(head + 1)?;
        }
        self.store.schedule(Arm::Pass);
        self.store.schedule(lost(end));
        let forgotten = self.fault == Fault::PublicationForgotten;
        PLANT.set(forgotten.then_some(Plant::AbandonUnknown));
        let answer = self.answer();
        PLANT.set(None);
        let answer = answer?;
        if answer != Err(WriteRefused::Store(StoreError::Unknown)) {
            return Err(format!("publish {answer:?}"));
        }
        self.cover();
        self.stage = None;
        self.capture.finish();
        Ok(())
    }

    fn landed(&self) -> usize {
        let landed = self.store.release().into_iter();
        let committed = landed.filter(|outcome| matches!(outcome, Outcome::Committed(_)));
        committed.count()
    }

    fn commits(&mut self) -> Result<(), String> {
        named(&[("landing", self.landed() == 1)])
    }

    fn confirms(&mut self, end: &str) -> Result<(), String> {
        let held = read(&mut self.client);
        let answered = end == "answered";
        if answered && self.fault == Fault::SettlingWriteUnsent {
            return Ok(());
        }
        if !answered {
            self.store.schedule(lost(end));
        }
        let answer = confirm(&mut self.client, &mut self.possible, &held, self.own);
        let unknown = Err(WriteRefused::Store(StoreError::Unknown));
        let answer = answer.map(drop);
        if answer != if answered { Ok(()) } else { unknown } {
            return Err(format!("confirm {answer:?}"));
        }
        if !answered && self.fault == Fault::SettledWithNoAnswer {
            let tenure = (shard(), session_of(self.session));
            let named = held.value().checkpoint;
            self.possible = PossiblyNamed::new(tenure, self.layout, named).drained(true);
        }
        self.cover();
        named(&[("landing", !answered || self.landed() == 0)])
    }

    fn abandon(&mut self) -> Result<(), String> {
        let answer = self.answer()?;
        if answer != Err(WriteRefused::Superseded) {
            return Err(format!("publish {answer:?}"));
        }
        let stage = self.stage.take().ok_or("a pass with no stage")?;
        stage.abandon(&mut self.possible);
        self.capture.finish();
        Ok(())
    }

    fn loads(&mut self) -> Result<Load, String> {
        let record = self.record();
        let named = record.checkpoint.ok_or("a start with no checkpoint")?;
        let chain = record.ancestry.as_slice();
        let mut reader = SlotReader::new(
            Crc32c::detect(),
            &self.layout,
            shard(),
            (named, record.cut, chain),
            session_of(self.session + 1),
            (load_limits(3), &EngineBudget::unlimited()),
            routing(4),
        )
        .map_err(|refused| format!("load {refused:?}"))?;
        drive(&mut reader, &self.image, |_| 0);
        let slot = Inline::load(reader);
        if slot.damage.is_some() || slot.slot_withheld > 0 || slot.suffix.withheld > 0 {
            return Err("load of a damaged slot".into());
        }
        if let Some(hole) = slot.suffix.damage.first() {
            // The records behind the hole stand whole, so only this word keeps the start from taking what they left.
            if slot.installable() {
                return Err("load of a damaged suffix that installs".into());
            }
            self.live.clear();
            return Ok(Load::Damage(hole.lsn));
        }
        let entries = match slot.load() {
            GuardedLoad::Warm(entries) if slot.installable() => entries,
            _ => return Err("load that does not install".into()),
        };
        let put = |entry: &CaptureEntry| self.puts.iter().find(|put| captured(put) == *entry);
        let live: Option<BTreeSet<Entry>> =
            entries.iter().map(|entry| put(entry).cloned()).collect();
        self.live = live.ok_or("load of an entry that no PUT made")?;
        let end = chain.last().map_or(0, |last| last.end);
        let from = chain.last().map_or(0, |last| last.start.max(record.cut));
        let tails = slot.suffix.tails.iter().map(|hole| hole.lsn);
        let tail = tails.filter(|lsn| (from..end).contains(lsn)).min();
        Ok(tail.map_or(Load::Whole(end), Load::Tail))
    }

    fn starts(&mut self, road: &str) -> Result<(), String> {
        self.load = Some(self.loads()?);
        let held = read(&mut self.client);
        let bumped = match road {
            "restart" => self.client.bump(&held),
            "takeover" => (self.client).take_over(&held, self.own, Host::new(STANDBY).unwrap()),
            _ => return Err(format!("start on the road {road}")),
        };
        let bumped = bumped.map_err(|refused| format!("{road} {refused:?}"))?;
        let record = bumped.committed().value();
        self.own = Target::of(record);
        self.session += 1;
        let tenure = (shard(), session_of(self.session));
        let possible = PossiblyNamed::new(tenure, self.layout, record.checkpoint);
        self.possible = possible.drained(true);
        self.capture = Capture::default();
        self.log().require();
        self.words = JournalWords::default();
        (self.stage, self.out, self.shut) = (None, None, false);
        self.filling = None;
        Ok(())
    }

    fn raise(&mut self, end: i64) -> Result<(), String> {
        let held = read(&mut self.client);
        let last = held.value().ancestry.as_slice().last();
        let ends = (last.ok_or("raise of no suffix")?.session, end as u64);
        if self.fault == Fault::EndUnraised {
            return Ok(());
        }
        certify_predecessor(&mut self.client, &mut self.possible, (held, self.own), ends)
            .map(drop)
            .map_err(|refused| format!("raise {refused:?}"))
    }

    fn open(&mut self) -> Result<(), String> {
        let held = read(&mut self.client);
        let start = suffix_start(held.value());
        let suffix = Suffix {
            session: session_of(self.session),
            start,
            certified: start,
            end: start + 1,
        };
        if !self.log().place(start) {
            return Err("place".into());
        }
        let tenure = (&held, self.own);
        let reserved = reserve_unbound(&mut self.client, &mut self.possible, tenure, suffix);
        let reserved = reserved.map_err(|refused| format!("open {refused:?}"))?;
        let floor = settled_floor(&self.possible, reserved.value()).ok_or("unsettled floor")?;
        let (limits, layout) = (self.limits, self.layout);
        let identity = (Crc32c::detect(), shard());
        if !self.log().open(identity, (limits, &layout), suffix, floor) {
            return Err("open".into());
        }
        if self.possible.reuses() {
            self.log().turns();
        }
        Ok(())
    }
}

impl Driver {
    fn agree(&mut self, st: &State) -> Result<(), String> {
        if st.running() {
            self.journal(st)?;
            self.slots(st)?;
        }
        let loaded = self.load.take();
        let compared = [
            ("record", self.stands(st)),
            ("region", self.region(st)),
            ("load", loaded.is_none_or(|load| loads(load, st))),
            ("live", !st.running() || self.live == st.work.live),
        ];
        named(&compared)
    }

    fn journal(&mut self, st: &State) -> Result<(), String> {
        let shut = self.shut;
        let blocks = st.log.queue.len();
        let model = &st.log;
        let log = self.log();
        let answer = log.admits_fill(1);
        if !st.open() {
            let closed = answer == Err(SuffixRefusal::Closed);
            return named(&[("room", closed && !log.pending())]);
        }
        let full = matches!(
            answer,
            Err(SuffixRefusal::Exhausted | SuffixRefusal::Capacity)
        );
        named(&[
            ("capacity", log.capacity() as i64 == model.given),
            ("room", full == (model.top >= model.given)),
            ("turns", log.turning().is_some() == model.turns),
            ("head", log.head() as i64 == model.top),
            ("durable", log.durable() as i64 == model.durable),
            ("queue", log.queued() == (blocks, 0)),
            ("send", log.pending() == (st.sends() || shut)),
            ("resend", !(shut && st.sends())),
        ])?;
        self.sent(st)
    }

    fn sent(&self, st: &State) -> Result<(), String> {
        for Attempt { of, .. } in &st.disk.flying {
            if of.place.area != "block" || of.data.kind == "torn" {
                continue;
            }
            let (unit, bytes) = self.attempt(of).ok_or("send")?;
            let first = &self.attempts[&(of.data.session, of.data.n)][0].1;
            named(&[
                (
                    "destination",
                    *unit == self.layout.units - J + of.place.at as u64,
                ),
                ("attempt", bytes == first),
                ("block", reads(&bytes[..], &of.data)),
            ])?;
        }
        Ok(())
    }

    fn slots(&mut self, st: &State) -> Result<(), String> {
        let slots = |slots: &[u32]| -> BTreeSet<i64> {
            let slots = slots.iter().map(|&slot| i64::from(slot) + 1);
            slots.filter(|slot| *slot <= SLOTS).collect()
        };
        let free: Vec<u32> = self.possible.free_slot().into_iter().collect();
        let stage = self.stage.as_ref().map(|stage| {
            let admitted = self.possible.admits(stage);
            (i64::from(stage.slot()) + 1, admitted)
        });
        let pass = st.work.pass.slot;
        let pass = st.passes().then(|| (pass, st.reuses(pass)));
        let record = *read(&mut self.client).value();
        let floor = settled_floor(&self.possible, &record);
        let answered = st.work.possible.len() == 1;
        named(&[
            (
                "possible",
                slots(&self.possible.slots()) == st.work.possible,
            ),
            ("free", slots(&free) == st.free()),
            ("admitted", stage == pass),
            ("settled", floor == answered.then_some(st.log.cut as u64)),
        ])
    }

    fn stands(&mut self, st: &State) -> bool {
        let record = self.record();
        let Named {
            slot,
            n,
            session,
            cut,
        } = st.store.named;
        let named = usize::try_from(n - 1).ok();
        let named = named.and_then(|at| self.stages.get(at)).copied();
        let of = |named: NamedCheckpoint| (i64::from(named.slot) + 1, named.session);
        let mut chain = from_the_cut(record.ancestry.as_slice(), record.cut);
        let own = session_of(st.owner.session);
        let unwritten = |last: &Suffix| {
            (last.session, last.start, last.end) == (own, st.log.top as u64, last.start + 1)
        };
        if st.store.recorded && chain.last().is_some_and(unwritten) {
            chain.pop();
        }
        record.checkpoint == named
            && named.map(of) == Some((slot, session_of(session)))
            && record.cut as i64 == cut
            && chain == st.suffixes()
    }

    fn region(&mut self, st: &State) -> bool {
        let first = self.layout.units - J;
        (0..J).all(|at| {
            let place = Place {
                area: "block".into(),
                at: at as i64,
                part: 1,
            };
            let Some(stored) = st.disk.medium.get(&place) else {
                return false;
            };
            let whole = self.attempts.get(&(stored.session, stored.n));
            let whole = whole.and_then(|attempts| attempts.first()).cloned();
            let bytes = &*self.unit(first + at);
            match stored.kind.as_str() {
                "" => bytes.iter().all(|&byte| byte == UNWRITTEN),
                "torn" => whole.is_some_and(|(_, whole)| torn(&whole)[..] == *bytes),
                _ => reads(bytes, stored),
            }
        })
    }

    fn act(&mut self, step: (&str, &[&str]), picks: &Value, st: &State) -> Result<(), String> {
        let number = |text: &str| text.parse::<i64>().map_err(|_| "recipe".to_string());
        match step {
            ("startFill", [unit, key, version]) => {
                self.fill((number(unit)?, number(key)?, number(version)?));
                named(&[("fill", self.filling.as_ref() == Some(&st.work.filling))])
            }
            ("succeeds", ["payload", _]) | ("hides", ["block", _]) | ("ends", []) => Ok(()),
            ("insert", []) => self.insert(),
            ("remove", ["e"]) => self.remove(&pick(picks, "e")?),
            ("sendNext" | "resends", []) => self.send(),
            ("lands", ["block", _, _]) => self.lands(&pick(picks, "a")?),
            ("succeeds", ["block", _]) => self.block_succeeds(),
            ("fails", ["block", _, end, _]) => self.block_fails(end),
            ("startPass", [slot, _]) => self.start_pass(number(slot)?),
            ("succeeds", ["slot", part]) => self.part_lands(number(part)?),
            ("fails", ["slot", part, ..]) => self.part_fails(number(part)?),
            ("publish", ["answered"]) => self.publish(),
            ("publish", [end @ ("taken" | "open")]) => self.unanswered(end),
            ("commits", []) => self.commits(),
            ("confirms", [end @ ("answered" | "taken" | "open")]) => self.confirms(end),
            ("abandonPass", []) => self.abandon(),
            ("starts", [road]) => self.starts(road),
            ("raises", []) => self.raise(st.work.loaded_end),
            ("opens", []) => self.open(),
            _ => Err("recipe".into()),
        }
    }
}

fn named(compared: &[(&str, bool)]) -> Result<(), String> {
    let differs = compared.iter().find(|(_, agrees)| !agrees);
    differs.map_or(Ok(()), |(name, _)| Err((*name).into()))
}

fn lost(end: &str) -> Arm {
    match end {
        "taken" => Arm::Timeout { commit: true },
        _ => Arm::Hold,
    }
}

fn records_ahead_of_an_answer(recipe: &[Value]) -> bool {
    let steps = recipe.iter().filter_map(Value::as_str);
    let mut steps =
        steps.take_while(|step| !["ends", "confirms"].iter().any(|end| step.contains(end)));
    steps.any(|step| step.contains("insert") || step.contains("remove"))
}

fn loads(load: Load, st: &State) -> bool {
    match load {
        Load::Damage(_) => st.owner.phase == "held",
        Load::Whole(end) | Load::Tail(end) => {
            st.owner.phase == "closed" && end as i64 == st.work.loaded_end
        }
    }
}

fn pick<T: serde::de::DeserializeOwned>(picks: &Value, name: &str) -> Result<T, String> {
    let pick = Some(&picks[name]).filter(|pick| pick["tag"] == "Some");
    let pick = pick.map(|pick| serde_json::from_value(pick["value"].clone()));
    pick.and_then(Result::ok).ok_or_else(|| "pick".into())
}

fn called(trace: &Trace, i: usize) -> Option<(&str, Vec<&str>)> {
    let action = trace.states[i]["mbt::actionTaken"].as_str()?;
    let (ahead, behind) = trace.meta["recipe"][i - 1].as_str()?.rsplit_once(action)?;
    if !(ahead.is_empty() || ahead.ends_with(' ')) {
        return None;
    }
    let arguments = behind.strip_prefix('(').map(|rest| rest.split(')').next());
    let arguments = arguments.flatten().map_or(Vec::new(), |rest| {
        let words = rest.split(", ");
        words.map(|word| word.trim_matches('"')).collect()
    });
    Some((action, arguments))
}

#[derive(Debug, Default)]
struct Replayed {
    taken: BTreeMap<String, usize>,
    loads: Vec<(usize, Load)>,
    landed: Vec<(i64, String)>,
}

fn replay(json: &str, fault: Fault) -> Result<Replayed, String> {
    let trace = opened::<i64>(json, MODEL, "displaced")?;
    let recipe = trace.meta["recipe"].as_array();
    let recipe = recipe.filter(|steps| steps.len() + 1 == trace.states.len());
    let recipe = recipe.ok_or("fixture recipe")?;
    let queue = trace.meta["constants"].as_str().and_then(|bound| {
        let (_, behind) = bound.split_once("QUEUE = ")?;
        behind.split(',').next()?.parse().ok()
    });
    let mut driver = Driver::new(fault, queue.ok_or("fixture queue")?)?;
    let mut replayed = Replayed::default();
    for i in 0..trace.states.len() {
        let mut state = || -> Result<(), String> {
            let st = State::read(&trace, i)?;
            if i > 0 {
                let (action, arguments) = called(&trace, i).ok_or("recipe")?;
                let picks = &trace.states[i]["mbt::nondetPicks"];
                driver.reserves_ahead = records_ahead_of_an_answer(&recipe[i..]);
                driver.act((action, &arguments), picks, &st)?;
                *replayed.taken.entry(action.into()).or_default() += 1;
                replayed.loads.extend(driver.load.map(|load| (i, load)));
                if action == "lands" {
                    let landed: Attempt = pick(picks, "a")?;
                    replayed.landed.push((landed.of.send, landed.of.data.kind));
                }
            }
            driver.agree(&st)
        };
        state().map_err(|error| format!("state {i}: {error}"))?;
    }
    Ok(replayed)
}

fn trace(name: &str) -> &'static str {
    let found = FIXTURES.iter().find(|(trace, _)| *trace == name);
    found.unwrap().1
}

type Edit = fn(&mut Value);

fn altered(name: &str, state: usize, edit: Edit) -> String {
    let json = edited(trace(name), |trace| {
        let state = trace["states"][state].as_object_mut().unwrap();
        let own = |name: &String| {
            name.split_once(MODULE)
                .map(|(_, own)| (name.clone(), own.into()))
        };
        let names: Vec<(String, String)> = state.keys().filter_map(own).collect();
        let mut variables = serde_json::Map::new();
        for (name, own) in &names {
            variables.insert(own.clone(), state[name].take());
        }
        let mut variables = Value::Object(variables);
        edit(&mut variables);
        for (name, own) in names {
            state[&name] = variables[own.as_str()].take();
        }
    });
    replay(&json, Fault::None).unwrap_err()
}

#[test]
fn committed_displaced_traces_replay() {
    let mut taken: BTreeMap<String, usize> = BTreeMap::new();
    let (mut loads, mut landed) = (Vec::new(), Vec::new());
    for (name, json) in FIXTURES {
        let replayed = replay(json, Fault::None);
        let replayed = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        for (action, count) in replayed.taken {
            *taken.entry(action).or_default() += count;
        }
        loads.extend(
            replayed
                .loads
                .into_iter()
                .map(|(at, load)| (name, at, load)),
        );
        landed.extend(
            replayed
                .landed
                .into_iter()
                .map(|(send, kind)| (name, send, kind)),
        );
    }
    let taken: Vec<(&str, usize)> = taken.iter().map(|(name, n)| (name.as_str(), *n)).collect();
    assert_eq!(taken, TAKEN);
    assert_eq!(
        loads,
        [
            ("room-at-the-late-success", 16, Load::Whole(3)),
            ("resend-beside-its-first-attempt", 14, Load::Whole(2)),
            ("no-resend-behind-a-made-up-end", 10, Load::Tail(0)),
            ("slot-behind-an-unanswered-publication", 10, Load::Whole(0)),
            ("slot-behind-the-write-that-settles", 17, Load::Whole(0)),
            (
                "slot-of-a-publication-that-can-land-no-more",
                15,
                Load::Whole(0)
            ),
            ("writes-with-no-answer-settle-nothing", 18, Load::Whole(0)),
            (
                "granted-room-behind-the-bad-end-of-an-earlier-block",
                18,
                Load::Whole(3)
            ),
            (
                "granted-room-behind-the-bad-end-of-a-slot",
                19,
                Load::Whole(3)
            ),
            (
                "granted-room-over-an-earlier-tenure-s-place",
                6,
                Load::Whole(1)
            ),
            (
                "granted-room-over-an-earlier-tenure-s-place",
                32,
                Load::Whole(5)
            ),
            ("bound-and-roll", 14, Load::Whole(0)),
            ("block-again-behind-a-takeover", 9, Load::Whole(0)),
            ("hole-ahead-of-a-whole-block", 20, Load::Damage(2)),
            ("hole-at-the-tail", 18, Load::Tail(2)),
        ]
    );
    let landed: Vec<_> = landed
        .iter()
        .map(|(name, send, kind)| (*name, *send, kind.as_str()))
        .collect();
    assert_eq!(
        landed,
        [
            ("resend-beside-its-first-attempt", 1, "ins"),
            ("no-resend-behind-a-made-up-end", 1, "torn"),
            ("hole-ahead-of-a-whole-block", 1, "ins"),
            ("hole-at-the-tail", 1, "ins"),
        ]
    );
    let model = std::str::from_utf8(MODEL).unwrap().lines();
    let actions = model.filter_map(|line| line.trim_start().strip_prefix("action "));
    let actions = actions.filter_map(|line| line.split(['(', ':', ' ']).next());
    let known = TAKEN.map(|(action, _)| action).into_iter().chain(LEFT);
    assert_eq!(BTreeSet::from_iter(actions), BTreeSet::from_iter(known));
}

#[test]
fn a_driver_that_breaks_one_rule_fails_at_the_state_that_shows_it() {
    for (name, fault, error) in [
        (
            "room-at-the-late-success",
            Fault::RoomOnTheCutAlone,
            "state 7: capacity",
        ),
        ("bound-and-roll", Fault::BadEndUntold, "state 4: turns"),
        (
            "slot-behind-a-bad-end",
            Fault::SetUntold,
            "state 11: admitted",
        ),
        (
            "resend-beside-its-first-attempt",
            Fault::ResendAltered,
            "state 8: attempt",
        ),
        (
            "no-resend-behind-a-made-up-end",
            Fault::ResendBehindAnyEnd,
            "state 7: send",
        ),
        (
            "room-at-the-late-success",
            Fault::BlockUnlanded,
            "state 8: region",
        ),
        (
            "hole-at-the-tail",
            Fault::AttemptUnlanded,
            "state 16: region",
        ),
        (
            "granted-room-over-an-earlier-tenure-s-place",
            Fault::EndUnraised,
            "state 7: record",
        ),
        (
            "slot-behind-an-unanswered-publication",
            Fault::PublicationForgotten,
            "state 8: possible",
        ),
        (
            "writes-with-no-answer-settle-nothing",
            Fault::SettledWithNoAnswer,
            "state 9: possible",
        ),
        (
            "slot-behind-the-write-that-settles",
            Fault::SettlingWriteUnsent,
            "state 10: capacity",
        ),
    ] {
        assert_eq!(replay(trace(name), fault).unwrap_err(), error, "{fault:?}");
    }
}

#[test]
fn an_altered_displaced_trace_fails_at_the_state_and_the_quantity_it_changes() {
    let (room, slot) = ("room-at-the-late-success", "slot-behind-a-bad-end");
    let shut = "no-resend-behind-a-made-up-end";
    let over = "block-again-behind-a-takeover";
    let rows: [(&str, usize, &str, Edit); 25] = [
        (room, 8, "capacity", |v| v["log"]["given"] = json!(2)),
        (room, 0, "room", |v| v["owner"]["phase"] = "closed".into()),
        (room, 16, "capacity", |v| {
            v["owner"]["phase"] = "open".into()
        }),
        (slot, 11, "turns", |v| v["log"]["turns"] = true.into()),
        (room, 0, "head", |v| v["log"]["top"] = json!(1)),
        (room, 8, "durable", |v| v["log"]["durable"] = json!(0)),
        (room, 3, "queue", |v| v["log"]["queue"] = json!([])),
        (room, 3, "send", |v| v["log"]["again"] = true.into()),
        (shut, 7, "resend", |v| v["log"]["again"] = true.into()),
        (room, 3, "send", |v| {
            v["disk"]["flying"]["#set"][0]["of"]["send"] = json!(2);
        }),
        (room, 3, "block", |v| {
            v["disk"]["flying"]["#set"][0]["of"]["data"]["entry"]["version"] = json!(2);
        }),
        (over, 3, "destination", |v| {
            v["disk"]["flying"]["#set"][0]["of"]["place"]["at"] = json!(1);
        }),
        (room, 3, "possible", |v| {
            v["work"]["possible"] = json!({ "#set": [2] });
        }),
        (slot, 12, "free", |v| {
            v["work"]["wrote"] = json!({ "#set": [2] });
        }),
        (slot, 11, "admitted", |v| {
            v["work"]["wrote"] = json!({ "#set": [2] });
        }),
        (room, 7, "settled", |v| v["log"]["cut"] = json!(0)),
        (room, 7, "record", |v| v["store"]["named"]["n"] = json!(1)),
        (room, 7, "record", |v| v["store"]["named"]["cut"] = json!(0)),
        (room, 9, "record", |v| v["store"]["certified"] = json!(2)),
        (room, 16, "record", |v| v["store"]["chain"] = json!([])),
        (room, 8, "region", |v| {
            v["disk"]["medium"]["#map"][0][1]["n"] = json!(2);
        }),
        (room, 16, "load", |v| v["work"]["loadedEnd"] = json!(2)),
        (room, 16, "load", |v| v["owner"]["phase"] = "held".into()),
        (room, 9, "live", |v| {
            v["work"]["live"] = json!({ "#set": [v["work"]["filling"].clone()] });
        }),
        (room, 1, "fill", |v| {
            v["work"]["filling"]["version"] = json!(2);
        }),
    ];
    let failed = rows.map(|(name, state, _, edit)| (name, altered(name, state, edit)));
    let named = rows.map(|(name, state, of, _)| (name, format!("state {state}: {of}")));
    assert_eq!(failed, named);
}

#[test]
fn a_displaced_trace_of_another_model_or_recipe_is_refused() {
    let rows: [(&str, Edit); 7] = [
        ("fixture model digest", |trace| {
            trace["#meta"]["displaced"]["model_sha256"] = "0".repeat(64).into();
        }),
        ("fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        ("fixture recipe", |trace| {
            let recipe = &mut trace["#meta"]["displaced"]["recipe"];
            recipe.as_array_mut().unwrap().pop();
        }),
        ("fixture queue", |trace| {
            trace["#meta"]["displaced"]["constants"] = "J = 2".into();
        }),
        ("state 1: recipe", |trace| {
            trace["states"][1]["mbt::actionTaken"] = "insert".into();
        }),
        ("state 4: stage in slot 1", |trace| {
            trace["#meta"]["displaced"]["recipe"][3] = "startPass(1, log.top)".into();
        }),
        ("state 9: pick", |trace| {
            trace["states"][9]["mbt::nondetPicks"]["e"]["tag"] = "None".into();
        }),
    ];
    for (error, edit) in rows {
        let json = edited(trace("room-at-the-late-success"), edit);
        assert_eq!(replay(&json, Fault::None).unwrap_err(), error);
    }
}

#[test]
#[ignore = "generated displaced traces; the quint lane runs it with Quint on PATH"]
fn generated_displaced_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let made = ReplayScratch::tool("displaced", "displaced_fixtures", &[]);
    let mut actions = 0;
    for (name, committed) in FIXTURES {
        let generated = made.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let replayed = replay(&generated, Fault::None);
        let replayed = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        actions += replayed.taken.values().sum::<usize>();
    }
    println!(
        "core replay: traces={} actions={actions} agreement=all",
        FIXTURES.len()
    );
}
