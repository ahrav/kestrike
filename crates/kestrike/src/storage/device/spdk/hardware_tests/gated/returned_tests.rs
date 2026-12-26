use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Opened, Refused};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::commands::Road;
use super::owner::Inside;
use super::owner_tests::{Run, shape, tenured_by};
use super::returned::{
    Asked, At, BLOCK, Barred, Clock, Deposed, FORMER, HOLDER, Outcome, Peer, Probe, REFUSAL,
    Return, SERVED, Seen, Sent, Served, Verdict, alone, block_of, judged, line_of, stated, stood,
    tenure_named,
};
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::{NotSole, Pair, Registrant};
use crate::failover::records::{
    AttachmentEvent, ERA, EventKind, Host, RecordedPair, VolumeId, VolumeRecord,
};
use crate::failover::restart::Check;
use crate::host::cause::Cause;
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{Mode, SimControl, SimDisk, sim};
use crate::storage::gate_fixture::{self, Control, Reserving, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange,
    DeviceStatus, Disk, DmaRange, Fenced, LossWord, QuiesceStatus, ReportError, ReservationCommand,
    ReservationLimits, SingleReach, SubmitRefusal,
};

const CONFLICT: DeviceStatus = DeviceStatus::Nvme(0x83 << 1);
const INSTANCE: &str = "i-0123456789abcdef0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Medium {
    /// `Table` returns generic NVMe status 0x83 when the reservation is type 2 and only other pairs hold it.
    /// Otherwise, `Reserving` handles the request.
    Table,
    Ends(DeviceStatus),
    Serves,
    Silent,
    /// `Late` ends the write in success at the first pick behind `PATIENCE_US` of the shared clock.
    Late,
}

#[derive(Default)]
struct Traced {
    admitted: Vec<Pair>,
    writes: Vec<(u64, Vec<u8>)>,
}

struct Conflicting {
    inner: Reserving,
    registry: Control,
    own: Pair,
    medium: Medium,
    control: Option<SimControl>,
    ended: VecDeque<Completion>,
    asked: Rc<Cell<u32>>,
    open: bool,
    traced: Rc<std::cell::RefCell<Traced>>,
    now: Rc<Cell<u64>>,
    late: Option<(CommandToken, u64)>,
}

impl Conflicting {
    fn answer(&self) -> Option<DeviceStatus> {
        let registry = self.registry.borrow();
        let holds = |own: bool| {
            let mut holders = registry.entries.iter().filter(|entry| entry.holder);
            holders.any(|entry| (entry.pair == self.own) == own)
        };
        match self.medium {
            Medium::Table if registry.rtype == 2 && holds(false) && !holds(true) => Some(CONFLICT),
            Medium::Table | Medium::Serves | Medium::Silent | Medium::Late => None,
            Medium::Ends(status) => Some(status),
        }
    }

    fn submitted(&mut self, token: CommandToken) -> Option<Result<(), SubmitRefusal>> {
        self.asked.set(self.asked.get() + 1);
        if !self.open {
            let reason = crate::storage::RefusalReason::NotVerified;
            return Some(Err(SubmitRefusal { reason, code: None }));
        }
        if let Some(status) = self.answer() {
            self.ended.push_back(Completion { token, status });
            return Some(Ok(()));
        }
        if self.medium == Medium::Late {
            self.late = Some((token, self.now.get()));
        }
        matches!(self.medium, Medium::Silent | Medium::Late).then_some(Ok(()))
    }
}

// SAFETY: `Conflicting` passes each submission it forwards to `Reserving` with the caller's arguments unchanged,
// so the caller's `Disk` obligations cover the inner call. A completion it makes itself names the token of one
// submission it accepted and moves no memory.
unsafe impl Disk for Conflicting {
    fn geometry(&self) -> DeviceGeometry {
        self.inner.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if let Some(answered) = self.submitted(token) {
            return answered;
        }
        // SAFETY: The caller satisfies the inner driver's `submit_read` preconditions for the unchanged `token`,
        // `device` and `memory`.
        unsafe { self.inner.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let len = memory.byte_len() as usize;
        // SAFETY: The caller keeps `memory` mapped, initialized and free of a writer for this call, as
        // `submit_write` requires.
        let bytes = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) }.to_vec();
        self.traced
            .borrow_mut()
            .writes
            .push((device.start(), bytes));
        if let Some(answered) = self.submitted(token) {
            return answered;
        }
        // SAFETY: The caller satisfies the inner driver's `submit_write` preconditions for the unchanged `token`,
        // `device` and `memory`.
        unsafe { self.inner.submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.inner.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.inner.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.inner.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller satisfies the inner driver's `submit_reservation` preconditions for the unchanged
        // `token`, `command` and `memory`.
        unsafe { self.inner.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        while sink.remaining() > 0
            && let Some(completion) = self.ended.pop_front()
        {
            sink.push(completion).expect("a sink with room");
        }
        if let Some((token, at)) = self.late
            && self.now.get() > at + PATIENCE_US
            && sink.remaining() > 0
        {
            let status = DeviceStatus::Nvme(0);
            sink.push(Completion { token, status })
                .expect("a sink with room");
            self.late = None;
        }
        if let Some(control) = &self.control {
            control.tick(64);
        }
        self.inner.pick_completions(sink);
    }

    fn drained(&self) -> bool {
        self.ended.is_empty() && self.inner.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.traced.borrow_mut().admitted.push(gate.own());
        self.open |= gate.own() == self.own;
        self.inner.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.inner.quiesce();
        if status == QuiesceStatus::Stopped {
            self.ended.clear();
        }
        status
    }

    fn service(&mut self) {
        if let Some(control) = &self.control {
            control.tick(64);
        }
        self.inner.service();
    }

    fn lost(&self) -> bool {
        self.inner.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.inner.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.inner.attach_facts()
    }
}

struct Stood {
    registry: Control,
    limits: ReservationLimits,
    pinned: Option<Pair>,
    medium: Medium,
    control: Option<SimControl>,
    asked: Rc<Cell<u32>>,
    traced: Rc<std::cell::RefCell<Traced>>,
    now: Rc<Cell<u64>>,
}

impl Stood {
    fn new(registry: &Control) -> Self {
        Self {
            registry: Rc::clone(registry),
            limits: super::owner::limits().unwrap(),
            pinned: None,
            medium: Medium::Table,
            control: None,
            asked: Rc::default(),
            traced: Rc::default(),
            now: Rc::default(),
        }
    }
}

impl<'a> Inside<'a, Sim<'a>> for Stood {
    type Inner = Conflicting;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn issued(&self, _: &Sim<'a>, caller: Pair) -> Pair {
        self.pinned.unwrap_or(caller)
    }

    fn gated(&mut self, rig: &mut Sim<'a>) -> Result<Capped<SimDisk>, Refused> {
        let disk = rig.driver()?;
        self.control = rig.control().cloned();
        Ok(disk)
    }

    fn binds(&self, _: &Sim<'a>, _: &FreshRecords<'_>) -> Result<(), String> {
        Ok(())
    }

    fn unproven(&self, _: &Sim<'a>) -> bool {
        false
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Conflicting> {
        let bytes = capped.geometry().capacity;
        let own = self.pinned.unwrap_or(pair);
        let inner =
            reserving_as(capped.into_inner(), &self.registry, own, 1).with_limits(self.limits);
        let conflicting = Conflicting {
            inner,
            registry: Rc::clone(&self.registry),
            own,
            medium: self.medium,
            control: self.control.clone(),
            ended: VecDeque::new(),
            asked: Rc::clone(&self.asked),
            open: false,
            traced: Rc::clone(&self.traced),
            now: Rc::clone(&self.now),
            late: None,
        };
        Capped::new(conflicting, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }

    fn unwrap(&mut self, disk: Capped<Conflicting>) -> Capped<SimDisk> {
        let bytes = disk.geometry().capacity;
        Capped::new(disk.into_inner().inner.into_disk(), bytes)
            .unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }
}

fn own() -> Pair {
    crate::failover::fresh::tests::own()
}

fn peer() -> Pair {
    gate_fixture::foreign()
}

fn row(pair: Pair, holder: bool) -> Registrant {
    Registrant {
        cntlid: 20,
        pair,
        holder,
    }
}

fn shown(registry: &Control, rtype: u8, rows: &[Registrant]) {
    let mut registry = registry.borrow_mut();
    (registry.rtype, registry.entries) = (rtype, rows.to_vec());
}

fn clock() -> Clock {
    clock_over(Rc::default())
}

fn clock_over(read: Rc<Cell<u64>>) -> Clock {
    Rc::new(move || {
        read.set(read.get() + 1_000);
        At {
            boot_us: Some(read.get()),
            wall_us: Some(1_700_000_000_000_000 + read.get()),
        }
    })
}

struct Planted {
    table: fn(&Control),
    store: fn(&Setup),
    medium: Medium,
    pinned: Option<Pair>,
    byte: u64,
    peer: Option<Peer>,
    spare: u64,
    put_fails: bool,
    instance: Option<&'static str>,
    /// `parting` runs the tenure under `served_by` in a cell's state directory and is the tenure's answer there.
    parting: Option<bool>,
}

fn peers() -> Peer {
    Peer {
        successor: peer(),
        former: own(),
    }
}

const PATIENCE_US: u64 = 50_000;

fn held_by_the_peer(registry: &Control) {
    shown(registry, 2, &[row(peer(), true)]);
}

impl Default for Planted {
    fn default() -> Self {
        Self {
            table: held_by_the_peer,
            store: |_| {},
            medium: Medium::Table,
            pinned: None,
            byte: shape().bytes,
            peer: Some(peers()),
            spare: 0,
            put_fails: false,
            instance: Some(INSTANCE),
            parting: None,
        }
    }
}

struct Case {
    record: Value,
    exit: i32,
    verdict: Verdict,
    registry: Control,
    traced: Traced,
    fresh: Vec<ReservationCommand>,
    medium: u32,
    stopped: Stopped,
    stops: u32,
    contained: u32,
    setup: Setup,
}

type Arena = crate::storage::BufferArena<TestPlatform>;

/// `staged` runs `run` over the store that two accepted tenures of this host left and `planted` then changed.
fn staged<T>(
    planted: &Planted,
    run: impl for<'a> FnOnce(Setup, &'a Arena, Sim<'a>, Stood, Control) -> T,
) -> T {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    if planted.spare > 0 {
        rig.media = crate::storage::device::sim::media(shape().bytes + 4096 + planted.spare);
    }
    let registry = registry();
    let mut adapter = Stood::new(&registry);
    for ordinal in 1..=2 {
        let tenured = tenured_by(&mut rig, &mut adapter, &setup, Run::of(ordinal));
        assert_ne!(tenured.open, Opened::Refused, "premise: {tenured:?}");
    }
    (planted.table)(&registry);
    (planted.store)(&setup);
    (adapter.medium, adapter.pinned) = (planted.medium, planted.pinned);
    run(setup, &arena, rig, adapter, registry)
}

fn returned(planted: Planted) -> Case {
    staged(&planted, |setup, arena, rig, adapter, registry| {
        returned_over(&planted, setup, arena, rig, adapter, registry)
    })
}

fn returned_over<'a>(
    planted: &Planted,
    setup: Setup,
    arena: &'a Arena,
    mut rig: Sim<'a>,
    adapter: Stood,
    registry: Control,
) -> Case {
    let (stops, depth) = (rig.stops, rig.planner().table_depth);
    let (logged, asked) = (registry.borrow().log.len(), Rc::clone(&adapter.asked));
    asked.set(0);
    let traced = Rc::clone(&adapter.traced);
    traced.take();
    let now = Rc::clone(&adapter.now);
    let probe = Probe {
        byte: planted.byte,
        peer: planted.peer,
        patience_us: PATIENCE_US,
        clock: clock_over(now),
    };
    let (mut kept, mut ran) = (None, None);
    let tenure = |road: &mut Return| {
        let mut deposed = road.deposed(adapter, (arena, depth), &setup.lock);
        let tenured = tenured_by(&mut rig, &mut deposed, &setup, Run::of(3));
        let clean = tenured.stopped == Stopped::Clean;
        Road::served(road, &tenured, (clean, true), None);
        (kept, ran) = (Some(deposed), Some(tenured));
    };
    let limits = super::owner::limits().unwrap();
    let mut line = Vec::new();
    let mut put = |dir: &std::path::Path, name: &str, bytes: &[u8], form| {
        line = bytes.to_vec();
        if planted.put_fails {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        super::super::cell::commands::put(dir, name, bytes, form)?;
        let stands = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(stands, bytes, "the record stands as the owner built it");
        Ok(())
    };
    let exit = match planted.parting {
        None => {
            let base = super::super::cell::inputs::Base {
                run: RUN.to_owned(),
                cycle: CYCLE,
                ..super::authority::based(setup.state.clone())
            };
            let mut road = Return::new((RUN.to_owned(), CYCLE, 3), probe);
            tenure(&mut road);
            let after = tenure_named(&setup.lock).ok();
            let exit = road.published(&base, (planted.instance, after), &mut put);
            exit.expect("a tenure that reached its adapter publishes")
        }
        Some(handed) => {
            let mut cycle = super::commands_tests::custody::Cycle::new();
            cycle.started(1);
            let entered = |road: &mut Return, lock| {
                drop::<super::super::cell::binding::OwnerLock>(lock);
                tenure(road);
                (handed, tenure_named(&setup.lock).ok())
            };
            let named = (1, planted.instance);
            let base = cycle.base();
            let exit = super::returned::served_by(&base, named, probe, entered, &mut put);
            let ended = super::super::cell::exercise::ending(&cycle.state, 1, &base);
            assert_eq!(
                ended,
                Ok(Some((1, false))),
                "the end record behind a refused open"
            );
            exit
        }
    };
    let (deposed, tenured) = (kept.unwrap(), ran.unwrap());
    drop(deposed);
    let record = stated(std::str::from_utf8(&line).unwrap()).unwrap();
    let verdict = judged(&record, limits).unwrap();
    let fresh = registry.borrow().log[logged..].to_vec();
    Case {
        record,
        exit,
        verdict,
        fresh,
        traced: traced.take(),
        registry,
        medium: asked.get(),
        stopped: tenured.stopped.clone(),
        stops: rig.stops - stops,
        contained: rig.contained,
        setup,
    }
}

#[test]
fn a_returned_owner_behind_a_takeover_reads_the_successor_alone_and_its_write_ends_in_conflict() {
    let case = returned(Planted::default());
    assert_eq!(case.verdict.faults, Vec::<String>::new(), "{}", case.record);
    assert_eq!((case.verdict.exit(), case.verdict.served), (0, Served::No));
    assert_eq!(
        case.exit, 0,
        "the owner's own publication exits by the verdict"
    );
    let sent = "kestrike returned write: run simulated cycle 1 ordinal 3 boot_us 2000 \
                wall_us 1700000000002000\n";
    let block: Vec<u8> = sent.bytes().cycle().take(4096).collect();
    assert_eq!(
        case.traced.admitted,
        [own()],
        "one admission, of this host's own pair"
    );
    assert_eq!(
        case.traced.writes,
        [(shape().bytes, block.clone())],
        "one write, of the line"
    );
    assert_eq!(case.record["write"]["line"], sent);
    let digest = super::super::cell::tools::sha256_of(&block);
    assert_eq!(case.record["write"]["sha256"], digest.as_str());
    assert_eq!(case.record["capacity"], shape().bytes + 4096);
    assert_eq!(
        (
            line_of(
                (RUN, CYCLE, 3),
                At {
                    boot_us: Some(2000),
                    wall_us: Some(1_700_000_000_002_000)
                }
            )
            .as_str(),
            block_of(sent)
        ),
        (sent, block)
    );
    let record = &case.record;
    assert_eq!(
        record["open"]["reason_code"],
        "Exit::Retire restart::Check::NotHolding"
    );
    assert_eq!(record["tenure"]["before"], record["tenure"]["after"]);
    assert_eq!(
        record["tenure"]["before"],
        json!({"generation": 1, "attempts": 2})
    );
    assert_eq!(record["report"]["type"], 2);
    let rows = record["report"]["registrants"].as_array().unwrap();
    let (key, host) = super::super::fence_premise::reserve::named(peer());
    assert_eq!(
        rows,
        &[json!({"cntlid": 20, "key": key, "host": host, "holder": true})]
    );
    let saved = super::super::fence_premise::reserve::named(own()).1;
    let attach = json!({"starts": 1, "issues": saved, "host_id": saved});
    assert_eq!(record["attach"], attach);
    assert_eq!(record["own"]["host"], saved);
    assert_eq!(record["barred"], json!({"reservation": 0, "medium": 0}));
    assert_eq!(record["gate"]["opened"], true);
    let write = &record["write"];
    assert_eq!(
        write["status"],
        json!({"nvme": 0x106, "type": 0, "code": 0x83})
    );
    assert_eq!(
        (&write["byte"], &write["len"]),
        (&json!(shape().bytes), &json!(4096))
    );
    assert_eq!((case.stops, case.contained), (1, 0));
    assert_eq!(case.verdict.holder.map(|holder| holder.pair), Some(peer()));
    let log = case.registry.borrow().log.clone();
    let reports = log.iter().filter(|command| command.is_report()).count();
    assert_eq!(
        log.len() - reports,
        3,
        "the two tenures' own commands alone: {log:?}"
    );
}
