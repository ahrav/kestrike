//! The tests replay suffix-model traces against the simulated device and the shard's stored record.
//!
//! A split record's block is filled with REMOVEs of identities whose versions no trace holds. They change no compared
//! membership and no lookup, so they are no step of the model.
//!
//! Two traces end where the code leaves the model ([`DEPARTS`]). In each a REMOVE lands in a block at or above an
//! end that a later session closed, and the model's later load installs the removed entry again: its rule
//! `ClosedEndExact` of `quint/suffix.qnt`, under which a later load takes from a closed suffix what the load that
//! established the end took, is one the code no longer follows above a closed end. The code counts a whole removal
//! there (CLOSED-TAIL of `storage::recovery::delta_replay`), so in these two histories it keeps the model's
//! `NoResurrection` where the model's own load does not. The code loads less than the model here and never more:
//! the one entry it leaves out is the one that the whole REMOVE names.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value;

use crate::failover::flip::plant::{BREAK, Break};
use crate::failover::records::{ShardRecord, Suffix};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{Card, Reservation, a_holds_c_registered};
use crate::host::HostGate;
use crate::host::fallback::reach_tests::Host;
use crate::host::fallback::tests::{commits, owner};
use crate::host::fallback::{Fallback, fall_back};
use crate::host::renewal::Renewal;
use crate::storage::capture_replay_tests::{int, parsed};
use crate::storage::checkpoint::tests::{open_loaded, open_loaded_under_refused_bounds, tenure_of};
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, WriteRefused, certify, publish,
    reserve_unbound,
};
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::Media;
use crate::storage::extent::ExtentLocator;
use crate::storage::keyops_replay_tests::altered;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::{self, Cause, Record, identity_of};
use crate::storage::recovery::delta_tests::{packed_at, renamed};
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::recovery::{Capture, CaptureEntry, CaptureEpoch, SideCap};
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Key, Read, Refusal, StoreError};
use crate::storage::store_tests::{client, shard};
use crate::storage::suffix_replay_tests::{
    Block, Kind, Mutation, declared, first_module, run, state,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    EngineBudget, IO_UNIT, LoadCause, LoadRefusal, LoadedEnds, MetadataOutcome, Readiness,
    ServingAuthority, Storage,
};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::warm_sim::{
    REPLAY_PLANT, ReplayPlant, SUFFIX_LIMITS, attach_successor, block_unit, layout, object_key,
    predecessor_session, prefix, regioned, shard_store, storage, tenure_a_with, tick,
};

const RUNS: [(&str, usize); 26] = [
    ("tombLost", 1),
    ("replaceOther", 1),
    ("replaceWhole", 1),
    ("removeLostInsertRetained", 1),
    ("splitCut", 1),
    ("midRegion", 1),
    ("chainABC", 2),
    ("ringReuse", 2),
    ("wrapRefused", 1),
    ("sameLevelDamage", 1),
    ("frontierBehindHole", 1),
    ("crossLevelDamage", 2),
    ("exhaustedSuccessor", 1),
    ("staleUnit", 2),
    ("damagedTombReused", 3),
    ("splitTombFirstDamaged", 1),
    ("splitTombLastDamaged", 1),
    ("removedAgain", 2),
    ("stopBetweenWrites", 2),
    ("splitAtClosedEnd", 2),
    ("damageBelowClosedEnd", 2),
    ("landBeforeRaise", 2),
    ("wholeBehindDamage", 1),
    ("damagedTail", 1),
    ("refillTombLanded", 1),
    ("refillNeitherLanded", 1),
];
/// The runs whose successor drops a damaged history and whose next tenure opens cold, each to its last state.
const DROPS: [(&str, usize); 2] = [(REMOVED, 1), ("coldFallback", 1)];
/// The runs that the code leaves, each with its last state, a recovery at which the replay ends on the installed
/// entries: the load there counts a removal above a closed end, which the model's load leaves out.
const DEPARTS: [(&str, usize); 2] = [("removedAgain", 14), ("landBeforeRaise", 12)];
const REMOVED: &str = "coldFallbackRemovedKey";
const BLOCKS: u64 = 4;
const RESERVE: u64 = 3;
const KEYS: [u8; 2] = [1, 2];

#[derive(Debug, Clone, serde::Deserialize)]
struct Recorded {
    session: u64,
    start: u64,
    certified: u64,
    end: u64,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    session: u64,
    live: Vec<Mutation>,
    ever: Vec<Mutation>,
    lsn_head: u64,
    open: Vec<Mutation>,
    reserved: u64,
    capacity: u64,
    start: u64,
    region: BTreeMap<String, Block>,
    pending: Vec<Block>,
    certified: u64,
    chain: Vec<Recorded>,
    owed: u64,
    cut: u64,
    base: Vec<Mutation>,
    named: bool,
    phase: String,
    recovered: Vec<Mutation>,
    damage: bool,
    ev: String,
}

impl State {
    fn history(&self) -> Vec<Recorded> {
        let own = (self.named && self.start < self.reserved).then_some(Recorded {
            session: self.session,
            start: self.start,
            certified: self.certified,
            end: self.reserved,
        });
        self.chain.iter().cloned().chain(own).collect()
    }

    fn reserve(&self) -> u64 {
        RESERVE.min(self.capacity - self.start).max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    NoEnds,
    EndPastHole,
    EndAtWrite,
    LateBlockLost,
    /// The closed log is placed at the dropped suffix's end behind the cold open.
    PlacesDroppedEnd,
}

struct World {
    driver: Driver,
    media: Media,
    records: Shared,
    reservation: Rc<RefCell<Reservation>>,
    template: CaptureEntry,
    entries: BTreeMap<u64, CaptureEntry>,
    sessions: BTreeMap<u64, u64>,
    sealed: BTreeMap<i64, Vec<u8>>,
    sequence: u64,
    captures: u32,
    /// What `fall_back` left behind, from the trace's `fallBack` on.
    dropped: Option<Dropped>,
}

struct Dropped {
    /// The reserved end of the dropped session, where the model starts the tenures behind it.
    end: u64,
    /// The units of the slot that the record no longer names and those of the intact blocks, as they stood ahead of the
    /// drop.
    units: Vec<(u64, Vec<u8>)>,
}

type Opened = Result<(Read<ShardRecord>, bool), WriteRefused>;

fn bounds(step: u64) -> SuffixBounds {
    SuffixBounds {
        limits: SUFFIX_LIMITS,
        step,
        margin: 1,
    }
}

impl World {
    fn new(driver: Driver) -> Self {
        let a = tenure_a_with(1, |n| vec![n; 44]);
        let mut possible = PossiblyNamed::new((shard(), a.named.session), layout(), None);
        let mut world = Self {
            driver,
            media: a.media,
            records: Shared::new(),
            reservation: a_holds_c_registered(),
            template: a.entries[0].clone(),
            entries: BTreeMap::new(),
            sessions: BTreeMap::new(),
            sealed: BTreeMap::new(),
            sequence: 0,
            captures: 9,
            dropped: None,
        };
        let staged = world.staged(&mut possible, predecessor_session().get(), &[]);
        world.records = shard_store(staged.named(), false);
        world
    }

    fn staged(
        &mut self,
        possible: &mut PossiblyNamed,
        session: u64,
        entries: &[CaptureEntry],
    ) -> StagedCheckpoint {
        self.captures += 1;
        let checkpoint = Checkpoint {
            shard: shard(),
            session,
            capture: self.captures,
        };
        let mut staged = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            possible,
            (checkpoint, entries),
            &EngineBudget::unlimited(),
        )
        .expect("premise: the checkpoint encodes");
        let units = staged.units().to_vec();
        for (at, bytes) in (0..).zip(&units) {
            let unit = layout().prefix_unit(staged.slot(), at).unwrap();
            self.unit(unit).copy_from_slice(&bytes[..]);
            staged.wrote(at);
            staged.read_back((staged.slot(), at), bytes);
        }
        staged
    }

    fn unit(&self, unit: u64) -> std::cell::RefMut<'_, [u8]> {
        let start = unit as usize * IO_UNIT;
        std::cell::RefMut::map(self.media.borrow_mut(), |media| {
            &mut media[start..start + IO_UNIT]
        })
    }

    fn block(&self, lsn: i64) -> std::cell::RefMut<'_, [u8]> {
        self.unit(u64::from(block_unit(lsn as u64)))
    }

    /// Reads the blocks of the stored chain's last suffix from the medium: its session and the first LSN whose block
    /// does not open.
    fn first_hole(&self) -> (u64, u64) {
        let record = *self.held().0.value();
        let last = *record.ancestry.as_slice().last().expect("premise: a chain");
        let opens = |&lsn: &u64| {
            let expected = delta::Block {
                shard: shard(),
                session: last.session,
                lsn,
            };
            let mut unit = self.block(lsn as i64).to_vec();
            let (crc, write) = (Crc32c::detect(), BlockWrite::Atomic);
            delta::open(crc, write, expected, last.session, &mut unit, Vec::new()).is_ok()
        };
        let hole = (last.start..last.end).find(|lsn| !opens(lsn));
        (last.session, hole.unwrap_or(last.end))
    }

    fn held(&self) -> (Read<ShardRecord>, Target, PossiblyNamed) {
        let read = client(&self.records)
            .read::<ShardRecord>(Key::Shard(shard()))
            .expect("premise: the record reads");
        let record = *read.value();
        let session =
            crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
        let possible = PossiblyNamed::new((shard(), session), layout(), record.checkpoint);
        (read, Target::of(&record), possible)
    }

    fn agree(&self, st: &State) -> Result<(), String> {
        let record = *self.held().0.value();
        if record.checkpoint.is_some() != st.named {
            return Err("checkpoint name".into());
        }
        // A drop leaves the floor of required history at the reserved end in the model and writes the cut 0 in the code.
        let agrees = match &self.dropped {
            Some(dropped) if !st.named => {
                (record.cut, st.cut, st.start) == (0, dropped.end, dropped.end)
            }
            _ => record.cut == st.cut,
        };
        if !agrees {
            return Err("cut".into());
        }
        if !st.named && !st.base.is_empty() {
            return Err("base".into());
        }
        let session = |session: &u64| self.sessions.get(session).copied();
        let model: Vec<_> = (st.history().iter())
            .map(|s| (session(&s.session), s.start, s.certified, s.end))
            .collect();
        let stored: Vec<_> = (record.ancestry.as_slice().iter())
            .map(|s| (Some(s.session), s.start, s.certified, s.end))
            .collect();
        match stored == model {
            true => Ok(()),
            false => Err("ancestry".into()),
        }
    }

    fn entered(&mut self, st: &State) {
        for m in &st.ever {
            let session = self.sessions[&st.session];
            let unit = ExtentLocator::new(m.unit, 1).unwrap().bits();
            self.entries.entry(m.id).or_insert_with(|| CaptureEntry {
                key: object_key(m.key),
                allocation: m.id << 32 | 1,
                session,
                version: m.id,
                extents: vec![unit],
                ..self.template.clone()
            });
        }
    }

    fn record(&self, m: &Mutation) -> Record {
        let new = || self.entries[&m.id].clone();
        let old = || identity_of(&self.entries[&m.old]);
        let cause = Cause::Evict;
        match m.kind {
            Kind::Ins => Record::Insert(new()),
            Kind::Rem => Record::Remove {
                identity: old(),
                cause,
            },
            Kind::Rep => Record::Replace {
                old: old(),
                cause,
                new: new(),
            },
        }
    }

    fn sealed(&mut self, before: &State, after: &State) {
        let m = &before.open[0];
        let mut records = vec![self.record(m)];
        let first = delta::Block {
            shard: shard(),
            session: self.sessions[&before.session],
            lsn: before.lsn_head,
        };
        let wanted = (after.lsn_head - before.lsn_head) as usize;
        let mut blocks = packed_at(first, (self.sequence..).zip(&records));
        while blocks.len() < wanted {
            let mut stranger = identity_of(&self.template);
            stranger.version = 1000 + records.len() as u64;
            let cause = Cause::Evict;
            let identity = stranger;
            records.insert(0, Record::Remove { identity, cause });
            blocks = packed_at(first, (self.sequence..).zip(&records));
        }
        self.sequence += records.len() as u64;
        for (lsn, bytes) in (before.lsn_head as i64..).zip(blocks) {
            self.sealed.insert(lsn, bytes.to_vec());
        }
    }

    fn landed(&self, before: &State, after: &State) {
        let lands = |b: &&Block| after.pending.iter().all(|kept| kept.lsn != b.lsn);
        for b in before.pending.iter().filter(lands) {
            let on_unit = after.region.values().find(|on| on.lsn == b.lsn);
            let command = on_unit.map_or(b.command, |on| on.command);
            let block = delta::Block {
                shard: shard(),
                session: self.sessions[&b.session],
                lsn: b.lsn as u64,
            };
            let unit = renamed(block, command as u64, &self.sealed[&b.lsn]);
            self.block(b.lsn).copy_from_slice(&unit[..]);
        }
    }

    fn damaged(&self, before: &State, after: &State) {
        for (at, b) in &after.region {
            if b.damaged && !before.region[at].damaged {
                self.block(b.lsn)[IO_UNIT / 2] ^= 1;
            }
        }
    }

    fn publishes(&mut self, after: &State) -> Result<(), String> {
        let (read, own, mut possible) = self.held();
        let entries: Vec<_> = after
            .live
            .iter()
            .map(|m| self.entries[&m.id].clone())
            .collect();
        let session = self.sessions[&after.session];
        let mut staged = self.staged(&mut possible, session, &entries);
        let mut pass = Capture::at_counter(u64::from(self.captures) - 1);
        assert!(pass.suffix.place(after.lsn_head));
        let epoch = CaptureEpoch::default();
        let cap = SideCap {
            entries: 1,
            words: 1,
        };
        pass.start((1, epoch), 1, 0, 1, true, cap).unwrap();
        pass.advance(1).unwrap();
        let proof = pass.intact((shard(), session), epoch).unwrap();
        let known = read.value().checkpoint;
        let published = publish(
            &mut client(&self.records),
            &mut possible,
            &read,
            (own, known),
            (&proof, epoch),
            &mut staged,
        );
        published.map(drop).map_err(|e| format!("publish {e:?}"))
    }

    fn opens(&self, storage: &Storage<TestPlatform>, ends: &LoadedEnds, step: u64) -> Opened {
        let (read, own, mut possible) = self.held();
        let bounds = bounds(step);
        let mut client = client(&self.records);
        let held = (read, own);
        open_loaded_under_refused_bounds(&mut client, &mut possible, held, (storage, ends), bounds)
            .0
    }

    /// The store lane's open over a record that names no checkpoint: it asks the store nothing and leaves the log
    /// closed and unplaced. The model gives the tenure its range at once. The slot that the drop left unnamed and the
    /// intact blocks stand on the medium behind it.
    fn unopened(
        &self,
        storage: &Storage<TestPlatform>,
        ends: &LoadedEnds,
        st: &State,
    ) -> Result<(), String> {
        let (read, own, mut possible) = self.held();
        let asked = self.records.0.borrow().asked();
        let (mut client, bounds) = (client(&self.records), bounds(st.reserve()));
        let held = (read.clone(), own);
        let opened = open_loaded(&mut client, &mut possible, held, (storage, ends), bounds).0;
        let unread = self.records.0.borrow().asked() == asked;
        if !unread || opened != Ok((read, false)) {
            return Err(format!("open of an unnamed record {opened:?}"));
        }
        // A log that took no place holds an empty range at 0, where the code starts the tenure's first suffix.
        let dropped = self.dropped.as_ref().expect("premise: a drop");
        let range = |log: &mut SuffixLog| {
            if self.driver == Driver::PlacesDroppedEnd {
                assert!(log.place(dropped.end), "premise: a log that never opened");
            }
            let own = log.recorded();
            (log.is_open(), own.start, own.end)
        };
        let log = storage.with_suffix(range);
        if log != Ok((false, 0, 0)) {
            return Err(format!("log behind a cold open {log:?}"));
        }
        if (st.start, st.reserved) != (dropped.end, dropped.end + RESERVE) {
            return Err("cold range".into());
        }
        let stands = |(unit, bytes): &(u64, Vec<u8>)| self.unit(*unit)[..] == bytes[..];
        assert!(
            dropped.units.iter().all(stands),
            "premise: the dropped slot and the intact blocks stand on the medium"
        );
        self.resident(storage, &st.live)
    }

    /// The successor whose warm load refuses the damaged history: one restart, one bring-up and one `fall_back`
    /// over what the bring-up handed out, which drops the checkpoint that load was given by one write of the record.
    fn falls_back(&mut self, before: &State, st: &State) -> Result<(), String> {
        let record = *self.held().0.value();
        let named = record.checkpoint.expect("premise: a named checkpoint");
        let slot = (0..named.units).map(|at| layout().prefix_unit(named.slot, at).unwrap());
        let intact = (before.region.values()).filter(|b| b.lsn >= 0 && !b.damaged);
        // Each of these blocks lands under the command of its own LSN, so its unit holds the sealed bytes as they are.
        let landed =
            |b: &Block| b.command == b.lsn && self.block(b.lsn)[..] == self.sealed[&b.lsn][..];
        if !intact.clone().all(landed) {
            return Err("intact blocks ahead of the drop".into());
        }
        let blocks = intact.map(|b| u64::from(block_unit(b.lsn as u64)));
        let units = slot.chain(blocks);
        self.dropped = Some(Dropped {
            end: before.reserved,
            units: units.map(|unit| (unit, self.unit(unit).to_vec())).collect(),
        });
        let fenced = ShardRecord {
            attempts: record.attempts + 1,
            ..record
        };
        let storage = storage(1);
        let world = (&self.records, &self.reservation, &self.media);
        let written = || (self.records.0.borrow().asked(), commits(&self.records));
        let fallen = Host::over(world, &storage).run(|brought, read, _, given| {
            let Err(unbrought) = brought else {
                return Err("a load over damage that went live".to_owned());
            };
            if *read.value() != fenced || st.session != before.session + 2 {
                return Err("session".into());
            }
            let refused = owner(unbrought);
            let outcome = refused.volume_metadata_outcome();
            let warm = refused.recovery_report().warm;
            let load = (outcome, warm.cause, warm.suffix_damage);
            let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
            if load != (stale, Some(LoadCause::Saved), 1) {
                return Err(format!("load {load:?}"));
            }
            self.resident(&storage, &st.live)?;
            let (asked, committed) = written();
            let mut client = client(&self.records);
            let recovery = &mut { RecoveryStatus::NO_ATTEMPT };
            let gate = HostGate::qualified();
            let fallen = fall_back(&gate, unbrought, &mut client, given, recovery);
            match written() == (asked + 1, committed + 1) {
                true => Ok(fallen),
                false => Err("store requests of a drop".into()),
            }
        })?;
        let phase = match fallen {
            Fallback::Dropped(_) => "dropped",
            _ => "refused",
        };
        if st.phase != phase {
            return Err(format!("phase {phase}"));
        }
        // The caller compares the three fields that a drop clears.
        let stored = *self.held().0.value();
        let kept = ShardRecord {
            checkpoint: stored.checkpoint,
            cut: stored.cut,
            ancestry: stored.ancestry,
            ..fenced
        };
        match stored == kept {
            true => Ok(()),
            false => Err("record of a drop".into()),
        }
    }

    fn recorded(
        &self,
        storage: &Storage<TestPlatform>,
        opened: Opened,
        st: &State,
    ) -> Result<(), String> {
        if st.start == st.reserved {
            return match opened {
                Err(WriteRefused::Chain) => Ok(()),
                other => Err(format!("open of an exhausted region {other:?}")),
            };
        }
        if !matches!(opened, Ok((_, true))) {
            return Err(format!("open {opened:?}"));
        }
        let log = storage.with_suffix(|log| (log.recorded(), log.head(), log.capacity()));
        let own = Suffix {
            session: self.sessions[&st.session],
            start: st.start,
            certified: st.certified,
            end: st.reserved,
        };
        match log == Ok((own, st.lsn_head, st.capacity)) {
            true => Ok(()),
            false => Err("open log".into()),
        }
    }

    fn resident(&self, storage: &Storage<TestPlatform>, live: &[Mutation]) -> Result<(), String> {
        let mut facts = Vec::new();
        storage.slot_facts_into(&mut facts).expect("a live pool");
        let held: BTreeSet<_> = (facts.iter().enumerate())
            .filter(|(_, fact)| fact.resident)
            .map(|(slot, fact)| (slot, fact.session, fact.version, fact.device_unit))
            .collect();
        let entry = |m: &Mutation| {
            let entry = &self.entries[&m.id];
            (entry.slot(), entry.session, m.id, prefix() + m.unit)
        };
        let model: BTreeSet<_> = live.iter().map(entry).collect();
        match held == model {
            true => Ok(()),
            false => Err("installed entries".into()),
        }
    }

    fn installed(&self, storage: &Storage<TestPlatform>, st: &State) -> Result<(), String> {
        self.resident(storage, &st.recovered)?;
        let mut reader = storage.register().expect("a registration");
        for key in KEYS {
            let found = match lookup(&mut reader, &object_key(key), 4) {
                Ok(_) => true,
                Err(LookupError::Missing) => false,
                Err(other) => return Err(format!("lookup {other:?}")),
            };
            if found != st.recovered.iter().any(|m| m.key == key) {
                return Err("hit".into());
            }
        }
        Ok(())
    }

    fn ends_of(&self, before: Option<&State>, st: &State) -> Vec<(u64, u64)> {
        let earlier = before.map_or(Vec::new(), State::history);
        let certified = |session: u64| {
            let suffix = earlier.iter().find(|suffix| suffix.session == session);
            suffix.map_or(0, |suffix| suffix.certified)
        };
        let end = |suffix: &Recorded| suffix.certified.max(st.owed);
        let last = st.chain.last();
        last.filter(|suffix| end(suffix) > certified(suffix.session))
            .map(|suffix| (self.sessions[&suffix.session], end(suffix)))
            .into_iter()
            .collect()
    }

    fn tenure(
        &mut self,
        trace: &Value,
        at: usize,
        before: Option<&State>,
    ) -> Result<(usize, State), String> {
        let st: State = state(trace, at)?;
        let named = |error: String| format!("state {at}: {error}");
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let mut card = Card::new(restart_tests::own(), &self.reservation);
        let attempts = self.held().0.value().attempts;
        let taken = restart_tests::restart()
            .run(
                &mut client(&self.records),
                &restart_tests::sample(),
                &mut card,
            )
            .unwrap_or_else(|refused| panic!("premise: the restart: {refused:?}"));
        let raised = self.held().0.value().attempts == attempts + 1;
        if !raised || before.is_some_and(|before| st.session != before.session + 2) {
            return Err(named("session".into()));
        }
        let sourced = taken.warm().is_some();
        let own = taken.fenced().own();
        let clock = Box::new(ZeroClock);
        let (authority, _) = ServingAuthority::restarted(bounds_of(limits()), clock, taken);
        let (mut volume, control, _) =
            attach_successor(&storage, &buffers, &self.media, authority, own);
        let pair = tenure_of(&self.held().2);
        self.sessions.insert(st.session, pair.1);
        self.sequence = 0;
        let mut records = client(&self.records);
        let mut naming = Renewal::new(&mut records);
        PARK.with(|park| park.set(true));
        for _ in 0..256 {
            if !volume.readiness().initializing() {
                break;
            }
            if naming.due(&mut volume, 0) {
                naming
                    .read(&mut volume, 0)
                    .expect("premise: the record names the tenure");
            }
            tick(&mut volume, &control);
        }
        PARK.with(|park| park.set(false));
        let outcome = volume.metadata_outcome();
        let warm = volume.recovery_report().warm;
        let refused = matches!(outcome, MetadataOutcome::Unloadable(_));
        let phase = match (refused, st.ev.as_str()) {
            (true, _) => "refused",
            (false, "load") => "loaded",
            (false, _) => "serving",
        };
        if st.phase != phase {
            let model = &st.phase;
            return Err(named(format!(
                "{model} behind a load that ended {outcome:?}"
            )));
        }
        if (warm.suffix_damage != 0) != st.damage {
            return Err(named(format!("damage of a load that ended {outcome:?}")));
        }
        if refused {
            self.resident(&storage, &st.live).map_err(named)?;
            if st.owed != 0 || volume.certified().is_some() {
                return Err(named("ends of a refused load".into()));
            }
            let kept: State = before.cloned().ok_or("a first load is whole")?;
            self.agree(&kept).map_err(named)?;
            self.agree(&st).map_err(named)?;
            return Ok((at, st));
        }
        if outcome != MetadataOutcome::Open {
            return Err(named(format!("load {outcome:?}")));
        }
        let live = match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay(),
            began => began,
        };
        assert_eq!(live, Ok(Readiness::Live), "premise: an open load goes live");
        self.installed(&storage, &st).map_err(named)?;
        let ends = volume.certified().expect("an open volume holds its ends");
        let wanted = self.ends_of(before, &st);
        if ends.as_slice() != wanted {
            return Err(named("ends of the load".into()));
        }
        let followed = st
            .chain
            .split_last()
            .map_or(&[][..], |(_, followed)| followed);
        let closed = followed
            .iter()
            .filter(|suffix| suffix.certified < suffix.end);
        if warm.suffix_closed as usize != closed.count() {
            return Err(named("closed suffixes".into()));
        }
        let active = self.held().0.value().active;
        let mut ends = match self.driver {
            Driver::NoEnds => LoadedEnds::assumed(pair, active, &[]),
            Driver::EndPastHole => {
                let past: Vec<_> = wanted.iter().map(|&(s, end)| (s, end + 1)).collect();
                LoadedEnds::assumed(pair, active, &past)
            }
            _ => ends,
        };
        if !st.named {
            if st.ev != "coldOpen" {
                return Err(named("event".into()));
            }
            if sourced || volume.warm_layout().is_some() || ends.of_warm_load() {
                return Err(named("a warm attach over an unnamed record".into()));
            }
            if st.owed != 0 {
                return Err(named("owed end of a cold open".into()));
            }
            self.unopened(&storage, &ends, &st).map_err(named)?;
        } else if st.ev != "load" {
            let opened = self.opens(&storage, &ends, st.reserve());
            self.recorded(&storage, opened, &st).map_err(named)?;
        }
        self.agree(&st).map_err(named)?;
        let mut before = st;
        let steps = trace["states"].as_array().unwrap().len();
        for i in at + 1..steps {
            let named = |error: String| format!("state {i}: {error}");
            let after: State = state(trace, i)?;
            let (action, _) = declared(trace, i).map_err(named)?;
            self.entered(&after);
            match action {
                "raiseEnd" => {
                    self.records.schedule(Arm::Pass);
                    self.records.schedule(Arm::Pass);
                    self.records.schedule(Arm::Unsent);
                    if self.driver == Driver::EndAtWrite {
                        ends = LoadedEnds::assumed(pair, active, &[self.first_hole()]);
                    }
                    let opened = self.opens(&storage, &ends, after.reserve());
                    let unsent = WriteRefused::Store(StoreError::Refused(Refusal::Unsent));
                    let stopped = opened.as_ref().is_err_and(|error| *error == unsent);
                    if !stopped {
                        return Err(named(format!("raise {opened:?}")));
                    }
                }
                "openSuffix" => {
                    let opened = self.opens(&storage, &ends, after.reserve());
                    self.recorded(&storage, opened, &after).map_err(named)?;
                }
                "extend" if before.start == before.reserved => {
                    let opened = self.opens(&storage, &ends, 1);
                    self.recorded(&storage, opened, &after).map_err(named)?;
                }
                "lose" => {
                    self.agree(&after).map_err(named)?;
                    return Ok((i, after));
                }
                _ => self.steps(action, &before, &after).map_err(named)?,
            }
            self.agree(&after).map_err(named)?;
            before = after;
        }
        Ok((steps - 1, before))
    }

    fn steps(&mut self, action: &str, before: &State, after: &State) -> Result<(), String> {
        let store = |result: Result<_, WriteRefused>| {
            result
                .map(|_: Read<ShardRecord>| ())
                .map_err(|error| format!("{action} {error:?}"))
        };
        match action {
            "fill" | "evict" | "replace" => {}
            "seal" => self.sealed(before, after),
            "land" if self.driver == Driver::LateBlockLost && before.phase != "serving" => {}
            "land" | "complete" => self.landed(before, after),
            "corrupt" => self.damaged(before, after),
            "fallBack" => return self.falls_back(before, after),
            "publish" => return self.publishes(after),
            "certify" => {
                let (read, own, mut possible) = self.held();
                let host = &mut client(&self.records);
                return store(certify(host, &mut possible, (&read, own), after.certified));
            }
            "extend" => {
                let (read, own, mut possible) = self.held();
                let suffix = Suffix {
                    session: self.sessions[&after.session],
                    start: after.start,
                    certified: before.certified,
                    end: after.reserved,
                };
                let host = &mut client(&self.records);
                return store(reserve_unbound(host, &mut possible, (&read, own), suffix));
            }
            other => return Err(format!("no call for {other}")),
        }
        Ok(())
    }
}

fn replay(json: &str, driver: Driver) -> Result<usize, String> {
    let _region = regioned(BLOCKS);
    let trace = parsed(json, "suffix", first_module())?;
    let steps = trace["states"].as_array().unwrap().len();
    let mut world = World::new(driver);
    let (mut at, mut before) = world.tenure(&trace, 0, None)?;
    let mut loads = 0;
    while at + 1 < steps {
        at += 1;
        let after: State = state(&trace, at)?;
        let (action, _) = declared(&trace, at)?;
        match action {
            "recover" | "load" => {
                (at, before) = world.tenure(&trace, at, Some(&before))?;
                loads += 1;
            }
            _ => {
                let named = |error: String| format!("state {at}: {error}");
                world.steps(action, &before, &after).map_err(named)?;
                world.agree(&after).map_err(named)?;
                before = after;
            }
        }
    }
    Ok(loads)
}

#[test]
fn committed_traces_replay_through_each_restart_of_their_chain() {
    let replayed = RUNS.map(|(name, _)| (name, replay(run(name).json, Driver::Faithful)));
    let expected = RUNS.map(|(name, loads)| {
        let departs = DEPARTS.iter().find(|(run, _)| *run == name);
        let ended = |(_, at): &(&str, usize)| Err(format!("state {at}: installed entries"));
        (name, departs.map_or(Ok(loads), ended))
    });
    assert_eq!(replayed, expected);
    // The model's recovery at each departure holds one entry, the one whose REMOVE stands whole above the closed
    // end. The code installs none: against the state with that entry taken out the replay passes the installed
    // entries, the look-ups and every later comparison of the state, and ends with the run's loads.
    for (name, at) in DEPARTS {
        let counted = altered(run(name).json, |trace| {
            let recovered = var(trace, at, "recovered");
            let entries = recovered["#set"].as_array().expect("the recovered set");
            let removed: Vec<_> = entries
                .iter()
                .map(|entry| &entry["id"]["#bigint"])
                .collect();
            assert_eq!(
                removed,
                ["1"],
                "premise, {name}: the model recovers the removed entry alone"
            );
            *recovered = serde_json::json!({ "#set": [] });
        });
        let loads = RUNS
            .iter()
            .find(|(run, _)| *run == name)
            .map(|(_, loads)| *loads);
        assert_eq!(replay(&counted, Driver::Faithful).ok(), loads, "{name}");
    }
}

#[test]
fn a_replay_past_a_closed_end_and_a_driver_that_departs_fail_at_their_states() {
    let planted = |plant: ReplayPlant, name: &str| {
        REPLAY_PLANT.with(|planted| planted.set(Some(plant)));
        let replayed = replay(run(name).json, Driver::Faithful);
        REPLAY_PLANT.with(|planted| planted.set(None));
        replayed.unwrap_err()
    };
    for (plant, name, error) in [
        (
            ReplayPlant::OpenTail,
            "splitAtClosedEnd",
            "state 10: installed entries",
        ),
        (
            ReplayPlant::NoExclusion,
            "refillTombLanded",
            "state 10: installed entries",
        ),
    ] {
        assert_eq!(planted(plant, name), error, "{name}");
    }
    for (name, driver, error) in [
        ("chainABC", Driver::NoEnds, "state 5: ancestry"),
        ("chainABC", Driver::EndPastHole, "state 5: ancestry"),
        ("landBeforeRaise", Driver::EndAtWrite, "state 9: ancestry"),
        (
            "stopBetweenWrites",
            Driver::LateBlockLost,
            "state 11: installed entries",
        ),
    ] {
        assert_eq!(replay(run(name).json, driver).unwrap_err(), error, "{name}");
    }
}

fn var<'v>(trace: &'v mut Value, i: usize, name: &str) -> &'v mut Value {
    &mut trace["states"][i][format!("suffixCase::suffix::{name}")]
}

#[test]
fn an_altered_chain_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 16] = [
        ("removedAgain", "state 7: ends of the load", |trace| {
            *var(trace, 7, "owed") = int(2);
        }),
        ("removedAgain", "state 7: installed entries", |trace| {
            *var(trace, 7, "recovered") = serde_json::json!({ "#set": [] });
        }),
        (
            "removedAgain",
            "state 7: damage of a load that ended Open",
            |trace| {
                *var(trace, 7, "damage") = true.into();
            },
        ),
        ("removedAgain", "state 8: ancestry", |trace| {
            var(trace, 8, "chain")[0]["certified"] = int(2);
        }),
        ("removedAgain", "state 9: open log", |trace| {
            *var(trace, 9, "reserved") = int(5);
        }),
        ("removedAgain", "state 9: ancestry", |trace| {
            var(trace, 9, "chain")[0]["end"] = int(2);
        }),
        ("removedAgain", "state 14: installed entries", |trace| {
            var(trace, 14, "chain")[0]["certified"] = int(3);
        }),
        ("removedAgain", "state 14: closed suffixes", |trace| {
            *var(trace, 14, "recovered") = serde_json::json!({ "#set": [] });
            var(trace, 14, "chain")[0]["certified"] = int(3);
        }),
        ("midRegion", "state 7: cut", |trace| {
            *var(trace, 7, "cut") = int(1);
        }),
        (
            "damageBelowClosedEnd",
            "state 8: damage of a load that ended Unloadable(StaleWrite)",
            |trace| {
                *var(trace, 8, "damage") = false.into();
            },
        ),
        (
            "damageBelowClosedEnd",
            "state 8: serving behind a load that ended Unloadable(StaleWrite)",
            |trace| {
                *var(trace, 8, "phase") = "serving".into();
            },
        ),
        ("damageBelowClosedEnd", "state 8: ancestry", |trace| {
            var(trace, 8, "chain")[0]["certified"] = int(2);
        }),
        ("wholeBehindDamage", "state 9: cut", |trace| {
            *var(trace, 9, "cut") = int(1);
        }),
        (
            "wholeBehindDamage",
            "state 9: ends of a refused load",
            |trace| {
                *var(trace, 9, "owed") = int(1);
            },
        ),
        ("wholeBehindDamage", "state 9: installed entries", |trace| {
            let ever = var(trace, 9, "ever").clone();
            *var(trace, 9, "live") = ever;
        }),
        (
            "refillNeitherLanded",
            "state 9: installed entries",
            |trace| {
                *var(trace, 9, "recovered") = var(trace, 8, "live").clone();
            },
        ),
    ];
    for (name, error, edit) in rows {
        let edited = altered(run(name).json, edit);
        assert_eq!(replay(&edited, Driver::Faithful).unwrap_err(), error);
    }
}

#[test]
fn a_dropped_history_and_the_cold_open_behind_it_replay_to_their_last_state() {
    let replayed = DROPS.map(|(name, _)| (name, replay(run(name).json, Driver::Faithful)));
    let expected = DROPS.map(|(name, loads)| (name, Ok(loads)));
    assert_eq!(replayed, expected);
}

#[test]
fn a_drop_that_keeps_the_checkpoint_fails_at_the_drop() {
    BREAK.with(|plant| plant.set(Some(Break::KeepsCheckpoint)));
    let kept = replay(run(REMOVED).json, Driver::Faithful);
    BREAK.with(|plant| plant.set(None));
    assert_eq!(kept.unwrap_err(), "state 14: checkpoint name");
}

#[test]
fn a_closed_log_at_the_dropped_end_fails_at_the_cold_open() {
    let placed = replay(run(REMOVED).json, Driver::PlacesDroppedEnd);
    let range = "state 15: log behind a cold open Ok((false, 3, 0))";
    assert_eq!(placed.unwrap_err(), range);
}

#[test]
fn an_altered_drop_trace_fails_at_the_state_and_the_component_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 17] = [
        (REMOVED, "state 14: cut", |trace| {
            *var(trace, 14, "start") = int(2);
        }),
        ("tombLost", "state 1: cut", |trace| {
            *var(trace, 1, "cut") = int(1);
        }),
        (REMOVED, "state 14: checkpoint name", |trace| {
            *var(trace, 14, "named") = true.into();
        }),
        (REMOVED, "state 14: cut", |trace| {
            *var(trace, 14, "cut") = int(1);
        }),
        (REMOVED, "state 14: cut", |trace| {
            (*var(trace, 14, "cut"), *var(trace, 14, "start")) = (int(2), int(2));
        }),
        (REMOVED, "state 14: base", |trace| {
            *var(trace, 14, "base") = var(trace, 13, "base").clone();
        }),
        (REMOVED, "state 14: ancestry", |trace| {
            *var(trace, 14, "chain") = serde_json::json!([{
                "session": int(2), "start": int(0), "certified": int(3), "end": int(3)
            }]);
        }),
        (REMOVED, "state 14: phase dropped", |trace| {
            *var(trace, 14, "phase") = "refused".into();
        }),
        (REMOVED, "state 14: session", |trace| {
            *var(trace, 14, "session") = int(5);
        }),
        (REMOVED, "state 14: installed entries", |trace| {
            *var(trace, 14, "live") = var(trace, 14, "ever").clone();
        }),
        (REMOVED, "state 15: session", |trace| {
            *var(trace, 15, "session") = int(7);
        }),
        (REMOVED, "state 15: event", |trace| {
            *var(trace, 15, "ev") = "recover".into();
        }),
        (REMOVED, "state 15: owed end of a cold open", |trace| {
            *var(trace, 15, "owed") = int(1);
        }),
        (REMOVED, "state 15: cold range", |trace| {
            *var(trace, 15, "reserved") = int(5);
        }),
        (REMOVED, "state 15: installed entries", |trace| {
            *var(trace, 15, "recovered") = var(trace, 15, "ever").clone();
        }),
        (REMOVED, "state 15: installed entries", |trace| {
            *var(trace, 15, "live") = var(trace, 15, "ever").clone();
        }),
        (
            REMOVED,
            "state 15: damage of a load that ended Open",
            |trace| {
                *var(trace, 15, "damage") = true.into();
            },
        ),
    ];
    for (name, error, edit) in rows {
        let edited = altered(run(name).json, edit);
        assert_eq!(replay(&edited, Driver::Faithful).unwrap_err(), error);
    }
}
