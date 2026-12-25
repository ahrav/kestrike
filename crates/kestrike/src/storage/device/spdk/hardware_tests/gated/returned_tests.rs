use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::owner::{CellRig, Opened, Refused};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::owner::Inside;
use super::owner_tests::{Run, shape, tenured_by};
use super::returned::{
    Asked, At, BLOCK, Barred, Clock, Deposed, Ended, Outcome, REFUSAL, SERVED, Seen, Sent, Stated,
    Verdict, alone, judged, recorded, stated, stood, tenure_named,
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
}

struct Conflicting {
    inner: Reserving,
    registry: Control,
    own: Pair,
    medium: Medium,
    control: Option<SimControl>,
    ended: VecDeque<Completion>,
    asked: Rc<Cell<u32>>,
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
            Medium::Table | Medium::Serves | Medium::Silent => None,
            Medium::Ends(status) => Some(status),
        }
    }

    fn submitted(&mut self, token: CommandToken) -> Option<Result<(), SubmitRefusal>> {
        self.asked.set(self.asked.get() + 1);
        if let Some(status) = self.answer() {
            self.ended.push_back(Completion { token, status });
            return Some(Ok(()));
        }
        (self.medium == Medium::Silent).then_some(Ok(()))
    }
}

// SAFETY: `Conflicting` passes each submission it forwards to `Reserving` with the caller's arguments unchanged,
// so the caller's `Disk` obligations cover the inner call.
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
        self.inner.pick_completions(sink);
    }

    fn drained(&self) -> bool {
        self.ended.is_empty() && self.inner.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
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
    let read = Cell::new(0_u64);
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
}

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
        }
    }
}

struct Case {
    record: Value,
    verdict: Verdict,
    seen: Seen,
    registry: Control,
    fresh: Vec<ReservationCommand>,
    medium: u32,
    stopped: Stopped,
    stops: u32,
    contained: u32,
    setup: Setup,
}

fn returned(planted: Planted) -> Case {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let registry = registry();
    let mut adapter = Stood::new(&registry);
    for ordinal in 1..=2 {
        let tenured = tenured_by(&mut rig, &mut adapter, &setup, Run::of(ordinal));
        assert_ne!(tenured.open, Opened::Refused, "premise: {tenured:?}");
    }
    (planted.table)(&registry);
    (planted.store)(&setup);
    (adapter.medium, adapter.pinned) = (planted.medium, planted.pinned);
    let read = stood(&setup.lock).ok();
    let (saved, before) = (read.map(|read| read.0), read.map(|read| read.1));
    let (stops, depth) = (rig.stops, rig.planner().table_depth);
    let (logged, asked) = (registry.borrow().log.len(), Rc::clone(&adapter.asked));
    asked.set(0);
    let named = (RUN.to_owned(), CYCLE, 3);
    let mut deposed = Deposed::new(
        adapter,
        (&arena, depth),
        saved,
        named,
        (planted.byte, clock()),
    );
    let tenured = tenured_by(&mut rig, &mut deposed, &setup, Run::of(3));
    let seen = deposed.into_seen();
    let after = tenure_named(&setup.lock).ok();
    let ended = Ended::of(&tenured, (tenured.stopped == Stopped::Clean, true));
    let limits = super::owner::limits().unwrap();
    let stated = Stated {
        named: (RUN, CYCLE, 3),
        instance: Some(INSTANCE),
        own: saved,
        tenure: (before, after),
        ended: &ended,
        limits,
    };
    let record = recorded(&stated, &seen);
    let verdict = judged(&record, limits).unwrap();
    let fresh = registry.borrow().log[logged..].to_vec();
    Case {
        record,
        verdict,
        seen,
        fresh,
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
    assert_eq!((case.verdict.exit(), case.verdict.served), (0, false));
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
        (3, true),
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
            (1, false),
            "{raw:#x}"
        );
        let kept = json!({"nvme": raw, "type": kind, "code": code});
        assert_eq!(case.record["write"]["status"], kept, "{raw:#x}");
        assert_eq!(case.verdict.faults.len(), 1, "{:?}", case.verdict.faults);
        assert!(faults(&case, "0x83"), "{:?}", case.verdict.faults);
        assert_eq!(case.medium, 1, "{raw:#x}: one write and no second try");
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
        alone_held().gate(Some(own()), Some(&cause), false, limits),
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
            .gate(Some(own()), Some(&cause), false, limits)
            .unwrap_err();
        assert!(refused.contains(fault), "{fault}: {refused}");
    }
    let held = alone_held();
    let other = Cause::Restart(Check::Unheld);
    let closed = [
        (
            held.gate(Some(own()), Some(&other), false, limits),
            "the open ended",
        ),
        (
            held.gate(Some(own()), None, false, limits),
            "the open ended",
        ),
        (
            held.gate(Some(own()), Some(&cause), true, limits),
            "reports a loss",
        ),
        (held.gate(None, Some(&cause), false, limits), "gave no pair"),
        (
            seen_with(zeroed).gate(Some(own()), Some(&cause), false, limits),
            "ExhidZero",
        ),
        (
            seen_with(report_of(0, &[row(peer(), false)])).gate(
                Some(own()),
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
    use super::returned::{STORE, store_admitted};
    for (store, refused) in [(enrolled_peer as fn(&Setup), true), (|_| {}, false)] {
        let case = returned(Planted {
            store,
            ..Planted::default()
        });
        let code = store_admitted(&case.setup.lock)
            .err()
            .map(|refusal| refusal.code);
        assert_eq!(code.as_deref() == Some(STORE), refused, "{code:?}");
        assert_eq!(STORE, "returned-store");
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
        "the block ends behind the device"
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
    assert_eq!(case.verdict.exit(), 1);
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
    let report = ReservationCommand::Report { not_before: 0 };
    table
        .submit_reservation(report, 2)
        .expect("a Report passes the bar");
    let seen = seen.borrow();
    assert_eq!((seen.reservation, seen.medium), (2, 2));
    let asked: Vec<_> = seen.commands.iter().map(|asked| asked.command).collect();
    assert_eq!(asked, ["register", "acquire", "report"]);
    assert_eq!(seen.commands[0].ended, Outcome::Barred);
    assert_eq!(seen.commands[2].ended, Outcome::Pending);
    let registry = registry.borrow();
    assert_eq!(registry.log, [report], "the driver saw the Report alone");
    assert_eq!(registry.medium, 0, "the driver saw no read and no write");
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
fn a_byte_inside_the_cell_s_bytes_or_off_a_block_and_an_instant_are_refused_with_exit_2() {
    use super::returned::{owner_under, placed, start_under};
    use crate::bind::authority_tests::Placement;
    let bytes = shape().bytes;
    let rows: [(u64, Option<&str>, bool); 5] = [
        (bytes, None, true),
        (bytes + 8192, None, true),
        (bytes - 4096, None, false),
        (bytes + 512, None, false),
        (bytes, Some("segment-write"), false),
    ];
    for (byte, instant, admitted) in rows {
        let mut set = vec![
            ("BYTES", bytes.to_string()),
            ("RETURNED_AT", byte.to_string()),
        ];
        set.extend(instant.map(|word| ("INSTANT", word.to_owned())));
        let var = words(&set);
        assert_eq!(
            placed(&var).ok(),
            admitted.then_some(byte),
            "{byte} {instant:?}"
        );
        if admitted {
            continue;
        }
        let host = super::super::cell::binding::Host::system();
        let caller = (0, (0, &host));
        let unit = |_: &super::super::cell::inputs::Base| -> super::super::cell::units::Systemd {
            unreachable!("a refused word reaches no unit")
        };
        let mut out = Vec::new();
        let exit = start_under(
            &var,
            caller,
            unit,
            |_, _, _, _, _, _| unreachable!(),
            &mut out,
        );
        assert_eq!((exit, out.len()), (2, 0), "{byte} {instant:?}: the start");
        let system = crate::bind::Host::system();
        let records = super::commands::Records {
            host: &system,
            metadata: &Placement,
            successor: None,
        };
        let exit = owner_under(&var, caller, &records, clock());
        assert_eq!(exit, 2, "{byte} {instant:?}: the owner");
    }
    let set = [("BYTES", bytes.to_string())];
    let unset = words(&set);
    assert_eq!(placed(&unset).unwrap_err(), "KESTRIKE_CELL_RETURNED_AT");
}

fn line(record: &Value) -> String {
    format!("{record}\n")
}

fn successor_record(successor: Pair, former: Pair, cycle: u64) -> String {
    let pair = |pair: Pair| {
        let host = super::super::fence_premise::reserve::named(pair).1;
        json!({"host_id": host, "key": pair.key.encode()})
    };
    line(&json!({
        "run": RUN,
        "cycle": cycle,
        "successor": {"pair": pair(successor)},
        "former": {"pair": pair(former)},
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
        json!({"run": RUN, "cycle": CYCLE, "ok": true, "served": false, "faults": []})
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
    let records = [
        line(&lacking),
        line(&added),
        line(&other_cycle),
        line(&rows),
        spaced,
        record.trim_end().to_owned(),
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
    let unstated = line(&json!({"run": RUN, "cycle": CYCLE, "successor": {}, "former": {}}));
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
        assert_eq!(exits(1, 2), (1, false), "the start left no record");
        std::fs::write(state.join("cell-returned.3"), line(&case.record)).unwrap();
        assert_eq!(exits(1, 2), (1, false), "the launch left no start 3");
        std::fs::write(state.join("cell-start.3"), "").unwrap();
        assert_eq!(exits(1, 2), (exit, true), "{medium:?}");
        assert_eq!(exits(0, 2), (exit, true), "{medium:?}: the record decides");
        assert_eq!(exits(2, 2), (2, false), "a refused launch stays refused");
        assert_eq!(exits(1, 1), (1, false), "an earlier start's ordinal");
        std::fs::write(state.join("cell-returned.4"), line(&case.record)).unwrap();
        std::fs::write(state.join("cell-start.4"), "").unwrap();
        assert_eq!(
            exits(1, 3),
            (1, false),
            "a record that states another ordinal"
        );
        std::fs::remove_file(state.join("cell-start.4")).unwrap();
        let other = super::super::cell::inputs::Base {
            cycle: CYCLE + 1,
            ..base.clone()
        };
        assert_eq!(behind(1, &other, 2, &mut Vec::new()), 1, "another cycle");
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
    let write = (shape().bytes, clock());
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
