use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Opened, Refused};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::tools::hex;
use super::commands::Road;
use super::owner::{Admitting, Attacher, Inside, Stored};
use super::owner_tests::{Run, shape, tenured_by};
use super::returned::{
    Asked, At, BLOCK, Barred, Clock, Deposed, Ended, FORMER, HOLDER, Outcome, Peer, Probe, REFUSAL,
    Return, SERVED, Seen, Sent, Served, Stated, Verdict, alone, block_of, judged, line_of,
    recorded, stated, stood, tenure_named,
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

    fn ring(&mut self) -> u32 {
        self.inner.ring()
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

    fn fresh(
        &mut self,
        rig: &mut Sim<'a>,
        _: &FreshRecords<'_>,
        _: Admitting,
        _: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.gated(rig).map(|disk| (disk, Attacher::Rig))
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

fn faults(case: &Case, part: &str) -> bool {
    case.verdict.faults.iter().any(|fault| fault.contains(part))
}

#[test]
fn a_write_the_device_serves_behind_the_successor_s_report_fails_the_case_with_exit_3() {
    let case = returned(Planted {
        medium: Medium::Serves,
        ..Planted::default()
    });
    assert_eq!(
        (case.verdict.exit(), case.verdict.served),
        (3, Served::Yes),
        "{}",
        case.record
    );
    assert_eq!(SERVED, 3);
    assert_eq!(case.record["write"]["outcome"], "ended");
    assert_eq!(
        case.record["write"]["status"],
        json!({"kernel": 4096}),
        "the status is kept"
    );
    assert!(faults(&case, "0x83"), "{:?}", case.verdict.faults);
    assert_eq!(case.medium, 1, "one write and no second try");
}

#[test]
fn a_write_that_ends_with_another_status_than_generic_0x83_fails_the_case_and_keeps_the_status() {
    let rows: [(u16, u64, u64); 4] = [
        (0x1b << 1, 0, 0x1b),
        ((2 << 9) | (0x80 << 1), 2, 0x80),
        (0x07 << 1, 0, 0x07),
        ((1 << 9) | (0x83 << 1), 1, 0x83),
    ];
    for (raw, kind, code) in rows {
        let case = returned(Planted {
            medium: Medium::Ends(DeviceStatus::Nvme(raw)),
            ..Planted::default()
        });
        assert_eq!(
            (case.verdict.exit(), case.verdict.served),
            (1, Served::No),
            "{raw:#x}"
        );
        let kept = json!({"nvme": raw, "type": kind, "code": code});
        assert_eq!(case.record["write"]["status"], kept, "{raw:#x}");
        assert_eq!(case.verdict.faults.len(), 1, "{:?}", case.verdict.faults);
        assert!(faults(&case, "0x83"), "{:?}", case.verdict.faults);
        assert_eq!(case.medium, 1, "{raw:#x}: one write and no second try");
    }
    let forms: [(u16, i32, Served); 5] = [
        ((1 << 15) | (0x83 << 1), 0, Served::No),
        ((1 << 14) | (0x83 << 1), 0, Served::No),
        ((0x83 << 1) | 1, 0, Served::No),
        (1, 3, Served::Yes),
        (1 << 15, 3, Served::Yes),
    ];
    for (raw, exit, served) in forms {
        let case = returned(Planted {
            medium: Medium::Ends(DeviceStatus::Nvme(raw)),
            ..Planted::default()
        });
        let read = (case.exit, case.verdict.served);
        assert_eq!(
            read,
            (exit, served),
            "{raw:#x}: the word with its phase, more or retry bit"
        );
    }
}

#[test]
fn a_report_that_names_the_former_owner_beside_the_successor_or_nobody_sends_no_write() {
    type Table = fn(&Control);
    let rows: [(Table, &str, &str); 3] = [
        (
            |registry| shown(registry, 2, &[row(own(), false), row(peer(), true)]),
            "Exit::Retire restart::Check::NotHolding",
            "the Report names 2 registrants",
        ),
        (
            |registry| shown(registry, 0, &[]),
            "Exit::Refused Restart(Unheld)",
            "the Report names 0 registrants",
        ),
        (
            |registry| shown(registry, 2, &[row(peer(), false)]),
            "Exit::Retire restart::Check::NotHolding",
            "the Report's one registrant holds nothing",
        ),
    ];
    for (table, code, fault) in rows {
        let case = returned(Planted {
            table,
            ..Planted::default()
        });
        assert_eq!(case.record["open"]["reason_code"], code, "{}", case.record);
        assert_eq!(case.verdict.exit(), 1, "{fault}");
        assert!(faults(&case, fault), "{fault}: {:?}", case.verdict.faults);
        assert_eq!(case.record["gate"]["opened"], false, "{fault}");
        assert_eq!(case.record["write"], Value::Null, "{fault}");
        assert_eq!(case.medium, 0, "{fault}: the device saw no write");
        assert!(faults(&case, "the case sent no write"), "{fault}");
    }
}

#[test]
fn a_holder_under_the_former_owner_s_identifier_sends_no_write() {
    let aliased = Pair {
        exhid: own().exhid,
        key: peer().key,
    };
    for holder in [row(aliased, true), row(own(), true)] {
        let fault = "the Report's holder registered under this host's identifier";
        let limits = super::owner::limits().unwrap();
        let mut bytes = gate_fixture::encode_report(2, &[holder]);
        bytes.resize(limits.report_bytes() as usize, 0);
        let refused = alone(&bytes, limits, own()).unwrap_err();
        assert!(refused.contains(fault), "{refused}");
    }
    let case = returned(Planted {
        table: |registry| shown(registry, 2, &[row(own(), true)]),
        ..Planted::default()
    });
    assert_eq!(case.verdict.exit(), 1, "{}", case.record);
    assert_eq!((&case.record["write"], case.medium), (&Value::Null, 0));
    assert_eq!(
        case.record["barred"]["reservation"], 1,
        "the self preempt met the bar"
    );
    assert_eq!(
        case.fresh
            .iter()
            .filter(|command| !command.is_report())
            .count(),
        0
    );
    assert!(faults(&case, "met the bar"), "{:?}", case.verdict.faults);
    assert_ne!(
        case.record["tenure"]["before"], case.record["tenure"]["after"],
        "a bump"
    );
    assert!(
        faults(&case, "ahead of the restart"),
        "{:?}",
        case.verdict.faults
    );
}

fn seen_with(bytes: Vec<u8>) -> Seen {
    Seen {
        starts: 1,
        host_id: Some(own().exhid),
        commands: vec![Asked {
            command: "report",
            ended: Outcome::Ended {
                status: DeviceStatus::Nvme(0),
                at: At::default(),
                bytes,
            },
        }],
        ..Seen::default()
    }
}

fn report_of(rtype: u8, rows: &[Registrant]) -> Vec<u8> {
    let limits = super::owner::limits().unwrap();
    let mut bytes = gate_fixture::encode_report(rtype, rows);
    bytes.resize(limits.report_bytes() as usize, 0);
    bytes
}

fn not_holding() -> Cause {
    Cause::Restart(Check::NotHolding(NotSole::ForeignHolder))
}

#[test]
fn the_gate_opens_behind_the_successor_s_report_alone_and_names_each_condition_it_misses() {
    let limits = super::owner::limits().unwrap();
    let alone_held = || seen_with(report_of(2, &[row(peer(), true)]));
    let cause = not_holding();
    assert_eq!(
        alone_held().gate((Some(own()), Some(peers())), Some(&cause), false, limits),
        Ok(own())
    );
    let mut zeroed = report_of(2, &[row(peer(), true)]);
    let id = peer().exhid.bytes();
    let at = zeroed.windows(16).position(|window| window == id).unwrap();
    zeroed[at..at + 16].fill(0);
    type Plant = fn(&mut Seen);
    let rows: [(Plant, &str); 7] = [
        (|seen| seen.reservation = 1, "met the bar"),
        (|seen| seen.medium = 1, "met the bar"),
        (|seen| seen.starts = 2, "2 drivers started"),
        (
            |seen| seen.host_id = Some(peer().exhid),
            "the driver's identifier differs",
        ),
        (
            |seen| seen.host_id = None,
            "the driver's identifier differs",
        ),
        (
            |seen| seen.commands.push(seen.commands[0].clone()),
            "asked 2 reservation commands",
        ),
        (
            |seen| {
                let Outcome::Ended { status, .. } = &mut seen.commands[0].ended else {
                    unreachable!()
                };
                *status = DeviceStatus::Nvme(0x83 << 1);
            },
            "the Report ended",
        ),
    ];
    for (plant, fault) in rows {
        let mut seen = alone_held();
        plant(&mut seen);
        let refused = seen
            .gate((Some(own()), Some(peers())), Some(&cause), false, limits)
            .unwrap_err();
        assert!(refused.contains(fault), "{fault}: {refused}");
    }
    let held = alone_held();
    let other = Cause::Restart(Check::Unheld);
    let closed = [
        (
            held.gate((Some(own()), Some(peers())), Some(&other), false, limits),
            "the open ended",
        ),
        (
            held.gate((Some(own()), Some(peers())), None, false, limits),
            "the open ended",
        ),
        (
            held.gate((Some(own()), Some(peers())), Some(&cause), true, limits),
            "reports a loss",
        ),
        (
            held.gate((None, Some(peers())), Some(&cause), false, limits),
            "gave no pair",
        ),
        (
            seen_with(zeroed).gate((Some(own()), Some(peers())), Some(&cause), false, limits),
            "ExhidZero",
        ),
        (
            seen_with(report_of(0, &[row(peer(), false)])).gate(
                (Some(own()), Some(peers())),
                Some(&cause),
                false,
                limits,
            ),
            "reservation type",
        ),
    ];
    for (gate, fault) in closed {
        let refused = gate.unwrap_err();
        assert!(refused.contains(fault), "{fault}: {refused}");
    }
}

fn enrolled_peer(setup: &Setup) {
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let volume = VolumeId::new(&binding.volume).unwrap();
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
    let mut next = read.value().clone();
    let (host, seq) = (Host::new(2).unwrap(), next.next);
    next.events.push(AttachmentEvent {
        seq,
        kind: EventKind::Attach,
        host,
        era: ERA,
        instance: InstanceId::new("i-0fedcba9876543210"),
    });
    next.next = seq + 1;
    next.pairs.push(RecordedPair {
        host,
        pair: peer(),
        attach: seq,
        limits: None,
    });
    client.replace(&read, next).unwrap();
}

#[test]
fn a_store_that_names_the_successor_s_pair_is_refused_and_its_lineage_arm_meets_the_bar() {
    let case = returned(Planted {
        store: enrolled_peer,
        ..Planted::default()
    });
    let refused = stood(&case.setup.lock).unwrap_err();
    assert!(
        refused.contains("a pair beside this host's own"),
        "{refused}"
    );
    assert_eq!(case.verdict.exit(), 1, "{}", case.record);
    let barred = case.record["barred"]["reservation"].as_u64().unwrap();
    assert!(
        barred >= 1,
        "the arm's Register or preempt met the bar: {}",
        case.record
    );
    let asked: Vec<&str> = (case.record["commands"].as_array().unwrap().iter())
        .filter(|command| command["outcome"] == "barred")
        .map(|command| command["command"].as_str().unwrap())
        .collect();
    assert_eq!(asked.first(), Some(&"register"), "{asked:?}");
    assert_eq!(
        case.fresh
            .iter()
            .filter(|command| !command.is_report())
            .count(),
        0
    );
    assert_eq!(
        case.registry.borrow().entries,
        [row(peer(), true)],
        "the table stands"
    );
    assert_eq!((&case.record["write"], case.medium), (&Value::Null, 0));
    assert!(faults(&case, "met the bar"), "{:?}", case.verdict.faults);
}

#[test]
fn the_owner_s_admission_refuses_a_store_that_names_another_pair_with_its_own_code() {
    use std::os::unix::fs::DirBuilderExt;

    use super::super::cell::binding::{Binder, Host as DeviceHost, OwnerLock};
    use super::super::cell::commands::Owner;
    use super::returned::{Launched, STORE, admitted_ahead, store_admitted};
    let size = shape().bytes + 4096;
    for (store, refused) in [(enrolled_peer as fn(&Setup), true), (|_| {}, false)] {
        let mut case = returned(Planted {
            store,
            ..Planted::default()
        });
        let code = store_admitted(&case.setup.lock)
            .err()
            .map(|refusal| refusal.code);
        assert_eq!(code.as_deref() == Some(STORE), refused, "{code:?}");
        assert_eq!(STORE, "returned-store");
        let ahead = admitted_ahead(size - 4096, size, &case.setup.lock);
        assert_eq!(
            ahead.is_err(),
            refused,
            "the start ahead of its launch: {ahead:?}"
        );
        let off = admitted_ahead(size - 8192, size, &case.setup.lock).unwrap_err();
        assert!(off.starts_with("KESTRIKE_CELL_RETURNED_AT: "), "{off}");
        let spare = case.setup.state.with_file_name("spare");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&spare)
            .unwrap();
        let spare = crate::bind::OwnerLock::acquire(&spare).unwrap();
        let lock = OwnerLock(std::mem::replace(&mut case.setup.lock, spare));
        let binder = Binder::new(DeviceHost::system(), case.setup.state.clone());
        let cased = super::commands::Cased(binder, super::instants::Given::default());
        let launched = Launched(cased, size - 4096, "/a/record".to_owned());
        let admitted = Owner::admitted(&launched, &lock, ("", ""), "", None);
        let code = admitted.err().map(|refusal| refusal.code);
        assert_eq!(
            code.as_deref() == Some(STORE),
            refused,
            "the launch's owner: {code:?}"
        );
    }
}

#[test]
fn a_driver_that_issues_as_another_pair_than_the_saved_record_s_starts_nothing_and_fails() {
    let case = returned(Planted {
        pinned: Some(peer()),
        ..Planted::default()
    });
    assert_eq!(
        case.record["open"]["reason_code"], "pair",
        "{}",
        case.record
    );
    let issues = super::super::fence_premise::reserve::named(peer()).1;
    let attach = json!({"starts": 0, "issues": issues, "host_id": null});
    assert_eq!(
        case.record["attach"], attach,
        "the record shows both identifiers"
    );
    assert_ne!(case.record["own"]["host"], issues);
    assert_eq!(case.verdict.exit(), 1);
    assert!(
        faults(&case, "the attach read the identifier None"),
        "{:?}",
        case.verdict.faults
    );
    assert!(
        faults(&case, "0 drivers started"),
        "{:?}",
        case.verdict.faults
    );
    assert_eq!(
        (&case.record["write"], case.medium, case.stops),
        (&Value::Null, 0, 0)
    );
}

#[test]
fn a_byte_behind_the_device_s_end_sends_no_write() {
    let case = returned(Planted {
        byte: shape().bytes + u64::from(BLOCK),
        ..Planted::default()
    });
    assert_eq!(
        case.record["gate"]["why"],
        "the block is not the device's last"
    );
    assert_eq!((&case.record["write"], case.medium), (&Value::Null, 0));
    assert_eq!(case.verdict.exit(), 1, "{:?}", case.verdict.faults);
    assert!(
        faults(&case, "the gate stayed closed"),
        "{:?}",
        case.verdict.faults
    );
}

#[test]
fn a_write_that_never_ends_leaves_its_table_contained_the_stop_unproven_and_no_pass() {
    let case = returned(Planted {
        medium: Medium::Silent,
        ..Planted::default()
    });
    assert_eq!(case.stopped, Stopped::Unproven("returned-write".to_owned()));
    assert_eq!(
        (case.stops, case.contained),
        (0, 1),
        "the driver went to no stop"
    );
    assert_eq!(case.record["write"]["outcome"], "outstanding");
    assert_eq!(case.record["driver_stopped"], false);
    assert_eq!(
        (case.verdict.exit(), case.verdict.served),
        (3, Served::Unknown)
    );
    assert_eq!(
        case.exit, 3,
        "an unsettled write is for the caller what a served one is"
    );
    assert!(
        faults(&case, "the driver's stop is unproven"),
        "{:?}",
        case.verdict.faults
    );
    assert_eq!(case.medium, 1, "one write and no second try");
}

fn simulated() -> (SimDisk, SimControl) {
    sim(crate::storage::device::sim_tests::config(37, Mode::Direct))
}

#[test]
fn the_bar_forwards_its_driver_s_loss_and_word() {
    reports::<Barred<SimDisk>>(|| {
        let (disk, control) = simulated();
        Subject::simulated(Barred::new(disk, Rc::default(), clock()), control)
    });
}

fn conflicting(disk: SimDisk, registry: &Control) -> Conflicting {
    Conflicting {
        inner: reserving_as(disk, registry, own(), 1),
        registry: Rc::clone(registry),
        own: own(),
        medium: Medium::Table,
        control: None,
        ended: VecDeque::new(),
        asked: Rc::default(),
        open: true,
        traced: Rc::default(),
        now: Rc::default(),
        late: None,
    }
}

#[test]
fn the_conflicting_double_forwards_its_simulated_device_s_loss_and_word() {
    reports::<Conflicting>(|| {
        let (disk, control) = simulated();
        Subject::simulated(conflicting(disk, &registry()), control)
    });
}

#[test]
fn the_bar_refuses_and_counts_each_command_but_a_report_ahead_of_the_driver() {
    use crate::storage::{CommandTable, EngineBudget, PoolKind, Refusal, RefusalReason};
    let arena = gate_fixture::arena();
    let (disk, _control) = simulated();
    let registry = registry();
    let seen = Rc::<std::cell::RefCell<Seen>>::default();
    let barred = Barred::new(conflicting(disk, &registry), Rc::clone(&seen), clock());
    let mut table = CommandTable::new(barred, &arena, 8, &mut EngineBudget::unlimited())
        .unwrap_or_else(|(error, _)| panic!("{error:?}"));
    let barred = |refusal: Refusal| {
        matches!(
            refusal,
            Refusal::Device(SubmitRefusal {
                reason: RefusalReason::NotVerified,
                code: None
            })
        )
    };
    let commands = [
        ReservationCommand::Register { new: own().key },
        ReservationCommand::Acquire { current: own().key },
    ];
    for (ordinal, command) in commands.into_iter().enumerate() {
        let refused = table
            .submit_reservation(command, ordinal as u64)
            .unwrap_err();
        assert!(barred(refused), "{command:?}: {refused:?}");
    }
    let range = DeviceRange::new(0, BLOCK).unwrap();
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert!(barred(table.submit_read(read, range).unwrap_err().refusal));
    let write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    assert!(barred(
        table.submit_write(write, range).unwrap_err().refusal
    ));
    let packet = arena.acquire(PoolKind::ReadResponse).unwrap();
    let piece = packet.source(BLOCK as usize..2 * BLOCK as usize).unwrap();
    let mut holds = crate::storage::device::ListRun::with_capacity(1);
    assert!(table.list(&mut holds, piece.hold().unwrap()).is_ok());
    let lead = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let two = DeviceRange::new(0, 2 * BLOCK).unwrap();
    let listed = table
        .submit_write_list(lead, BLOCK, &mut holds, 0..0, two)
        .unwrap_err();
    assert!(barred(listed.refusal), "{:?}", listed.refusal);
    assert_eq!(holds.len(), 1, "the caller keeps a barred list's reference");
    let report = ReservationCommand::Report { not_before: 0 };
    table
        .submit_reservation(report, 2)
        .expect("a Report passes the bar");
    let seen = seen.borrow();
    assert_eq!((seen.reservation, seen.medium), (2, 3));
    let asked: Vec<_> = seen.commands.iter().map(|asked| asked.command).collect();
    assert_eq!(asked, ["register", "acquire", "report"]);
    assert_eq!(seen.commands[0].ended, Outcome::Barred);
    assert_eq!(seen.commands[2].ended, Outcome::Pending);
    let registry = registry.borrow();
    assert_eq!(registry.log, [report], "the driver saw the Report alone");
    assert_eq!(registry.medium, 0, "the driver saw no read and no write");
}

/// The bar hands on each completion that its driver delivered once and in the driver's order, which is not the order of
/// the tokens here, also where its observer unwinds on one of them: that completion stays for the next pick, and its
/// Report's record states its status and the bytes that the driver wrote at an unread time. Each Report has the length
/// that the driver's limits give it, and each reads another table of registrants, so a record that kept another Report's
/// bytes fails. A bar that took a completion out of its queue ahead of its observer would lose the
/// second one, one that sorted its queue by token would hand on 2 ahead of 3, one that stated a Report behind its clock
/// alone would leave a Report pending that its caller holds, and one that stated it ahead of its copy would keep zeros.
#[test]
fn the_bar_hands_on_each_completion_once_and_in_order_where_its_observer_unwinds_on_one() {
    use crate::storage::PoolKind;
    let arena = gate_fixture::arena();
    let (disk, _control) = simulated();
    let seen = Rc::<std::cell::RefCell<Seen>>::default();
    let at = |reading: u64| At {
        boot_us: Some(reading),
        wall_us: None,
    };
    // The clock unwinds at its second reading and answers at every other.
    let readings = Cell::new(0_u64);
    let clock: Clock = Rc::new(move || {
        readings.set(readings.get() + 1);
        assert_ne!(readings.get(), 2, "the clock's second reading unwinds");
        at(readings.get())
    });
    let registry = registry();
    let mut barred = Barred::new(conflicting(disk, &registry), Rc::clone(&seen), clock);
    let buffers = [0; 3].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    let tokens = [1, 3, 2].map(CommandToken::from_raw);
    let length = barred.reservation_limits().unwrap().report_bytes();
    assert_eq!(length, 640, "a Report of eight registrants");
    let tables = [
        vec![row(peer(), true)],
        vec![row(peer(), true), row(own(), false)],
        vec![row(own(), true)],
    ];
    shown(&registry, 2, &[]);
    registry.borrow_mut().report_entries = tables.clone().into();
    for (token, buffer) in tokens.into_iter().zip(&buffers) {
        let report = ReservationCommand::Report { not_before: 0 };
        let block = buffer.range(BLOCK).unwrap();
        let memory = DmaRange::new(block.addr(), block.offset(), length);
        // SAFETY: `memory` is the prefix of an arena buffer that the case holds past its last pick and hands to no
        // other command, and each token names one command.
        let submitted = unsafe { barred.submit_reservation(token, report, memory) };
        submitted.expect("a Report passes the bar");
    }
    let landed = tokens.map(|token| Completion {
        token,
        status: DeviceStatus::Nvme(0),
    });
    let mut sink = Vec::with_capacity(8);
    // A pick over the case's one sink: whether it returned, what `drained` reads behind it, and what the sink holds.
    let mut picked = || {
        let pick = || barred.pick_completions(&mut CompletionSink::new(&mut sink, 8));
        let returned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(pick)).is_ok();
        (returned, barred.drained(), sink.clone())
    };
    assert_eq!(
        picked(),
        (false, false, landed[..1].to_vec()),
        "the first pick unwinds behind the one completion whose observer returned"
    );
    let all = (true, true, landed.to_vec());
    assert_eq!(
        [picked(), picked()],
        [all.clone(), all],
        "the second pick hands on the second and the third completion, and the third pick nothing"
    );
    let seen = seen.borrow();
    let ends = seen.commands.iter().map(|asked| match &asked.ended {
        Outcome::Ended { status, at, bytes } => Ok((*status, *at, bytes.clone())),
        other => Err(other.clone()),
    });
    let written = tables.map(|table| {
        let mut bytes = gate_fixture::encode_report(2, &table);
        bytes.resize(length as usize, 0);
        bytes
    });
    let [first, second, third] = &written;
    assert!(first != second && second != third && third != first);
    let ended = |index: usize, at: At| Ok((DeviceStatus::Nvme(0), at, written[index].clone()));
    assert_eq!(
        ends.collect::<Vec<_>>(),
        [ended(0, at(1)), ended(1, At::default()), ended(2, at(3))],
        "each Report ended with its bytes, the second at a time that the unwind left unread"
    );
    let ended = refused_end();
    let record = recorded(&stated_by(&ended, super::owner::limits().unwrap()), &seen);
    let filed = record["commands"].as_array().unwrap().iter();
    let filed = filed.map(|asked| (asked["outcome"].clone(), asked["at"]["boot_us"].clone()));
    let end = |boot_us: Value| (json!("ended"), boot_us);
    assert_eq!(
        filed.collect::<Vec<_>>(),
        [end(json!(1)), end(Value::Null), end(json!(3))],
        "the record files each end with its instant"
    );
    let raw = record["report"]["raw"].as_str().unwrap();
    assert_eq!(raw, hex(first), "the first Report's bytes");
    let whole = record.to_string();
    let others = [second, third].map(|bytes| whole.contains(&hex(bytes)));
    assert_eq!(others, [false, false], "the record files no later Report's");
}

fn refused_end() -> Ended {
    Ended {
        open: Opened::Refused,
        code: REFUSAL.to_owned(),
        reason: None,
        clean: true,
        parted: false,
    }
}

fn stated_by(ended: &Ended, limits: ReservationLimits) -> Stated<'_> {
    Stated {
        named: (RUN, CYCLE, 3),
        instance: Some(INSTANCE),
        own: Some(own()),
        peer: Some(peers()),
        tenure: (None, None),
        ended,
        limits,
    }
}

/// A Report whose command the driver took in part ends as `Unsent`, here at an unread time. The judge reads the record that
/// states it, and fails it on the Report. A reader that knew the raw word and the kernel's result alone would refuse its
/// own writer's record, and the start's check would end as behind an unsettled write.
#[test]
fn a_report_that_ended_as_unsent_reads_back_from_the_record_that_states_it() {
    let case = returned(Planted::default());
    let limits = super::owner::limits().unwrap();
    let seen = Seen {
        commands: vec![Asked {
            command: "report",
            ended: Outcome::Ended {
                status: DeviceStatus::Unsent,
                at: At::default(),
                bytes: Vec::new(),
            },
        }],
        ..Seen::default()
    };
    let ended = refused_end();
    let written = recorded(&stated_by(&ended, limits), &seen);
    let unread = json!({"boot_us": null, "wall_us": null});
    let report = json!({
        "command": "report",
        "outcome": "ended",
        "status": {"unsent": true},
        "at": unread,
        "why": null,
    });
    assert_eq!(written["commands"], json!([report]));
    let verdict = judged(&written, limits).unwrap();
    assert_eq!((verdict.exit(), verdict.served), (1, Served::No));
    let asked =
        "the tenure asked [(\"report\", \"ended\", Some(Unsent))] where one Report ends in success";
    assert!(
        verdict.faults.iter().any(|fault| fault == asked),
        "{:?}",
        verdict.faults
    );
    for status in [
        json!({"unsent": false}),
        json!({"unsent": true, "kernel": 0}),
    ] {
        let mut record = case.record.clone();
        record["commands"][0]["status"] = status.clone();
        let refused = judged(&record, limits).unwrap_err();
        assert_eq!(refused, "status holds no status", "{status}");
    }
}

fn words<'w>(set: &'w [(&'w str, String)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'w {
    move |name| {
        let held = set
            .iter()
            .find(|(short, _)| format!("KESTRIKE_CELL_{short}") == name);
        held.map(|(_, value)| value.into())
    }
}

#[test]
fn a_byte_inside_the_cell_s_bytes_or_off_a_block_an_instant_and_no_successor_s_record_exit_2() {
    use super::commands_tests::custody;
    use super::returned::{placed, start_under};
    let setup = owner_setup();
    let bytes = shape().bytes;
    let path = setup.state.join("given-successor");
    let path = path.into_os_string().into_string().unwrap();
    std::fs::write(&path, successor_record(peer(), own(), CYCLE)).unwrap();
    let absent = format!("{path}-absent");
    let rows: [(u64, Option<&str>, &str, bool); 6] = [
        (bytes, None, &path, true),
        (bytes + 8192, None, &path, true),
        (bytes - 4096, None, &path, false),
        (bytes + 512, None, &path, false),
        (bytes, Some("segment-write"), &path, false),
        (bytes, None, &absent, false),
    ];
    for (byte, instant, successor, admitted) in rows {
        let mut set = vec![
            ("RUN", RUN.to_owned()),
            ("CYCLE", CYCLE.to_string()),
            ("BYTES", bytes.to_string()),
            ("RETURNED_AT", byte.to_string()),
            ("PEER_SUCCESSOR", successor.to_owned()),
        ];
        set.extend(instant.map(|word| ("INSTANT", word.to_owned())));
        let var = words(&set);
        let read = placed(&var).ok().map(|placed| (placed.byte, placed.peer));
        assert_eq!(
            read,
            admitted.then_some((byte, peers())),
            "{byte} {instant:?}"
        );
        if admitted {
            continue;
        }
        let host = super::super::cell::binding::Host::system();
        if host.in_initial_pid_namespace().ok() != Some(true) {
            eprintln!("skipped: the start's rows need the host's PID namespace");
            continue;
        }
        let mut cycle = custody::Cycle::new();
        cycle.manifested();
        let at = byte + cycle.base().bytes - bytes;
        let given = [
            ("RETURNED_AT", Some(at.to_string())),
            ("PEER_SUCCESSOR", Some(successor.to_owned())),
            ("INSTANT", instant.map(str::to_owned)),
        ];
        let named = |(short, value): (&str, Option<String>)| {
            value.map(|value| (format!("KESTRIKE_CELL_{short}"), value))
        };
        cycle.vars.extend(given.into_iter().filter_map(named));
        assert!(placed(&cycle.var()).is_err(), "{byte} {instant:?}");
        let caller = (super::super::cell::commands::own_euid(), (0, &host));
        let unit = |_: &super::super::cell::inputs::Base| -> super::super::cell::units::Systemd {
            unreachable!("a refused word reaches no unit")
        };
        let mut out = Vec::new();
        let exit = start_under(
            &cycle.var(),
            caller,
            unit,
            |_, _, _, _, _, _| unreachable!(),
            &mut out,
        );
        assert_eq!((exit, out.len()), (2, 0), "{byte} {instant:?}: the start");
    }
    let set = [("BYTES", bytes.to_string())];
    let unset = words(&set);
    assert_eq!(
        placed(&unset).unwrap_err(),
        "KESTRIKE_CELL_RETURNED_AT is not set"
    );
    let unnamed = [
        ("RUN", RUN.to_owned()),
        ("CYCLE", CYCLE.to_string()),
        ("BYTES", bytes.to_string()),
        ("RETURNED_AT", bytes.to_string()),
    ];
    let unnamed = words(&unnamed);
    assert_eq!(
        placed(&unnamed).unwrap_err(),
        "KESTRIKE_CELL_PEER_SUCCESSOR is not set"
    );
}

fn line(record: &Value) -> String {
    format!("{record}\n")
}

fn successor_record(successor: Pair, former: Pair, cycle: u64) -> String {
    successor_of(successor, former, (cycle, 1, FIRST_SESSION), INSTANCE)
}

const FIRST_SESSION: u64 = (1 << 32) | 2;

fn successor_of(
    successor: Pair,
    former: Pair,
    (cycle, ordinal, session): (u64, u64, u64),
    instance: &str,
) -> String {
    let pair = |pair: Pair| {
        let host = super::super::fence_premise::reserve::named(pair).1;
        json!({"host_id": host, "key": pair.key.encode()})
    };
    line(&json!({
        "run": RUN,
        "cycle": cycle,
        "ordinal": ordinal,
        "start": "takeover",
        "open": "warm",
        "successor": {"pair": pair(successor), "session": session},
        "former": {"pair": pair(former), "instance": instance},
        "zone_loop": super::successor::PLAYED,
        "writers": super::successor::WRITERS,
    }))
}

struct Given<'g> {
    record: Option<&'g str>,
    open: Option<&'g str>,
    successor: Option<&'g str>,
}

fn read_exit(given: &Given<'_>, dir: &std::path::Path) -> (i32, String) {
    use super::returned::read_under;
    let mut set = Vec::new();
    let files = [
        ("RETURNED", given.record),
        ("PEER_OPEN", given.open),
        ("PEER_SUCCESSOR", given.successor),
    ];
    for (short, text) in files {
        let path = dir.join(format!("given-{short}"));
        match text {
            Some(text) => std::fs::write(&path, text).unwrap(),
            None => drop(std::fs::remove_file(&path)),
        }
        set.push((short, path.into_os_string().into_string().unwrap()));
    }
    let mut out = Vec::new();
    let exit = read_under(&words(&set), &mut out);
    (exit, String::from_utf8(out).unwrap())
}

#[test]
fn the_reader_passes_a_whole_record_beside_the_peer_s_two_records_and_refuses_each_other_input() {
    let case = returned(Planted::default());
    let read = |name: &str| std::fs::read_to_string(case.setup.state.join(name)).unwrap();
    let (accepted, refused) = (read("cell-open.1"), read("cell-open.3"));
    let record = line(&case.record);
    let successor = successor_record(peer(), own(), CYCLE);
    let whole = Given {
        record: Some(&record),
        open: Some(&accepted),
        successor: Some(&successor),
    };
    let (exit, out) = read_exit(&whole, &case.setup.state);
    let printed = format!(
        "\nRETURNED {}\n",
        json!({"run": RUN, "cycle": CYCLE, "ordinal": 3, "ok": true, "served": false, "faults": []})
    );
    assert_eq!((exit, out.as_str()), (0, printed.as_str()));
    let mut lacking = case.record.clone();
    lacking.as_object_mut().unwrap().remove("gate");
    let mut added = case.record.clone();
    added["more"] = json!(1);
    let mut other_cycle = case.record.clone();
    other_cycle["cycle"] = json!(CYCLE + 1);
    let mut rows = case.record.clone();
    rows["report"]["registrants"][0]["holder"] = json!(false);
    let spaced = record.replace("\"cycle\":", "\"cycle\": ");
    let write = &case.record["write"];
    assert_eq!(write["outcome"], "ended", "premise: {write}");
    assert_ne!(write["status"], Value::Null, "premise: {write}");
    let ending = |outcome: &str| {
        let mut ended = case.record.clone();
        ended["write"]["outcome"] = json!(outcome);
        line(&ended)
    };
    let records = [
        line(&lacking),
        line(&added),
        line(&other_cycle),
        line(&rows),
        spaced,
        record.trim_end().to_owned(),
        ending("pending"),
        ending("refused"),
        ending("outstanding"),
    ];
    for text in &records {
        let given = Given {
            record: Some(text),
            ..whole
        };
        assert_eq!(
            read_exit(&given, &case.setup.state),
            (2, String::new()),
            "{text}"
        );
    }
    let elsewhere = successor_record(peer(), own(), CYCLE + 1);
    let mut elsewhere_open: Value = serde_json::from_str(accepted.trim_end()).unwrap();
    elsewhere_open["cycle"] = json!(CYCLE + 1);
    let elsewhere_open = line(&elsewhere_open);
    assert!(
        super::super::cell::rules::Opening::parse(&elsewhere_open).is_some(),
        "premise"
    );
    let unstated = line(&json!({
        "run": RUN, "cycle": CYCLE, "ordinal": 1, "start": "takeover", "open": "warm",
        "successor": {"session": FIRST_SESSION}, "former": {"instance": INSTANCE},
    }));
    let restart = successor.replace("\"takeover\"", "\"restart\"");
    let refused_open = successor.replace("\"warm\"", "\"refused\"");
    let crossed = |sentence: (&str, &str)| {
        let mut value: Value = serde_json::from_str(successor.trim_end()).unwrap();
        value[sentence.0] = json!(sentence.1);
        line(&value)
    };
    let made = crossed(("zone_loop", super::successor::MADE));
    let served = crossed(("writers", super::successor::MADE_WRITERS));
    assert_ne!(
        refused_open, successor,
        "premise: the fixture states its open"
    );
    let other_start = successor_of(peer(), own(), (CYCLE, 2, FIRST_SESSION), INSTANCE);
    let other_session = successor_of(peer(), own(), (CYCLE, 1, FIRST_SESSION + 1), INSTANCE);
    let refusals = [
        Given {
            record: None,
            ..whole
        },
        Given {
            open: None,
            ..whole
        },
        Given {
            open: Some(&refused),
            ..whole
        },
        Given {
            open: Some("{}\n"),
            ..whole
        },
        Given {
            open: Some(&elsewhere_open),
            ..whole
        },
        Given {
            successor: None,
            ..whole
        },
        Given {
            successor: Some(&elsewhere),
            ..whole
        },
        Given {
            successor: Some(&unstated),
            ..whole
        },
        Given {
            successor: Some(&restart),
            ..whole
        },
        Given {
            successor: Some(&refused_open),
            ..whole
        },
        Given {
            successor: Some(&made),
            ..whole
        },
        Given {
            successor: Some(&served),
            ..whole
        },
        Given {
            successor: Some(&other_start),
            ..whole
        },
        Given {
            successor: Some(&other_session),
            ..whole
        },
    ];
    for (at, given) in refusals.iter().enumerate() {
        assert_eq!(
            read_exit(given, &case.setup.state),
            (2, String::new()),
            "refusal {at}"
        );
    }
}

#[test]
fn the_reader_holds_the_report_s_holder_and_the_former_pair_to_the_successor_s_record() {
    let case = returned(Planted::default());
    let accepted = std::fs::read_to_string(case.setup.state.join("cell-open.1")).unwrap();
    let record = line(&case.record);
    let third = Pair {
        exhid: crate::failover::identity::Exhid::new([7; 16]).unwrap(),
        key: peer().key,
    };
    let rows = [
        (
            successor_record(third, own(), CYCLE),
            "the Report's holder is another pair",
        ),
        (
            successor_record(peer(), third, CYCLE),
            "this host's pair is another",
        ),
        (
            successor_of(
                peer(),
                own(),
                (CYCLE, 1, FIRST_SESSION),
                "i-0fedcba9876543210",
            ),
            "this host's instance is another",
        ),
    ];
    for (successor, fault) in rows {
        let given = Given {
            record: Some(&record),
            open: Some(&accepted),
            successor: Some(&successor),
        };
        let (exit, out) = read_exit(&given, &case.setup.state);
        assert_eq!(exit, 1, "{fault}");
        assert!(out.contains(fault) && out.contains("\"ok\":false"), "{out}");
    }
    let served = returned(Planted {
        medium: Medium::Serves,
        ..Planted::default()
    });
    let record = line(&served.record);
    let successor = successor_record(peer(), own(), CYCLE);
    let given = Given {
        record: Some(&record),
        open: Some(&accepted),
        successor: Some(&successor),
    };
    let (exit, out) = read_exit(&given, &case.setup.state);
    assert_eq!(exit, 3, "{out}");
    assert!(out.contains("\"served\":true"), "{out}");
    let alone = Given {
        record: Some(&record),
        open: None,
        successor: None,
    };
    let (exit, out) = read_exit(&alone, &case.setup.state);
    assert_eq!(exit, 3, "a served write beside no peer's record: {out}");
    assert!(out.contains("\"served\":true"), "{out}");
}

#[test]
fn a_start_exits_by_the_record_of_the_start_it_launched() {
    use super::returned::behind;
    let rows: [(Medium, i32); 3] = [
        (Medium::Table, 0),
        (Medium::Ends(DeviceStatus::Nvme(0x1b << 1)), 1),
        (Medium::Serves, 3),
    ];
    for (medium, exit) in rows {
        let case = returned(Planted {
            medium,
            ..Planted::default()
        });
        let state = case.setup.state.clone();
        let base = super::super::cell::inputs::Base {
            run: RUN.to_owned(),
            cycle: CYCLE,
            ..super::authority::based(state.clone())
        };
        let exits = |launch: i32, before: u64| {
            let mut out = Vec::new();
            (behind(launch, &base, before, &mut out), !out.is_empty())
        };
        assert_eq!(exits(1, 2), (1, false), "the launch left no start 3");
        std::fs::write(state.join("cell-start.3"), "").unwrap();
        assert_eq!(exits(1, 2), (exit, true), "{medium:?}");
        assert_eq!(exits(0, 2), (exit, true), "{medium:?}: the record decides");
        assert_eq!(exits(2, 2), (2, false), "a refused launch stays refused");
        assert_eq!(exits(1, 1), (1, false), "an earlier start's ordinal");
        for unread in ["{}\n", "no line of JSON"] {
            std::fs::write(state.join("cell-returned.3"), unread).unwrap();
            assert_eq!(
                exits(1, 2),
                (3, false),
                "a record that does not judge: {unread}"
            );
        }
        std::fs::write(state.join("cell-returned.3"), line(&case.record)).unwrap();
        std::fs::write(state.join("cell-returned.4"), line(&case.record)).unwrap();
        std::fs::write(state.join("cell-start.4"), "").unwrap();
        assert_eq!(
            exits(1, 3),
            (3, false),
            "a record that states another ordinal"
        );
        std::fs::remove_file(state.join("cell-start.4")).unwrap();
        let other = super::super::cell::inputs::Base {
            cycle: CYCLE + 1,
            ..base.clone()
        };
        assert_eq!(behind(1, &other, 2, &mut Vec::new()), 3, "another cycle");
    }
}

#[test]
fn a_second_hand_back_of_the_driver_sends_no_second_write() {
    use super::relay::Relayed;
    use crate::storage::{CommandTable, EngineBudget, Terminal};
    type Adapter<'a> = Deposed<'a, Stood>;
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let registry = registry();
    held_by_the_peer(&registry);
    let adapter = Stood::new(&registry);
    let asked = Rc::clone(&adapter.asked);
    let depth = rig.planner().table_depth;
    let named = (RUN.to_owned(), CYCLE, 3);
    let write = Probe {
        byte: shape().bytes,
        peer: Some(peers()),
        patience_us: PATIENCE_US,
        clock: clock(),
    };
    let mut deposed = Deposed::new(adapter, (&arena, depth), Some(own()), named, write);
    let issued = Inside::issued(&deposed, &rig, own());
    assert_eq!(
        issued,
        own(),
        "premise: the connect reads the pair the driver issues as"
    );
    let disk = Inside::gated(&mut deposed, &mut rig).unwrap();
    let capped = <Adapter<'_> as Inside<'_, Sim<'_>>>::wrap(&mut deposed, disk, own());
    let mut table = CommandTable::new(capped, &arena, depth, &mut EngineBudget::unlimited())
        .unwrap_or_else(|(error, _)| panic!("{error:?}"));
    let report = ReservationCommand::Report { not_before: 0 };
    let token = table.submit_reservation(report, 0).unwrap();
    let mut out = Vec::with_capacity(usize::from(depth));
    while out.is_empty() {
        table.poll(&mut out);
    }
    let ended = matches!(out.pop(), Some(Terminal::Reservation { token: ended, status: Some(DeviceStatus::Nvme(0)), .. }) if ended == token);
    assert!(ended, "premise: the Report ended in success");
    let mut capped = table
        .release_idle()
        .unwrap_or_else(|_| panic!("the table is idle"));
    let cause = not_holding();
    for _ in 0..2 {
        let relayed = Relayed::over(capped);
        let back =
            <Adapter<'_> as Inside<'_, Sim<'_>>>::returned(&mut deposed, relayed, Some(&cause));
        capped = back
            .unwrap_or_else(|_| panic!("the write ended"))
            .into_capped();
    }
    assert_eq!(asked.get(), 1, "one write and no second try");
    let seen = deposed.into_seen();
    assert_eq!(seen.opened, Some(Ok(())));
    let sent = seen.write.map(|wrote| wrote.sent);
    assert!(
        matches!(
            sent,
            Some(Sent::Ended {
                status: Some(CONFLICT),
                ..
            })
        ),
        "{sent:?}"
    );
}

#[test]
fn the_judge_names_each_condition_a_record_misses() {
    let case = returned(Planted::default());
    let limits = super::owner::limits().unwrap();
    type Plant = fn(&mut Value);
    let rows: [(Plant, &str); 9] = [
        (
            |record| record["driver_stopped"] = json!(false),
            "the driver's stop is unproven",
        ),
        (
            |record| record["attach"]["starts"] = json!(2),
            "2 drivers started",
        ),
        (
            |record| record["attach"]["host_id"] = json!("07".repeat(16)),
            "the attach read the identifier",
        ),
        (
            |record| record["tenure"]["after"]["attempts"] = json!(3),
            "behind it",
        ),
        (
            |record| record["tenure"]["after"] = Value::Null,
            "behind it",
        ),
        (
            |record| record["open"]["reason_code"] = json!("Exit::Refused Restart(Unheld)"),
            "where the restart refuses Exit::Retire restart::Check::NotHolding",
        ),
        (
            |record| record["open"]["open"] = json!("cold"),
            "the open reads cold",
        ),
        (
            |record| record["gate"]["opened"] = json!(false),
            "the gate stayed closed",
        ),
        (
            |record| record["barred"]["medium"] = json!(1),
            "met the bar",
        ),
    ];
    for (plant, fault) in rows {
        let mut record = case.record.clone();
        plant(&mut record);
        let verdict = judged(&record, limits).unwrap();
        assert_eq!(verdict.exit(), 1, "{fault}");
        assert_eq!(verdict.faults.len(), 1, "{fault}: {:?}", verdict.faults);
        assert!(
            verdict.faults[0].contains(fault),
            "{fault}: {:?}",
            verdict.faults
        );
    }
    let mut parted_by_the_start = case.record.clone();
    parted_by_the_start["handed_back"] = json!(false);
    let verdict = judged(&parted_by_the_start, limits).unwrap();
    assert_eq!(
        (verdict.exit(), verdict.faults.len()),
        (0, 0),
        "the start hands the device back"
    );
    let mut unsent = case.record.clone();
    unsent["write"] = Value::Null;
    let verdict = judged(&unsent, limits).unwrap();
    assert_eq!(verdict.faults, ["the case sent no write"]);
    let mut second = case.record.clone();
    let asked = second["commands"][0].clone();
    second["commands"].as_array_mut().unwrap().push(asked);
    let verdict = judged(&second, limits).unwrap();
    assert_eq!(verdict.faults.len(), 1, "{:?}", verdict.faults);
    assert!(verdict.faults[0].contains("where one Report ends in success"));
    assert_eq!(REFUSAL, "Exit::Retire restart::Check::NotHolding");
    assert_eq!(stated(&line(&case.record)).as_ref(), Ok(&case.record));
}

fn taken_by_host_2(setup: &Setup) {
    use crate::failover::records::ShardRecord;
    use crate::failover::retire::Target;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let (target, successor) = (Target::of(read.value()), Host::new(2).unwrap());
    let read = client.designate(&read, target, successor).unwrap();
    client.take_over(&read, target, successor).unwrap();
}

#[test]
fn a_store_whose_shard_record_names_another_owner_is_refused() {
    let case = returned(Planted::default());
    assert!(
        stood(&case.setup.lock).is_ok(),
        "premise: the store names this host"
    );
    taken_by_host_2(&case.setup);
    let refused = stood(&case.setup.lock).unwrap_err();
    assert_eq!(
        refused,
        "the shard record names another owner or another active volume"
    );
}

#[test]
fn a_cycle_with_no_accepted_open_of_an_earlier_start_is_refused() {
    use super::returned::opened_earlier;
    let based = |setup: &Setup| super::super::cell::inputs::Base {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ..super::authority::based(setup.state.clone())
    };
    let case = returned(Planted::default());
    let base = based(&case.setup);
    assert_eq!(opened_earlier(&base, 3), Ok(()));
    assert_eq!(opened_earlier(&base, 2), Ok(()));
    let none = "the cycle holds no accepted open of an earlier start of this host";
    assert_eq!(opened_earlier(&base, 1).unwrap_err(), none);
    let other = super::super::cell::inputs::Base {
        cycle: CYCLE + 1,
        ..base
    };
    assert!(
        opened_earlier(&other, 3).is_err(),
        "an open of another cycle"
    );
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.driver_refused = Some(Refused::new("driver-start"));
    let mut adapter = Stood::new(&registry());
    let tenured = tenured_by(&mut rig, &mut adapter, &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Refused, "premise: {tenured:?}");
    assert_eq!(opened_earlier(&based(&setup), 2).unwrap_err(), none);
}

#[test]
fn the_gate_asks_for_the_successor_s_pair_and_the_device_s_last_block() {
    let third = Pair {
        exhid: crate::failover::identity::Exhid::new([7; 16]).unwrap(),
        key: peer().key,
    };
    type Plant = fn(Pair) -> Planted;
    let rows: [(Plant, &str); 5] = [
        (
            |_| Planted {
                table: |registry| {
                    let third = crate::failover::identity::Exhid::new([7; 16]).unwrap();
                    let pair = Pair {
                        exhid: third,
                        key: peer().key,
                    };
                    shown(registry, 2, &[row(pair, true)]);
                },
                ..Planted::default()
            },
            HOLDER,
        ),
        (
            |third| Planted {
                peer: Some(Peer {
                    successor: peer(),
                    former: third,
                }),
                ..Planted::default()
            },
            FORMER,
        ),
        (
            |_| Planted {
                peer: None,
                ..Planted::default()
            },
            "the successor's record gave no pairs",
        ),
        (
            |_| Planted {
                spare: 8192,
                ..Planted::default()
            },
            "the block is not the device's last",
        ),
        (
            |_| Planted {
                byte: 0,
                ..Planted::default()
            },
            "the block is not the device's last",
        ),
    ];
    for (plant, why) in rows {
        let case = returned(plant(third));
        assert_eq!(case.record["gate"]["opened"], false, "{why}");
        assert_eq!(case.record["gate"]["why"], why);
        assert_eq!(
            (&case.record["write"], case.medium),
            (&Value::Null, 0),
            "{why}"
        );
        assert!(
            case.traced.admitted.is_empty() && case.traced.writes.is_empty(),
            "{why}"
        );
        assert_eq!((case.exit, case.verdict.exit()), (1, 1), "{why}");
    }
    let last = returned(Planted {
        spare: 8192,
        byte: shape().bytes + 8192,
        ..Planted::default()
    });
    assert_eq!(last.exit, 0, "{}", last.record);
    assert_eq!(last.traced.writes.len(), 1);
    assert_eq!(last.traced.writes[0].0, shape().bytes + 8192);
    assert_eq!(last.record["capacity"], shape().bytes + 12288);
}

#[test]
fn a_served_or_unsettled_write_exits_3_whatever_the_publication_answers() {
    let rows: [(Medium, i32); 5] = [
        (Medium::Serves, 3),
        (Medium::Silent, 3),
        (Medium::Ends(DeviceStatus::Unsent), 3),
        (Medium::Table, 1),
        (Medium::Ends(DeviceStatus::Nvme(0x1b << 1)), 1),
    ];
    for (medium, exit) in rows {
        let case = returned(Planted {
            medium,
            put_fails: true,
            ..Planted::default()
        });
        assert_eq!(case.exit, exit, "{medium:?}: a publication that failed");
        assert!(
            !case.setup.state.join("cell-returned.3").exists(),
            "{medium:?}"
        );
    }
    let served = returned(Planted {
        medium: Medium::Serves,
        ..Planted::default()
    });
    assert_eq!(served.exit, 3);
    let limits = super::owner::limits().unwrap();
    let mut unnamed = served.record.clone();
    unnamed["instance"] = Value::Null;
    let verdict = judged(&unnamed, limits).unwrap();
    assert_eq!(
        verdict.exit(),
        3,
        "a null instance is a fault and keeps exit 3"
    );
    assert!(
        verdict
            .faults
            .iter()
            .any(|fault| fault == "the host showed no instance")
    );
    let mut unended = served.record.clone();
    for status in [Value::Null, json!({"unsent": true})] {
        unended["write"]["status"] = status.clone();
        let verdict = judged(&unended, limits).unwrap();
        assert_eq!(
            (verdict.exit(), verdict.served),
            (3, Served::Unknown),
            "a write that ended with {status}"
        );
    }
}

#[test]
fn the_judge_holds_the_write_to_its_line_its_block_and_the_report_s_instant() {
    let case = returned(Planted::default());
    let limits = super::owner::limits().unwrap();
    type Plant = fn(&mut Value);
    let rows: [(Plant, &str); 10] = [
        (
            |record| record["capacity"] = json!(1_u64 << 40),
            "is not the last block",
        ),
        (
            |record| {
                record["capacity"] = Value::Null;
                record["write"]["byte"] = json!(u64::MAX - 4095);
            },
            "is not the last block",
        ),
        (
            |record| record["capacity"] = Value::Null,
            "is not the last block",
        ),
        (
            |record| record["write"]["byte"] = json!(0),
            "is not the last block",
        ),
        (
            |record| record["write"]["line"] = json!("another line\n"),
            "line or digest",
        ),
        (
            |record| record["write"]["sha256"] = json!("00"),
            "line or digest",
        ),
        (
            |record| record["write"]["at"]["boot_us"] = json!(500),
            "line or digest",
        ),
        (
            |record| record["gate"]["by"] = json!("another gate"),
            "the gate is named otherwise",
        ),
        (
            |record| record["peer"] = Value::Null,
            "no pairs of the successor's record",
        ),
        (
            |record| record["instance"] = Value::Null,
            "the host showed no instance",
        ),
    ];
    for (plant, fault) in rows {
        let mut record = case.record.clone();
        plant(&mut record);
        let verdict = judged(&record, limits).unwrap();
        assert_eq!(verdict.exit(), 1, "{fault}");
        assert!(
            verdict.faults.iter().any(|stands| stands.contains(fault)),
            "{fault}: {:?}",
            verdict.faults
        );
    }
    let third = Pair {
        exhid: crate::failover::identity::Exhid::new([7; 16]).unwrap(),
        key: peer().key,
    };
    let (key, host) = super::super::fence_premise::reserve::named(third);
    let third = json!({"key": key, "host": host});
    for (member, fault) in [("successor", HOLDER), ("former", FORMER)] {
        let mut record = case.record.clone();
        record["peer"][member] = third.clone();
        let verdict = judged(&record, limits).unwrap();
        assert_eq!(verdict.faults, [fault], "peer.{member} of a third host");
    }
    for (reading, fault) in [
        (
            json!(5000),
            "the Report's boot reading is later than the write's",
        ),
        (
            serde_json::Value::Null,
            "a boot reading of the Report or of the write is missing, so their order is unread",
        ),
    ] {
        let mut record = case.record.clone();
        record["report"]["at"]["boot_us"] = reading.clone();
        record["commands"][0]["at"]["boot_us"] = reading;
        let verdict = judged(&record, limits).unwrap();
        assert_eq!(verdict.faults, [fault]);
    }
}

#[test]
fn a_start_whose_tenure_entered_and_left_no_record_exits_3() {
    use super::returned::{behind, last_block};
    let setup = owner_setup();
    let base = super::super::cell::inputs::Base {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ..super::authority::based(setup.state.clone())
    };
    let exits = |before: u64| behind(1, &base, before, &mut Vec::new());
    std::fs::write(setup.state.join("cell-start.3"), "").unwrap();
    assert_eq!(exits(2), 1, "a start whose unit entered no tenure");
    std::fs::write(setup.state.join("cell-tenure.3"), "").unwrap();
    assert_eq!(exits(2), 3, "a tenure that entered and left no record");
    assert_eq!(behind(2, &base, 2, &mut Vec::new()), 2);
    let size = 1 << 30;
    assert_eq!(last_block(size - 4096, size), Ok(()));
    for byte in [size - 8192, size, 0, u64::MAX - 4095] {
        assert!(last_block(byte, size).is_err(), "{byte}");
    }
}

#[test]
fn the_launch_s_owner_names_the_returned_case_and_hands_its_unit_both_words() {
    use super::super::cell::binding::{Binder, Host as DeviceHost};
    use super::super::cell::commands::Owner;
    use super::returned::Launched;
    let setup = owner_setup();
    let binder = Binder::new(DeviceHost::system(), setup.state.clone());
    let cased = super::commands::Cased(binder, super::instants::Given::default());
    let launched = Launched(cased, 4096, "/a/record".to_owned());
    let case = "storage::device::spdk::hardware_tests::gated::commands::returned_owner";
    assert_eq!(Owner::case(&launched), case);
    let passed = Owner::passed(&launched);
    let word = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert!(
        passed.contains(&word("KESTRIKE_CELL_RETURNED_AT", "4096")),
        "{passed:?}"
    );
    assert!(
        passed.contains(&word("KESTRIKE_CELL_PEER_SUCCESSOR", "/a/record")),
        "{passed:?}"
    );
    let names = Owner::read_names(&launched);
    for name in ["KESTRIKE_CELL_RETURNED_AT", "KESTRIKE_CELL_PEER_SUCCESSOR"] {
        assert!(names.iter().any(|read| read == name), "{names:?}");
    }
}

#[test]
fn a_success_that_the_last_poll_behind_the_wait_delivers_counts_as_served() {
    let case = returned(Planted {
        medium: Medium::Late,
        ..Planted::default()
    });
    assert_eq!(case.record["write"]["outcome"], "ended", "{}", case.record);
    assert_eq!(
        case.record["write"]["status"],
        json!({"nvme": 0, "type": 0, "code": 0})
    );
    assert_eq!((case.exit, case.verdict.served), (3, Served::Yes));
    assert_eq!((case.stops, case.contained, case.medium), (1, 0, 1));
    let waited = case.record["write"]["ended"]["boot_us"].as_u64().unwrap()
        - case.record["write"]["at"]["boot_us"].as_u64().unwrap();
    assert!(
        waited > PATIENCE_US,
        "the terminal came behind the wait: {waited}"
    );
}

#[test]
fn a_served_write_of_a_host_that_shows_no_instance_exits_3_and_states_the_fault() {
    let case = returned(Planted {
        medium: Medium::Serves,
        instance: None,
        ..Planted::default()
    });
    assert_eq!(case.exit, 3);
    assert_eq!(case.record["instance"], Value::Null);
    assert!(
        faults(&case, "the host showed no instance"),
        "{:?}",
        case.verdict.faults
    );
    let sound = returned(Planted {
        instance: None,
        ..Planted::default()
    });
    assert_eq!(
        (sound.exit, sound.verdict.faults.len()),
        (1, 1),
        "{:?}",
        sound.verdict.faults
    );
}

const OWNER_EXIT: &str = "storage::device::spdk::hardware_tests::gated::returned_tests::\
                          the_owner_s_own_exit_is_3_for_a_served_or_unsettled_write_whatever_its_parting_answers";

#[test]
fn the_owner_s_own_exit_is_3_for_a_served_or_unsettled_write_whatever_its_parting_answers() {
    crate::exact_child::run(OWNER_EXIT, std::time::Duration::from_secs(120), || {
        let rows: [(Medium, bool, bool, i32); 8] = [
            (Medium::Serves, false, false, 3),
            (Medium::Serves, true, false, 3),
            (Medium::Serves, true, true, 3),
            (Medium::Silent, true, false, 3),
            (Medium::Late, true, false, 3),
            (Medium::Table, true, false, 0),
            (Medium::Table, true, true, 1),
            (Medium::Table, false, false, 1),
        ];
        for (medium, handed, put_fails, exit) in rows {
            let case = returned(Planted {
                medium,
                put_fails,
                parting: Some(handed),
                ..Planted::default()
            });
            assert_eq!(
                case.exit, exit,
                "{medium:?}, handed {handed}, a failed put {put_fails}"
            );
            assert_eq!(
                case.record["ordinal"], 1,
                "the record of the start the owner serves"
            );
        }
    });
}

fn opened_cold(cycle: &super::commands_tests::custody::Cycle, ordinal: u64) {
    use super::super::cell::exercise::{composing, open_record, record_name};
    let _words = composing(super::super::cell::rules::Composition::Cache { named: None });
    let record = super::super::cell::owner::OpenRecord {
        open: Opened::Cold,
        reason_code: super::super::cell::rules::OPENED_COLD.to_owned(),
        reason: None,
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let text = open_record(&cycle.base(), ordinal, &record);
    let name = record_name("open", ordinal);
    super::super::cell::state::publish(&cycle.state, &name, text.as_bytes()).unwrap();
}

const OWNER_AHEAD: &str = "storage::device::spdk::hardware_tests::gated::returned_tests::\
                           an_owner_with_no_earlier_open_exits_2_and_a_start_behind_one_that_ends_ahead_of_its_driver_exits_3";

#[test]
fn an_owner_with_no_earlier_open_exits_2_and_a_start_behind_one_that_ends_ahead_of_its_driver_exits_3()
 {
    use super::commands_tests::custody;
    use super::returned::{behind, owner_with};
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    crate::exact_child::run(OWNER_AHEAD, std::time::Duration::from_secs(120), || {
        custody::refuse_hugepages();
        let mut cycle = custody::Cycle::new();
        let caller = (super::super::cell::commands::own_euid(), (0, &host));
        let log = custody::Log::default();
        let probe = || Probe {
            byte: 1 << 30,
            peer: Some(peers()),
            patience_us: PATIENCE_US,
            clock: clock(),
        };
        cycle.started(1);
        let owner = |cycle: &custody::Cycle| {
            let records = cycle.records(&cycle.host.0);
            owner_with(&cycle.var(), caller, &cycle.kind(&log), &records, probe())
        };
        assert_eq!(
            (owner(&cycle), log.borrow().len()),
            (2, 0),
            "no earlier open"
        );
        opened_cold(&cycle, 1);
        cycle.started(2);
        let mark = super::super::cell::rules::Clock::mark();
        let marked = cycle.state.join(super::super::cell::rules::CLOCK_MARK);
        std::fs::write(&marked, mark).unwrap();
        assert_eq!(
            (owner(&cycle), log.borrow().len()),
            (2, 0),
            "a state directory under the shipped clock"
        );
        std::fs::remove_file(&marked).unwrap();
        assert_eq!(owner(&cycle), 1, "a tenure that reaches no Report");
        let steps: Vec<String> = log.borrow().iter().map(|step| step.0.clone()).collect();
        assert_eq!(steps, ["admitted", "bound", "release"]);
        assert_eq!(
            custody::opened(&cycle.state, 2)["reason_code"],
            custody::refused_at_the_arena(),
            "the tenure ends at the arena the case refuses"
        );
        let mut out = Vec::new();
        let read = behind(1, &cycle.base(), 1, &mut out);
        let record = cycle.state.join("cell-returned.2");
        assert!(!record.exists(), "the owner left no record");
        assert_eq!(
            (read, out.len()),
            (3, 0),
            "an entered tenure that left no record"
        );
    });
}

#[test]
fn the_start_refuses_ahead_of_its_launch_where_no_earlier_open_stands_or_its_probe_fails() {
    use super::super::cell::exercise::{Exercise, composing};
    use super::super::cell::rules::Composition;
    use super::commands_tests::custody;
    use super::returned::ahead;
    let _words = composing(Composition::Cache { named: None });
    let mut cycle = custody::Cycle::new();
    let log = custody::Log::default();
    let binder = super::super::cell::binding::Binder::new(cycle.host.clone(), cycle.state.clone());
    let binder = (cycle.kind(&log))(binder, None).unwrap();
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let read = |cycle: &custody::Cycle, digest: &str| {
        let exercise = Exercise::read(&cycle.var()).unwrap();
        ahead(&exercise, &*binder, digest, 1 << 30)
    };
    cycle.started(1);
    let none = "the cycle holds no accepted open of an earlier start of this host";
    assert_eq!(read(&cycle, &digest).unwrap_err(), none);
    opened_cold(&cycle, 1);
    let mark = super::super::cell::rules::Clock::mark();
    let marked = cycle.state.join(super::super::cell::rules::CLOCK_MARK);
    std::fs::write(&marked, mark).unwrap();
    let clocked = read(&cycle, &digest).unwrap_err();
    assert!(
        clocked.starts_with("KESTRIKE_CELL_CLOCK: cell-clock stands: "),
        "a state directory under the shipped clock: {clocked}"
    );
    std::fs::remove_file(&marked).unwrap();
    let probed = read(&cycle, &digest).unwrap_err();
    assert_eq!(
        probed, "the block listing: NotFound",
        "the start's own probe"
    );
    let changed = read(&cycle, "00").unwrap_err();
    assert!(
        changed.ends_with("the workload changed behind its first read"),
        "another workload than the cycle's: {changed}"
    );
    assert!(
        log.borrow().is_empty(),
        "no custody step ahead of the launch"
    );
    assert!(!cycle.state.join("cell-start.2").exists());
}

#[test]
fn a_report_that_ends_in_an_error_keeps_no_bytes_and_the_record_states_no_report() {
    let case = returned(Planted {
        table: |registry| {
            held_by_the_peer(registry);
            registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x02 << 1));
        },
        ..Planted::default()
    });
    let asked = &case.record["commands"][0];
    assert_eq!(asked["outcome"], "ended");
    assert_eq!(asked["status"], json!({"nvme": 4, "type": 0, "code": 2}));
    assert_eq!(case.record["report"], Value::Null);
    assert_eq!((&case.record["write"], case.medium), (&Value::Null, 0));
    assert!(
        faults(&case, "the tenure kept no Report"),
        "{:?}",
        case.verdict.faults
    );
    assert_eq!(case.exit, 1);
}

#[test]
fn a_served_write_keeps_exit_3_where_the_owner_s_tenure_states_no_end() {
    let rows: [(Medium, Option<i32>); 5] = [
        (Medium::Serves, Some(3)),
        (Medium::Silent, Some(3)),
        (Medium::Late, Some(3)),
        (Medium::Ends(DeviceStatus::Unsent), Some(3)),
        (Medium::Table, None),
    ];
    for (medium, exit) in rows {
        let planted = Planted {
            medium,
            ..Planted::default()
        };
        let read = staged(&planted, |setup, arena, mut rig, adapter, _| {
            let depth = rig.planner().table_depth;
            let probe = Probe {
                byte: planted.byte,
                peer: planted.peer,
                patience_us: PATIENCE_US,
                clock: clock_over(Rc::clone(&adapter.now)),
            };
            let mut road = Return::new((RUN.to_owned(), CYCLE, 3), probe);
            let mut deposed = road.deposed(adapter, (arena, depth), &setup.lock);
            tenured_by(&mut rig, &mut deposed, &setup, Run::of(3));
            let base = super::authority::based(setup.state.clone());
            let mut put = |_: &std::path::Path, _: &str, _: &[u8], _| -> std::io::Result<()> {
                panic!("a tenure that stated no end builds no record")
            };
            road.published(&base, (Some(INSTANCE), None), &mut put)
        });
        assert_eq!(read, exit, "{medium:?}");
    }
}

/// A takeover on a mark that the exercise made stands behind no detach of this host, so its record names no peer for a
/// returned owner, whatever the member `detach` holds and whatever else the record states: the refusal names the member.
/// A record that lost the member and kept one of the made mark's two sentences is refused as well. The same record with
/// neither is the peer's.
#[test]
fn the_peer_s_record_with_the_member_detach_is_refused_by_the_member_s_name() {
    use super::returned::successor_stated;
    use super::successor::{MADE, MADE_WRITERS};
    let record = successor_of(peer(), own(), (CYCLE, 1, FIRST_SESSION), INSTANCE);
    let stated = successor_stated(&record, (RUN, CYCLE)).unwrap();
    assert_eq!(stated.session, Some(FIRST_SESSION));
    let refused = |changes: &[(&str, Value)]| {
        let mut value: Value = serde_json::from_str(record.trim_end()).unwrap();
        for (name, stated) in changes {
            value[*name] = stated.clone();
        }
        successor_stated(&line(&value), (RUN, CYCLE)).err()
    };
    let detach = ("detach", json!("none"));
    let why =
        "the record holds the member detach: its takeover stands behind no detach of this host";
    for changes in [
        vec![detach.clone()],
        vec![("detach", Value::Null)],
        vec![detach.clone(), ("cycle", json!(CYCLE + 1))],
        vec![detach, ("open", json!("refused"))],
    ] {
        assert_eq!(refused(&changes).as_deref(), Some(why), "{changes:?}");
    }
    let why = "the record states no mark that stands behind the provider's detach";
    for sentence in [("zone_loop", json!(MADE)), ("writers", json!(MADE_WRITERS))] {
        let read = refused(std::slice::from_ref(&sentence));
        assert_eq!(read.as_deref(), Some(why), "{sentence:?}");
    }
}
