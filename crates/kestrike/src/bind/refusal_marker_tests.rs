use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

use super::authority::FreshRecords;
use super::authority_tests::{Setup, marker_path, owner_records, owner_setup};
use super::record_step::{RecordStep, SCRIPT, Script};
use crate::failover::admission::AdmissionError;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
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
use crate::failover::restart::{self, Driver, Failed, Local, LocalSource};
use crate::failover::retire::Target;
use crate::failover::takeover;
use crate::failover::takeover::tests::{c_host, c_pair, designate, stored_c, takeover_of};
use crate::host::recover::{Role, role};
use crate::storage::activation::RECORD_LEN;
use crate::storage::gate_fixture::encode_report;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Refusal, Store, StoreError, Unavailable, Write,
};
use crate::storage::store_tests::{client, shard};
use crate::storage::{DeviceStatus, Fenced, LineagePreempt, SelfPreempt};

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
}

fn guarded<T>(run: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => Some(result),
        Err(payload) if payload.is::<Exited>() => None,
        Err(payload) => resume_unwind(payload),
    }
}

enum Answer {
    Refuse(Refusal),
    Unknown,
    Garble,
    Name,
    Depose,
}

struct Wire {
    inner: Shared,
    life: Rc<Life>,
    bump: Option<Refusal>,
    confirm: Option<Answer>,
    shard_writes: usize,
}

impl Store for Wire {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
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
            if self.shard_writes == 1
                && let Some(refusal) = self.bump.take()
            {
                return Outcome::NotCommitted(refusal);
            }
            if self.shard_writes == 2 {
                match self.confirm.take() {
                    Some(Answer::Refuse(refusal)) => return Outcome::NotCommitted(refusal),
                    Some(Answer::Unknown) => return Outcome::Unknown,
                    Some(Answer::Garble) => raw(&self.inner, |_| vec![0; 3]),
                    Some(Answer::Name) => raw(&self.inner, |record| named(record).encode()),
                    Some(Answer::Depose) => raw(&self.inner, |record| deposed(record).encode()),
                    None => {}
                }
            }
        }
        self.inner.write(key, write)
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

fn named(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        checkpoint: Some(crate::failover::records::NamedCheckpoint {
            slot: 0,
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

    fn release_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if !self.life.effect("local release") {
            return Err(AdmissionError::DurableWrite);
        }
        self.inner.release_refusal(record)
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
}

#[derive(Debug)]
enum End {
    Exited,
    Activated,
    Restarted,
    Fresh(Refused),
    Restart(restart::Refused),
}

#[derive(Default)]
struct Start {
    exits: Option<usize>,
    faults: Faults,
    bump: Option<Refusal>,
    confirm: Option<Answer>,
    marker: Marker,
}

struct Ran {
    end: End,
    trace: Vec<String>,
    late: usize,
}

impl World {
    fn over(store: Shared) -> Self {
        Self {
            setup: owner_setup(),
            store,
            disk: Disk::default(),
        }
    }

    fn start(&mut self, start: Start) -> Ran {
        let life = Life::of(start.exits);
        let wire = Wire {
            inner: self.store.clone(),
            life: life.clone(),
            bump: start.bump,
            confirm: start.confirm,
            shard_writes: 0,
        };
        let mut client = Client::open(wire, MemLog::default()).unwrap();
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
                let run = guarded(|| restart.run(&mut client, &desk, &mut plug).map(drop));
                match run {
                    None => End::Exited,
                    Some(Ok(())) => End::Restarted,
                    Some(Err(refused)) => End::Restart(refused),
                }
            }
            other => panic!("the role read gave {other:?}"),
        };
        Ran {
            end,
            trace: life.trace.borrow().clone(),
            late: life.late.get(),
        }
    }

    fn marked(&self) -> bool {
        marker_path(&self.setup, &local_record()).exists()
    }

    fn local(&self) -> Result<LocalRecord, Local> {
        owner_records(&self.setup).local()
    }

    fn attempts(&self) -> u32 {
        shard_now(&self.store).attempts
    }
}

fn new_shard() -> Shared {
    store(shard_record(0), volume_record())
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

fn own_target(store: &Shared) -> Target {
    Target::of(&shard_now(store))
}

#[test]
fn a_first_acquisition_whose_process_exits_leaves_no_marker_and_the_second_start_follows_the_records()
 {
    for (kind, shard_of) in [
        ("a new shard", new_shard as fn() -> Shared),
        ("a flipped shard", flipped_shard),
    ] {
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
            assert_eq!(
                matches!(first.end, End::Exited),
                behind < EFFECTS.len(),
                "{name}: {:?}",
                first.end
            );
            assert!(!world.marked(), "{name}: no refusal, no marker");
            let second = world.start(Start::default());
            assert_eq!((first.late, second.late), (0, 0), "{name}");
            match behind {
                1 | 2 => {
                    assert!(
                        matches!(second.end, End::Activated),
                        "{name}: {:?}",
                        second.end
                    );
                    assert_eq!(world.attempts(), 1, "{name}");
                }
                3..=5 => {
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

fn locals(trace: &[String]) -> Vec<&str> {
    trace
        .iter()
        .map(String::as_str)
        .filter(|effect| effect.starts_with("local"))
        .collect()
}

#[test]
fn each_refusal_from_the_activation_write_on_that_requests_a_flip_retains_it_before_the_run_returns()
 {
    let status = Failed(Some(DeviceStatus::Nvme(0x02 << 1)));
    let write = |failed| Start {
        faults: Faults {
            write: Some(failed),
            ..Faults::default()
        },
        ..Start::default()
    };
    let confirm = |answer| Start {
        confirm: Some(answer),
        ..Start::default()
    };
    type Judge = fn(&Check) -> bool;
    let rows: Vec<(&str, Start, Judge, bool)> = vec![
        (
            "a write with no completion",
            write(Failed(None)),
            |check| *check == Check::Write(Failed(None)),
            true,
        ),
        (
            "a write with a status that does not end the tenure",
            write(status),
            |check| matches!(check, Check::Write(Failed(Some(_)))),
            true,
        ),
        (
            "a Confirm the store rejects",
            confirm(Answer::Refuse(Refusal::Rejected)),
            |check| *check == Check::Confirm(StoreError::Refused(Refusal::Rejected)),
            true,
        ),
        (
            "a Confirm the store denies",
            confirm(Answer::Refuse(Refusal::Denied)),
            |check| *check == Check::Confirm(StoreError::Refused(Refusal::Denied)),
            true,
        ),
        (
            "a Confirm whose reread does not decode",
            confirm(Answer::Garble),
            |check| matches!(check, Check::Confirm(StoreError::Codec(_))),
            false,
        ),
        (
            "a Confirm whose reread names a checkpoint",
            confirm(Answer::Name),
            |check| *check == Check::Named,
            true,
        ),
    ];
    for (name, start, judge, readable) in rows {
        let mut world = World::over(new_shard());
        let first = world.start(start);
        let End::Fresh(refused) = &first.end else {
            panic!("{name}: {:?}", first.end);
        };
        let own = Target {
            attempts: 1,
            ..Target::of(&shard_record(0))
        };
        assert!(judge(&refused.check), "{name}: {:?}", refused.check);
        assert_eq!(refused.flip, Some(own), "{name}");
        assert_eq!(
            (locals(&first.trace), first.trace.last().map(String::as_str)),
            (
                vec!["local record", "local retention"],
                Some("local retention")
            ),
            "{name}: the one retention is the run's last effect"
        );
        assert_eq!(
            LocalRecord::decode(
                &std::fs::read(marker_path(&world.setup, &local_record())).unwrap()
            ),
            Ok(local_record()),
            "{name}"
        );
        assert_eq!(world.local(), Err(Local::Retained), "{name}");
        if !readable {
            continue;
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

#[test]
fn a_refusal_that_requests_no_flip_or_precedes_the_boundary_and_a_whole_activation_leave_no_marker()
{
    let ending = Failed(Some(DeviceStatus::Nvme(0x83 << 1)));
    let faulty = |faults| Start {
        faults,
        ..Start::default()
    };
    let failing = |name| {
        faulty(Faults {
            fail: Some(name),
            ..Faults::default()
        })
    };
    let confirm = |answer| Start {
        confirm: Some(answer),
        ..Start::default()
    };
    type Judge = fn(&Check) -> bool;
    let rows: Vec<(&str, Start, Judge, bool)> = vec![
        (
            "a write that ends the tenure",
            faulty(Faults {
                write: Some(ending),
                ..Faults::default()
            }),
            |check| matches!(check, Check::Write(_)),
            false,
        ),
        (
            "a read-back that ends the tenure",
            faulty(Faults {
                read: Some(ending),
                ..Faults::default()
            }),
            |check| matches!(check, Check::Read(_)),
            false,
        ),
        (
            "two torn read-backs",
            faulty(Faults {
                torn: 2,
                ..Faults::default()
            }),
            |check| matches!(check, Check::Activation(_)),
            false,
        ),
        (
            "a Confirm of unknown outcome",
            confirm(Answer::Unknown),
            |check| *check == Check::Confirm(StoreError::Unknown),
            false,
        ),
        (
            "a Confirm that was not sent",
            confirm(Answer::Refuse(Refusal::Unsent)),
            |check| *check == Check::Confirm(StoreError::Refused(Refusal::Unsent)),
            false,
        ),
        (
            "a Confirm whose reread names another owner",
            confirm(Answer::Depose),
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
    ];
    for (name, start, judge, flips) in rows {
        let mut world = World::over(new_shard());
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
    let mut world = World::over(new_shard());
    let whole = world.start(Start::default());
    assert!(matches!(whole.end, End::Activated), "{:?}", whole.end);
    assert_eq!(locals(&whole.trace), ["local record"]);
    assert_eq!((world.marked(), world.local()), (false, Ok(local_record())));
}

#[test]
fn a_process_exit_between_a_late_flip_and_its_marker_leaves_no_refusal_and_the_restart_runs() {
    let ahead = |start: Start| Start {
        marker: Marker::ExitAhead,
        ..start
    };
    let write = || Start {
        faults: Faults {
            write: Some(Failed(None)),
            ..Faults::default()
        },
        ..Start::default()
    };
    let confirm = |answer| Start {
        confirm: Some(answer),
        ..Start::default()
    };
    let rows: Vec<(&str, Start, &str, Option<Refusal>)> = vec![
        ("a failed write", write(), "device activation write", None),
        (
            "a rejected Confirm that then passes",
            confirm(Answer::Refuse(Refusal::Rejected)),
            "store shard",
            None,
        ),
        (
            "a rejected Confirm whose store still rejects",
            confirm(Answer::Refuse(Refusal::Rejected)),
            "store shard",
            Some(Refusal::Rejected),
        ),
        (
            "a denied Confirm whose store still denies",
            confirm(Answer::Refuse(Refusal::Denied)),
            "store shard",
            Some(Refusal::Denied),
        ),
        (
            "a Confirm whose reread names a checkpoint",
            confirm(Answer::Name),
            "store shard",
            None,
        ),
    ];
    for (name, start, last, stays) in rows {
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
        let second = world.start(Start {
            bump: stays,
            ..Start::default()
        });
        match stays {
            None => {
                assert!(
                    matches!(second.end, End::Restarted),
                    "{name}: {:?}",
                    second.end
                );
                assert_eq!(world.attempts(), 2, "{name}");
            }
            Some(refusal) => {
                let End::Restart(held) = &second.end else {
                    panic!("{name}: {:?}", second.end);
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
                    "{name}: the restart's own first write meets the fault and holds"
                );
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
        faults: Faults {
            write: Some(Failed(None)),
            ..Faults::default()
        },
        marker: Marker::ExitBehind,
        ..Start::default()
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
    let life = Life::of(None);
    let wire = Wire {
        inner: world.store.clone(),
        life: life.clone(),
        bump: None,
        confirm: None,
        shard_writes: 0,
    };
    let mut client = Client::open(wire, MemLog::default()).unwrap();
    let witness = Revalidated {
        shard: shard(),
        target: own_target(&world.store),
        until_us: 1,
    };
    let restart = restart::tests::restart_of(shard(), holder());
    let takeover = takeover::Takeover::nominated(restart, &witness, 0).unwrap();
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
    for refuses in [false, true] {
        let mut world = World::over(new_shard());
        let first = world.start(match refuses {
            false => Start {
                exits: Some(11),
                ..Start::default()
            },
            true => Start {
                faults: Faults {
                    write: Some(Failed(None)),
                    ..Faults::default()
                },
                ..Start::default()
            },
        });
        assert_eq!(
            (matches!(first.end, End::Fresh(_)), world.marked()),
            (refuses, refuses),
            "{:?}",
            first.end
        );
        standby_takes_over_and_names_the_first_owner(&mut world);
        let before = shard_now(&world.store);
        let (ran, trace) = first_owner_takes_over(&mut world);
        let after = shard_now(&world.store);
        if refuses {
            let refused = ran.expect_err("a retained refusal refuses the takeover");
            assert_eq!(refused.check, takeover::Check::Local(Local::Retained));
            assert!(trace.is_empty(), "{trace:?}");
            assert_eq!(after, before);
        } else {
            ran.expect("the former owner's takeover");
            assert_eq!(
                (after.owner, after.attempts),
                (holder().host, before.attempts + 1)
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
    let first = world.start(Start {
        exits: Some(6),
        ..Start::default()
    });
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
    let first = world.start(Start {
        exits: Some(11),
        ..Start::default()
    });
    assert!(matches!(first.end, End::Exited), "{:?}", first.end);
    let marker = mark(&world);
    standby_takes_over_and_names_the_first_owner(&mut world);
    let before = shard_now(&world.store);
    let (ran, trace) = first_owner_takes_over(&mut world);
    assert_eq!(
        (ran.map_err(|refused| refused.check), trace.len()),
        (Err(takeover::Check::Local(Local::Retained)), 0)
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

const MARKER_WRITE: [RecordStep; 7] = [
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::Link,
    RecordStep::Rename,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];

#[test]
fn a_process_exit_inside_the_marker_s_write_retains_the_refusal_only_behind_the_rename() {
    for step in MARKER_WRITE {
        let mut world = World::over(new_shard());
        let reached = Rc::new(Cell::new(0));
        let counted = Rc::clone(&reached);
        SCRIPT.set(Some(Script {
            outcomes: vec![],
            reached: vec![],
            observe: Box::new(move |at| {
                if at == step {
                    counted.set(counted.get() + 1);
                    if counted.get() == 2 {
                        resume_unwind(Box::new(Exited));
                    }
                }
            }),
        }));
        let first = world.start(Start {
            faults: Faults {
                write: Some(Failed(None)),
                ..Faults::default()
            },
            ..Start::default()
        });
        SCRIPT.take().unwrap();
        assert!(
            matches!(first.end, End::Exited),
            "{step:?}: {:?}",
            first.end
        );
        assert_eq!(
            (reached.get(), &first.trace[first.trace.len() - 2..]),
            (
                2,
                &[
                    "device activation write".to_owned(),
                    "local retention".to_owned()
                ][..]
            ),
            "{step:?}: the local record's write passed the step, and the marker's write exited at it"
        );
        let renamed = matches!(step, RecordStep::DirectoryOpen | RecordStep::DirectorySync);
        assert_eq!(world.marked(), renamed, "{step:?}");
        let own = own_target(&world.store);
        let second = world.start(Start::default());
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
