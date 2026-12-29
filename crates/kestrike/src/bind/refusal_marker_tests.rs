use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

use super::authority::FreshRecords;
use super::authority_tests::{Setup, WRITE, marker_path, owner_records, owner_setup};
use super::record_step::{Reached, RecordStep, Scripted, scripted_run};
use crate::failover::admission::AdmissionError;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::fresh::resume::Hold;
use crate::failover::fresh::tests::{
    fresh_of, holder, local_record, plane, shard_now, shard_record, store, volume_record,
};
use crate::failover::fresh::{self, Check, LocalRecords, Refusals, Refused};
use crate::failover::identity::{Exhid, Key as ReservationKey};
use crate::failover::poll::Holder;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    ERA, EventKind, Record, RecordedPair, ShardRecord, VolumeRecord, VolumeState,
};
use crate::failover::report::{
    RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus, StoreClass,
};
use crate::failover::restart::{self, Driver, Failed, Local, LocalSource};
use crate::failover::retire::Target;
use crate::failover::takeover;
use crate::failover::takeover::tests::{c_host, c_pair, designate, stored_c, takeover_of};
use crate::host::recover::{Role, role};
use crate::storage::activation::RECORD_LEN;
use crate::storage::gate_fixture::encode_report;
use crate::storage::store::sim::{Arm, MemLog, NAMESPACE, Shared};
use crate::storage::store::{
    Client, FileLog, Item, Key, Outcome, Refusal, Store, StoreError, Unavailable, Watermark,
    WatermarkLog, Write,
};
use crate::storage::store_tests::{client, other_namespace, shard};
use crate::storage::{DeviceStatus, Fenced, LineagePreempt, SelfPreempt};

#[path = "refusal_marker_resume_tests.rs"]
mod resume;

struct Exited;

#[derive(Default)]
struct Life {
    left: Cell<Option<usize>>,
    exited: Cell<bool>,
    late: Cell<usize>,
    trace: RefCell<Vec<String>>,
}

impl Life {
    fn of(left: Option<usize>) -> Rc<Self> {
        Rc::new(Self {
            left: Cell::new(left),
            ..Self::default()
        })
    }

    fn effect(&self, name: impl Into<String>) -> bool {
        if self.exited.get() {
            self.late.set(self.late.get() + 1);
            return false;
        }
        match self.left.get() {
            Some(0) => {
                self.exited.set(true);
                resume_unwind(Box::new(Exited));
            }
            Some(left) => self.left.set(Some(left - 1)),
            None => {}
        }
        self.trace.borrow_mut().push(name.into());
        true
    }

    fn cut(&self) {
        if self.left.get() == Some(0) && !self.exited.get() {
            self.exited.set(true);
            resume_unwind(Box::new(Exited));
        }
    }
}

fn guarded<T>(run: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => Some(result),
        Err(payload) if payload.is::<Exited>() => None,
        Err(payload) => resume_unwind(payload),
    }
}

type Plant = Box<dyn FnOnce()>;

enum Answer {
    Refuse(Refusal),
    Unknown,
    Garble,
    Foreign,
    Name,
    NameOutside,
    Depose,
    Retry(Refusal),
    Moved,
    Late,
    Misreport,
}

struct Wire {
    inner: Shared,
    life: Rc<Life>,
    bump: Option<Refusal>,
    confirm: Option<Answer>,
    retry: Option<Refusal>,
    plants: Vec<(usize, Plant)>,
    on_read: Option<Plant>,
    shard_writes: usize,
}

impl Store for Wire {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if let Some(plant) = self.on_read.take() {
            plant();
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let name = match key {
            Key::Shard(_) => "store shard".to_owned(),
            Key::Volume(_) => "store volume".to_owned(),
            Key::Page(_, page) => format!("store page {page}"),
            other => format!("store {other:?}"),
        };
        if !self.life.effect(name) {
            return Outcome::NotCommitted(Refusal::Unsent);
        }
        if matches!(key, Key::Shard(_)) {
            self.shard_writes += 1;
            let due = |(at, _): &(usize, Plant)| *at == self.shard_writes;
            if let Some(index) = self.plants.iter().position(due) {
                (self.plants.remove(index).1)();
            }
            if self.shard_writes == 1
                && let Some(refusal) = self.bump.take()
            {
                return Outcome::NotCommitted(refusal);
            }
            if self.shard_writes == 2 {
                match self.confirm.take() {
                    Some(Answer::Refuse(refusal)) => {
                        self.life.cut();
                        return Outcome::NotCommitted(refusal);
                    }
                    Some(Answer::Unknown) => return Outcome::Unknown,
                    Some(Answer::Garble) => raw(&self.inner, |_| vec![0; 3]),
                    Some(Answer::Foreign) => raw(&self.inner, |record| foreign(record).encode()),
                    Some(Answer::Name) => raw(&self.inner, |record| named(record, 0).encode()),
                    Some(Answer::NameOutside) => {
                        let slots = layout_of(&self.inner).slots;
                        raw(&self.inner, |record| named(record, slots).encode());
                    }
                    Some(Answer::Depose) => raw(&self.inner, |record| deposed(record).encode()),
                    Some(Answer::Retry(refusal)) => {
                        raw(&self.inner, |record| record.encode());
                        self.retry = Some(refusal);
                    }
                    Some(Answer::Moved) => raw(&self.inner, |record| record.encode()),
                    Some(Answer::Late) => self.inner.schedule(Arm::Hold),
                    Some(Answer::Misreport) => {
                        let Write::Exact { expect, .. } = write else {
                            panic!("the Confirm is an exact-version write");
                        };
                        return Outcome::Committed(*expect);
                    }
                    None => {}
                }
            }
            if self.shard_writes == 3
                && let Some(refusal) = self.retry.take()
            {
                return Outcome::NotCommitted(refusal);
            }
        }
        let written = self.inner.write(key, write);
        self.life.cut();
        written
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

fn raw(store: &Shared, edit: impl FnOnce(ShardRecord) -> Vec<u8>) {
    let key = Key::Shard(shard());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value: edit(ShardRecord::decode(&item.value).unwrap()),
    };
    let written = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)));
}

fn layout_of(store: &Shared) -> crate::failover::records::Layout {
    let volume = client(store)
        .read::<VolumeRecord>(Key::Volume(holder().volume))
        .unwrap();
    volume.value().layout
}

fn foreign(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        namespace: other_namespace(),
        ..record
    }
}

fn named(record: ShardRecord, slot: u32) -> ShardRecord {
    ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            slot,
            session: (record.generation.get() << 32) | 2,
            capture: 1,
            units: 1,
        }),
        ..record
    }
}

fn deposed(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        owner: c_host(),
        attempts: record.attempts + 1,
        ..record
    }
}

#[derive(Default)]
struct Disk {
    entries: Vec<Registrant>,
    rtype: u8,
    unit: Option<Vec<u8>>,
}

#[derive(Default, Clone, Copy)]
struct Faults {
    fail: Option<&'static str>,
    write: Option<Failed>,
    read: Option<Failed>,
    torn: u32,
}

struct Plug<'a> {
    disk: &'a mut Disk,
    life: Rc<Life>,
    cntlid: u16,
    faults: Faults,
}

impl Plug<'_> {
    fn command(&self, name: &str) -> Result<(), Failed> {
        match self.life.effect(format!("device {name}")) && self.faults.fail != Some(name) {
            true => Ok(()),
            false => Err(Failed(None)),
        }
    }

    fn enter(&mut self, own: Pair) {
        if self.disk.entries.iter().all(|entry| entry.pair != own) {
            self.disk.entries.push(Registrant {
                cntlid: self.cntlid,
                pair: own,
                holder: false,
            });
        }
    }

    fn listed(&self) -> Vec<u8> {
        encode_report(self.disk.rtype, &self.disk.entries)
    }

    fn oust(&mut self, preempt: LineagePreempt) {
        let (own, key) = (preempt.pair(), preempt.preempted());
        let entries = &mut self.disk.entries;
        let transfers = entries
            .iter()
            .any(|entry| entry.holder && entry.pair.key == key);
        entries.retain(|entry| entry.pair.key != key);
        if transfers {
            for entry in entries.iter_mut() {
                entry.holder = entry.pair == own;
            }
        }
    }
}

impl fresh::Device for Plug<'_> {
    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.enter(own);
        Ok(())
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("acquire")?;
        let entries = &mut self.disk.entries;
        if entries
            .iter()
            .any(|entry| entry.holder && entry.pair != own)
        {
            let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
            return Err(Failed(Some(conflict)));
        }
        for entry in entries.iter_mut() {
            entry.holder = entry.pair == own;
        }
        self.disk.rtype = 2;
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self.listed())
    }

    fn look(
        &mut self,
        _: &Fenced,
        _: u64,
        _: &crate::storage::Session,
    ) -> Result<Option<crate::storage::Unwritten>, Failed> {
        Ok(None)
    }

    fn write(&mut self, _: &Fenced, _: u64, bytes: &[u8; RECORD_LEN]) -> Result<(), Failed> {
        self.command("activation write")?;
        if let Some(failed) = self.faults.write {
            return Err(failed);
        }
        self.disk.unit = Some(bytes.to_vec());
        Ok(())
    }

    fn read(&mut self, _: &Fenced, _: u64) -> Result<Vec<u8>, Failed> {
        self.command("activation read")?;
        if let Some(failed) = self.faults.read {
            return Err(failed);
        }
        if self.faults.torn > 0 {
            self.faults.torn -= 1;
            return Err(Failed(None));
        }
        self.disk.unit.clone().ok_or(Failed(None))
    }
}

impl restart::Device for Plug<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start").map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self.listed())
    }

    fn preempt(&mut self, _: SelfPreempt) -> Result<(), Failed> {
        self.command("self preempt")
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.enter(own);
        Ok(())
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command("lineage preempt")?;
        self.oust(preempt);
        Ok(())
    }
}

impl takeover::Device for Plug<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start").map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self.listed())
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.enter(own);
        Ok(())
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command("takeover preempt")?;
        self.oust(preempt);
        Ok(())
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Marker {
    #[default]
    Written,
    ExitAhead,
    ExitBehind,
}

struct Desk<'a> {
    inner: FreshRecords<'a>,
    life: Rc<Life>,
    marker: Marker,
}

impl LocalRecords for Desk<'_> {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        if !self.life.effect("local record") {
            return Err(AdmissionError::DurableWrite);
        }
        let persisted = self.inner.persist(holder, attempt, key);
        if persisted.is_err() {
            self.life.trace.borrow_mut().pop();
        }
        persisted
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if self.marker == Marker::ExitAhead {
            self.life.exited.set(true);
            resume_unwind(Box::new(Exited));
        }
        if !self.life.effect("local retention") {
            return Err(AdmissionError::DurableWrite);
        }
        let retained = self.inner.retain_refusal(record);
        if self.marker == Marker::ExitBehind && retained.is_ok() {
            self.life.exited.set(true);
            resume_unwind(Box::new(Exited));
        }
        retained
    }
}

impl LocalSource for Desk<'_> {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.inner.local()
    }

    fn local_where(
        &self,
        live: &dyn Fn(&LocalRecord) -> Result<(), Local>,
    ) -> Result<LocalRecord, Local> {
        self.inner.local_where(live)
    }
}

struct World {
    setup: Setup,
    store: Shared,
    disk: Disk,
    log: MemLog,
}

#[derive(Debug)]
enum End {
    Exited,
    Activated,
    Restarted,
    /// The restart refused `Unheld` and `Fresh::resume` activated behind it.
    Resumed,
    Fresh(Refused),
    Restart(restart::Refused),
    Unopened(std::io::ErrorKind),
    Unread(StoreError),
}

#[derive(Default)]
struct Start {
    exits: Option<usize>,
    faults: Faults,
    bump: Option<Refusal>,
    confirm: Option<Answer>,
    marker: Marker,
    plants: Vec<(usize, Plant)>,
    on_read: Option<Plant>,
    resumes: bool,
}

impl Start {
    fn exit_behind(effect: &str) -> Self {
        let at = (EFFECTS.iter().position(|name| *name == effect))
            .unwrap_or_else(|| panic!("no effect {effect}"));
        Self {
            exits: Some(at + 1),
            ..Self::default()
        }
    }

    fn faulty(faults: Faults) -> Self {
        Self {
            faults,
            ..Self::default()
        }
    }

    fn failing_write(failed: Failed) -> Self {
        Self::faulty(Faults {
            write: Some(failed),
            ..Faults::default()
        })
    }

    fn confirming(answer: Answer) -> Self {
        Self {
            confirm: Some(answer),
            ..Self::default()
        }
    }

    fn planting(mut self, at: usize, plant: Plant) -> Self {
        let free = self.plants.iter().all(|(taken, _)| *taken != at);
        assert!(free, "two plants at shard write {at}");
        self.plants.push((at, plant));
        self
    }
}

struct Ran {
    end: End,
    trace: Vec<String>,
    late: usize,
    /// The admission term that refused the resume behind a restart that refused `Unheld`.
    hold: Option<Hold>,
}

impl World {
    fn over(store: Shared) -> Self {
        Self {
            setup: owner_setup(),
            store,
            disk: Disk::default(),
            log: MemLog::default(),
        }
    }

    fn start(&mut self, start: Start) -> Ran {
        let log = self.log.clone();
        self.start_over(start, log)
    }

    fn start_over(&mut self, start: Start, log: impl WatermarkLog) -> Ran {
        self.setup.relock();
        let life = Life::of(start.exits);
        let wire = Wire {
            inner: self.store.clone(),
            life: life.clone(),
            bump: start.bump,
            confirm: start.confirm,
            retry: None,
            plants: start.plants,
            on_read: start.on_read,
            shard_writes: 0,
        };
        let mut client = match Client::open(wire, log) {
            Ok(client) => client,
            Err(error) => {
                return Ran {
                    end: End::Unopened(error.kind()),
                    trace: life.trace.borrow().clone(),
                    late: life.late.get(),
                    hold: None,
                };
            }
        };
        let read = role(&mut client, shard(), &holder());
        let mut desk = Desk {
            inner: owner_records(&self.setup),
            life: life.clone(),
            marker: start.marker,
        };
        let mut plug = Plug {
            disk: &mut self.disk,
            life: life.clone(),
            cntlid: 1,
            faults: start.faults,
        };
        let mut hold = None;
        let end = match read {
            Ok(Role::Fresh) => {
                let run = guarded(|| {
                    let ran = fresh_of(shard(), holder()).run(
                        &mut client,
                        &mut plane(),
                        &mut desk,
                        &mut plug,
                        &mut Refusals::default(),
                    );
                    ran.map(drop)
                });
                match run {
                    None => End::Exited,
                    Some(Ok(())) => End::Activated,
                    Some(Err(refused)) => End::Fresh(refused),
                }
            }
            Ok(Role::Restart) => {
                let restart = restart::tests::restart_of(shard(), holder());
                let run = guarded(|| {
                    let refused = match restart.run(&mut client, &desk, &mut plug) {
                        Ok(_) => return End::Restarted,
                        Err(refused) => refused,
                    };
                    if refused.check != restart::Check::Unheld || !start.resumes {
                        return End::Restart(refused);
                    }
                    let resumed = fresh_of(shard(), holder()).resume(
                        &mut client,
                        &mut plane(),
                        &mut desk,
                        &mut plug,
                        &mut Refusals::default(),
                    );
                    match resumed {
                        Ok(Ok(_)) => End::Resumed,
                        Ok(Err(refused)) => End::Fresh(refused),
                        Err(term) => {
                            hold = Some(term);
                            End::Restart(refused)
                        }
                    }
                });
                run.unwrap_or(End::Exited)
            }
            Err(error) => End::Unread(error),
            other => panic!("the role read gave {other:?}"),
        };
        Ran {
            end,
            trace: life.trace.borrow().clone(),
            late: life.late.get(),
            hold,
        }
    }

    fn land(&self) -> Outcome {
        landed(&self.store)
    }

    fn commits(&self) -> usize {
        self.store.0.borrow().commit_count(&Key::Shard(shard()))
    }

    fn marked(&self) -> bool {
        marker_path(&self.setup, &local_record()).exists()
    }

    fn local(&self) -> Result<LocalRecord, Local> {
        owner_records(&self.setup).local()
    }

    fn role(&self) -> Result<Role, StoreError> {
        let mut client = Client::open(self.store.clone(), self.log.clone()).unwrap();
        role(&mut client, shard(), &holder())
    }

    fn attempts(&self) -> u32 {
        shard_now(&self.store).attempts
    }

    fn staged(&self) -> Vec<String> {
        let mut names: Vec<String> = (std::fs::read_dir(&self.setup.state).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        names.sort();
        names
    }
}

fn new_shard() -> Shared {
    let created = ShardRecord {
        spare: None,
        ..shard_record(0)
    };
    store(created, volume_record())
}

fn flipped_shard() -> Shared {
    let own = volume_record();
    let displaced = crate::failover::records::VolumeId::new("vol-0c").unwrap();
    let prior = ShardRecord {
        active: displaced,
        owner: c_host(),
        attempts: 2,
        spare: Some((own.volume, holder().host)),
        ..shard_record(0)
    };
    let store = Shared::new();
    crate::storage::store_tests::seed_shard(&store, prior);
    let mut seed = client(&store);
    let old = VolumeRecord {
        volume: displaced,
        ..crate::failover::poll_tests::volume(VolumeState::Active, c_host())
    };
    seed.create(Key::Volume(displaced), old).unwrap();
    let spare = VolumeRecord {
        state: VolumeState::Fresh,
        shard: Some(prior.shard),
        ..own
    };
    seed.create(Key::Volume(spare.volume), spare).unwrap();
    Reconciler::new(client(&store))
        .flip(&StandbyGate::qualified(), shard(), Target::of(&prior))
        .unwrap();
    let flipped = shard_now(&store);
    assert_eq!(
        (flipped.owner, flipped.active, flipped.attempts),
        (holder().host, holder().volume, 0)
    );
    assert!(flipped.generation > prior.generation);
    store
}

const EFFECTS: [&str; 12] = [
    "local record",
    "store volume",
    "store shard",
    "device host id",
    "device register",
    "device acquire",
    "device report",
    "device activation write",
    "device activation read",
    "store shard",
    "store page 0",
    "store page 1",
];

type Origin = (&'static str, fn() -> Shared);

const ORIGINS: [Origin; 2] = [
    ("a new shard", new_shard),
    ("a flipped shard", flipped_shard),
];

fn own_target(store: &Shared) -> Target {
    Target::of(&shard_now(store))
}

fn bumped_target(store: &Shared) -> Target {
    Target {
        attempts: 1,
        ..own_target(store)
    }
}

fn locals(trace: &[String]) -> Vec<&str> {
    trace
        .iter()
        .map(String::as_str)
        .filter(|effect| effect.starts_with("local"))
        .collect()
}

fn shard_writes(trace: &[String]) -> usize {
    trace
        .iter()
        .filter(|effect| *effect == "store shard")
        .count()
}

#[test]
fn a_first_acquisition_whose_process_exits_leaves_no_marker_and_the_second_start_follows_the_records()
 {
    for (kind, shard_of) in ORIGINS {
        let mut twin = World::over(shard_of());
        let whole = twin.start(Start::default());
        assert!(
            matches!(whole.end, End::Activated),
            "{kind}: {:?}",
            whole.end
        );
        assert_eq!(whole.trace, EFFECTS, "{kind}");
        assert!(
            !twin.marked(),
            "{kind}: a whole activation leaves no marker"
        );
        for behind in 1..=EFFECTS.len() {
            let name = format!("{kind}, exit behind {}", EFFECTS[behind - 1]);
            let mut world = World::over(shard_of());
            let first = world.start(Start {
                exits: Some(behind),
                ..Start::default()
            });
            assert_eq!(first.trace, EFFECTS[..behind], "{name}");
            assert!(matches!(first.end, End::Exited), "{name}: {:?}", first.end);
            assert!(!world.marked(), "{name}: no refusal, no marker");
            let second = world.start(Start::default());
            assert_eq!((first.late, second.late), (0, 0), "{name}");
            match EFFECTS[behind - 1] {
                "local record" | "store volume" => {
                    assert!(
                        matches!(second.end, End::Activated),
                        "{name}: {:?}",
                        second.end
                    );
                    assert_eq!(world.attempts(), 1, "{name}");
                }
                "store shard" | "device host id" | "device register" if behind <= 5 => {
                    let End::Restart(refused) = &second.end else {
                        panic!("{name}: {:?}", second.end);
                    };
                    assert_eq!(
                        (
                            refused.check.clone(),
                            refused.flip,
                            refused.recovery.map(|target| target.attempts)
                        ),
                        (restart::Check::Unheld, None, Some(1)),
                        "{name}"
                    );
                    assert_eq!(world.attempts(), 1, "{name}");
                }
                _ => {
                    assert!(
                        matches!(second.end, End::Restarted),
                        "{name}: {:?}",
                        second.end
                    );
                    assert_eq!(world.attempts(), 2, "{name}");
                }
            }
            assert!(!world.marked(), "{name}: the second start leaves no marker");
        }
    }
}

type Judge = fn(&Check) -> bool;

#[derive(Clone, Copy)]
enum Left {
    Readable,
    Undecoded,
    Foreign,
}

fn flipping_rows() -> Vec<(&'static str, Start, Judge, Left, usize)> {
    let status = Failed(Some(DeviceStatus::Nvme(0x02 << 1)));
    vec![
        (
            "a write with no completion",
            Start::failing_write(Failed(None)),
            |check| *check == Check::Write(Failed(None)),
            Left::Readable,
            1,
        ),
        (
            "a write with a status that does not end the tenure",
            Start::failing_write(status),
            |check| matches!(check, Check::Write(Failed(Some(_)))),
            Left::Readable,
            1,
        ),
        (
            "a Confirm the store acknowledges at the version its condition names",
            Start::confirming(Answer::Misreport),
            |check| matches!(check, Check::Confirm(StoreError::Regression(_))),
            Left::Readable,
            2,
        ),
        (
            "a Confirm whose reread does not decode",
            Start::confirming(Answer::Garble),
            |check| matches!(check, Check::Confirm(StoreError::Codec(_))),
            Left::Undecoded,
            2,
        ),
        (
            "a Confirm whose reread reads a shard record of another store instance",
            Start::confirming(Answer::Foreign),
            |check| *check == Check::Confirm(StoreError::Namespace),
            Left::Foreign,
            2,
        ),
        (
            "a Confirm whose reread names a checkpoint",
            Start::confirming(Answer::Name),
            |check| *check == Check::Named,
            Left::Readable,
            2,
        ),
    ]
}

#[test]
fn each_refusal_from_the_activation_write_on_that_requests_a_flip_retains_it_before_the_run_returns()
 {
    for (kind, shard_of) in ORIGINS {
        for (row, start, judge, left, writes) in flipping_rows() {
            let name = format!("{kind}, {row}");
            let mut world = World::over(shard_of());
            let own = bumped_target(&world.store);
            let first = world.start(start);
            let End::Fresh(refused) = &first.end else {
                panic!("{name}: {:?}", first.end);
            };
            assert!(judge(&refused.check), "{name}: {:?}", refused.check);
            assert_eq!(refused.flip, Some(own), "{name}");
            assert_eq!(
                (
                    locals(&first.trace),
                    first.trace.last().map(String::as_str),
                    shard_writes(&first.trace)
                ),
                (
                    vec!["local record", "local retention"],
                    Some("local retention"),
                    writes
                ),
                "{name}: the one retention is the run's last effect"
            );
            let marker = std::fs::read(marker_path(&world.setup, &local_record())).unwrap();
            assert_eq!(LocalRecord::decode(&marker), Ok(local_record()), "{name}");
            assert_eq!(world.local(), Err(Local::Retained), "{name}");
            match left {
                Left::Readable => {}
                Left::Undecoded => {
                    assert!(
                        matches!(world.role(), Err(StoreError::Codec(_))),
                        "{name}: a role read of the shard record the Confirm left refuses it as Codec"
                    );
                    continue;
                }
                Left::Foreign => {
                    assert_eq!(
                        world.role(),
                        Err(StoreError::Namespace),
                        "{name}: a role read of the shard record the Confirm left refuses it as Namespace"
                    );
                    let commits = world.commits();
                    let unread = world.start(Start::default());
                    assert!(
                        matches!(unread.end, End::Unread(StoreError::Namespace)),
                        "{name}: {:?}",
                        unread.end
                    );
                    assert_eq!(
                        (unread.trace.len(), world.commits(), world.marked()),
                        (0, commits, true),
                        "{name}: the start selects no sequence, writes nothing and keeps the marker"
                    );
                    raw(&world.store, |record| {
                        let own = ShardRecord {
                            namespace: NAMESPACE,
                            ..record
                        };
                        own.encode()
                    });
                }
            }
            let second = world.start(Start::default());
            let End::Restart(again) = &second.end else {
                panic!("{name}: {:?}", second.end);
            };
            assert_eq!(
                (again.check.clone(), again.flip, again.recovery),
                (restart::Check::Local(Local::Retained), Some(own), None),
                "{name}"
            );
            assert!(second.trace.is_empty(), "{name}: {:?}", second.trace);
            assert_eq!((world.attempts(), world.marked()), (1, true), "{name}");
        }
    }
}

fn unretained_rows() -> Vec<(&'static str, Start, Judge, bool)> {
    let ending = Failed(Some(DeviceStatus::Nvme(0x83 << 1)));
    let failing = |name| {
        Start::faulty(Faults {
            fail: Some(name),
            ..Faults::default()
        })
    };
    vec![
        (
            "a write that ends the tenure",
            Start::failing_write(ending),
            |check| matches!(check, Check::Write(_)),
            false,
        ),
        (
            "a read-back that ends the tenure",
            Start::faulty(Faults {
                read: Some(ending),
                ..Faults::default()
            }),
            |check| matches!(check, Check::Read(_)),
            false,
        ),
        (
            "two torn read-backs",
            Start::faulty(Faults {
                torn: 2,
                ..Faults::default()
            }),
            |check| matches!(check, Check::Activation(_)),
            false,
        ),
        (
            "a Confirm of unknown outcome",
            Start::confirming(Answer::Unknown),
            |check| *check == Check::Confirm(StoreError::Unknown),
            false,
        ),
        (
            "a Confirm that was not sent",
            Start::confirming(Answer::Refuse(Refusal::Unsent)),
            |check| *check == Check::Confirm(StoreError::Refused(Refusal::Unsent)),
            false,
        ),
        (
            "a Confirm whose reread names another owner",
            Start::confirming(Answer::Depose),
            |check| *check == Check::Superseded,
            false,
        ),
        (
            "the host ID",
            failing("host id"),
            |check| matches!(check, Check::HostId(_)),
            true,
        ),
        (
            "the Register",
            failing("register"),
            |check| matches!(check, Check::Register(_)),
            true,
        ),
        (
            "the Acquire",
            failing("acquire"),
            |check| matches!(check, Check::Acquire(_)),
            true,
        ),
        (
            "the fresh Report",
            failing("report"),
            |check| matches!(check, Check::Report(_)),
            true,
        ),
    ]
}

#[test]
fn a_refusal_that_requests_no_flip_or_precedes_the_boundary_and_a_whole_activation_leave_no_marker()
{
    for (kind, shard_of) in ORIGINS {
        for (row, start, judge, flips) in unretained_rows() {
            let name = format!("{kind}, {row}");
            let mut world = World::over(shard_of());
            let first = world.start(start);
            let End::Fresh(refused) = &first.end else {
                panic!("{name}: {:?}", first.end);
            };
            assert!(judge(&refused.check), "{name}: {:?}", refused.check);
            assert_eq!(refused.flip.is_some(), flips, "{name}");
            assert_eq!(locals(&first.trace), ["local record"], "{name}");
            assert_eq!(
                (world.marked(), world.local()),
                (false, Ok(local_record())),
                "{name}"
            );
        }
        let mut world = World::over(shard_of());
        let whole = world.start(Start::default());
        assert!(
            matches!(whole.end, End::Activated),
            "{kind}: {:?}",
            whole.end
        );
        assert_eq!(locals(&whole.trace), ["local record"], "{kind}");
        assert_eq!(
            (world.marked(), world.local()),
            (false, Ok(local_record())),
            "{kind}"
        );
    }
}

fn labels(refused: &Refused) -> (RecoveryCheck, RecoveryNext, Option<StoreClass>) {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Fresh, 0);
    status.refuse(RecoveryRefusal::from(refused));
    let part = status.recovery(0);
    (part.check.unwrap(), part.next.unwrap(), part.store)
}

fn failing(log: &MemLog) -> Plant {
    let fail = log.fail.clone();
    Box::new(move || fail.set(true))
}

fn moving(store: &Shared) -> Plant {
    let store = store.clone();
    Box::new(move || raw(&store, |record| record.encode()))
}

fn timing_out(store: &Shared, commit: bool) -> Plant {
    let store = store.clone();
    Box::new(move || store.schedule(Arm::Timeout { commit }))
}

fn landed(store: &Shared) -> Outcome {
    let mut released = store.release();
    assert_eq!(released.len(), 1, "one parked Confirm");
    released.remove(0)
}

fn refused_confirm(world: &mut World, start: Start, error: StoreError, name: &str) -> Ran {
    let first = world.start(start);
    let End::Fresh(refused) = &first.end else {
        panic!("{name}: {:?}", first.end);
    };
    assert_eq!(
        (refused.check.clone(), refused.flip),
        (Check::Confirm(error), None),
        "{name}"
    );
    assert_eq!(
        (world.marked(), world.local(), world.attempts()),
        (false, Ok(local_record()), 1),
        "{name}"
    );
    first
}

fn restarted(world: &World, ran: &Ran, name: &str) {
    assert!(matches!(ran.end, End::Restarted), "{name}: {:?}", ran.end);
    assert_eq!((world.attempts(), world.marked()), (2, false), "{name}");
}

type Unrecorded = (
    &'static str,
    fn(&World) -> Start,
    (StoreError, StoreClass),
    usize,
    usize,
);

fn unrecorded_rows() -> Vec<Unrecorded> {
    let refused = |refusal| (StoreError::Refused(refusal), StoreClass::Refused);
    let unlogged = (StoreError::Log, StoreClass::Log);
    vec![
        (
            "a Confirm the store denies",
            |_| Start::confirming(Answer::Refuse(Refusal::Denied)),
            refused(Refusal::Denied),
            2,
            1,
        ),
        (
            "a Confirm the store rejects",
            |_| Start::confirming(Answer::Refuse(Refusal::Rejected)),
            refused(Refusal::Rejected),
            2,
            1,
        ),
        (
            "a Confirm that commits with its watermark unrecorded",
            |world| Start::default().planting(2, failing(&world.log)),
            unlogged,
            2,
            2,
        ),
        (
            "a Confirm whose write behind the reread the store denies",
            |_| Start::confirming(Answer::Retry(Refusal::Denied)),
            refused(Refusal::Denied),
            3,
            2,
        ),
        (
            "a Confirm whose write behind the reread the store rejects",
            |_| Start::confirming(Answer::Retry(Refusal::Rejected)),
            refused(Refusal::Rejected),
            3,
            2,
        ),
        (
            "a Confirm whose write behind the reread was not sent",
            |_| Start::confirming(Answer::Retry(Refusal::Unsent)),
            refused(Refusal::Unsent),
            3,
            2,
        ),
        (
            "a Confirm whose write behind the reread loses its version condition",
            |world| Start::confirming(Answer::Moved).planting(3, moving(&world.store)),
            refused(Refusal::Condition),
            3,
            3,
        ),
        (
            "a Confirm whose write behind the reread commits with its watermark unrecorded",
            |world| Start::confirming(Answer::Moved).planting(3, failing(&world.log)),
            unlogged,
            3,
            3,
        ),
        (
            "a Confirm whose reread raises a watermark the log does not record",
            |world| Start::confirming(Answer::Moved).planting(2, failing(&world.log)),
            unlogged,
            2,
            2,
        ),
    ]
}

#[test]
fn a_confirm_the_store_refused_or_the_log_left_unrecorded_requests_nothing_keeps_no_marker_and_the_restart_completes_at_e_2()
 {
    for (kind, shard_of) in ORIGINS {
        for (row, start, (error, class), writes, commits) in unrecorded_rows() {
            let name = format!("{kind}, {row}");
            let mut world = World::over(shard_of());
            let (created, bumped) = (world.commits(), bumped_target(&world.store));
            let start = start(&world);
            let first = refused_confirm(&mut world, start, error, &name);
            let End::Fresh(refused) = &first.end else {
                panic!("{name}: {:?}", first.end);
            };
            assert_eq!(
                refused.retirement(shard(), holder().volume),
                None,
                "{name}: no retirement is requested"
            );
            assert_eq!(
                labels(refused),
                (RecoveryCheck::Confirm, RecoveryNext::Restart, Some(class)),
                "{name}: the status reads confirm with the store class and next restart"
            );
            assert_eq!(
                (
                    locals(&first.trace),
                    first.trace.last().map(String::as_str),
                    shard_writes(&first.trace)
                ),
                (vec!["local record"], Some("store shard"), writes),
                "{name}: the run ends at the refused write with no retention"
            );
            assert_eq!(
                (world.commits(), own_target(&world.store)),
                (created + commits, bumped),
                "{name}: the commits the store holds behind the run, under the bumped tenure"
            );
            if error == StoreError::Log {
                let unchanged = |world: &World, broken: &Ran, stage: &str| {
                    assert_eq!(
                        (broken.trace.len(), world.marked(), world.attempts()),
                        (0, false, 1),
                        "{name}, {stage}: the start selects no sequence and writes nothing"
                    );
                };
                let unopened = world.start(Start::default());
                assert!(
                    matches!(unopened.end, End::Unopened(_)),
                    "{name}, the log fails its reload: {:?}",
                    unopened.end
                );
                unchanged(&world, &unopened, "the log fails its reload");
                world.log.fail.set(false);
                let unread = world.start(Start {
                    on_read: Some(failing(&world.log)),
                    ..Start::default()
                });
                assert!(
                    matches!(unread.end, End::Unread(StoreError::Log)),
                    "{name}, the log fails the role read's raise: {:?}",
                    unread.end
                );
                unchanged(&world, &unread, "the log fails the role read's raise");
                world.log.fail.set(false);
            }
            let second = world.start(Start::default());
            restarted(&world, &second, &name);
            assert_eq!(
                world.commits(),
                created + commits + 1,
                "{name}: the restart's bump is the one commit behind the first start's"
            );
        }
    }
}

#[test]
fn a_confirm_whose_write_behind_the_reread_ends_unknown_requests_nothing_and_the_restart_completes_at_e_2()
 {
    for (kind, shard_of) in ORIGINS {
        for commit in [false, true] {
            let name = format!("{kind}, the second write unknown, landed: {commit}");
            let mut world = World::over(shard_of());
            let (created, bumped) = (world.commits(), bumped_target(&world.store));
            let start =
                Start::confirming(Answer::Moved).planting(3, timing_out(&world.store, commit));
            let first = refused_confirm(&mut world, start, StoreError::Unknown, &name);
            assert_eq!(
                (
                    locals(&first.trace),
                    first.trace.last().map(String::as_str),
                    shard_writes(&first.trace)
                ),
                (vec!["local record"], Some("store shard"), 3),
                "{name}: the run ends at the unknown write with no retention"
            );
            let commits = created + 2 + usize::from(commit);
            assert_eq!(
                (world.commits(), own_target(&world.store)),
                (commits, bumped),
                "{name}: the commits the store holds behind the run, under the bumped tenure"
            );
            let second = world.start(Start::default());
            restarted(&world, &second, &name);
            assert_eq!(world.commits(), commits + 1, "{name}");
        }
    }
}

#[test]
fn a_store_refusal_that_outlasts_the_confirm_holds_each_restart_at_its_bump_and_the_restart_completes_once_it_ends()
 {
    for refusal in [Refusal::Denied, Refusal::Rejected] {
        let name = format!("{refusal:?}");
        let mut world = World::over(new_shard());
        let start = Start::confirming(Answer::Refuse(refusal));
        refused_confirm(&mut world, start, StoreError::Refused(refusal), &name);
        for round in 0..3 {
            let again = world.start(Start {
                bump: Some(refusal),
                ..Start::default()
            });
            let End::Restart(held) = &again.end else {
                panic!("{name}, round {round}: {:?}", again.end);
            };
            assert_eq!(
                (
                    held.check.clone(),
                    held.flip,
                    held.recovery.map(|target| target.attempts)
                ),
                (
                    restart::Check::Bump(StoreError::Refused(refusal)),
                    None,
                    Some(1)
                ),
                "{name}, round {round}: the restart's bump meets the refusal and holds"
            );
            assert_eq!(
                (world.marked(), world.local(), world.attempts()),
                (false, Ok(local_record()), 1),
                "{name}, round {round}"
            );
        }
        let opened = world.start(Start::default());
        restarted(&world, &opened, &name);
    }
}

fn superseded(world: &World, name: &str) {
    let record = shard_now(&world.store);
    assert_eq!(
        (record.owner, record.standby, record.attempts),
        (c_host(), Some(holder().host), 2),
        "{name}: the record names the competing owner under that owner's bump"
    );
    assert!(
        matches!(world.role(), Ok(Role::Standby { .. })),
        "{name}: the first owner's role read selects no owner sequence"
    );
    assert!(!world.marked(), "{name}");
}

#[test]
fn a_confirm_that_landed_unseen_is_followed_by_one_owner_under_a_bump_of_its_own() {
    for competing in [false, true] {
        let name = format!("landed unseen, competing owner: {competing}");
        let mut world = World::over(new_shard());
        let (created, bumped) = (world.commits(), bumped_target(&world.store));
        let unseen = Start::default().planting(2, failing(&world.log));
        refused_confirm(&mut world, unseen, StoreError::Log, &name);
        assert_eq!(
            (world.commits(), own_target(&world.store)),
            (created + 2, bumped),
            "{name}: the store holds the Confirm one version above the bump, under the bumped tenure"
        );
        world.log.fail.set(false);
        if competing {
            let _unfenced = takeover::tests::Unfenced::set();
            standby_takes_over_and_names_the_first_owner(&mut world);
            superseded(&world, &name);
        } else {
            let second = world.start(Start::default());
            restarted(&world, &second, &name);
            assert_eq!(world.commits(), created + 3, "{name}");
        }
    }
}

#[test]
fn a_confirm_that_lands_late_commits_ahead_of_the_next_bump_or_loses_its_condition_behind_it() {
    let late = |name: &str| {
        let mut world = World::over(new_shard());
        let created = world.commits();
        let start = Start::confirming(Answer::Late);
        refused_confirm(&mut world, start, StoreError::Unknown, name);
        assert_eq!(
            world.commits(),
            created + 1,
            "{name}: the Confirm is in flight"
        );
        (world, created)
    };
    let lost = Outcome::NotCommitted(Refusal::Condition);

    let name = "late, ahead of the restart";
    let (mut world, created) = late(name);
    assert!(matches!(world.land(), Outcome::Committed(_)), "{name}");
    let second = world.start(Start::default());
    restarted(&world, &second, name);
    assert_eq!(world.commits(), created + 3, "{name}");

    let name = "late, between the restart's read and its bump";
    let (mut world, created) = late(name);
    let store = world.store.clone();
    let landing: Plant = Box::new(move || {
        assert!(matches!(landed(&store), Outcome::Committed(_)));
    });
    let second = world.start(Start::default().planting(1, landing));
    let End::Restart(raced) = &second.end else {
        panic!("{name}: {:?}", second.end);
    };
    assert_eq!(
        (raced.check.clone(), raced.flip),
        (
            restart::Check::Bump(StoreError::Refused(Refusal::Condition)),
            None
        ),
        "{name}: the restart's bump loses its version condition to the Confirm"
    );
    assert_eq!((world.attempts(), world.marked()), (1, false), "{name}");
    let third = world.start(Start::default());
    restarted(&world, &third, name);
    assert_eq!(world.commits(), created + 3, "{name}");

    let name = "late, behind the restart";
    let (mut world, created) = late(name);
    let second = world.start(Start::default());
    restarted(&world, &second, name);
    let bumped = shard_now(&world.store);
    assert_eq!(world.land(), lost, "{name}");
    assert_eq!(
        (shard_now(&world.store), world.commits()),
        (bumped, created + 2),
        "{name}: the record stays as the restart's bump wrote it"
    );

    let _unfenced = takeover::tests::Unfenced::set();
    let name = "late, ahead of a competing owner";
    let (mut world, _) = late(name);
    assert!(matches!(world.land(), Outcome::Committed(_)), "{name}");
    standby_takes_over_and_names_the_first_owner(&mut world);
    superseded(&world, name);

    let name = "late, behind a competing owner";
    let (mut world, _) = late(name);
    standby_takes_over_and_names_the_first_owner(&mut world);
    let taken = shard_now(&world.store);
    assert_eq!(world.land(), lost, "{name}");
    assert_eq!(shard_now(&world.store), taken, "{name}");
    superseded(&world, name);
}

#[test]
fn a_confirm_the_production_watermark_log_fails_to_record_restarts_behind_a_reopen_and_opens_no_client_while_the_log_stays_broken()
 {
    for mended in [true, false] {
        let mut world = World::over(new_shard());
        let created = world.commits();
        let path = world.setup.state.join("watermark");
        let twin = world.setup.state.join("watermark-twin");
        let log = || FileLog::new(path.clone()).unwrap();
        log().record(&Watermark::default()).unwrap();
        let (from, to) = (path.clone(), twin.clone());
        let link: Plant = Box::new(move || std::fs::hard_link(from, to).unwrap());
        let first = world.start_over(Start::default().planting(2, link), log());
        let End::Fresh(refused) = &first.end else {
            panic!("{:?}", first.end);
        };
        assert_eq!(
            (refused.check.clone(), refused.flip),
            (Check::Confirm(StoreError::Log), None),
            "the log refuses an in-place raise of a file with a second link"
        );
        let left = (false, Ok(local_record()), 1, created + 2);
        let state = |world: &World| {
            (
                world.marked(),
                world.local(),
                world.attempts(),
                world.commits(),
            )
        };
        assert_eq!(state(&world), left, "the Confirm stands in the store");
        if mended {
            std::fs::remove_file(&twin).unwrap();
            let second = world.start_over(Start::default(), log());
            restarted(&world, &second, "behind a reopen");
            continue;
        }
        for _ in 0..2 {
            let unopened = world.start_over(Start::default(), log());
            assert!(
                matches!(unopened.end, End::Unopened(std::io::ErrorKind::InvalidData)),
                "the reload refuses the linked file, so the start has no client: {:?}",
                unopened.end
            );
            assert_eq!(state(&world), left);
        }
    }
}

enum Next {
    Restarts,
    Parks,
}

#[test]
fn a_process_exit_between_a_late_flip_and_its_marker_leaves_no_refusal_and_the_restart_runs() {
    let ahead = |start: Start| Start {
        marker: Marker::ExitAhead,
        ..start
    };
    let rows: Vec<(&str, Start, &str, Next)> = vec![
        (
            "a failed write",
            Start::failing_write(Failed(None)),
            "device activation write",
            Next::Restarts,
        ),
        (
            "a Confirm whose reread names a checkpoint",
            Start::confirming(Answer::Name),
            "store shard",
            Next::Restarts,
        ),
        (
            "a Confirm whose reread names a checkpoint outside the layout",
            Start::confirming(Answer::NameOutside),
            "store shard",
            Next::Parks,
        ),
    ];
    for (name, start, last, next) in rows {
        let mut world = World::over(new_shard());
        let first = world.start(ahead(start));
        assert!(matches!(first.end, End::Exited), "{name}: {:?}", first.end);
        assert_eq!(
            (first.trace.last().map(String::as_str), locals(&first.trace)),
            (Some(last), vec!["local record"]),
            "{name}: the process exits behind the refusing effect and ahead of the marker"
        );
        assert_eq!(
            (world.marked(), world.local(), world.attempts()),
            (false, Ok(local_record()), 1),
            "{name}"
        );
        let second = world.start(Start::default());
        match next {
            Next::Restarts => {
                assert!(
                    matches!(second.end, End::Restarted),
                    "{name}: {:?}",
                    second.end
                );
                assert_eq!(world.attempts(), 2, "{name}");
            }
            Next::Parks => {
                let End::Restart(parked) = &second.end else {
                    panic!("{name}: {:?}", second.end);
                };
                assert_eq!(
                    (parked.check.clone(), parked.flip, parked.recovery),
                    (restart::Check::Named, None, None),
                    "{name}"
                );
                assert!(second.trace.is_empty(), "{name}: {:?}", second.trace);
                assert_eq!(world.attempts(), 1, "{name}");
            }
        }
        assert!(!world.marked(), "{name}");
    }
}

#[test]
fn a_process_exit_behind_the_durable_marker_reads_retained_on_the_next_start() {
    let mut world = World::over(new_shard());
    let first = world.start(Start {
        marker: Marker::ExitBehind,
        ..Start::failing_write(Failed(None))
    });
    assert!(matches!(first.end, End::Exited), "{:?}", first.end);
    assert_eq!(
        first.trace[first.trace.len() - 2..],
        ["device activation write", "local retention"]
    );
    let own = own_target(&world.store);
    assert_eq!((own.attempts, world.marked()), (1, true));
    let second = world.start(Start::default());
    let End::Restart(refused) = &second.end else {
        panic!("{:?}", second.end);
    };
    assert_eq!(
        (refused.check.clone(), refused.flip, refused.recovery),
        (restart::Check::Local(Local::Retained), Some(own), None)
    );
    assert!(second.trace.is_empty(), "{:?}", second.trace);
    assert_eq!(own_target(&world.store), own);
}

fn standby_takes_over_and_names_the_first_owner(world: &mut World) {
    let mut writer = client(&world.store);
    let read = writer
        .read::<VolumeRecord>(Key::Volume(holder().volume))
        .unwrap();
    let mut enrolled = read.value().clone();
    let attach = enrolled.push(EventKind::Attach, c_host(), ERA).unwrap();
    enrolled.pairs.push(RecordedPair {
        host: c_host(),
        pair: c_pair(),
        attach,
        limits: None,
    });
    writer.replace(&read, enrolled).unwrap();
    designate(&world.store, Some(c_host()));
    let mut plug = Plug {
        disk: &mut world.disk,
        life: Life::of(None),
        cntlid: 2,
        faults: Faults::default(),
    };
    takeover_of(&world.store, c_host())
        .run(&mut client(&world.store), &stored_c(), &mut plug)
        .expect("the standby's takeover");
    designate(&world.store, Some(holder().host));
    let taken = shard_now(&world.store);
    assert_eq!(
        (taken.owner, taken.standby),
        (c_host(), Some(holder().host))
    );
}

fn first_owner_takes_over(world: &mut World) -> (Result<(), takeover::Refused>, Vec<String>) {
    world.setup.relock();
    let life = Life::of(None);
    let wire = Wire {
        inner: world.store.clone(),
        life: life.clone(),
        bump: None,
        confirm: None,
        retry: None,
        plants: Vec::new(),
        on_read: None,
        shard_writes: 0,
    };
    let mut client = Client::open(wire, world.log.clone()).unwrap();
    let witness = Revalidated {
        shard: shard(),
        target: own_target(&world.store),
        until_us: 1,
    };
    let restart = restart::tests::restart_of(shard(), holder());
    let takeover =
        takeover::Takeover::nominated(restart, &witness, 0, takeover::tests::UNREAD).unwrap();
    let desk = Desk {
        inner: owner_records(&world.setup),
        life: life.clone(),
        marker: Marker::Written,
    };
    let mut plug = Plug {
        disk: &mut world.disk,
        life: life.clone(),
        cntlid: 1,
        faults: Faults::default(),
    };
    let ran = takeover.run(&mut client, &desk, &mut plug).map(drop);
    (ran, life.trace.borrow().clone())
}

#[test]
fn a_former_owner_named_standby_again_takes_over_unless_it_retained_a_refusal() {
    let _unfenced = takeover::tests::Unfenced::set();
    for refuses in [false, true] {
        let mut world = World::over(new_shard());
        let first = world.start(match refuses {
            false => Start::exit_behind("store page 0"),
            true => Start::failing_write(Failed(None)),
        });
        assert_eq!(
            (
                matches!(first.end, End::Exited),
                matches!(first.end, End::Fresh(_)),
                world.marked()
            ),
            (!refuses, refuses, refuses),
            "{:?}",
            first.end
        );
        standby_takes_over_and_names_the_first_owner(&mut world);
        let before = shard_now(&world.store);
        let (ran, trace) = first_owner_takes_over(&mut world);
        let after = shard_now(&world.store);
        if refuses {
            let refused = ran.expect_err("a retained refusal refuses the takeover");
            assert_eq!(
                (refused.check, refused.recovery),
                (takeover::Check::Local(Local::Retained), None)
            );
            assert!(trace.is_empty(), "{trace:?}");
            assert_eq!(after, before);
        } else {
            ran.expect("the former owner's takeover");
            assert_eq!(
                (after.owner, after.attempts),
                (holder().host, before.attempts + 1)
            );
            assert!(
                trace.iter().any(|effect| effect.starts_with("device")),
                "{trace:?}: the trace the refusing arm reads as empty holds a completed takeover's device \
                 commands"
            );
        }
        assert_eq!(world.marked(), refuses);
    }
}

#[test]
fn a_marker_an_earlier_run_left_reads_retained_in_a_restart_a_takeover_and_a_fresh_start() {
    let mark = |world: &World| {
        owner_records(&world.setup)
            .retain_refusal(&local_record())
            .unwrap();
        std::fs::read(marker_path(&world.setup, &local_record())).unwrap()
    };
    let kept = |world: &World| std::fs::read(marker_path(&world.setup, &local_record())).unwrap();

    let mut world = World::over(new_shard());
    let first = world.start(Start::exit_behind("device acquire"));
    assert!(matches!(first.end, End::Exited), "{:?}", first.end);
    let marker = mark(&world);
    let own = own_target(&world.store);
    let restarted = world.start(Start::default());
    let End::Restart(refused) = &restarted.end else {
        panic!("{:?}", restarted.end);
    };
    assert_eq!(
        (refused.check.clone(), refused.flip, restarted.trace.len()),
        (restart::Check::Local(Local::Retained), Some(own), 0)
    );
    assert_eq!((kept(&world), own_target(&world.store)), (marker, own));

    let mut world = World::over(new_shard());
    let first = world.start(Start::exit_behind("store page 0"));
    assert!(matches!(first.end, End::Exited), "{:?}", first.end);
    let marker = mark(&world);
    let unfenced = takeover::tests::Unfenced::set();
    standby_takes_over_and_names_the_first_owner(&mut world);
    let before = shard_now(&world.store);
    let (ran, trace) = first_owner_takes_over(&mut world);
    drop(unfenced);
    assert_eq!(
        (
            ran.map_err(|refused| (refused.check, refused.recovery)),
            trace.len()
        ),
        (Err((takeover::Check::Local(Local::Retained), None)), 0)
    );
    assert_eq!((kept(&world), shard_now(&world.store)), (marker, before));

    let mut world = World::over(new_shard());
    let marker = mark(&world);
    let read = own_target(&world.store);
    let fresh = world.start(Start::default());
    let End::Fresh(refused) = &fresh.end else {
        panic!("{:?}", fresh.end);
    };
    assert_eq!(
        (refused.check.clone(), refused.flip, fresh.trace.len()),
        (Check::Persist(AdmissionError::Retained), Some(read), 0)
    );
    assert_eq!((kept(&world), own_target(&world.store)), (marker, read));
}

fn exit_at(
    world: &mut World,
    outcomes: &[(RecordStep, Scripted)],
    step: RecordStep,
    visit: usize,
) -> (Ran, Reached) {
    let visits = Rc::new(Cell::new(0));
    let counted = Rc::clone(&visits);
    let observe = move |at| {
        if at == step {
            counted.set(counted.get() + 1);
            if counted.get() == visit {
                resume_unwind(Box::new(Exited));
            }
        }
    };
    let (first, reached) = scripted_run(outcomes, observe, || {
        world.start(Start::failing_write(Failed(None)))
    });
    assert!(
        matches!(first.end, End::Exited),
        "{step:?}: {:?}",
        first.end
    );
    assert_eq!(
        (visits.get(), &first.trace[first.trace.len() - 2..]),
        (
            visit,
            &[
                "device activation write".to_owned(),
                "local retention".to_owned()
            ][..]
        ),
        "{step:?}: the process exits at visit {visit} of the step, inside the retention"
    );
    (first, reached)
}

type Stored = Option<Result<LocalRecord, crate::failover::record::RecordError>>;

fn stored(world: &World) -> (Stored, Stored) {
    let decoded = |path: std::path::PathBuf| Some(LocalRecord::decode(&std::fs::read(path).ok()?));
    (
        decoded(world.setup.state.join("authority")),
        decoded(marker_path(&world.setup, &local_record())),
    )
}

fn staging_at(world: &World, step: RecordStep) -> Vec<String> {
    let marker = marker_path(&world.setup, &local_record());
    let name = marker.file_name().unwrap().to_str().unwrap();
    match step {
        RecordStep::Rename => vec![format!("{name}.tmp")],
        _ => Vec::new(),
    }
}

#[test]
fn a_process_exit_inside_the_marker_s_write_retains_the_refusal_only_behind_the_rename() {
    for step in WRITE {
        let mut world = World::over(new_shard());
        exit_at(&mut world, &[], step, 2);
        let renamed = matches!(step, RecordStep::DirectoryOpen | RecordStep::DirectorySync);
        assert_eq!(world.marked(), renamed, "{step:?}");
        assert_eq!(
            world.staged(),
            staging_at(&world, step),
            "{step:?}: the staging entry at the exit"
        );
        let own = own_target(&world.store);
        let second = world.start(Start::default());
        assert_eq!(
            world.staged(),
            [""; 0],
            "{step:?}: the next start's lock sweeps the staging entry"
        );
        match renamed {
            true => {
                let End::Restart(refused) = &second.end else {
                    panic!("{step:?}: {:?}", second.end);
                };
                assert_eq!(
                    (refused.check.clone(), refused.flip),
                    (restart::Check::Local(Local::Retained), Some(own)),
                    "{step:?}"
                );
                assert_eq!(world.attempts(), 1, "{step:?}");
            }
            false => {
                assert!(
                    matches!(second.end, End::Restarted),
                    "{step:?}: {:?}",
                    second.end
                );
                assert_eq!(world.attempts(), 2, "{step:?}");
            }
        }
    }
}

const FIRST_MARKER_SYNC_FAILS: [(RecordStep, Scripted); 2] = [
    (RecordStep::DirectorySync, Scripted::Pass),
    (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
];

#[test]
fn a_process_exit_inside_a_landed_marker_s_second_write_keeps_the_local_record_and_the_retained_refusal()
 {
    for step in WRITE {
        let mut world = World::over(new_shard());
        let own = bumped_target(&world.store);
        exit_at(&mut world, &FIRST_MARKER_SYNC_FAILS, step, 3);
        assert_eq!(
            stored(&world),
            (Some(Ok(local_record())), Some(Ok(local_record()))),
            "{step:?}: (the local record, the marker) at the exit"
        );
        assert_eq!(
            world.staged(),
            staging_at(&world, step),
            "{step:?}: the staging entry at the exit"
        );
        let second = world.start(Start::default());
        assert_eq!(
            world.staged(),
            [""; 0],
            "{step:?}: the next start's lock sweeps the staging entry"
        );
        let End::Restart(refused) = &second.end else {
            panic!("{step:?}: {:?}", second.end);
        };
        assert_eq!(
            (refused.check.clone(), refused.flip, refused.recovery),
            (restart::Check::Local(Local::Retained), Some(own), None),
            "{step:?}: the next start reads the retained refusal with the first start's target"
        );
        assert!(second.trace.is_empty(), "{step:?}: {:?}", second.trace);
        assert_eq!(world.attempts(), 1, "{step:?}");
    }
}

#[test]
fn a_process_exit_behind_the_local_record_s_removal_leaves_the_marker_and_the_restart_reads_absent()
{
    let mut world = World::over(new_shard());
    let outcomes = [
        (RecordStep::Create, Scripted::Pass),
        (RecordStep::Create, Scripted::Pass),
        (RecordStep::Create, Scripted::Errno(libc::EIO)),
        FIRST_MARKER_SYNC_FAILS[0],
        FIRST_MARKER_SYNC_FAILS[1],
    ];
    let (_, reached) = exit_at(&mut world, &outcomes, RecordStep::DirectoryOpen, 3);
    assert_eq!(
        reached.last(),
        Some(&(RecordStep::Unlink, None)),
        "the first marker write fails at its directory sync, the second at its create, and the process \
         exits behind the local record's unlink, at the removal's directory open"
    );
    assert_eq!(
        stored(&world),
        (None, Some(Ok(local_record()))),
        "(the local record, the marker) at the exit"
    );
    let second = world.start(Start::default());
    let End::Restart(refused) = &second.end else {
        panic!("{:?}", second.end);
    };
    assert_eq!(
        (refused.check.clone(), refused.flip, refused.recovery),
        (restart::Check::Local(Local::Absent), None, None),
        "the restart finds no local record beside the marker and requests nothing"
    );
    assert!(second.trace.is_empty(), "{:?}", second.trace);
    assert_eq!(world.attempts(), 1);
}

#[test]
fn a_failed_retention_of_a_named_refusal_outside_the_layout_is_followed_by_a_park_that_bumps_nothing()
 {
    let mut world = World::over(new_shard());
    let own = bumped_target(&world.store);
    let outcomes = [
        (RecordStep::Create, Scripted::Pass),
        (RecordStep::Create, Scripted::Errno(libc::EIO)),
        (RecordStep::Unlink, Scripted::Errno(libc::EIO)),
    ];
    let (first, _) = scripted_run(
        &outcomes,
        |_| {},
        || world.start(Start::confirming(Answer::NameOutside)),
    );
    let End::Fresh(refused) = &first.end else {
        panic!("{:?}", first.end);
    };
    assert_eq!(
        (refused.check.clone(), refused.flip),
        (
            Check::Retention {
                original: Box::new(Check::Named),
                error: AdmissionError::DurableWrite,
            },
            Some(own)
        )
    );
    assert_eq!(
        stored(&world),
        (Some(Ok(local_record())), None),
        "(the local record, the marker): the marker's create and the local record's unlink failed"
    );
    let request = refused
        .retirement(shard(), holder().volume)
        .expect("the request");
    let second = world.start(Start::default());
    let End::Restart(parked) = &second.end else {
        panic!("{:?}", second.end);
    };
    assert_eq!(
        (parked.check.clone(), parked.flip, parked.recovery),
        (restart::Check::Named, None, None),
        "the restart parks on the checkpoint the layout cannot hold"
    );
    assert!(second.trace.is_empty(), "{:?}", second.trace);
    assert_eq!(world.attempts(), 1);
    assert!(
        request.admit(&shard_now(&world.store)).is_ok(),
        "the park commits no bump, so the record still admits the first start's request"
    );
}

crate::failover_unit_test! {
fn a_full_disk_on_the_refusal_marker_then_the_next_start() {
    use crate::bind::record_step::scripted_run;
    let mut clean = World::over(new_shard());
    let (clean_ran, clean_steps) = scripted_run(
        &[],
        |_| {},
        || clean.start(Start::failing_write(Failed(None))),
    );
    eprintln!(
        "MARKER clean end={:?} marked={} local={:?} steps={:?}",
        clean_ran.end,
        clean.marked(),
        clean.local(),
        clean_steps
    );
    let mut full = World::over(new_shard());
    let outcomes = [
        (RecordStep::Create, Scripted::Pass),
        (RecordStep::Create, Scripted::Errno(libc::ENOSPC)),
    ];
    let (full_ran, full_steps) = scripted_run(
        &outcomes,
        |_| {},
        || full.start(Start::failing_write(Failed(None))),
    );
    eprintln!(
        "MARKER full end={:?} marked={} local={:?} steps={:?}",
        full_ran.end,
        full.marked(),
        full.local(),
        full_steps
    );
    let next = full.start(Start::default());
    eprintln!(
        "MARKER next end={:?} marked={} local={:?} trace={:?}",
        next.end,
        full.marked(),
        full.local(),
        next.trace
    );
    let clean_next = clean.start(Start::default());
    eprintln!("MARKER clean-next end={:?} marked={}", clean_next.end, clean.marked());
    assert!(
        matches!(full.local(), Err(Local::Retained)),
        "a full disk keeps the retained refusal: {:?}",
        full.local()
    );
}
}
