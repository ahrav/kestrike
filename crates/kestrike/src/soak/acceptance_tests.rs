use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::SMOKE;
use super::acceptance::{
    CHANGED, Deadline, Judged, PHASE, STOPPED, Selected, Stepped, UNREAD, Unjudged, attach,
    concluded, exit_status, limits, ordered, output, printed, reported, reserved, selected, step,
};
use super::bound::{Recorded, SMOKE_BOUND, conclude, names_mappings, recorded, soak_bound};
use super::inputs::Given;
use super::output::{Descriptor, Output, Sink, Threaded};
use crate::bind::fixture::device_acquired_once_free;
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock, Host, NvmeBinding, OwnerLock, format_pci};
use crate::failover::evidence::Pair;
use crate::failover::identity::{Exhid, Key};
use crate::native::registration_tests::UndoStep;
use crate::native::watchdog_tests::{Scripted as Clocked, reserved_for};
use crate::native::{
    DmaObserved, Environment, OpenRoad, OpenRoads, Reserved, Watchdog, registration_tests,
};
use crate::sim::fork::threads;
use crate::storage::device::connect::{
    HELD, Inspected, Within, parking_watchdog, stop, teardown_watchdog,
};
use crate::storage::device::{
    Call, Live, Scripted, calls, isolated, on_detach, pause, recorded_attach, scripted_attached,
    scripted_connect_host_id, scripted_device_commanded, scripted_writes,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BufferArena, CommandToken, DeviceRange, Disk, DmaRange, Named, OpenReport, Provenance,
    RefusalReason, ReservationCommand, SpdkAttachError, Unreported,
};

mod gates;

const OFF: Given<bool> = Given {
    value: false,
    given: false,
};

/// The scripted controller's Get Features reads back this host identifier.
fn own() -> Pair {
    Pair {
        exhid: Exhid::new(*b"persisted-exhid!").unwrap(),
        key: Key::decode(1 << 32 | 1).unwrap(),
    }
}

/// `Watched` snapshots the accumulated text and scripted native call log together at each flush.
#[derive(Default)]
struct Watched {
    bytes: Vec<u8>,
    flushed: Option<(String, Vec<Call>)>,
}

impl std::io::Write for Watched {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let text = String::from_utf8(self.bytes.clone()).unwrap();
        self.flushed = Some((text, calls()));
        Ok(())
    }
}

impl Sink for Watched {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        direct(self, &record)
    }
}

struct Ran {
    first_line: String,
    judged: Judged,
    armed: bool,
    printed: Result<(), Unjudged>,
    calls: Vec<Call>,
    /// The extended host identifier the connect's options carried.
    host_id: Option<[u8; 16]>,
    commanded: bool,
    maps: usize,
    state: (Vec<std::ffi::OsString>, Vec<std::ffi::OsString>),
    log: Vec<String>,
    outcome: Result<Judged, Unjudged>,
}

struct Ended {
    judged: Judged,
    /// `armed` records whether the watchdog was running before [`concluded`] began teardown.
    armed: bool,
    printed: Result<(), Unjudged>,
    log: Vec<String>,
    outcome: Result<Judged, Unjudged>,
}

/// The teardown order behind a step's watchdog: the timer finalizer, the environment finalizer, the arena's release.
const TORN: [&str; 3] = ["Timers", "Environment", "released"];

fn finishing(
    env: Environment,
    log: &RefCell<Vec<String>>,
) -> impl FnOnce(&Watchdog) -> Result<(), crate::native::Unfinished> + '_ {
    move |watchdog| {
        env.finish_with(watchdog, |finalizer| {
            assert!(
                watchdog.running(),
                "{finalizer:?} ran with the watchdog's deadline ended"
            );
            log.borrow_mut().push(format!("{finalizer:?}"));
        })
    }
}

fn releasing(
    arena: BufferArena<TestPlatform>,
    log: &RefCell<Vec<String>>,
) -> impl FnOnce() -> Result<(), String> + '_ {
    move || {
        super::bound::release(arena)?;
        log.borrow_mut().push("released".to_owned());
        Ok(())
    }
}

fn held<'f, E>(
    stepped: &Stepped,
    finish: impl FnOnce(&Watchdog) -> Result<(), E> + 'f,
) -> impl FnOnce(&Watchdog) -> Result<(), E> + 'f {
    let returned = stepped.watchdog.shared();
    move |given| {
        assert!(
            Arc::ptr_eq(&given.shared(), &returned),
            "the finish ran under another watchdog than the step returned"
        );
        finish(given)
    }
}

fn ended(env: Environment, arena: BufferArena<TestPlatform>, stepped: Stepped) -> Ended {
    let log = RefCell::new(Vec::new());
    let (judged, armed) = (stepped.judged, stepped.watchdog.running());
    let printed = stepped.printed.clone();
    let finish = held(&stepped, finishing(env, &log));
    let outcome = concluded(stepped, finish, releasing(arena, &log));
    Ended {
        judged,
        armed,
        printed,
        log: log.into_inner(),
        outcome,
    }
}

fn entries(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

fn direct(out: &mut dyn std::io::Write, record: &str) -> std::io::Result<()> {
    out.write_all(record.as_bytes())?;
    out.flush()
}

fn run(row: usize, live: Live, bdf: &str, out: &mut dyn Sink) -> Ran {
    hooked(row, live, bdf, out, || {})
}

/// [`run`], with `hook` run once the script is set up and ahead of the step.
fn hooked(row: usize, live: Live, bdf: &str, out: &mut dyn Sink, hook: impl FnOnce()) -> Ran {
    reserving(row, live, bdf, out, hook, reserved)
}

fn reserving(
    row: usize,
    live: Live,
    bdf: &str,
    out: &mut dyn Sink,
    hook: impl FnOnce(),
    reserve: impl Fn(Deadline) -> Result<Reserved, String>,
) -> Ran {
    let setup = recorded_attach(row, live, bdf);
    hook();
    let mappings = setup.lock.mappings().unwrap();
    let file = mappings.nvme.clone().unwrap();
    let first_line = format!(
        "instance={} boot={} address={} kind={} serial={} nsid={}",
        mappings.instance, mappings.boot, file.bdf, file.kind, file.serial, file.nsid
    );
    let Recorded {
        instance,
        boot,
        nvme,
        ..
    } = recorded(setup.host(), &setup.lock).unwrap();
    let provenance = Provenance {
        instance: &instance,
        boot: &boot,
    };
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let (registration, mapped) = registration_tests::registered_counted(&env, &arena);
    let before = entries(&setup.state);
    let stepped = step::<Scripted>(
        setup.host(),
        &setup.lock,
        registration,
        provenance,
        (Named::of(&nvme).unwrap(), None),
        limits().unwrap(),
        out,
        reserve,
    )
    .unwrap();
    let maps = mapped();
    drop(mapped);
    let calls = calls();
    let Ended {
        judged,
        armed,
        printed,
        log,
        outcome,
    } = ended(env, arena, stepped);
    Ran {
        first_line,
        judged,
        armed,
        printed,
        calls,
        host_id: scripted_connect_host_id(),
        commanded: scripted_device_commanded(),
        maps,
        state: (before, entries(&setup.state)),
        log,
        outcome,
    }
}

/// The returned call log captures calls through the final flush; `Ran::calls` captures calls through step completion.
fn printing(row: usize, live: Live, bdf: &str) -> (String, Ran, Vec<Call>) {
    let mut out = Watched::default();
    let ran = run(row, live, bdf, &mut out);
    assert_eq!(ran.printed, Ok(()));
    let (text, at_flush) = out.flushed.expect("the step flushed its output");
    assert_eq!(
        text.as_bytes(),
        out.bytes,
        "the flush followed the last write"
    );
    (text, ran, at_flush)
}

fn text(unjudged: &Unjudged) -> &str {
    let (Unjudged::Error(text) | Unjudged::Undelivered(text)) = unjudged;
    text
}

fn unprinted<T>(text: &str) -> Result<T, Unjudged> {
    Err(Unjudged::Error(text.to_owned()))
}

fn undelivered<T>(text: &str) -> Result<T, Unjudged> {
    Err(Unjudged::Undelivered(text.to_owned()))
}

fn child(name: &str, body: fn()) {
    isolated(&format!("soak::acceptance_tests::{name}"), body);
}

fn attaching<'l>(
    setup: &'l crate::bind::authority_tests::Setup,
    registration: &mut crate::native::ArenaRegistration<'_>,
    provenance: Provenance<'_>,
    nvme: &NvmeBinding,
    limits: crate::storage::ReservationLimits,
) -> Result<Inspected<'l, Scripted>, SpdkAttachError> {
    let deadline = reserved(Deadline::Attach).unwrap().begin();
    let mut claim = None;
    let within = Within {
        deadline: &deadline,
        claim: &mut claim,
    };
    let (host, lock) = (setup.host(), &setup.lock);
    attach::<Scripted>(
        host,
        lock,
        registration,
        provenance,
        nvme,
        limits,
        (within, None),
    )
}

/// The final flush follows `AllocQpair` and precedes `Disconnect`.
fn stopped_after_the_flush(at_flush: &[Call], ran: &Ran) {
    assert!(at_flush.contains(&Call::AllocQpair), "{at_flush:?}");
    assert!(!ran.calls.contains(&Call::GetFeature), "{:?}", ran.calls);
    let stopping = [Call::Disconnect, Call::Registers, Call::Free, Call::Detach];
    assert!(
        !stopping.iter().any(|call| at_flush.contains(call)),
        "{at_flush:?}"
    );
    assert!(ran.calls.contains(&Call::Disconnect), "{:?}", ran.calls);
}

const INSTANCE: &str = "instance=i-0123456789abcdef0 boot=6f2a9a1c-0000-4000-8000-000000000001";

const FACTS: &str = "attach_facts=identity,vfio-pci,device-lock,connect statement_facts=ready";

const PAIR: &str = "host_id=unset";

const EBS_MODEL: &str =
    "model=\"Amazon Elastic Block Store\" pci=1d0f:8061 sector_size=512 capacity=68719476736";

const NVME_MODEL: &str =
    "model=\"Amazon EC2 NVMe Instance Storage\" pci=1d0f:cd01 sector_size=512 capacity=68719476736";

/// The device line of a report on the scripted volume. `named` holds the line's `kind` and `serial` words, and
/// `reasons` every word behind the verdict.
fn device_line(named: &str, verdict: &str, reasons: &str) -> String {
    format!("device {named} volume=vol-0123456789abcdef0 verdict={verdict} {reasons}")
}

/// One reason of a device line for each listed slot: `slots` holds the text of S1 to S4 behind the slot's name,
/// and `listed` the positions the line names, from zero.
fn slot_reasons(slots: [&str; 4], listed: &[usize]) -> String {
    let reasons: Vec<String> = (listed.iter())
        .map(|&at| format!("supply=S{} reason={}", at + 1, slots[at]))
        .collect();
    reasons.join(" ")
}

/// The slot lines of a record, from the text of S1 to S4 behind the slot's name.
fn slot_lines(slots: [&str; 4]) -> String {
    let lines: Vec<String> = (slots.iter().enumerate())
        .map(|(at, slot)| format!("S{} {slot}", at + 1))
        .collect();
    lines.join("\n")
}

const ACCEPTED_EBS: [&str; 4] = [
    "Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
    "Mechanism::IdentifyAtomicUnit sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=32 unit_source=both",
    "Mechanism::NvmeReservations extended_host_id=true reservations=true share_fits=true shared_namespace=false",
    "Mechanism::ControlPlaneListing reading=nothing-at-attach",
];

const EBS_DEVICE: &str = "kind=ebs serial=vol0123456789abcdef0";

const NVME_DEVICE: &str = "kind=nvme serial=AWS1F2E3D4C5B6A79801";

const HDD_DEVICE: &str = "kind=hdd serial=AWS1F2E3D4C5B6A79802";

const HDD_MODEL: &str =
    "model=\"Amazon EC2 NVMe Instance Storage\" pci=1d0f:cd02 sector_size=512 capacity=68719476736";

fn accepted_ebs(bdf: &str) -> String {
    [
        &format!("{INSTANCE} address={bdf} {EBS_DEVICE} nsid=1"),
        EBS_MODEL,
        PAIR,
        &slot_lines(ACCEPTED_EBS),
        "verdict=accepted",
        &device_line(
            EBS_DEVICE,
            "accepted",
            &slot_reasons(ACCEPTED_EBS, &[0, 1, 2, 3]),
        ),
        "",
    ]
    .join("\n")
}

fn refused_hdd(provenance: &str, bdf: &str) -> String {
    let reach = format!(
        "Mechanism::SingleReach extended_host_id=false reservations=false share_fits=true shared_namespace=false {FACTS}"
    );
    let slots = [
        "ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
        "ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=none",
        &reach,
        "SupplyRefusal::NoMechanism reading=nothing-at-attach",
    ];
    [
        &format!("{provenance} address={bdf} {HDD_DEVICE} nsid=1"),
        HDD_MODEL,
        PAIR,
        &slot_lines(slots),
        "verdict=refused",
        &device_line(HDD_DEVICE, "refused", &slot_reasons(slots, &[0, 1, 3])),
        "",
    ]
    .join("\n")
}

#[test]
fn the_ebs_step_prints_every_supply_accepted_then_stops_and_detaches_the_driver() {
    child(
        "the_ebs_step_prints_every_supply_accepted_then_stops_and_detaches_the_driver",
        || {
            let (out, ran, at_flush) = printing(0, Live::Recorded, "0000:5c:1a.0");
            assert_eq!(out, accepted_ebs("0000:5c:1a.0"));
            assert_eq!(
                ran.host_id,
                Some([0; 16]),
                "the record's host_id=unset line is the connect's"
            );
            assert_eq!(out.lines().next(), Some(ran.first_line.as_str()));
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert_eq!(ran.log, TORN);
            stopped_after_the_flush(&at_flush, &ran);
            let at = |call| ran.calls.iter().position(|&c| c == call);
            let (Some(read), Some(free)) = (at(Call::Registers), at(Call::Free)) else {
                panic!(
                    "the stop read the registers and freed the queue pair: {:?}",
                    ran.calls
                )
            };
            assert!(read < free, "{:?}", ran.calls);
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(ran.maps, 0, "the registration is never mapped");
            assert_eq!(ran.state.0, ran.state.1, "no soak store and no receipt");
            assert_eq!(exit_status(ran.outcome), (0, None));
        },
    );
}

#[test]
fn the_ebs_step_over_a_131_072_grant_prints_the_record_it_prints_at_262_144_then_stops() {
    child(
        "the_ebs_step_over_a_131_072_grant_prints_the_record_it_prints_at_262_144_then_stops",
        || {
            let mut out = Watched::default();
            let bdf = "0000:5c:1a.0";
            let ran = hooked(0, Live::Recorded, bdf, &mut out, || {
                crate::storage::device::grant_transfer(131_072);
            });
            assert_eq!(
                crate::storage::device::granted_transfer(),
                Some(131_072),
                "premise: the scripted namespace granted 131,072 bytes"
            );
            assert_eq!(ran.printed, Ok(()));
            let (text, _) = out.flushed.expect("the step flushed its output");
            assert_eq!(text, accepted_ebs(bdf));
            assert_eq!(
                crate::storage::device::scripted_qpair_requests(),
                Some(16),
                "the step attached once, at the request of 16"
            );
            let attaches = |call: &&Call| matches!(call, Call::Connect);
            assert_eq!(ran.calls.iter().filter(attaches).count(), 1);
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(exit_status(ran.outcome), (0, None));
        },
    );
}

#[test]
fn the_direct_hdd_step_prints_each_supply_verdict_and_refuses() {
    child(
        "the_direct_hdd_step_prints_each_supply_verdict_and_refuses",
        || {
            let instance_model = "model=\"Amazon EC2 NVMe Instance Storage\"";
            let cases = [(
                2,
                "kind=hdd serial=AWS1F2E3D4C5B6A79802",
                format!("{instance_model} pci=1d0f:cd02 sector_size=512"),
                "ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
                "ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=none",
                "extended_host_id=false reservations=false",
                &[0, 1, 3][..],
            )];
            for (row, kind, model, durable, atomic, ownership, refusing) in cases {
                let bdf = format!("0000:5c:1b.{row}");
                let (out, ran, _) = printing(row, Live::Recorded, &bdf);
                let reach = format!(
                    "Mechanism::SingleReach {ownership} share_fits=true shared_namespace=false {FACTS}"
                );
                let slots = [
                    durable,
                    atomic,
                    &reach,
                    "SupplyRefusal::NoMechanism reading=nothing-at-attach",
                ];
                let expected = [
                    format!("{INSTANCE} address={bdf} {kind} nsid=1"),
                    format!("{model} capacity=68719476736"),
                    PAIR.to_owned(),
                    slot_lines(slots),
                    "verdict=refused".to_owned(),
                    device_line(kind, "refused", &slot_reasons(slots, refusing)),
                    String::new(),
                ]
                .join("\n");
                assert_eq!(out, expected, "row {row}");
                assert_eq!(
                    ran.host_id,
                    Some([0; 16]),
                    "row {row}: the record's host_id=unset line is the connect's"
                );
                assert_eq!(out.lines().next(), Some(ran.first_line.as_str()));
                assert_eq!((ran.judged, ran.armed), (Judged::Refused, true));
                assert_eq!(ran.log, TORN, "row {row}");
                assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
                let unissued = [Call::GetFeature, Call::AllocQpair];
                assert!(
                    !ran.commanded && !unissued.iter().any(|call| ran.calls.contains(call)),
                    "{:?}",
                    ran.calls
                );
                assert_eq!(ran.maps, 0, "row {row}: the registration is never mapped");
                assert_eq!(
                    ran.state.0, ran.state.1,
                    "row {row}: no soak store and no receipt"
                );
                assert_eq!(exit_status(ran.outcome), (1, None), "row {row}");
            }
        },
    );
}

#[test]
fn the_st1_step_prints_every_supply_accepted_with_the_volume_s_label_then_stops() {
    child(
        "the_st1_step_prints_every_supply_accepted_with_the_volume_s_label_then_stops",
        || {
            const ST1_DEVICE: &str = "kind=hdd serial=vol0123456789abcdef0";
            let (out, ran, at_flush) = printing(3, Live::Recorded, "0000:5c:1c.6");
            let reach = format!(
                "Mechanism::SingleReach extended_host_id=false reservations=false share_fits=true shared_namespace=false {FACTS}"
            );
            let slots = [
                "Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
                "Mechanism::IdentifyAtomicUnit sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=32 unit_source=both",
                &reach,
                "Mechanism::LabelAtOpen reading=label-at-open state=volume limit=a-failure-under-a-running-instance-shows-as-io-errors-and-at-the-next-open",
            ];
            let expected = [
                &format!("{INSTANCE} address=0000:5c:1c.6 {ST1_DEVICE} nsid=1"),
                EBS_MODEL,
                PAIR,
                &slot_lines(slots),
                "verdict=accepted",
                &device_line(ST1_DEVICE, "accepted", &slot_reasons(slots, &[0, 1, 2, 3])),
                "",
            ]
            .join("\n");
            assert_eq!(out, expected);
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert_eq!(
                ran.host_id,
                Some([0; 16]),
                "the step connects with no host identifier"
            );
            stopped_after_the_flush(&at_flush, &ran);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(ran.maps, 0, "the registration is never mapped");
            assert_eq!(ran.state.0, ran.state.1, "no soak store and no receipt");
            assert_eq!(ran.log, TORN);
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert_eq!(exit_status(ran.outcome), (0, None));
        },
    );
}

#[test]
fn an_accepted_single_reach_step_prints_s3_single_reach_with_its_five_facts_then_stops() {
    child(
        "an_accepted_single_reach_step_prints_s3_single_reach_with_its_five_facts_then_stops",
        || {
            let (out, ran, at_flush) = printing(1, Live::Recorded, "0000:5c:1b.4");
            let reach = format!(
                "Mechanism::SingleReach extended_host_id=false reservations=false share_fits=true shared_namespace=false {FACTS}"
            );
            let slots = [
                "Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
                "Mechanism::Sealed sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=1 unit_source=one-block",
                &reach,
                "Mechanism::LabelAtOpen reading=label-at-open state=instance limit=a-failure-under-a-running-instance-shows-as-io-errors-and-at-the-next-open",
            ];
            let expected = [
                &format!("{INSTANCE} address=0000:5c:1b.4 {NVME_DEVICE} nsid=1"),
                NVME_MODEL,
                PAIR,
                &slot_lines(slots),
                "verdict=accepted",
                &device_line(NVME_DEVICE, "accepted", &slot_reasons(slots, &[0, 1, 2, 3])),
                "",
            ]
            .join("\n");
            assert_eq!(
                out, expected,
                "the device line holds each slot line's text behind its name, the reach facts included"
            );
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert_eq!(
                ran.host_id,
                Some([0; 16]),
                "the step connects with no host identifier"
            );
            stopped_after_the_flush(&at_flush, &ran);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(ran.maps, 0, "the registration is never mapped");
            assert_eq!(ran.state.0, ran.state.1, "no soak store and no receipt");
            assert_eq!(ran.log, TORN);
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert_eq!(exit_status(ran.outcome), (0, None));
        },
    );
}

#[test]
fn an_attach_refusal_other_than_unsupplied_prints_its_code_and_the_value_read() {
    child(
        "an_attach_refusal_other_than_unsupplied_prints_its_code_and_the_value_read",
        || {
            let (out, ran, _) = printing(0, Live::Serial("vol0fedcba9876543210"), "0000:5c:1c.0");
            assert_eq!(
                out,
                format!(
                    "{}\n",
                    device_line(
                        EBS_DEVICE,
                        "refused",
                        "reason=SpdkAttachError::Identity part=serial read=\"vol0fedcba9876543210\""
                    )
                ),
                "the report is the device line alone, under the recorded serial"
            );
            assert_eq!((ran.judged, ran.armed), (Judged::Refused, true));
            assert_eq!(ran.log, TORN);
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(exit_status(ran.outcome), (1, None));
        },
    );
}

struct Counting {
    bytes: Vec<u8>,
    /// At each print, the process's thread count and the step's running deadlines.
    seen: Vec<(usize, Vec<Deadline>)>,
    deadlines: Deadlines,
    /// The thread count between the step's phases: the case's own threads and two reserved workers.
    between: usize,
}

impl Sink for Counting {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        // The step joined the attach's worker just ahead of the print, and a joined thread can stay listed.
        let settling = Instant::now();
        let mut count = threads().unwrap();
        while count > self.between && settling.elapsed() < Duration::from_secs(5) {
            std::thread::yield_now();
            count = threads().unwrap();
        }
        let running = [Deadline::Attach, Deadline::Stop, Deadline::Teardown]
            .into_iter()
            .filter(|deadline| clocked(&self.deadlines, *deadline, Clocked::running))
            .collect();
        self.seen.push((count, running));
        direct(&mut self.bytes, &record)
    }
}

#[test]
fn each_print_runs_under_no_deadline_beside_the_two_workers_reserved_for_the_stop() {
    child(
        "each_print_runs_under_no_deadline_beside_the_two_workers_reserved_for_the_stop",
        || {
            let alone = threads().unwrap();
            let worker = reserved(Deadline::Teardown).unwrap();
            assert_eq!(
                threads().unwrap(),
                alone + 1,
                "a reserved worker runs one thread"
            );
            drop(worker);
            let cases = [
                (0, Live::Recorded, "0000:5c:16.0", Judged::Accepted),
                (2, Live::Recorded, "0000:5c:16.1", Judged::Refused),
                (
                    0,
                    Live::Serial("vol0fedcba9876543210"),
                    "0000:5c:16.2",
                    Judged::Refused,
                ),
            ];
            for (row, live, bdf, judged) in cases {
                let settling = Instant::now();
                while threads().unwrap() != alone {
                    assert!(
                        settling.elapsed() < Duration::from_secs(20),
                        "{bdf}: {} threads where the case began with {alone}",
                        threads().unwrap()
                    );
                    std::thread::yield_now();
                }
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
                let mut out = Counting {
                    bytes: Vec::new(),
                    seen: Vec::new(),
                    deadlines: deadlines.clone(),
                    between: alone + 2,
                };
                let reserve = arming(deadlines, supervisor.clone());
                let ran = reserving(row, live, bdf, &mut out, || {}, reserve);
                assert!(!out.bytes.is_empty(), "{bdf}: the step printed");
                assert_eq!((ran.printed, ran.judged), (Ok(()), judged), "{bdf}");
                assert!(ran.armed, "{bdf}: the step returned a running watchdog");
                assert_eq!(
                    out.seen,
                    [(alone + 2, Vec::new())],
                    "{bdf}: the threads and the running deadlines at the print"
                );
                assert_eq!(ran.log, TORN, "{bdf}");
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 0, "{bdf}");
            }
        },
    );
}

/// Raises SIGTERM on this thread, under the guard the case installed.
fn terminate() {
    let mut kept = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: `term` is a zeroed `sigset_t` that `sigemptyset` and `sigaddset` fill before the call, and `kept`
    // is writable storage for one `sigset_t`.
    unsafe {
        let mut term: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut term);
        libc::sigaddset(&mut term, libc::SIGTERM);
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &term, kept.as_mut_ptr()),
            0
        );
    }
    // SAFETY: `raise` takes no pointer, and the installed guard's handler makes one atomic store.
    assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
    // SAFETY: `kept` is the storage `pthread_sigmask` filled on this thread, and a null old mask is valid.
    assert_eq!(
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, kept.as_ptr(), std::ptr::null_mut()) },
        0
    );
}

/// A step that met a SIGTERM: nothing printed, the teardown in its order, status 2 with the mode's line.
fn stopped_by_the_request(ran: Ran, out: &[u8]) {
    stopped_by(ran, out, "SIGTERM");
}

fn stopped_by(ran: Ran, out: &[u8], name: &str) {
    assert!(out.is_empty(), "the step printed {out:?}");
    assert_eq!(ran.judged, Judged::Refused);
    assert_eq!(ran.printed, unprinted(&format!("{name}: {STOPPED}")));
    assert_eq!(ran.log, TORN);
    assert_eq!(
        exit_status(ran.outcome),
        (
            2,
            Some(format!(
                "kestrike-soak: {name}: the acceptance mode stopped before it printed a record"
            ))
        )
    );
}

#[test]
fn a_sigterm_ahead_of_the_attach_makes_no_native_call_and_ends_with_status_2() {
    child(
        "a_sigterm_ahead_of_the_attach_makes_no_native_call_and_ends_with_status_2",
        || {
            let _serving = crate::net::serving::Serving::try_installed().unwrap();
            terminate();
            let mut out = Vec::new();
            let ran = run(0, Live::Recorded, "0000:5c:1a.4", &mut out);
            assert!(ran.calls.is_empty(), "{:?}", ran.calls);
            stopped_by_the_request(ran, &out);
        },
    );
}

fn holds(signal: libc::c_int, status: &str, field: &str) -> bool {
    let set = status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .unwrap_or_else(|| panic!("a status record holds its {field} line"));
    u64::from_str_radix(set.trim(), 16).unwrap() & (1u64 << (signal - 1)) != 0
}

fn holds_sigterm(status: &str, field: &str) -> bool {
    holds(libc::SIGTERM, status, field)
}

fn tasks() -> std::collections::BTreeSet<std::ffi::OsString> {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .map(|task| task.unwrap().file_name())
        .collect()
}

/// `None` for a thread that ended between its listing and the read of its status.
fn blocks(task: &std::ffi::OsStr, signal: libc::c_int) -> Option<bool> {
    let status = Path::new("/proc/self/task").join(task).join("status");
    match std::fs::read_to_string(status) {
        Ok(status) => Some(holds(signal, &status, "SigBlk:")),
        Err(gone)
            if gone.kind() == std::io::ErrorKind::NotFound
                || gone.raw_os_error() == Some(libc::ESRCH) =>
        {
            None
        }
        Err(error) => panic!("a thread's status: {error}"),
    }
}

fn every_thread_blocks_sigterm() -> bool {
    let me = std::fs::read_link("/proc/thread-self").unwrap();
    let me = me.file_name().expect("the thread-self link names its task");
    let mut read_me = false;
    for task in tasks() {
        match blocks(&task, libc::SIGTERM) {
            Some(true) => read_me |= task == me,
            Some(false) => return false,
            None => {}
        }
    }
    read_me
}

/// `SigtermBlocked::new` blocks SIGTERM on the calling thread and saves its previous signal mask;
/// the drop sets that mask again, also when the scope unwinds.
struct SigtermBlocked(
    MaybeUninit<libc::sigset_t>,
    std::marker::PhantomData<*const ()>,
);

impl SigtermBlocked {
    fn new() -> Self {
        let mut kept = MaybeUninit::<libc::sigset_t>::zeroed();
        // SAFETY: `only` returns an initialized set, and `kept` is writable storage for one `sigset_t`.
        let blocked = unsafe {
            libc::pthread_sigmask(
                libc::SIG_BLOCK,
                &crate::net::serving::only(libc::SIGTERM),
                kept.as_mut_ptr(),
            )
        };
        assert_eq!(blocked, 0);
        Self(kept, std::marker::PhantomData)
    }
}

impl Drop for SigtermBlocked {
    fn drop(&mut self) {
        // SAFETY: the storage is the mask `pthread_sigmask` filled, and a null old mask is valid.
        let restored = unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, self.0.as_ptr(), std::ptr::null_mut())
        };
        if !std::thread::panicking() {
            assert_eq!(restored, 0);
        }
    }
}

#[test]
fn a_sigterm_sent_to_a_process_started_with_it_blocked_ends_the_mode_with_status_2_and_no_native_call()
 {
    let name = "a_sigterm_sent_to_a_process_started_with_it_blocked_ends_the_mode_with_status_2_and_no_native_call";
    let parent = !crate::exact_child::is_child(&format!("soak::acceptance_tests::{name}"));
    let blocked = parent.then(SigtermBlocked::new);
    child(name, || {
        assert!(
            every_thread_blocks_sigterm(),
            "the premise: the child started with SIGTERM blocked in every thread"
        );
        // SAFETY: `getpid()` identifies the calling process, and `SIGTERM` is a valid signal. Every thread blocks
        // SIGTERM, so the process-directed signal stays pending.
        assert_eq!(unsafe { libc::kill(libc::getpid(), libc::SIGTERM) }, 0);
        assert!(
            holds_sigterm(
                &std::fs::read_to_string("/proc/self/status").unwrap(),
                "ShdPnd:"
            ),
            "the SIGTERM stands in the process's shared pending set ahead of the install"
        );
        let _serving = crate::net::serving::Serving::try_installed().unwrap();
        assert!(
            crate::net::serving::Serving::requested(),
            "the process-pending SIGTERM set the request by the install's return"
        );
        assert!(
            !holds_sigterm(
                &std::fs::read_to_string("/proc/thread-self/status").unwrap(),
                "SigBlk:"
            ),
            "the live guard opened SIGTERM on the installing thread"
        );
        let mut out = Vec::new();
        let ran = run(0, Live::Recorded, "0000:5c:1a.3", &mut out);
        assert!(
            ran.calls.is_empty(),
            "{:?}; the step printed {}",
            ran.calls,
            String::from_utf8_lossy(&out)
        );
        stopped_by_the_request(ran, &out);
    });
    drop(blocked);
}

/// The control of the refusal of a second owner. A copy of a claim, dropped beside a live guard, gives that
/// guard's hold back, as a guard that keeps no hold would leave it: the next install takes SIGTERM and clears
/// the request the live guard had taken, where the install ahead of that drop is refused and leaves it.
#[test]
fn negative_control_a_hold_given_back_beside_a_live_guard_admits_a_second_owner_that_clears_its_request()
 {
    child(
        "negative_control_a_hold_given_back_beside_a_live_guard_admits_a_second_owner_that_clears_its_request",
        || {
            use crate::net::serving::Serving;
            let claim = Serving::claimed().unwrap();
            // SAFETY: a claim holds no data, and its drop stores the free word alone, so the copy's drop repeats
            // that store and frees nothing twice.
            let copy = unsafe { std::ptr::read(&claim) };
            drop(claim);
            let _live = Serving::try_installed().unwrap();
            terminate();
            assert!(
                Serving::try_installed().is_err() && Serving::requested(),
                "the premise: the live guard's hold refuses a second owner and keeps the request"
            );
            drop(copy);
            let second = Serving::try_installed();
            assert!(
                second.is_ok() && !Serving::requested(),
                "a second owner installed beside a live guard and cleared its request"
            );
        },
    );
}

#[test]
fn a_sigterm_during_a_refused_attach_s_rollback_prints_nothing_and_ends_with_status_2() {
    child(
        "a_sigterm_during_a_refused_attach_s_rollback_prints_nothing_and_ends_with_status_2",
        || {
            let cases = [
                (0, Live::Serial("vol0fedcba9876543210"), "0000:5c:1a.5"),
                (2, Live::Recorded, "0000:5c:1e.2"),
            ];
            for (row, live, bdf) in cases {
                let _serving = crate::net::serving::Serving::try_installed().unwrap();
                let mut out = Vec::new();
                let ran = hooked(row, live, bdf, &mut out, || {
                    on_detach(Box::new(terminate));
                });
                assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
                assert!(!ran.calls.contains(&Call::AllocQpair), "{:?}", ran.calls);
                stopped_by_the_request(ran, &out);
            }
        },
    );
}

struct Raising(Vec<u8>);

impl Sink for Raising {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        terminate();
        direct(&mut self.0, &record)
    }
}

#[test]
fn a_sigterm_behind_the_second_read_leaves_the_printed_record_and_its_status() {
    child(
        "a_sigterm_behind_the_second_read_leaves_the_printed_record_and_its_status",
        || {
            for (row, bdf, status) in [(0, "0000:5c:1a.7", 0), (2, "0000:5c:1b.6", 1)] {
                let _serving = crate::net::serving::Serving::try_installed().unwrap();
                let mut out = Raising(Vec::new());
                let ran = run(row, Live::Recorded, bdf, &mut out);
                assert!(
                    crate::net::serving::Serving::requested(),
                    "row {row}: the request landed"
                );
                let text = String::from_utf8(out.0).unwrap();
                let whole = match row {
                    0 => accepted_ebs(bdf),
                    _ => refused_hdd(INSTANCE, bdf),
                };
                assert_eq!(text, whole, "row {row}: the sink took the record once");
                assert_eq!(ran.printed, Ok(()), "row {row}");
                assert_eq!(ran.log, TORN, "row {row}");
                assert_eq!(exit_status(ran.outcome), (status, None), "row {row}");
            }
        },
    );
}

#[test]
fn a_sigterm_during_a_connect_that_returns_a_driver_stops_it_unprinted_with_status_2() {
    child(
        "a_sigterm_during_a_connect_that_returns_a_driver_stops_it_unprinted_with_status_2",
        || {
            let _serving = crate::net::serving::Serving::try_installed().unwrap();
            let mut out = Vec::new();
            let ran = hooked(0, Live::Recorded, "0000:5c:1a.6", &mut out, || {
                Scripted::on_connect(Box::new(terminate));
            });
            let at = |call| ran.calls.iter().position(|&c| c == call);
            let stop = [Call::Disconnect, Call::Registers, Call::Free, Call::Detach].map(at);
            assert!(
                stop.iter().all(Option::is_some) && stop.is_sorted(),
                "the attached driver stopped in order: {:?}",
                ran.calls
            );
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            stopped_by_the_request(ran, &out);
        },
    );
}

fn stopped_inside_connect(signal: libc::c_int, name: &str) {
    crate::exact_child::default_action(signal);
    let _serving = crate::net::serving::Serving::try_installed().unwrap();
    let mut out = Vec::new();
    let ran = hooked(0, Live::Recorded, "0000:5c:1a.6", &mut out, || {
        Scripted::on_connect(Box::new(move || {
            // SAFETY: `raise` sends `signal` to the calling thread.
            assert_eq!(unsafe { libc::raise(signal) }, 0);
        }));
    });
    let at = |call| ran.calls.iter().position(|&c| c == call);
    let stop = [Call::Disconnect, Call::Registers, Call::Free, Call::Detach].map(at);
    assert!(
        stop.iter().all(Option::is_some) && stop.is_sorted(),
        "{name}: the attached driver stopped in order: {:?}",
        ran.calls
    );
    assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
    stopped_by(ran, &out, name);
}

#[test]
fn a_sigint_during_a_connect_that_returns_a_driver_stops_it_unprinted_with_status_2_and_its_name() {
    child(
        "a_sigint_during_a_connect_that_returns_a_driver_stops_it_unprinted_with_status_2_and_its_name",
        || stopped_inside_connect(libc::SIGINT, "SIGINT"),
    );
}

#[test]
fn a_sighup_during_a_connect_that_returns_a_driver_stops_it_unprinted_with_status_2_and_its_name() {
    child(
        "a_sighup_during_a_connect_that_returns_a_driver_stops_it_unprinted_with_status_2_and_its_name",
        || stopped_inside_connect(libc::SIGHUP, "SIGHUP"),
    );
}

#[test]
fn a_refused_unregistration_behind_a_refusal_ends_the_step_with_its_error_and_keeps_the_registration_live()
 {
    child(
        "a_refused_unregistration_behind_a_refusal_ends_the_step_with_its_error_and_keeps_the_registration_live",
        || {
            for (function, closed) in [(0, false), (1, true)] {
                let bdf = format!("0000:5c:19.{function}");
                let setup = recorded_attach(0, Live::Serial("vol0fedcba9876543210"), &bdf);
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::unregister_refused(&env, &arena);
                let mut open = Vec::new();
                let out: &mut dyn Sink = if closed { &mut Closed } else { &mut open };
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                    limits().unwrap(),
                    out,
                    reserved,
                );
                let prefix = if closed {
                    "standard output: broken pipe; unregister: "
                } else {
                    "unregister: "
                };
                assert!(
                    stepped.as_ref().is_err_and(|error| {
                        text(error).starts_with(prefix) && error.status() == 2 + u8::from(closed)
                    }),
                    "{closed}: {:?}",
                    stepped.map(|stepped| stepped.printed)
                );
                assert_eq!(calls().last(), Some(&Call::Detach), "{:?}", calls());
                let supervisor = Arc::new(Contained::default());
                let (watchdog, _deadline) = crate::native::watchdog_tests::scripted(supervisor);
                let finished = env.finish_with(&watchdog, |finalizer| {
                    panic!("{finalizer:?} ran with the registration retained")
                });
                assert!(
                    matches!(finished, Err(crate::native::Unfinished::Registered(_, 1))),
                    "{closed}: the registration stays live"
                );
            }
        },
    );
}

#[test]
fn a_record_of_another_boot_or_instance_behind_the_checked_read_prints_nothing_and_connects_nothing()
 {
    child(
        "a_record_of_another_boot_or_instance_behind_the_checked_read_prints_nothing_and_connects_nothing",
        || {
            for (function, part) in [(2, "boot"), (3, "instance")] {
                let setup = recorded_attach(0, Live::Recorded, &format!("0000:5c:1c.{function}"));
                let Recorded {
                    instance,
                    boot,
                    nvme,
                    ..
                } = recorded(setup.host(), &setup.lock).unwrap();
                let mut other = setup.lock.mappings().unwrap();
                match part {
                    "boot" => other.boot = "6f2a9a1c-0000-4000-8000-000000000002".to_owned(),
                    _ => other.instance = "i-0fedcba9876543210".to_owned(),
                }
                other.write(&setup.state.join("mappings")).unwrap();
                let read = setup.lock.mappings().unwrap();
                assert_eq!(read.nvme.as_ref(), Some(&nvme), "{part}");
                assert_ne!((&read.instance, &read.boot), (&instance, &boot), "{part}");
                let provenance = Provenance {
                    instance: &instance,
                    boot: &boot,
                };
                let (out, ended) = stepping(&setup, provenance, &nvme);
                assert!(out.is_empty(), "{part}: the step printed {out:?}");
                assert_eq!(ended.log, TORN, "{part}");
                assert!(calls().is_empty(), "{part}: {:?}", calls());
                assert_eq!(
                    exit_status(ended.outcome),
                    (2, Some(format!("kestrike-soak: {CHANGED}"))),
                    "{part}"
                );
            }
        },
    );
}

#[test]
fn the_step_s_driver_refuses_a_well_formed_read_write_and_reservation_command_not_verified() {
    child(
        "the_step_s_driver_refuses_a_well_formed_read_write_and_reservation_command_not_verified",
        || {
            let bdf = "0000:5c:1c.1";
            let setup = recorded_attach(0, Live::Recorded, bdf);
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let (mut registration, maps) = registration_tests::registered_counted(&env, &arena);
            let limits = limits().unwrap();
            let Recorded {
                instance,
                boot,
                nvme,
                ..
            } = recorded(setup.host(), &setup.lock).unwrap();
            let provenance = Provenance {
                instance: &instance,
                boot: &boot,
            };
            let mut disk = attaching(&setup, &mut registration, provenance, &nvme, limits)
                .unwrap()
                .into_disk();
            let attached = calls();
            let mut page = [0u8; 4096];
            let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
            let device = DeviceRange::new(0, 4096).unwrap();
            // SAFETY: the driver refuses the read and the write before the scripted native layer can access `memory`.
            let (read, write) = unsafe {
                (
                    disk.submit_read(CommandToken::from_raw(0), device, memory),
                    disk.submit_write(CommandToken::from_raw(1), device, memory),
                )
            };
            let register = ReservationCommand::Register { new: own().key };
            let mut payload = [0u8; 16];
            register.encode(&mut payload);
            let key = DmaRange::new(NonNull::from(&mut payload).cast(), 0, 16);
            // SAFETY: the driver refuses `register` before the scripted native layer can access `key`.
            let reserve =
                unsafe { disk.submit_reservation(CommandToken::from_raw(2), register, key) };
            let reasons =
                [read, write, reserve].map(|refused| refused.map_err(|refusal| refusal.reason));
            assert_eq!(reasons, [Err(RefusalReason::NotVerified); 3]);
            assert_eq!(
                calls(),
                attached,
                "no refused command reached the native layer"
            );
            stop(disk, registration, SMOKE.patience).unwrap();
            assert_eq!(calls().last(), Some(&Call::Detach));
            assert!(!scripted_device_commanded(), "{:?}", calls());
            assert_eq!(maps(), 0, "the registration is never mapped");
        },
    );
}

#[test]
fn an_attached_ebs_driver_with_a_refused_supply_prints_its_record_refused_then_stops() {
    child(
        "an_attached_ebs_driver_with_a_refused_supply_prints_its_record_refused_then_stops",
        || {
            let (out, ran, at_flush) = printing(0, Live::VolatileCache, "0000:5c:1d.0");
            let slots = [
                "ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
                "ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=none",
                ACCEPTED_EBS[2],
                ACCEPTED_EBS[3],
            ];
            let expected = [
                &format!("{INSTANCE} address=0000:5c:1d.0 {EBS_DEVICE} nsid=1"),
                EBS_MODEL,
                PAIR,
                &slot_lines(slots),
                "verdict=refused",
                &device_line(EBS_DEVICE, "refused", &slot_reasons(slots, &[0, 1])),
                "",
            ]
            .join("\n");
            assert_eq!(out, expected);
            assert_eq!((ran.judged, ran.armed), (Judged::Refused, true));
            stopped_after_the_flush(&at_flush, &ran);
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(ran.maps, 0, "the registration is never mapped");
            assert_eq!(exit_status(ran.outcome), (1, None));
        },
    );
}

#[test]
fn an_attached_ebs_driver_whose_atomic_units_disagree_reports_s2_alone_with_its_code_and_reading() {
    child(
        "an_attached_ebs_driver_whose_atomic_units_disagree_reports_s2_alone_with_its_code_and_reading",
        || {
            let (out, ran, at_flush) = printing(0, Live::Nawupf15, "0000:5c:1d.4");
            let slots = [
                ACCEPTED_EBS[0],
                "AtomicsRefusal::UnitsDisagree standard=16 vendor=32 sector_size=512 awupf=0 nawupf=15 namespace_atomics=true unit=none",
                ACCEPTED_EBS[2],
                ACCEPTED_EBS[3],
            ];
            let expected = [
                &format!("{INSTANCE} address=0000:5c:1d.4 {EBS_DEVICE} nsid=1"),
                EBS_MODEL,
                PAIR,
                &slot_lines(slots),
                "verdict=refused",
                &device_line(
                    EBS_DEVICE,
                    "refused",
                    "supply=S2 reason=AtomicsRefusal::UnitsDisagree standard=16 vendor=32 sector_size=512 awupf=0 nawupf=15 namespace_atomics=true unit=none",
                ),
                "",
            ]
            .join("\n");
            assert_eq!(out, expected);
            assert_eq!((ran.judged, ran.armed), (Judged::Refused, true));
            stopped_after_the_flush(&at_flush, &ran);
            assert_eq!(exit_status(ran.outcome), (1, None));
        },
    );
}

#[test]
fn a_shared_namespace_refuses_the_nvme_step_and_the_device_line_names_each_refused_supply() {
    child(
        "a_shared_namespace_refuses_the_nvme_step_and_the_device_line_names_each_refused_supply",
        || {
            let shared = "SupplyRefusal::SharedNamespace extended_host_id=false reservations=false share_fits=true shared_namespace=true";
            let durable = "Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false";
            let sealed = "Mechanism::Sealed sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=1 unit_source=one-block";
            let loss = "Mechanism::LabelAtOpen reading=label-at-open state=instance limit=a-failure-under-a-running-instance-shows-as-io-errors-and-at-the-next-open";
            let refusing = &[2][..];
            for assumed in [false, true] {
                let _assumed =
                    assumed.then(|| crate::storage::device::assume_supplies(DeviceKind::Nvme));
                let bdf = format!("0000:5c:1e.{}", u8::from(assumed));
                let (out, ran, _) = printing(1, Live::Nmic1, &bdf);
                let slots = [durable, sealed, shared, loss];
                let expected = [
                    format!("{INSTANCE} address={bdf} {NVME_DEVICE} nsid=1"),
                    "model=\"Amazon EC2 NVMe Instance Storage\" pci=1d0f:cd01 sector_size=512 capacity=68719476736".to_owned(),
                    PAIR.to_owned(),
                    slot_lines(slots),
                    "verdict=refused".to_owned(),
                    device_line(NVME_DEVICE, "refused", &slot_reasons(slots, refusing)),
                    String::new(),
                ]
                .join("\n");
                assert_eq!(out, expected, "assumed {assumed}");
                assert_eq!((ran.judged, ran.armed), (Judged::Refused, true));
                let unissued = [Call::GetFeature, Call::AllocQpair];
                assert!(
                    !ran.commanded && !unissued.iter().any(|call| ran.calls.contains(call)),
                    "assumed {assumed}: the attach ended unsupplied: {:?}",
                    ran.calls
                );
                assert_eq!(exit_status(ran.outcome), (1, None), "assumed {assumed}");
            }
        },
    );
}

#[test]
fn a_refused_queue_pair_prints_the_record_then_the_device_line_with_its_code() {
    child(
        "a_refused_queue_pair_prints_the_record_then_the_device_line_with_its_code",
        || {
            let (out, ran, _) = printing(0, Live::NoQpair, "0000:5c:1d.5");
            let expected = [
                &format!("{INSTANCE} address=0000:5c:1d.5 {EBS_DEVICE} nsid=1"),
                EBS_MODEL,
                PAIR,
                &slot_lines(ACCEPTED_EBS),
                "verdict=accepted",
                &device_line(EBS_DEVICE, "refused", "reason=SpdkAttachError::Qpair"),
                "",
            ]
            .join("\n");
            assert_eq!(
                out, expected,
                "the record the attach formed stands above the refusal that followed it"
            );
            assert_eq!((ran.judged, ran.armed), (Judged::Refused, true));
            assert!(ran.calls.contains(&Call::AllocQpair), "{:?}", ran.calls);
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert!(!ran.commanded, "{:?}", ran.calls);
            assert_eq!(ran.log, TORN);
            assert_eq!(exit_status(ran.outcome), (1, None));
        },
    );
}

#[test]
fn an_entry_outside_the_device_line_s_rule_or_of_another_instance_or_boot_ends_the_mode_with_status_2_ahead_of_its_native_half()
 {
    child(
        "an_entry_outside_the_device_line_s_rule_or_of_another_instance_or_boot_ends_the_mode_with_status_2_ahead_of_its_native_half",
        || {
            type Change = fn(&mut crate::bind::Mappings);
            fn nvme(mappings: &mut crate::bind::Mappings) -> &mut NvmeBinding {
                mappings.nvme.as_mut().unwrap()
            }
            let volume = r#"mappings: Format("nvme.volume")"#;
            let rows: [(Change, &str); 7] = [
                (
                    |file| nvme(file).volume = "vol-1 verdict accepted".to_owned(),
                    volume,
                ),
                (
                    |file| nvme(file).volume = "vol0123456789abcdef0".to_owned(),
                    volume,
                ),
                (
                    |file| nvme(file).volume = "vol-0123456789abcdef01".to_owned(),
                    volume,
                ),
                (
                    |file| nvme(file).volume = "vol-0123456789ABCDEF0".to_owned(),
                    volume,
                ),
                (
                    |file| nvme(file).serial = "vol0123456789abcdef01".to_owned(),
                    r#"mappings: Format("nvme.serial")"#,
                ),
                (|file| file.instance.push('1'), "mappings: Instance"),
                (|file| file.boot.push('1'), "mappings: Boot"),
            ];
            let unprinted =
                crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-entry", 0o700);
            let report = std::fs::File::create(unprinted.join("out")).unwrap();
            for (function, (change, line)) in rows.into_iter().enumerate() {
                let setup = recorded_attach(1, Live::Recorded, &format!("0000:5c:18.{function}"));
                let mut file = setup.lock.mappings().unwrap();
                change(&mut file);
                file.write(&setup.state.join("mappings")).unwrap();
                let mut opened = false;
                let outcome = on_standard_output(&report, || {
                    ordered(
                        setup.host(),
                        OFF,
                        || Ok::<_, String>(&setup.lock),
                        |_, _, _, _| {
                            opened = true;
                            Ok(Judged::Accepted)
                        },
                    )
                });
                assert!(
                    !opened,
                    "row {function}: the mode went on to the part that holds its native steps"
                );
                let line = match line {
                    "mappings: Boot" => super::bound_tests::another_boot(&setup.state),
                    "mappings: Instance" => super::bound_tests::another_instance(&setup.state),
                    line => line.to_owned(),
                };
                assert_eq!(
                    exit_status(outcome),
                    (2, Some(format!("kestrike-soak: {line}"))),
                    "row {function}"
                );
                assert_eq!(
                    std::fs::read(unprinted.join("out")).unwrap(),
                    b"",
                    "row {function}: the refused mode wrote to its standard output"
                );
            }
            drop(report);
            std::fs::remove_dir_all(&unprinted).unwrap();
            let setup = recorded_attach(1, Live::Recorded, "0000:5c:18.7");
            let file = setup.lock.mappings().unwrap();
            let outcome = ordered(
                setup.host(),
                OFF,
                || Ok::<_, String>(&setup.lock),
                |lock, provenance, device, _| {
                    assert!(std::ptr::eq(lock, &raw const setup.lock));
                    assert_eq!(Some(device.entry()), file.nvme.as_ref());
                    assert_eq!(
                        (provenance.instance, provenance.boot),
                        (file.instance.as_str(), file.boot.as_str())
                    );
                    Ok(Judged::Accepted)
                },
            );
            assert_eq!(
                outcome,
                Ok(Judged::Accepted),
                "an entry inside the rule reaches the open with the checked read"
            );
        },
    );
}

#[test]
fn the_device_line_names_the_checked_volume_whatever_the_file_holds_behind_the_connect_s_read() {
    child(
        "the_device_line_names_the_checked_volume_whatever_the_file_holds_behind_the_connect_s_read",
        || {
            const CHECKED: &str = "vol-0c0ffee0c0ffee0c1";
            const LATER: &str = "vol-0fedcba9876543210";
            for (function, assumed, verdict, status) in
                [(4, false, "refused", 1), (5, true, "accepted", 0)]
            {
                let _assumed =
                    assumed.then(|| crate::storage::device::assume_supplies(DeviceKind::Hdd));
                let setup = recorded_attach(2, Live::Recorded, &format!("0000:5c:18.{function}"));
                let path = setup.state.join("mappings");
                let mut file = setup.lock.mappings().unwrap();
                let fixture =
                    std::mem::replace(&mut file.nvme.as_mut().unwrap().volume, CHECKED.to_owned());
                file.write(&path).unwrap();
                let Recorded {
                    instance,
                    boot,
                    nvme,
                    ..
                } = recorded(setup.host(), &setup.lock).unwrap();
                assert_eq!(nvme.volume, CHECKED, "{verdict}: the checked read");
                let provenance = Provenance {
                    instance: &instance,
                    boot: &boot,
                };
                let mut later = file.clone();
                later.nvme.as_mut().unwrap().volume = LATER.to_owned();
                let replaced = later.clone();
                Scripted::on_connect(Box::new(move || later.write(&path).unwrap()));
                let (out, ended) = stepping(&setup, provenance, &nvme);
                assert_eq!(
                    setup.lock.mappings().unwrap(),
                    replaced,
                    "{verdict}: the connect rewrote the file behind the attach's read"
                );
                let out = String::from_utf8(out).unwrap();
                let line = out.lines().last().unwrap_or_default();
                assert!(
                    line.starts_with(&format!(
                        "device {HDD_DEVICE} volume={CHECKED} verdict={verdict} "
                    )),
                    "{verdict}: {out}"
                );
                assert!(
                    !out.contains(LATER) && !out.contains(&fixture),
                    "{verdict}: the output names the checked volume alone: {out}"
                );
                assert_eq!(exit_status(ended.outcome), (status, None), "{verdict}");
            }
        },
    );
}

fn on_standard_output<R>(target: &std::fs::File, body: impl FnOnce() -> R) -> R {
    use std::os::fd::{AsFd, AsRawFd};
    let saved = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
    // SAFETY: the calling child process runs this one case, which reserves the process-wide descriptor 1.
    let placed = unsafe { libc::dup2(target.as_raw_fd(), 1) };
    assert_eq!(placed, 1, "descriptor 1 takes the case's state");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    // SAFETY: `saved` is a live descriptor this function owns, and `dup2` repoints descriptor 1 at it.
    assert_eq!(unsafe { libc::dup2(saved.as_raw_fd(), 1) }, 1);
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The limit is process-wide, so a caller runs inside a one-case child.
fn under_soft_limit<R>(
    resource: libc::__rlimit_resource_t,
    soft: libc::rlim_t,
    body: impl FnOnce() -> R,
) -> R {
    let mut kept = MaybeUninit::<libc::rlimit>::zeroed();
    // SAFETY: `kept` is writable storage for one `rlimit`.
    assert_eq!(unsafe { libc::getrlimit(resource, kept.as_mut_ptr()) }, 0);
    // SAFETY: `getrlimit` returned 0, so it filled `kept`.
    let kept = unsafe { kept.assume_init() };
    let low = libc::rlimit {
        rlim_cur: soft,
        ..kept
    };
    // SAFETY: `low` is one initialized `rlimit`.
    assert_eq!(unsafe { libc::setrlimit(resource, &raw const low) }, 0);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    // SAFETY: `kept` is one initialized `rlimit`.
    assert_eq!(unsafe { libc::setrlimit(resource, &raw const kept) }, 0);
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn stepped(
    host: &Host,
    lock: &OwnerLock,
    provenance: Provenance<'_>,
    device: Named<'_>,
    out: &mut dyn Sink,
) -> Result<Ended, Unjudged> {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let registration = registration_tests::registered(&env, &arena);
    let stepped = step::<Scripted>(
        host,
        lock,
        registration,
        provenance,
        (device, None),
        limits().unwrap(),
        out,
        reserved,
    )?;
    Ok(ended(env, arena, stepped))
}

fn mode(
    setup: &crate::bind::authority_tests::Setup,
    log: &RefCell<Vec<String>>,
    moved: Option<&std::fs::File>,
) -> Result<Judged, Unjudged> {
    ordered(
        setup.host(),
        OFF,
        || Ok::<_, String>(&setup.lock),
        |lock, provenance, device, out| {
            let mut open = || stepped(setup.host(), lock, provenance, device, out);
            let ended = match moved {
                None => open(),
                Some(target) => on_standard_output(target, open),
            }?;
            log.borrow_mut().extend(ended.log);
            ended.outcome
        },
    )
}

fn stopped_and_torn(log: &RefCell<Vec<String>>, case: &str) {
    assert_eq!(calls().last(), Some(&Call::Detach), "{case}: {:?}", calls());
    assert_eq!(log.take(), TORN, "{case}");
}

#[test]
fn the_mode_s_standard_output_returns_each_error_of_descriptor_1() {
    child(
        "the_mode_s_standard_output_returns_each_error_of_descriptor_1",
        || {
            use std::io::Write;
            let base = owner_lock_scratch("closed-output");
            let state = state_dir(&base, 0o700);
            let unduplicated = under_soft_limit(libc::RLIMIT_NOFILE, 3, || {
                super::acceptance::device_acceptance(&state.join("mappings"), OFF)
            });
            let line = "standard output: Invalid argument (os error 22)";
            assert_eq!(
                unduplicated,
                undelivered(line),
                "a descriptor 1 that cannot be duplicated gives the mode the duplication's error"
            );
            assert_eq!(
                exit_status(unduplicated),
                (3, Some(format!("kestrike-soak: {line}")))
            );
            assert_eq!(
                entries(&state),
                ["mappings"],
                "the mode ended ahead of the owner lock"
            );
            drop(super::bound::owner_lock(&state.join("mappings")).unwrap());
            assert_eq!(
                entries(&state),
                ["bind.lock", "mappings"],
                "the state directory admits an owner lock"
            );
            std::fs::remove_dir_all(&base).unwrap();

            let log = RefCell::new(Vec::new());
            let dir = crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-output", 0o700);
            let create = |name: &str| std::fs::File::create(dir.join(name)).unwrap();
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
            drop(create("unwritable"));
            let unwritable = std::fs::File::open(dir.join("unwritable")).unwrap();
            let handle = on_standard_output(&unwritable, || {
                let mut handle = std::io::stdout();
                let written = handle.write_all(b"record\n").and_then(|()| handle.flush());
                written.map_err(|error| error.kind())
            });
            assert_eq!(
                handle,
                Ok(()),
                "the premise: the standard handle reads a write that a descriptor 1 open for reading alone refuses as written"
            );
            let full = std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .unwrap();
            let (pipe_end, _pipe_writer) = std::io::pipe().unwrap();
            let pipe_end = std::fs::File::from(std::os::fd::OwnedFd::from(pipe_end));
            let refusals = [
                ("read-only", &unwritable, "Bad file descriptor (os error 9)"),
                (
                    "a pipe's read end",
                    &pipe_end,
                    "Bad file descriptor (os error 9)",
                ),
                ("full", &full, "No space left on device (os error 28)"),
            ];
            for (function, (case, target, error)) in refusals.into_iter().enumerate() {
                let setup = recorded_attach(0, Live::Recorded, &format!("0000:5c:1a.{function}"));
                let refused = on_standard_output(target, || mode(&setup, &log, None));
                let line = format!("standard output: {error}");
                assert_eq!(refused, undelivered(&line), "{case}");
                stopped_and_torn(&log, case);
                assert_eq!(
                    exit_status(refused),
                    (3, Some(format!("kestrike-soak: {line}"))),
                    "{case}"
                );
            }
            assert_eq!(read("unwritable"), "");

            let bdf = "0000:5c:1a.2";
            let setup = recorded_attach(0, Live::Recorded, bdf);
            let (first, second) = (create("first"), create("second"));
            let delivered = on_standard_output(&first, || mode(&setup, &log, Some(&second)));
            assert_eq!(delivered, Ok(Judged::Accepted));
            stopped_and_torn(&log, "moved");
            assert_eq!(exit_status(delivered), (0, None));
            assert_eq!(
                read("first"),
                accepted_ebs(bdf),
                "the duplicate taken at the mode's start holds one whole report"
            );
            assert_eq!(
                read("second"),
                "",
                "the file placed on descriptor 1 behind the duplicate"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        },
    );
}

#[test]
fn a_report_that_meets_the_file_size_limit_ends_with_status_3_behind_the_stop_and_the_teardown() {
    child(
        "a_report_that_meets_the_file_size_limit_ends_with_status_3_behind_the_stop_and_the_teardown",
        || {
            use std::io::{Seek, SeekFrom};
            const LIMIT: u64 = 1 << 20;
            let own = |field: &str| {
                let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
                holds(libc::SIGXFSZ, &status, field)
            };
            let mut set = MaybeUninit::<libc::sigset_t>::uninit();
            // SAFETY: `SIG_DFL` selects the kernel's default disposition for `SIGXFSZ` alone, and `pthread_sigmask`
            // reads the set that `sigemptyset` and `sigaddset` initialized with that signal.
            unsafe {
                assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_DFL), libc::SIG_ERR);
                assert_eq!(libc::sigemptyset(set.as_mut_ptr()), 0);
                assert_eq!(libc::sigaddset(set.as_mut_ptr(), libc::SIGXFSZ), 0);
                let unblocked =
                    libc::pthread_sigmask(libc::SIG_UNBLOCK, set.as_ptr(), std::ptr::null_mut());
                assert_eq!(unblocked, 0);
            }
            assert_eq!(
                (own("SigIgn:"), own("SigCgt:"), own("SigBlk:")),
                (false, false, false),
                "the premise: the case set SIGXFSZ to its default and unblocked it"
            );
            super::acceptance::limits_as_errors().unwrap();
            assert!(own("SigIgn:"));
            let log = RefCell::new(Vec::new());
            let dir = crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-limit", 0o700);
            let mut at_limit = std::fs::File::create(dir.join("out")).unwrap();
            at_limit.set_len(LIMIT).unwrap();
            assert_eq!(at_limit.seek(SeekFrom::End(0)).unwrap(), LIMIT);
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:1b.0");
            let limit = libc::rlimit {
                rlim_cur: LIMIT,
                rlim_max: LIMIT,
            };
            // SAFETY: `limit` is a valid `rlimit`, which the call reads.
            assert_eq!(
                unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) },
                0
            );
            let refused = on_standard_output(&at_limit, || mode(&setup, &log, None));
            let line = "standard output: File too large (os error 27)";
            assert_eq!(refused, undelivered(line));
            stopped_and_torn(&log, "limit");
            assert_eq!(
                exit_status(refused),
                (3, Some(format!("kestrike-soak: {line}")))
            );
            assert_eq!(
                std::fs::metadata(dir.join("out")).unwrap().len(),
                LIMIT,
                "the report added no byte to the file"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        },
    );
}

struct Closed;

impl std::io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink for Closed {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        direct(self, &record)
    }
}

struct Unflushed(Vec<u8>);

impl std::io::Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::StorageFull.into())
    }
}

impl Sink for Unflushed {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        direct(self, &record)
    }
}

#[test]
fn a_record_whose_flush_fails_is_an_output_error_and_the_driver_still_stops() {
    child(
        "a_record_whose_flush_fails_is_an_output_error_and_the_driver_still_stops",
        || {
            let mut out = Unflushed(Vec::new());
            let ran = run(0, Live::Recorded, "0000:5c:1a.1", &mut out);
            assert_eq!(
                String::from_utf8(out.0).unwrap(),
                accepted_ebs("0000:5c:1a.1"),
                "the sink took the record once"
            );
            assert_eq!(
                ran.printed,
                undelivered("standard output: no storage space")
            );
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert_eq!(
                ran.outcome,
                undelivered("standard output: no storage space")
            );
        },
    );
}

#[test]
fn the_checked_read_refuses_a_record_of_another_instance_or_boot_and_returns_the_file_s_own() {
    child(
        "the_checked_read_refuses_a_record_of_another_instance_or_boot_and_returns_the_file_s_own",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:1a.2");
            let file = setup.lock.mappings().unwrap();
            let read = recorded(setup.host(), &setup.lock).unwrap();
            assert_eq!(
                (read.instance, read.boot, Some(read.nvme)),
                (file.instance.clone(), file.boot.clone(), file.nvme.clone())
            );
            let path = setup.state.join("mappings");
            let other = |change: fn(&mut crate::bind::Mappings)| {
                let mut changed = file.clone();
                change(&mut changed);
                changed.write(&path).unwrap();
                recorded(setup.host(), &setup.lock).map(|_| ())
            };
            assert_eq!(
                other(|mappings| mappings.instance.push('1')),
                Err(super::bound_tests::another_instance(&setup.state))
            );
            assert_eq!(
                other(|mappings| mappings.boot.push('1')),
                Err(super::bound_tests::another_boot(&setup.state))
            );
            assert_eq!(other(|_| {}), Ok(()));
            std::fs::remove_file(&path).unwrap();
            let absent = recorded(setup.host(), &setup.lock).map(|_| ());
            assert!(
                absent
                    .as_ref()
                    .is_err_and(|error| error.starts_with("mappings: Io(")),
                "{absent:?}"
            );
        },
    );
}

#[test]
fn a_closed_standard_output_still_stops_an_attached_driver_and_returns_its_watchdog() {
    child(
        "a_closed_standard_output_still_stops_an_attached_driver_and_returns_its_watchdog",
        || {
            let attached = run(0, Live::Recorded, "0000:5c:1d.1", &mut Closed);
            let refusal = undelivered("standard output: broken pipe");
            let line = (
                3,
                Some("kestrike-soak: standard output: broken pipe".to_owned()),
            );
            assert_eq!(attached.printed, refusal);
            assert_eq!((attached.judged, attached.armed), (Judged::Accepted, true));
            assert_eq!(
                attached.calls.last(),
                Some(&Call::Detach),
                "{:?}",
                attached.calls
            );
            assert_eq!(exit_status(attached.outcome), line);
            let unsupplied = run(2, Live::Recorded, "0000:5c:1d.2", &mut Closed);
            assert_eq!(unsupplied.printed, refusal);
            assert_eq!(
                (unsupplied.judged, unsupplied.armed),
                (Judged::Refused, true)
            );
            assert_eq!(unsupplied.log, TORN);
            assert_eq!(
                unsupplied.calls.last(),
                Some(&Call::Detach),
                "{:?}",
                unsupplied.calls
            );
            assert_eq!(exit_status(unsupplied.outcome), line);
        },
    );
}

#[test]
fn a_failed_stop_after_a_failed_print_reports_the_output_error_then_the_stop_error() {
    child(
        "a_failed_stop_after_a_failed_print_reports_the_output_error_then_the_stop_error",
        || {
            let setup = recorded_attach(0, Live::DetachRefused, "0000:5c:1d.3");
            let mappings = setup.lock.mappings().unwrap();
            let provenance = Provenance {
                instance: &mappings.instance,
                boot: &mappings.boot,
            };
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let (registration, _) = registration_tests::registered_counted(&env, &arena);
            let stepped = step::<Scripted>(
                setup.host(),
                &setup.lock,
                registration,
                provenance,
                (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                limits().unwrap(),
                &mut Closed,
                reserved,
            );
            assert_eq!(
                stepped.err(),
                Some(Unjudged::Undelivered(
                    "standard output: broken pipe; the controller stayed attached".to_owned()
                ))
            );
            assert_eq!(calls().last(), Some(&Call::Detach));
        },
    );
}

struct Shared(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink for Shared {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        direct(self, &record)
    }
}

const PRINT: &str = "planted in the print";

/// An output whose print panics.
struct Unwinding;

impl Sink for Unwinding {
    fn print(&mut self, _: String) -> std::io::Result<()> {
        panic!("{PRINT}")
    }
}

/// A panic between the attach and the proven stop parks the step, with the controller attached and still able to
/// write host memory: the scripted controller ends its writes at its own disable alone. The panic stands in turn
/// in the record's print and in the stop's disconnect, ahead of every register read. A step whose unwind reaches
/// its caller ends the process, which gives its pages back while the controller still writes them.
#[test]
fn a_step_that_panics_behind_its_attach_parks_while_its_controller_can_still_write() {
    child(
        "a_step_that_panics_behind_its_attach_parks_while_its_controller_can_still_write",
        || {
            const DISCONNECT: &str = "planted in the stop's disconnect";
            for (bdf, planted) in [("0000:5c:1d.1", PRINT), ("0000:5c:1d.2", DISCONNECT)] {
                let (left, leaving) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let parked = left.clone();
                    HELD.set(Some(Box::new(move |why: &str| {
                        let _ = parked.send((Some(why.to_owned()), scripted_writes()));
                    })));
                    let ran = std::panic::catch_unwind(|| {
                        if planted == PRINT {
                            run(0, Live::Recorded, bdf, &mut Unwinding);
                        }
                        hooked(0, Live::Recorded, bdf, &mut Watched::default(), || {
                            Scripted::on_disconnect(Box::new(|| panic!("{DISCONNECT}")));
                        });
                    });
                    drop(ran);
                    let _ = left.send((None, scripted_writes()));
                });
                let (parked, writes) = leaving
                    .recv_timeout(Duration::from_secs(60))
                    .expect("the step parks or ends");
                assert!(
                    writes && scripted_attached(bdf),
                    "premise: {planted}: the attached controller can still write"
                );
                assert_eq!(
                    parked,
                    Some(format!(
                        "step: {planted}\nkestrike: the step unwound with its controller's stop unproven"
                    )),
                    "{planted}: the step ended while its controller can still write host memory"
                );
            }
        },
    );
}

/// When the scripted detach fails during attach rollback, the step parks before printing.
#[test]
fn a_refused_attach_that_keeps_its_controller_parks_the_step_before_it_prints() {
    child(
        "a_refused_attach_that_keeps_its_controller_parks_the_step_before_it_prints",
        || {
            const BDF: &str = "0000:5c:1e.1";
            let written = Arc::new(Mutex::new(Vec::new()));
            let out = Arc::clone(&written);
            let rolled_back = Arc::new(AtomicBool::new(false));
            let detached = Arc::clone(&rolled_back);
            let stepping = std::thread::spawn(move || {
                let setup = recorded_attach(2, Live::DetachRefused, BDF);
                on_detach(Box::new(move || detached.store(true, Ordering::SeqCst)));
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                drop(step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                    limits().unwrap(),
                    &mut Shared(out),
                    reserved,
                ));
            });
            let attaching = Instant::now();
            while !(scripted_attached(BDF) && rolled_back.load(Ordering::SeqCst)) {
                assert!(
                    !stepping.is_finished(),
                    "the step ended before its rollback detach"
                );
                assert!(
                    attaching.elapsed() < Duration::from_secs(60),
                    "the step attached nothing"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_secs(1));
            assert!(
                !stepping.is_finished(),
                "the step returned with its controller attached"
            );
            assert!(scripted_attached(BDF));
            assert!(
                written.lock().unwrap().is_empty(),
                "the parked step printed"
            );
        },
    );
}

fn concluding(
    judged: Judged,
    printed: Result<(), Unjudged>,
    finish: impl FnOnce(&Watchdog) -> Result<(), &'static str>,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Judged, Unjudged> {
    let (watchdog, _deadline) =
        crate::native::watchdog_tests::scripted(Arc::new(Contained::default()));
    let stepped = Stepped {
        judged,
        watchdog,
        printed,
    };
    let finish = held(&stepped, finish);
    concluded(stepped, finish, release)
}

#[test]
fn the_conclusion_joins_the_output_error_ahead_of_the_cleanup_error() {
    fn failed<T>(text: &str) -> Result<T, String> {
        Err(text.to_owned())
    }
    let finished = |watchdog: &Watchdog| {
        assert!(watchdog.running(), "the finish ran with the deadline ended");
        Ok(())
    };
    let unfinished = |watchdog: &Watchdog| {
        assert!(watchdog.running(), "the finish ran with the deadline ended");
        Err("finish")
    };
    let unreleased = || panic!("an unfinished environment released its arena");
    let cases = [
        (Ok(()), Ok(()), Ok(Judged::Accepted)),
        (undelivered("output"), Ok(()), undelivered("output")),
        (Ok(()), failed("release"), unprinted("release")),
        (
            undelivered("output"),
            failed("release"),
            undelivered("output; release"),
        ),
        (
            unprinted("refusal"),
            failed("release"),
            unprinted("refusal; release"),
        ),
    ];
    for (printed, released, expected) in cases {
        let concluded = concluding(Judged::Accepted, printed, finished, || released);
        assert_eq!(concluded, expected);
    }
    assert_eq!(
        concluding(Judged::Accepted, Ok(()), unfinished, unreleased),
        unprinted("environment finish: \"finish\"")
    );
    assert_eq!(
        concluding(
            Judged::Accepted,
            undelivered("output"),
            unfinished,
            unreleased
        ),
        undelivered("output; environment finish: \"finish\"")
    );
    assert_eq!(
        concluding(Judged::Refused, Ok(()), finished, || Ok(())),
        Ok(Judged::Refused)
    );
    let release_refused = concluding(Judged::Refused, Ok(()), finished, || failed("release"));
    assert_eq!(
        exit_status(release_refused),
        (2, Some("kestrike-soak: release".to_owned()))
    );
    let unprinted_and_unreleased =
        concluding(Judged::Accepted, undelivered("output"), finished, || {
            failed("release")
        });
    assert_eq!(
        exit_status(unprinted_and_unreleased),
        (3, Some("kestrike-soak: output; release".to_owned())),
        "a failed print keeps its status behind a teardown error"
    );
    assert_eq!(
        (Judged::Accepted.status(), Judged::Refused.status()),
        (0, 1)
    );
}

#[test]
fn the_current_cpu_is_field_39_of_a_stat_file_within_its_bound() {
    let fields: Vec<String> = (3..=52).map(|field| field.to_string()).collect();
    let stat = format!("1234 (kestrike soak) {}", fields.join(" "));
    assert_eq!(super::bound::cpu_in(stat.as_bytes()), Some(39));
    let padded = format!("{stat}{}", " ".repeat(4096 - stat.len()));
    assert_eq!(super::bound::cpu_in(padded.as_bytes()), Some(39));
    let oversized = format!("{padded} ");
    assert_eq!(super::bound::cpu_in(oversized.as_bytes()), None);
    let mut named = b"1234 (soak\xff) \xfe) ".to_vec();
    named.extend_from_slice(fields.join(" ").as_bytes());
    assert!(std::str::from_utf8(&named).is_err());
    assert_eq!(super::bound::cpu_in(&named[..]), Some(39));
    let mut torn = stat.clone().into_bytes();
    torn.push(0xff);
    assert_eq!(super::bound::cpu_in(&torn[..]), None);
    let mut endless = Endless(0);
    assert_eq!(super::bound::cpu_in(&mut endless), None);
    assert_eq!(endless.0, 4097, "the read stops one byte past the bound");
}

struct Endless(usize);

impl std::io::Read for Endless {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        assert!(self.0 <= 4097, "the read went past the bound");
        bytes.fill(b' ');
        self.0 += bytes.len();
        Ok(bytes.len())
    }
}

#[test]
fn the_soak_s_owner_lock_refuses_a_sibling_of_mappings_before_it_takes_the_lock() {
    let state = crate::scratch::own_dir(&std::env::temp_dir(), "owner-lock-sibling", 0o700);
    std::fs::write(state.join("mappings"), "").unwrap();
    let refused = super::bound::owner_lock(&state.join("sibling")).map(|_| ());
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.starts_with("a mappings path")),
        "{refused:?}"
    );
    assert!(!state.join("bind.lock").exists(), "no owner lock was taken");
    std::fs::remove_file(state.join("mappings")).unwrap();
    std::fs::remove_dir(&state).unwrap();
}

fn bound(nvme: &NvmeBinding) -> String {
    format!(
        "{} kind={} serial={} nsid={} pci={} sector_size={} capacity={}",
        nvme.bdf,
        nvme.kind,
        nvme.serial,
        nvme.nsid,
        format_pci(nvme.pci),
        nvme.sector_size,
        nvme.capacity
    )
}

impl Sink for Vec<u8> {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        direct(self, &record)
    }
}

fn stepping(
    setup: &crate::bind::authority_tests::Setup,
    provenance: Provenance<'_>,
    checked: &NvmeBinding,
) -> (Vec<u8>, Ended) {
    let mut out = Vec::new();
    let device = Named::of(checked).unwrap();
    let ended = stepped(setup.host(), &setup.lock, provenance, device, &mut out).unwrap();
    (out, ended)
}

type Differ = fn(&mut NvmeBinding);

fn differing() -> [(&'static str, Differ); 8] {
    [
        ("address", |nvme| nvme.bdf = "0000:5c:1f.9".to_owned()),
        ("kind", |nvme| {
            nvme.kind = match nvme.kind {
                DeviceKind::Ebs => DeviceKind::Hdd,
                _ => DeviceKind::Ebs,
            }
        }),
        ("serial", |nvme| {
            nvme.serial.pop();
            nvme.serial.push('x');
        }),
        ("nsid", |nvme| nvme.nsid = 2),
        ("pci vendor", |nvme| nvme.pci.0 ^= 1),
        ("pci device", |nvme| nvme.pci.1 ^= 1),
        ("sector size", |nvme| nvme.sector_size = 4096),
        ("capacity", |nvme| nvme.capacity += 512),
    ]
}

#[test]
fn the_attached_record_is_held_to_each_field_of_the_checked_binding() {
    child(
        "the_attached_record_is_held_to_each_field_of_the_checked_binding",
        || {
            for row in [0, 1] {
                let setup = recorded_attach(row, Live::Recorded, &format!("0000:5c:14.{row}"));
                let Recorded {
                    instance,
                    boot,
                    nvme,
                    ..
                } = recorded(setup.host(), &setup.lock).unwrap();
                let provenance = Provenance {
                    instance: &instance,
                    boot: &boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (mut registration, _) = registration_tests::registered_counted(&env, &arena);
                let attached = attaching(
                    &setup,
                    &mut registration,
                    provenance,
                    &nvme,
                    limits().unwrap(),
                );
                let record = match attached {
                    Ok(disk) => {
                        let record = disk.acceptance().clone();
                        let deadline = reserved(Deadline::Stop).unwrap().begin();
                        disk.stop(registration, SMOKE.patience, &deadline, teardown_watchdog)
                            .unwrap();
                        record
                    }
                    Err(SpdkAttachError::Unsupplied(record)) => *record,
                    Err(error) => panic!("row {row}: {error}"),
                };
                let printed_for = |checked: &NvmeBinding| {
                    let mut out = Vec::new();
                    let device = Named::of(checked).unwrap();
                    let ended = reported(&mut out, provenance, device, Ok(&record));
                    (String::from_utf8(out).unwrap(), ended)
                };
                let (text, ended) = printed_for(&nvme);
                let report = OpenReport::of(Named::of(&nvme).unwrap(), provenance, Ok(&record));
                let report = report.unwrap_or_else(|other| panic!("row {row}: {other:?}"));
                assert_eq!(text, format!("{report}\n"), "row {row}");
                assert_eq!(ended.1, Ok(()), "row {row}");
                let device = format!(
                    "device kind={} serial={} volume={} verdict=",
                    nvme.kind, nvme.serial, nvme.volume
                );
                assert!(
                    (text.lines().last()).is_some_and(|line| line.starts_with(&device)),
                    "row {row}: the report of the record's own device names it: {text}"
                );
                let volume: (&str, Differ) = ("volume", |nvme| {
                    nvme.volume = "vol-0fedcba9876543210".to_owned();
                });
                let moves = differing().into_iter().chain((row == 0).then_some(volume));
                for (name, differ) in moves {
                    let mut checked = nvme.clone();
                    differ(&mut checked);
                    let named = Named::of(&checked).unwrap();
                    assert_eq!(
                        OpenReport::of(named, provenance, Ok(&record))
                            .map(|report| report.to_string()),
                        Err(Unreported::Moved(&record)),
                        "row {row}, {name}"
                    );
                    assert_eq!(
                        printed_for(&checked),
                        (
                            String::new(),
                            (
                                Judged::Refused,
                                unprinted(&format!(
                                    "mappings: the attach connected {}, the checked read records {} volume={}",
                                    bound(&nvme),
                                    bound(&checked),
                                    checked.volume
                                ))
                            )
                        ),
                        "row {row}, {name}: the mode prints nothing and names both devices"
                    );
                }
            }
        },
    );
}

#[test]
fn a_checked_binding_that_differs_from_the_connect_s_read_in_one_field_prints_nothing_and_connects_nothing()
 {
    child(
        "a_checked_binding_that_differs_from_the_connect_s_read_in_one_field_prints_nothing_and_connects_nothing",
        || {
            let unrecorded: [(&str, Differ); 3] = [
                ("volume", |nvme| {
                    nvme.volume = "vol-0fedcba9876543210".to_owned();
                }),
                ("original driver", |nvme| nvme.original_driver.push('x')),
                ("original override", |nvme| {
                    nvme.original_override = Some("other".to_owned());
                }),
            ];
            let fields = differing().into_iter().chain(unrecorded).enumerate();
            let cases = fields.flat_map(|(index, field)| [(0, index, field), (1, index, field)]);
            for (row, index, (name, differ)) in cases {
                let bdf = format!("0000:5c:{:02x}.{}", 0x10 + 2 * row + index / 8, index % 8);
                let setup = recorded_attach(row, Live::Recorded, &bdf);
                let Recorded {
                    instance,
                    boot,
                    nvme,
                    ..
                } = recorded(setup.host(), &setup.lock).unwrap();
                let provenance = Provenance {
                    instance: &instance,
                    boot: &boot,
                };
                let mut checked = nvme.clone();
                differ(&mut checked);
                assert_ne!(checked, nvme, "row {row}, {name}");
                let (out, ended) = stepping(&setup, provenance, &checked);
                assert!(out.is_empty(), "row {row}, {name}: the step printed");
                assert!(calls().is_empty(), "row {row}, {name}: {:?}", calls());
                assert_eq!(ended.judged, Judged::Refused, "row {row}, {name}");
                assert_eq!(ended.log, TORN, "row {row}, {name}");
                assert_eq!(ended.printed, unprinted(CHANGED), "row {row}, {name}");
                assert_eq!(
                    exit_status(ended.outcome),
                    (2, Some(format!("kestrike-soak: {CHANGED}"))),
                    "row {row}, {name}"
                );
            }
        },
    );
}

#[test]
fn a_mappings_file_that_differs_at_the_connect_s_read_prints_nothing_and_ends_with_status_2() {
    child(
        "a_mappings_file_that_differs_at_the_connect_s_read_prints_nothing_and_ends_with_status_2",
        || {
            let changes: [(&str, Differ); 2] = [
                ("capacity", |nvme| nvme.capacity += 512),
                ("nsid", |nvme| nvme.nsid = 2),
            ];
            for (function, (name, change)) in changes.into_iter().enumerate() {
                let setup = recorded_attach(0, Live::Recorded, &format!("0000:5c:15.{function}"));
                let Recorded {
                    instance,
                    boot,
                    nvme,
                    ..
                } = recorded(setup.host(), &setup.lock).unwrap();
                let provenance = Provenance {
                    instance: &instance,
                    boot: &boot,
                };
                let path = setup.state.join("mappings");
                let mut other = setup.lock.mappings().unwrap();
                change(other.nvme.as_mut().unwrap());
                other.write(&path).unwrap();
                assert_eq!(setup.lock.mappings().unwrap(), other, "{name}");
                let (out, ended) = stepping(&setup, provenance, &nvme);
                assert!(out.is_empty(), "{name}: the step printed {out:?}");
                assert_eq!(ended.log, TORN, "{name}");
                assert!(calls().is_empty(), "{name}: {:?}", calls());
                assert_eq!(
                    exit_status(ended.outcome),
                    (2, Some(format!("kestrike-soak: {CHANGED}"))),
                    "{name}"
                );
            }
        },
    );
}

#[test]
fn a_mappings_file_without_its_nvme_section_at_the_connect_s_read_prints_nothing_and_connects_nothing()
 {
    child(
        "a_mappings_file_without_its_nvme_section_at_the_connect_s_read_prints_nothing_and_connects_nothing",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:15.3");
            let Recorded {
                instance,
                boot,
                nvme,
                ..
            } = recorded(setup.host(), &setup.lock).unwrap();
            let provenance = Provenance {
                instance: &instance,
                boot: &boot,
            };
            let mut other = setup.lock.mappings().unwrap();
            other.nvme = None;
            other.eni = Some(crate::bind::mappings_tests::eni(1));
            other.write(&setup.state.join("mappings")).unwrap();
            assert_eq!(setup.lock.mappings().unwrap().nvme, None);
            let (out, ended) = stepping(&setup, provenance, &nvme);
            assert!(out.is_empty(), "the step printed {out:?}");
            assert_eq!(ended.log, TORN);
            assert!(calls().is_empty(), "{:?}", calls());
            assert_eq!(
                exit_status(ended.outcome),
                (2, Some(format!("kestrike-soak: {CHANGED}")))
            );
        },
    );
}

#[test]
fn a_record_refused_at_the_attach_prints_under_the_checked_instance_and_boot_whatever_the_file_holds_afterwards()
 {
    child(
        "a_record_refused_at_the_attach_prints_under_the_checked_instance_and_boot_whatever_the_file_holds_afterwards",
        || {
            for (function, rewritten) in ["instance", "boot"].into_iter().enumerate() {
                let setup = recorded_attach(2, Live::Recorded, &format!("0000:5c:17.{function}"));
                let Recorded {
                    instance,
                    boot,
                    nvme,
                    ..
                } = recorded(setup.host(), &setup.lock).unwrap();
                let provenance = Provenance {
                    instance: &instance,
                    boot: &boot,
                };
                let path = setup.state.join("mappings");
                let mut other = setup.lock.mappings().unwrap();
                match rewritten {
                    "instance" => other.instance = "i-0fedcba9876543210".to_owned(),
                    _ => other.boot = "6f2a9a1c-0000-4000-8000-000000000002".to_owned(),
                }
                let replaced = other.clone();
                on_detach(Box::new(move || other.write(&path).unwrap()));
                let (out, ended) = stepping(&setup, provenance, &nvme);
                assert_eq!(ended.log, TORN);
                assert_eq!(
                    setup.lock.mappings().unwrap(),
                    replaced,
                    "{rewritten}: the detach rewrote the file"
                );
                let out = String::from_utf8(out).unwrap();
                let checked = format!("instance={instance} boot={boot}");
                assert_eq!(
                    out,
                    refused_hdd(&checked, &nvme.bdf),
                    "{rewritten}: the sink took the record once"
                );
                assert_eq!(exit_status(ended.outcome), (1, None), "{rewritten}");
            }
        },
    );
}

#[test]
fn a_mappings_file_removed_behind_the_checked_read_prints_nothing_and_connects_nothing() {
    child(
        "a_mappings_file_removed_behind_the_checked_read_prints_nothing_and_connects_nothing",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:15.2");
            let Recorded {
                instance,
                boot,
                nvme,
                ..
            } = recorded(setup.host(), &setup.lock).unwrap();
            let provenance = Provenance {
                instance: &instance,
                boot: &boot,
            };
            std::fs::remove_file(setup.state.join("mappings")).unwrap();
            let (out, ended) = stepping(&setup, provenance, &nvme);
            assert!(out.is_empty(), "the step printed {out:?}");
            assert_eq!(ended.log, TORN);
            assert!(calls().is_empty(), "{:?}", calls());
            assert_eq!(
                exit_status(ended.outcome),
                (2, Some(format!("kestrike-soak: {UNREAD}")))
            );
        },
    );
}

fn refuses_each_sibling_of_mappings(state: &Path) {
    for path in [
        state.join("sibling"),
        state.join("mappings/"),
        state.join("mappings/."),
    ] {
        let refused = super::acceptance::device_acceptance(&path, OFF);
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| text(error).starts_with("a mappings path")),
            "{path:?}: {refused:?}"
        );
    }
}

#[test]
fn a_sibling_of_a_valid_mappings_record_is_refused_ahead_of_the_owner_lock() {
    child(
        "a_sibling_of_a_valid_mappings_record_is_refused_ahead_of_the_owner_lock",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:1f.2");
            let state = setup.lock.state_dir().to_path_buf();
            assert!(setup.lock.mappings().is_ok(), "the record is valid");
            refuses_each_sibling_of_mappings(&state);
            let held = super::acceptance::device_acceptance(&state.join("mappings"), OFF);
            assert!(
                held.as_ref()
                    .is_err_and(|error| text(error).starts_with("owner lock")),
                "the held lock refuses the file's own path: {held:?}"
            );
        },
    );
}

#[test]
fn only_a_path_whose_last_component_is_mappings_names_the_mappings_file() {
    for (path, named) in [
        ("mappings", true),
        ("state/mappings", true),
        ("/var/lib/state/mappings", true),
        ("state/mappings/", false),
        ("state/mappings/.", false),
        ("state/other", false),
        ("state/xmappings", false),
    ] {
        assert_eq!(names_mappings(Path::new(path)), named, "{path}");
    }
}

#[test]
fn the_acceptance_mode_refuses_a_sibling_of_mappings_before_it_takes_the_owner_lock() {
    let state = crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-sibling", 0o700);
    std::fs::write(state.join("mappings"), "").unwrap();
    refuses_each_sibling_of_mappings(&state);
    assert!(!state.join("bind.lock").exists(), "no owner lock was taken");
    std::fs::remove_file(state.join("mappings")).unwrap();
    std::fs::remove_dir(&state).unwrap();
}

#[derive(Default)]
struct Contained(std::sync::atomic::AtomicUsize);

impl crate::native::Supervisor for Contained {
    fn contain(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_deadline_that_passes_during_the_arena_s_release_contains_no_finished_teardown() {
    let supervisor = Arc::new(Contained::default());
    let (watchdog, deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
    let released = AtomicBool::new(false);
    let finished = super::bound::torn_down(
        watchdog,
        |watchdog| {
            assert!(!watchdog.expired(), "the finish ran inside the deadline");
            Ok::<(), ()>(())
        },
        || {
            assert!(
                !deadline.pass(),
                "the deadline passed with the watchdog armed"
            );
            released.store(true, Ordering::SeqCst);
            Ok(())
        },
    );
    assert_eq!(finished, Ok(()));
    assert!(released.load(Ordering::SeqCst), "the arena was released");
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 0);
    let (watchdog, _deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
    let retained = super::bound::torn_down(
        watchdog,
        |_| Ok::<(), ()>(()),
        || Err("arena release retained".to_owned()),
    );
    assert_eq!(retained, Err("arena release retained".to_owned()));
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 0);
    let (watchdog, deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
    let expired = super::bound::torn_down(
        watchdog,
        |watchdog| {
            assert!(deadline.pass(), "the deadline passed inside the finish");
            assert!(watchdog.expired());
            Err::<(), _>("Expired")
        },
        || panic!("an unfinished environment released its arena"),
    );
    assert_eq!(expired, Err("environment finish: \"Expired\"".to_owned()));
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 1);
}

#[test]
fn a_deadline_that_passes_behind_the_finish_s_last_check_contains_no_finished_teardown() {
    let supervisor = Arc::new(Contained::default());
    let (watchdog, deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
    let finalized = std::cell::Cell::new(0);
    let finished = super::bound::torn_down(
        watchdog,
        |watchdog| {
            let finished = Environment::detached()
                .finish_with(watchdog, |_| finalized.set(finalized.get() + 1));
            assert!(
                !deadline.pass(),
                "the deadline passed behind the finish's last check"
            );
            finished
        },
        || Ok(()),
    );
    assert_eq!(finished, Ok(()));
    assert_eq!(finalized.get(), 2, "both finalizers ran");
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 0);
    let (watchdog, deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
    let contained = super::bound::torn_down(
        watchdog,
        |watchdog| {
            finalized.set(0);
            Environment::detached().finish_with(watchdog, |_| {
                finalized.set(finalized.get() + 1);
                if finalized.get() == 2 {
                    assert!(deadline.pass(), "the deadline passed in the last finalizer");
                }
            })
        },
        || panic!("a contained environment released its arena"),
    );
    assert!(
        contained
            .as_ref()
            .is_err_and(|error| error.starts_with("environment finish: Contained")),
        "{contained:?}"
    );
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 1);
}

/// The clock reaches the deadline inside the last finalizer while the watchdog's worker stays in its wait, so the
/// worker has published no expiry when the finish reaches its last check. That check reads the clock: the teardown
/// ends contained, releases no arena, and the supervisor is asked to contain once.
#[test]
fn a_finalizer_that_crosses_the_deadline_ahead_of_the_owner_s_disarm_ends_in_containment() {
    let supervisor = Arc::new(Contained::default());
    let (watchdog, deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
    let finalized = std::cell::Cell::new(0);
    let contained = super::bound::torn_down(
        watchdog,
        |watchdog| {
            Environment::detached().finish_with(watchdog, |_| {
                finalized.set(finalized.get() + 1);
                if finalized.get() == 2 {
                    deadline.cross();
                    assert!(!watchdog.expired(), "the worker published no expiry");
                }
            })
        },
        || panic!("a teardown that missed its deadline released its arena"),
    );
    assert!(
        contained
            .as_ref()
            .is_err_and(|error| error.starts_with("environment finish: Contained")),
        "{contained:?}"
    );
    assert_eq!(finalized.get(), 2, "both finalizers ran");
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 1);
}

/// The deadlines a step reserved over scripted clocks, in the order it reserved them.
type Deadlines = Arc<Mutex<Vec<(Deadline, Clocked)>>>;

#[test]
fn the_mode_reserves_each_deadline_s_worker_at_the_bound_the_cases_time_it_by() {
    let reserved = [Deadline::Attach, Deadline::Stop, Deadline::Teardown].map(|deadline| {
        let worker = reserved(deadline).unwrap();
        (deadline, deadline.bound(), worker.deadline())
    });
    assert_eq!(
        reserved,
        [
            (Deadline::Attach, PHASE, PHASE),
            (Deadline::Stop, PHASE, PHASE),
            (
                Deadline::Teardown,
                Duration::from_secs(30),
                Duration::from_secs(30)
            ),
        ],
        "(the deadline, its bound, the deadline of the worker the mode reserves for it)"
    );
}

/// # Panics
///
/// If the step reserved no `deadline`.
fn clocked<R>(deadlines: &Deadlines, deadline: Deadline, on: impl FnOnce(&Clocked) -> R) -> R {
    let reserved = deadlines.lock().unwrap();
    let (_, clock) = reserved
        .iter()
        .find(|(which, _)| *which == deadline)
        .unwrap_or_else(|| panic!("the step reserved {deadline:?}"));
    on(clock)
}

/// A reserve seam for [`step`]: each deadline it reserves runs on a scripted clock of its own, joins `deadlines`,
/// and asks `supervisor` to contain at its expiry.
fn arming(
    deadlines: Deadlines,
    supervisor: Arc<Contained>,
) -> impl Fn(Deadline) -> Result<Reserved, String> {
    move |deadline| {
        let (reserved, clock) = reserved_for(deadline.bound(), supervisor.clone());
        deadlines.lock().unwrap().push((deadline, clock));
        Ok(reserved)
    }
}

fn began(deadlines: &Deadlines) -> Vec<Deadline> {
    let reserved = deadlines.lock().unwrap();
    [Deadline::Attach, Deadline::Stop, Deadline::Teardown]
        .into_iter()
        .filter(|deadline| {
            reserved
                .iter()
                .any(|(which, clock)| which == deadline && clock.begun())
        })
        .collect()
}

/// A reserve seam whose `nth` use, counted from one, answers the error a thread that cannot start gives.
fn refusing(
    nth: usize,
    deadlines: Deadlines,
    supervisor: Arc<Contained>,
) -> impl Fn(Deadline) -> Result<Reserved, String> {
    let (uses, reserve) = (std::cell::Cell::new(0), arming(deadlines, supervisor));
    move |deadline| {
        uses.set(uses.get() + 1);
        if uses.get() == nth {
            Err(format!("watchdog: no thread for {deadline:?}"))
        } else {
            reserve(deadline)
        }
    }
}

/// The real-time bound of each wait of a stalled step's test.
const SETTLED: Duration = Duration::from_secs(60);

type Returned = (Result<Judged, Unjudged>, Vec<Call>, bool, bool);

struct Stalled {
    deadlines: Deadlines,
    supervisor: Arc<Contained>,
    written: Arc<Mutex<Vec<u8>>>,
    stepping: std::thread::JoinHandle<()>,
    /// The native call log as the stalled call read it, sent from inside that call.
    entered: std::sync::mpsc::Receiver<Vec<Call>>,
    held: std::sync::mpsc::Receiver<(String, Vec<Call>, Vec<UndoStep>)>,
    ended: std::sync::mpsc::Receiver<Returned>,
    locks: std::path::PathBuf,
}

/// Puts a hook on the calling thread's script, to run inside one scripted native call.
type Install = fn(Box<dyn FnOnce()>);

struct Hooks {
    deadlines: Deadlines,
    entering: std::sync::mpsc::Sender<Vec<Call>>,
    mapped: bool,
    claimed: bool,
    undoing: (UndoStep, Box<dyn FnOnce()>),
}

fn apart(bdf: &'static str, hooks: impl FnOnce(&mut Hooks) + Send + 'static) -> Stalled {
    apart_live(bdf, Live::Recorded, hooks)
}

fn apart_live(
    bdf: &'static str,
    live: Live,
    hooks: impl FnOnce(&mut Hooks) + Send + 'static,
) -> Stalled {
    let (deadlines, supervisor) = (Deadlines::default(), Arc::new(Contained::default()));
    let written = Arc::new(Mutex::new(Vec::new()));
    let (entering, entered) = std::sync::mpsc::channel();
    let (holding, held) = std::sync::mpsc::channel();
    let (ending, ended) = std::sync::mpsc::channel();
    let (locating, located) = std::sync::mpsc::channel();
    let (armed, containing, out) = (deadlines.clone(), supervisor.clone(), written.clone());
    let stepping = std::thread::spawn(move || {
        let setup = recorded_attach(0, live, bdf);
        let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
        locating.send(locks.clone()).unwrap();
        let mut installed = Hooks {
            deadlines: armed.clone(),
            entering,
            mapped: false,
            claimed: false,
            undoing: (UndoStep::Spdk, Box::new(|| {})),
        };
        hooks(&mut installed);
        let mappings = setup.lock.mappings().unwrap();
        let provenance = Provenance {
            instance: &mappings.instance,
            boot: &mappings.boot,
        };
        let named = Named::of(mappings.nvme.as_ref().unwrap()).unwrap();
        let claim = installed.claimed.then(|| {
            crate::storage::device::DeviceClaim::acquire(setup.host(), named.entry()).unwrap()
        });
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let (registration, undone) =
            registration_tests::undoing_behind(&env, &arena, installed.mapped, installed.undoing);
        HELD.set(Some(Box::new(move |why: &str| {
            holding.send((why.to_owned(), calls(), undone())).unwrap();
        })));
        let stepped = step::<Scripted>(
            setup.host(),
            &setup.lock,
            registration,
            provenance,
            (named, claim),
            limits().unwrap(),
            &mut Shared(out),
            arming(armed, containing),
        );
        let outcome = stepped.map(|stepped| stepped.judged);
        let held = claimed(&locks, bdf);
        let _ = ending.send((outcome, calls(), scripted_attached(bdf), held));
    });
    let locks = located
        .recv_timeout(SETTLED)
        .expect("the step's thread set up its script");
    Stalled {
        deadlines,
        supervisor,
        written,
        stepping,
        entered,
        held,
        ended,
        locks,
    }
}

/// Starts the step with a hook that `install` puts on the stepping thread's script. The hook sends the call log and
/// then parks for good, so the native call it runs in never returns.
fn stalled(bdf: &'static str, install: Install) -> Stalled {
    apart(bdf, move |hooks| {
        let entering = hooks.entering.clone();
        install(Box::new(move || {
            entering.send(calls()).unwrap();
            loop {
                std::thread::park();
            }
        }));
    })
}

impl Stalled {
    /// Waits until the stalled call sent its call log, and returns the log.
    fn entered(&self) -> Vec<Call> {
        self.entered
            .recv_timeout(SETTLED)
            .expect("the step entered the call that stalls")
    }

    fn contained(&self) -> usize {
        self.supervisor.0.load(Ordering::SeqCst)
    }

    fn held(&self) -> (String, Vec<Call>, Vec<UndoStep>) {
        self.held
            .recv_timeout(SETTLED)
            .expect("the step's thread parked in `hold`")
    }

    fn contained_once(&self) {
        let containing = Instant::now();
        while self.contained() == 0 {
            assert!(
                containing.elapsed() < SETTLED,
                "the expiry asked for no containment"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(self.contained(), 1, "the supervisor contained once");
    }

    /// Holds the deadline `which` of the step to its bound on that deadline's clock: nothing is contained one
    /// nanosecond short of `bound`, and at `bound` the supervisor is asked to contain once while the step stays
    /// inside its call.
    fn contains_at(&self, which: Deadline, bound: Duration) {
        assert_eq!(which.bound(), bound, "the bound of {which:?}");
        let deadlines = self.deadlines.lock().unwrap();
        let (_, deadline) = deadlines
            .iter()
            .find(|(reserved, _)| *reserved == which)
            .expect("the step reserved the deadline");
        assert!(
            !deadline.wake_at(bound - Duration::from_nanos(1)),
            "the deadline runs one nanosecond short of {bound:?}"
        );
        assert_eq!(
            self.contained(),
            0,
            "nothing is contained short of {bound:?}"
        );
        assert!(deadline.wake_at(bound), "the deadline expired at {bound:?}");
        self.contained_once();
        assert!(
            !self.stepping.is_finished(),
            "the step returned from a call that never returns"
        );
    }

    fn written(&self) -> String {
        String::from_utf8(self.written.lock().unwrap().clone()).unwrap()
    }
}

fn claimed(locks: &Path, bdf: &str) -> bool {
    match DeviceLock::acquire(locks, bdf) {
        Ok(_) => false,
        Err(error) => {
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::WouldBlock,
                "{bdf}: {error}"
            );
            true
        }
    }
}

/// The stop's admin poll never returns. The step armed a deadline of 30 seconds over its attach, which the attach's
/// return ended with nothing contained, and a second of 30 seconds over its stop. At 30 seconds on the stop's
/// clock, and no earlier, the supervisor is asked to contain, with the owner still inside the poll, the record
/// printed and the controller attached.
#[test]
fn a_native_admin_poll_that_never_returns_ends_the_step_in_containment_at_30_seconds() {
    child(
        "a_native_admin_poll_that_never_returns_ends_the_step_in_containment_at_30_seconds",
        || {
            const BDF: &str = "0000:5c:1e.5";
            let step = stalled(BDF, Scripted::on_admin_poll);
            let log = step.entered();
            assert_eq!(log.last(), Some(&Call::Admin), "{log:?}");
            assert!(log.contains(&Call::Disconnect), "the stop began: {log:?}");
            assert_eq!(
                began(&step.deadlines),
                [Deadline::Attach, Deadline::Stop],
                "one deadline began for each phase"
            );
            assert!(
                !clocked(&step.deadlines, Deadline::Attach, Clocked::pass),
                "the attach's return ended the attach's deadline"
            );
            assert_eq!(PHASE, Duration::from_secs(30));
            step.contains_at(Deadline::Stop, Duration::from_secs(30));
            assert_eq!(step.written(), accepted_ebs(BDF), "the record printed once");
            assert!(scripted_attached(BDF), "the controller stays attached");
        },
    );
}

/// The attach's connect never returns. The one deadline the step armed, ahead of the connect, asks the supervisor to
/// contain at 30 seconds on its clock; the step printed nothing and armed no second deadline.
#[test]
fn a_native_connect_that_never_returns_ends_the_step_in_containment_at_30_seconds() {
    child(
        "a_native_connect_that_never_returns_ends_the_step_in_containment_at_30_seconds",
        || {
            let step = stalled("0000:5c:1e.6", Scripted::on_connect);
            let log = step.entered();
            assert_eq!(log, [Call::ConnectOptions, Call::Connect]);
            step.contains_at(Deadline::Attach, Duration::from_secs(30));
            assert_eq!(began(&step.deadlines), [Deadline::Attach]);
            assert_eq!(step.written(), "", "the stalled attach printed nothing");
        },
    );
}

#[test]
fn a_phase_that_returns_at_its_deadline_is_contained_and_the_step_judges_nothing() {
    child(
        "a_phase_that_returns_at_its_deadline_is_contained_and_the_step_judges_nothing",
        || {
            let refused = Live::Serial("vol0fedcba9876543210");
            let rows = [
                ("attach", Deadline::Attach, refused, "0000:5c:1e.7", false),
                (
                    "stop",
                    Deadline::Stop,
                    Live::Recorded,
                    "0000:5c:1f.0",
                    false,
                ),
                (
                    "stop",
                    Deadline::Stop,
                    Live::DetachRefused,
                    "0000:5c:1f.1",
                    false,
                ),
                ("attach", Deadline::Attach, refused, "0000:5c:1c.0", true),
                ("stop", Deadline::Stop, Live::Recorded, "0000:5c:1c.1", true),
                (
                    "stop",
                    Deadline::Stop,
                    Live::DetachRefused,
                    "0000:5c:1c.2",
                    true,
                ),
            ];
            for (phase, which, live, bdf, preclaimed) in rows {
                let row = format!("{phase}, with a claim taken ahead of the step: {preclaimed}");
                let detached = !matches!(live, Live::DetachRefused);
                let setup = recorded_attach(0, live, bdf);
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
                let crossing = deadlines.clone();
                on_detach(Box::new(move || clocked(&crossing, which, Clocked::cross)));
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let named = Named::of(mappings.nvme.as_ref().unwrap()).unwrap();
                let claim = preclaimed.then(|| {
                    crate::storage::device::DeviceClaim::acquire(setup.host(), named.entry())
                        .unwrap()
                });
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                let mut out = Vec::new();
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (named, claim),
                    limits().unwrap(),
                    &mut out,
                    arming(deadlines.clone(), supervisor.clone()),
                );
                assert_eq!(
                    stepped.map(|stepped| stepped.judged),
                    Err(Unjudged::Error(format!(
                        "{phase}: the phase outlived its deadline"
                    ))),
                    "{row}"
                );
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 1, "{row}");
                assert_eq!(calls().last(), Some(&Call::Detach), "{row}: {:?}", calls());
                assert_eq!(scripted_attached(bdf), !detached, "{row}: {bdf}");
                let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
                assert!(
                    claimed(&locks, bdf),
                    "{row}: the device lock stays held behind the late detach"
                );
                let (began, out) = (began(&deadlines), String::from_utf8(out));
                if phase == "attach" {
                    assert_eq!(
                        (began, out.as_deref()),
                        (vec![Deadline::Attach], Ok("")),
                        "{row}"
                    );
                    assert!(!calls().contains(&Call::Free), "{row}: {:?}", calls());
                } else {
                    let all = vec![Deadline::Attach, Deadline::Stop, Deadline::Teardown];
                    assert_eq!((began, out), (all, Ok(accepted_ebs(bdf))), "{row}");
                }
            }
        },
    );
}

struct Probing<'a> {
    locks: &'a Path,
    bdf: &'a str,
    seen: Vec<(bool, bool)>,
}

impl Sink for Probing<'_> {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        let serial = record.contains("reason=SpdkAttachError::Identity part=serial");
        self.seen.push((claimed(self.locks, self.bdf), serial));
        Ok(())
    }
}

#[test]
fn a_step_that_ends_inside_its_deadlines_releases_the_device_lock() {
    child(
        "a_step_that_ends_inside_its_deadlines_releases_the_device_lock",
        || {
            let refused = Live::Serial("vol0fedcba9876543210");
            let rows = [
                (refused, "0000:5d:03.0", false, false),
                (Live::Recorded, "0000:5d:03.1", true, false),
                (refused, "0000:5d:03.2", false, true),
                (Live::Recorded, "0000:5d:03.3", true, true),
            ];
            for (live, bdf, attached, preclaimed) in rows {
                let setup = recorded_attach(0, live, bdf);
                let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let named = Named::of(mappings.nvme.as_ref().unwrap()).unwrap();
                let claim = preclaimed.then(|| {
                    crate::storage::device::DeviceClaim::acquire(setup.host(), named.entry())
                        .unwrap()
                });
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                let mut out = Probing {
                    locks: &locks,
                    bdf,
                    seen: Vec::new(),
                };
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (named, claim),
                    limits().unwrap(),
                    &mut out,
                    arming(deadlines.clone(), supervisor.clone()),
                );
                assert!(stepped.is_ok(), "{bdf}: {:?}", stepped.err());
                assert_eq!(
                    out.seen,
                    [(attached, !attached)],
                    "{bdf}: at the step's one print, (the device lock is held, the record refuses the serial)"
                );
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 0, "{bdf}");
                let released = device_acquired_once_free(&locks, bdf);
                assert_eq!(
                    released.map(drop).map_err(|error| error.kind()),
                    Ok(()),
                    "{bdf}: the step released the lock"
                );
            }
        },
    );
}

type Late = fn(&Clocked);

const LATENESS: [(&str, Late); 2] = [
    ("the owner's check latches the expiry", Clocked::cross),
    ("the worker published the expiry", |clock| {
        assert!(clock.pass(), "the worker published the expiry");
    }),
];

fn parked(step: &Stalled, bdf: &str, why: &str) -> Vec<Call> {
    parked_undone(step, bdf, why).0
}

fn parked_undone(step: &Stalled, bdf: &str, why: &str) -> (Vec<Call>, Vec<UndoStep>) {
    let (reason, log, undone) = step.held();
    assert_eq!(reason, why, "{bdf}");
    step.contained_once();
    assert!(
        claimed(&step.locks, bdf),
        "{bdf}: the device lock stays held"
    );
    assert!(scripted_attached(bdf), "{bdf}: the address stays attached");
    assert!(
        !step.stepping.is_finished(),
        "{bdf}: the owner stays parked"
    );
    (log, undone)
}

#[test]
fn a_connect_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_configuration() {
    child(
        "a_connect_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_configuration",
        || {
            let bdfs = ["0000:5d:02.0", "0000:5d:02.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let step = apart(bdf, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    Scripted::on_connect(Box::new(move || {
                        clocked(&deadlines, Deadline::Attach, late);
                    }));
                });
                let log = parked(
                    &step,
                    bdf,
                    "the attach outlived its deadline at its connect",
                );
                assert_eq!(log, [Call::ConnectOptions, Call::Connect], "{how}");
                assert_eq!(step.written(), "", "{how}: the late attach printed nothing");
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{how}");
            }
        },
    );
}

#[test]
fn an_attach_due_ahead_of_the_device_lock_parks_the_owner_with_no_lock_and_no_native_call() {
    child(
        "an_attach_due_ahead_of_the_device_lock_parks_the_owner_with_no_lock_and_no_native_call",
        || {
            let bdfs = ["0000:5d:08.0", "0000:5d:08.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let supervisor = Arc::new(Contained::default());
                let containing = supervisor.clone();
                let (holding, held) = std::sync::mpsc::channel();
                let (locating, located) = std::sync::mpsc::channel();
                let attaching = std::thread::spawn(move || {
                    let setup = recorded_attach(0, Live::Recorded, bdf);
                    let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
                    locating.send(locks).unwrap();
                    HELD.set(Some(Box::new(move |why: &str| {
                        holding.send((why.to_owned(), calls())).unwrap();
                    })));
                    let mappings = setup.lock.mappings().unwrap();
                    let provenance = Provenance {
                        instance: &mappings.instance,
                        boot: &mappings.boot,
                    };
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    let (mut registration, _) =
                        registration_tests::registered_counted(&env, &arena);
                    let (reserved, clock) = reserved_for(PHASE, containing);
                    let deadline = reserved.begin();
                    late(&clock);
                    let mut claim = None;
                    let within = Within {
                        deadline: &deadline,
                        claim: &mut claim,
                    };
                    let nvme = mappings.nvme.as_ref().unwrap();
                    let (host, lock, limits) = (setup.host(), &setup.lock, limits().unwrap());
                    let registration = &mut registration;
                    drop(attach::<Scripted>(
                        host,
                        lock,
                        registration,
                        provenance,
                        nvme,
                        limits,
                        (within, None),
                    ));
                });
                let locks = located
                    .recv_timeout(SETTLED)
                    .expect("the attach's thread set up its script");
                let (why, log) = held
                    .recv_timeout(SETTLED)
                    .expect("the attach's thread parked in `hold`");
                assert_eq!(
                    why, "the attach outlived its deadline ahead of its device lock",
                    "{how}"
                );
                assert_eq!(log, [], "{how}: the owner made no native call");
                let containing = Instant::now();
                while supervisor.0.load(Ordering::SeqCst) == 0 {
                    assert!(
                        containing.elapsed() < SETTLED,
                        "{how}: the expiry asked for no containment"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 1, "{how}");
                assert!(!scripted_attached(bdf), "{how}: no address is attached");
                let free = device_acquired_once_free(&locks, bdf);
                assert_eq!(
                    free.map(drop).map_err(|error| error.kind()),
                    Ok(()),
                    "{how}: the device lock is free for a second acquisition"
                );
                assert!(!attaching.is_finished(), "{how}: the owner stays parked");
            }
        },
    );
}

#[test]
fn a_stop_stage_that_returns_at_the_stop_s_deadline_parks_the_owner_ahead_of_the_next_stage() {
    child(
        "a_stop_stage_that_returns_at_the_stop_s_deadline_parks_the_owner_ahead_of_the_next_stage",
        || {
            let bdfs = ["0000:5d:04.0", "0000:5d:04.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let step = apart(bdf, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    Scripted::on_admin_poll(Box::new(move || {
                        clocked(&deadlines, Deadline::Stop, late);
                    }));
                });
                let log = parked(
                    &step,
                    bdf,
                    "the stop outlived its deadline at its proven disable",
                );
                assert!(
                    log.contains(&Call::Free),
                    "{how}: the disable was proven: {log:?}"
                );
                assert!(!log.contains(&Call::Detach), "{how}: {log:?}");
                assert_eq!(
                    began(&step.deadlines),
                    [Deadline::Attach, Deadline::Stop],
                    "{how}: the deadlines that began"
                );
                assert_eq!(step.written(), accepted_ebs(bdf), "{how}");
            }
        },
    );
}

#[test]
fn a_worker_that_cannot_start_refuses_the_step_ahead_of_its_first_native_call() {
    child(
        "a_worker_that_cannot_start_refuses_the_step_ahead_of_its_first_native_call",
        || {
            let order = [Deadline::Teardown, Deadline::Attach, Deadline::Stop];
            for (nth, which) in order.into_iter().enumerate() {
                let bdf = format!("0000:5d:05.{nth}");
                let setup = recorded_attach(0, Live::Recorded, &bdf);
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                let mut out = Vec::new();
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                    limits().unwrap(),
                    &mut out,
                    refusing(nth + 1, deadlines.clone(), supervisor.clone()),
                );
                assert_eq!(calls(), [], "{which:?}: the step made no native call");
                assert!(!scripted_attached(&bdf), "{which:?}");
                assert!(out.is_empty(), "{which:?}: the step printed nothing");
                let error = format!("watchdog: no thread for {which:?}");
                match stepped {
                    Err(refused) => {
                        assert_eq!(
                            (nth, refused),
                            (0, Unjudged::Error(error)),
                            "the teardown's worker"
                        );
                        let (watchdog, _clock) =
                            crate::native::watchdog_tests::scripted(supervisor.clone());
                        let finished = env.finish_with(&watchdog, |finalizer| {
                            panic!("{finalizer:?} ran with the registration live")
                        });
                        assert!(
                            matches!(finished, Err(crate::native::Unfinished::Registered(_, 1))),
                            "the registration stays live"
                        );
                    }
                    Ok(stepped) => {
                        assert!(nth > 0, "{which:?}: a phase's worker");
                        assert_eq!(began(&deadlines), [Deadline::Teardown], "{which:?}");
                        let ended = ended(env, arena, stepped);
                        assert_eq!(
                            (ended.judged, ended.printed),
                            (Judged::Refused, Err(Unjudged::Error(error.clone()))),
                            "{which:?}"
                        );
                        assert_eq!(ended.log, TORN, "{which:?}");
                        assert_eq!(
                            exit_status(ended.outcome),
                            (2, Some(format!("kestrike-soak: {error}"))),
                            "{which:?}"
                        );
                    }
                }
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 0, "{which:?}");
            }
        },
    );
}

/// If `detach` returns an error at `Deadline::Teardown`, `step` requests containment once.
#[test]
fn a_refused_detach_at_the_teardown_s_deadline_is_contained_and_one_inside_it_is_not() {
    child(
        "a_refused_detach_at_the_teardown_s_deadline_is_contained_and_one_inside_it_is_not",
        || {
            for (function, late) in [false, true].into_iter().enumerate() {
                let bdf = format!("0000:5d:00.{function}");
                let setup = recorded_attach(0, Live::DetachRefused, &bdf);
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
                if late {
                    let crossing = deadlines.clone();
                    on_detach(Box::new(move || {
                        clocked(&crossing, Deadline::Teardown, Clocked::cross);
                    }));
                }
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                    limits().unwrap(),
                    &mut Vec::new(),
                    arming(deadlines.clone(), supervisor.clone()),
                );
                assert_eq!(
                    stepped.err(),
                    Some(Unjudged::Error("the controller stayed attached".to_owned())),
                    "late {late}"
                );
                assert_eq!(
                    supervisor.0.load(Ordering::SeqCst),
                    usize::from(late),
                    "late {late}: the containment requests"
                );
                assert_eq!(calls().last(), Some(&Call::Detach), "{:?}", calls());
                assert!(scripted_attached(&bdf), "late {late}");
            }
        },
    );
}

#[test]
fn a_refused_unregistration_at_the_teardown_s_deadline_is_contained_and_one_inside_it_is_not() {
    child(
        "a_refused_unregistration_at_the_teardown_s_deadline_is_contained_and_one_inside_it_is_not",
        || {
            let refused = Live::Serial("vol0fedcba9876543210");
            let rows = [
                (refused, false),
                (refused, true),
                (Live::Recorded, false),
                (Live::Recorded, true),
            ];
            for (function, (live, late)) in rows.into_iter().enumerate() {
                let bdf = format!("0000:5d:01.{function}");
                let setup = recorded_attach(0, live, &bdf);
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
                let crossing = deadlines.clone();
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let registration = registration_tests::unregister_refused_behind(
                    &env,
                    &arena,
                    Box::new(move || {
                        if late {
                            clocked(&crossing, Deadline::Teardown, Clocked::cross);
                        }
                    }),
                );
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                    limits().unwrap(),
                    &mut Vec::new(),
                    arming(deadlines.clone(), supervisor.clone()),
                );
                let error = stepped.err().expect("a refused unregistration is an error");
                assert!(text(&error).starts_with("unregister: "), "{bdf}: {error:?}");
                assert_eq!(
                    supervisor.0.load(Ordering::SeqCst),
                    usize::from(late),
                    "{bdf}: the containment requests"
                );
                let stopped = calls().contains(&Call::Free);
                assert_eq!(stopped, function >= 2, "{bdf}: {:?}", calls());
            }
        },
    );
}

#[test]
fn a_finish_refused_for_a_live_registration_at_the_deadline_is_contained_and_one_inside_it_is_not()
{
    for late in [false, true] {
        let supervisor = Arc::new(Contained::default());
        let (watchdog, deadline) = crate::native::watchdog_tests::scripted(supervisor.clone());
        let env = Environment::detached();
        env.registered();
        let refused = super::bound::torn_down(
            watchdog,
            |watchdog| {
                if late {
                    deadline.cross();
                }
                assert!(!watchdog.expired(), "the worker published no expiry");
                env.finish_with(watchdog, |finalizer| {
                    panic!("{finalizer:?} ran with a registration live")
                })
            },
            || panic!("a refused finish released its arena"),
        );
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.starts_with("environment finish: Registered(")),
            "late {late}: {refused:?}"
        );
        assert_eq!(
            supervisor.0.load(Ordering::SeqCst),
            usize::from(late),
            "late {late}: the containment requests"
        );
    }
}

/// After a refused registration, `unstepped_on` logs environment cleanup before arena release.
fn unstepped_on(
    env: Environment,
    arena: BufferArena<TestPlatform>,
    arm: impl FnOnce() -> Result<Watchdog, String>,
) -> (String, Vec<String>) {
    let log = RefCell::new(Vec::new());
    let error = super::acceptance::unstepped(
        "refused".to_owned(),
        arm,
        finishing(env, &log),
        releasing(arena, &log),
    );
    (error, log.into_inner())
}

#[test]
fn a_refusal_ahead_of_the_step_finishes_the_environment_under_the_watchdog_then_releases_the_arena()
{
    let supervisor = Arc::new(Contained::default());
    let armed = || Ok(crate::native::watchdog_tests::scripted(supervisor.clone()).0);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let refusal = registration_tests::refused(&env, &arena, false);
    assert!(!refusal.retained, "{refusal:?}");
    let (error, log) = unstepped_on(env, arena, armed);
    assert_eq!(
        (error.as_str(), log),
        ("refused", TORN.map(str::to_owned).to_vec())
    );
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let refusal = registration_tests::refused(&env, &arena, true);
    assert!(refusal.retained, "{refusal:?}");
    let (error, log) = unstepped_on(env, arena, armed);
    assert!(
        error.starts_with("refused; environment finish: Registered("),
        "{error}"
    );
    assert!(log.is_empty(), "a retained registration ran {log:?}");
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let (error, log) = unstepped_on(env, arena, || Err("watchdog: refused arm".to_owned()));
    assert_eq!(error, "refused; watchdog: refused arm");
    assert!(log.is_empty(), "an unarmed teardown ran {log:?}");
    assert_eq!(supervisor.0.load(Ordering::SeqCst), 0);
}

#[test]
fn the_owner_lock_refuses_a_supplied_path_through_a_directory_others_can_write() {
    use std::os::unix::fs::PermissionsExt;
    let base = owner_lock_scratch("linked");
    let (state, private, shared) = (
        base.join("state"),
        base.join("private"),
        base.join("shared"),
    );
    for dir in [&state, &private, &shared] {
        std::fs::DirBuilder::new().create(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(state.join("mappings"), "").unwrap();
    for dir in [&private, &shared] {
        std::os::unix::fs::symlink(&state, dir.join("link")).unwrap();
    }
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    let refused = super::bound::owner_lock(&shared.join("link/mappings")).map(|_| ());
    assert_eq!(refused, Err(format!("{RULE}: {shared:?}")));
    assert!(!state.join("bind.lock").exists(), "no owner lock was taken");
    let lock = super::bound::owner_lock(&private.join("link/mappings")).unwrap();
    assert_eq!(lock.state_dir(), state.canonicalize().unwrap());
    assert!(state.join("bind.lock").exists());
    drop(lock);
    for file in [
        "state/mappings",
        "state/bind.lock",
        "private/link",
        "shared/link",
    ] {
        std::fs::remove_file(base.join(file)).unwrap();
    }
    for dir in [&state, &private, &shared, &base] {
        std::fs::remove_dir(dir).unwrap();
    }
}

fn owner_lock_scratch(name: &str) -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map_or_else(
        || std::env::current_dir().unwrap(),
        std::path::PathBuf::from,
    );
    owner_lock_scratch_in(&home, name)
}

/// A fresh 0700 directory under `home`'s scratch root, in its canonical form, so a mount table and an expected text
/// built from it name resolved paths, as the kernel's table does.
fn owner_lock_scratch_in(home: &Path, name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::MetadataExt;
    let owner = std::fs::metadata("/proc/self").unwrap().uid();
    let scratches = home.join(".tmp/kestrike-soak-owner-lock-tests");
    crate::bind::prepare_state_dir(&scratches, owner).unwrap();
    crate::scratch::own_dir(&scratches, name, 0o700)
        .canonicalize()
        .unwrap()
}

fn state_dir(base: &Path, mode: u32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let state = base.join("state");
    std::fs::DirBuilder::new().create(&state).unwrap();
    std::fs::write(state.join("mappings"), "").unwrap();
    std::fs::set_permissions(&state, std::fs::Permissions::from_mode(mode)).unwrap();
    state
}

const RULE: &str = "state directory: a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs";

#[test]
fn the_owner_lock_refuses_a_tmpfs_state_directory_ahead_of_its_lock_entry() {
    let base = owner_lock_scratch("tmpfs");
    let state = state_dir(&base, 0o700);
    let locked = |kind: crate::bind::local_fs::Magic| {
        let _typed = crate::bind::authority_tests::Typed::new(&state, Ok(kind));
        let locked = super::bound::owner_lock(&state.join("mappings")).map(drop);
        (locked, state.join("bind.lock").exists())
    };
    assert_eq!(
        [locked(libc::TMPFS_MAGIC), locked(libc::XFS_SUPER_MAGIC)],
        [
            (Err(format!("{RULE}: StateDirectory")), false),
            (Ok(()), true)
        ],
        "(the owner lock, a lock file behind it) with the state directory read as tmpfs, then as XFS"
    );
    std::fs::remove_dir_all(&base).unwrap();
}

type Replaced = (std::path::PathBuf, std::path::PathBuf);

thread_local! {
    static REPLACED: std::cell::RefCell<Option<Replaced>> = const { std::cell::RefCell::new(None) };
    static WALKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The test's `OPENED` hook sets `WALKED`, marking the next `replaces_behind_the_rule` call as a walk read. At
/// the first other type read of the state directory, `replaces_behind_the_rule` moves the directory aside and
/// creates a mode `0o755` directory at the state path.
fn replaces_behind_the_rule(
    file: std::os::fd::BorrowedFd<'_>,
) -> std::io::Result<crate::bind::local_fs::Magic> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let walked = WALKED.replace(false);
    let own = std::fs::File::from(file.try_clone_to_owned()?).metadata()?;
    let due = !walked
        && REPLACED.with_borrow(|replaced| {
            replaced.as_ref().is_some_and(|(state, _)| {
                std::fs::metadata(state)
                    .is_ok_and(|named| (named.dev(), named.ino()) == (own.dev(), own.ino()))
            })
        });
    if due && let Some((state, aside)) = REPLACED.take() {
        std::fs::rename(&state, &aside)?;
        std::fs::create_dir(&state)?;
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755))?;
    }
    crate::bind::local_fs::type_of(file)
}

#[test]
fn a_state_directory_replaced_behind_its_check_gets_no_lock_file_and_the_checked_one_takes_the_lock()
 {
    let base = owner_lock_scratch("replaced");
    let state = state_dir(&base, 0o700);
    let aside = base.join("aside");
    REPLACED.set(Some((state.clone(), aside.clone())));
    crate::bind::OPENED.set(Some(Box::new(|_: &Path| WALKED.set(true))));
    let reader = crate::bind::fixture::StandInType::set(replaces_behind_the_rule);
    let locked = super::bound::owner_lock(&state.join("mappings")).map(drop);
    drop(reader);
    crate::bind::OPENED.set(None);
    let ran = REPLACED.take().is_none();
    let found = (
        locked,
        state.join("bind.lock").exists(),
        aside.join("bind.lock").exists(),
    );
    std::fs::remove_dir_all(&base).unwrap();
    assert!(ran, "premise: the rule read its own descriptor's type");
    assert_eq!(
        found,
        (
            Err(
                "owner lock: the state path names another directory than the one its lock holds"
                    .to_owned()
            ),
            false,
            true
        ),
        "(the owner lock, a lock file in the directory that took the checked one's place, a lock file in the \
         checked directory)"
    );
}

#[test]
fn a_state_directory_whose_lookup_fails_is_refused_with_that_error_and_not_with_the_rule() {
    child(
        "a_state_directory_whose_lookup_fails_is_refused_with_that_error_and_not_with_the_rule",
        || {
            use std::os::fd::AsRawFd;
            let base = owner_lock_scratch("unread");
            let state = state_dir(&base, 0o700);
            drop(super::bound::owner_lock(&state.join("mappings")).unwrap());
            let probe = std::fs::File::open("/").unwrap();
            let free = libc::rlim_t::try_from(probe.as_raw_fd()).unwrap();
            drop(probe);
            let seen: Vec<_> = (free..free + 16)
                .map(|limit| {
                    until("an output thread kept its descriptor", || {
                        super::output::WRITERS.unfinished() == 0
                    });
                    under_soft_limit(libc::RLIMIT_NOFILE, limit, || {
                        super::bound::owner_lock(&state.join("mappings")).map(drop)
                    })
                })
                .collect();
            std::fs::remove_dir_all(&base).unwrap();
            let full = std::io::Error::from_raw_os_error(libc::EMFILE).to_string();
            let named = format!("state directory: {}: ", state.display());
            let refusals: Vec<_> = seen
                .iter()
                .filter_map(|locked| locked.as_ref().err())
                .collect();
            assert!(
                refusals.iter().all(|refused| !refused.starts_with(RULE)),
                "{seen:#?}"
            );
            assert!(
                refusals
                    .iter()
                    .any(|refused| refused.starts_with(&named) && refused.ends_with(&full)),
                "a lookup of the rule's checks met the limit: {seen:#?}"
            );
            assert_eq!(seen.last(), Some(&Ok(())), "{seen:#?}");
        },
    );
}

#[test]
fn the_owner_lock_refuses_a_supplied_path_through_a_link_under_proc() {
    use std::os::fd::AsRawFd;
    let base = owner_lock_scratch("proc");
    let state = state_dir(&base, 0o700);
    let held = std::fs::File::open(&state).unwrap();
    let through = std::path::PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    assert_eq!(
        through.canonicalize().unwrap(),
        state.canonicalize().unwrap()
    );
    std::os::unix::fs::symlink(&through, base.join("link")).unwrap();
    for (path, read) in [
        (through.join("mappings"), Path::new("/proc")),
        (base.join("link/mappings"), Path::new("/proc")),
    ] {
        assert_eq!(
            super::bound::owner_lock(&path).map(|_| ()),
            Err(format!(
                "state directory: a path that reads no entry under /proc: {read:?}"
            )),
            "{path:?}"
        );
        assert!(!state.join("bind.lock").exists(), "{path:?}: a lock file");
    }
    let lock = super::bound::owner_lock(&state.join("mappings")).unwrap();
    assert_eq!(lock.state_dir(), state.canonicalize().unwrap());
    drop(lock);
    drop(held);
    for file in ["state/mappings", "state/bind.lock", "link"] {
        std::fs::remove_file(base.join(file)).unwrap();
    }
    for dir in [&state, &base] {
        std::fs::remove_dir(dir).unwrap();
    }
}

/// A step of the walk that failed comes ahead of the sorting by the spelling. Under a state directory named
/// through `/proc`, each call of the owner lock's walk is failed in turn, and the refusal names the state
/// directory with the call's error. A lock that sorted by the spelling first would answer its refusal of a
/// path under `/proc` for an entry that no call examined. The run whose every call answers is refused by the
/// rule, at `/proc`.
#[test]
fn the_owner_lock_tells_a_failed_read_ahead_of_a_spelling_under_proc() {
    let through = Path::new("/proc/self/root/kestrike-soak-unread");
    let path = through.join("mappings");
    let cause = std::io::Error::from_raw_os_error(libc::EIO);
    let mut failed = 0;
    for call in 0.. {
        crate::bind::EIO_AFTER.set(Some(call));
        let refused = super::bound::owner_lock(&path).map(|_| ());
        if crate::bind::EIO_AFTER.take().is_some() {
            assert_eq!(
                refused,
                Err(
                    "state directory: a path that reads no entry under /proc: \"/proc\"".to_owned()
                ),
                "every call answered"
            );
            break;
        }
        assert_eq!(
            refused,
            Err(format!("state directory: {through:?}: {cause}")),
            "call {call}"
        );
        failed += 1;
    }
    // The walk opens `/` and `/proc`, and reads the metadata and the type of each.
    assert_eq!(failed, 6, "the calls of the walk ahead of its refusal");
}

#[test]
fn the_owner_lock_refuses_a_supplied_path_through_a_proc_mount_at_another_path() {
    through_a_proc_mount(&owner_lock_scratch("proc-mount"));
}

#[test]
fn the_owner_lock_refuses_a_path_through_a_proc_mount_under_a_home_behind_a_link() {
    let outer = owner_lock_scratch("linked-home");
    let real = outer.join("re\\al\thome");
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&real)
        .unwrap();
    std::os::unix::fs::symlink(&real, outer.join("home")).unwrap();
    let base = owner_lock_scratch_in(&outer.join("home"), "proc-mount");
    assert!(base.starts_with(&real), "{base:?}");
    through_a_proc_mount(&base);
    std::fs::remove_dir_all(&outer).unwrap();
}

thread_local! {
    /// The directory at or below which [`proc_below_the_mount`] reports each descriptor as procfs.
    static PROC_MOUNT: RefCell<Option<std::path::PathBuf>> = const { RefCell::new(None) };
}

fn proc_below_the_mount(
    held: std::os::fd::BorrowedFd<'_>,
) -> std::io::Result<crate::bind::local_fs::Magic> {
    use std::os::fd::AsRawFd;
    let at = std::fs::read_link(format!("/proc/self/fd/{}", held.as_raw_fd()))?;
    let below =
        PROC_MOUNT.with_borrow(|mount| mount.as_ref().is_some_and(|mount| at.starts_with(mount)));
    match below {
        true => Ok(libc::PROC_SUPER_MAGIC),
        false => crate::bind::local_fs::type_of(held),
    }
}

/// Removes `base` at its end.
fn through_a_proc_mount(base: &Path) {
    let state = state_dir(base, 0o700);
    let mount = base.join("else where");
    crate::bind::fixture::owner_dir(mount.join("self/fd")).unwrap();
    PROC_MOUNT.set(Some(mount.clone()));
    let through = mount.join("self/fd/7");
    std::os::unix::fs::symlink(&state, &through).unwrap();
    std::os::unix::fs::symlink(&through, base.join("link")).unwrap();
    let host = |table: Vec<u8>| {
        let proc = base.join(format!("proc-{}", table.len()));
        std::fs::create_dir_all(proc.join("thread-self")).unwrap();
        std::fs::write(proc.join("thread-self/mountinfo"), table).unwrap();
        Host {
            proc,
            ..Host::system()
        }
    };
    let own = b"25 1 0:24 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw\n";
    let mut row = b"26 25 0:25 / ".to_vec();
    for &byte in std::os::unix::ffi::OsStrExt::as_bytes(mount.as_os_str()) {
        match byte {
            b'\\' | b' ' | b'\t' | b'\n' => row.extend(format!("\\{byte:03o}").bytes()),
            _ => row.push(byte),
        }
    }
    row.extend_from_slice(b" rw,relatime - proc proc rw\n");
    let (plain, mounted) = (host(own.to_vec()), host([&own[..], &row].concat()));
    for (path, read) in [
        (through.join("mappings"), mount.as_path()),
        (base.join("link/mappings"), mount.as_path()),
    ] {
        crate::bind::STAND_IN_TYPE.set(Some(proc_below_the_mount));
        let refused = super::bound::owner_lock_on(&mounted, &path).map(|_| ());
        crate::bind::STAND_IN_TYPE.set(None);
        assert_eq!(
            refused,
            Err(format!(
                "state directory: a path that reads no entry of a proc file system: {read:?}"
            )),
            "{path:?}"
        );
        assert!(!state.join("bind.lock").exists(), "{path:?}: a lock file");
        let lock = super::bound::owner_lock_on(&plain, &path).unwrap();
        assert_eq!(lock.state_dir(), state.canonicalize().unwrap());
        drop(lock);
        std::fs::remove_file(state.join("bind.lock")).unwrap();
    }
    let torn = host(b"27 1 0:26 / /torn\\04 rw - proc proc rw\n".to_vec());
    let refused = super::bound::owner_lock_on(&torn, &state.join("mappings")).map(|_| ());
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.starts_with("state directory: the mount table: ")),
        "{refused:?}"
    );
    assert!(!state.join("bind.lock").exists(), "a lock file");
    let unread = Host {
        proc: base.join("no-table"),
        ..Host::system()
    };
    let refused = super::bound::owner_lock_on(&unread, &state.join("mappings")).map(|_| ());
    let line = format!(
        "state directory: the mount table: the mount table is unreadable: {}: {}",
        unread.proc.join("thread-self/mountinfo").display(),
        std::io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(refused, Err(line), "an absent mount table");
    assert!(!state.join("bind.lock").exists(), "a lock file");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn a_state_directory_the_rule_refuses_holds_no_lock_file_afterwards() {
    use std::os::unix::fs::PermissionsExt;
    for (name, mode) in [("open", 0o755), ("group", 0o750), ("unwritable", 0o500)] {
        let base = owner_lock_scratch(name);
        let state = state_dir(&base, mode);
        assert_eq!(
            super::bound::owner_lock(&state.join("mappings")).map(|_| ()),
            Err(format!("{RULE}: StateDirectory")),
            "{mode:o}"
        );
        assert_eq!(entries(&state), ["mappings"], "{mode:o}");
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_file(state.join("mappings")).unwrap();
        for dir in [&state, &base] {
            std::fs::remove_dir(dir).unwrap();
        }
    }
}

#[test]
fn a_refused_state_directory_below_an_ancestor_closed_to_reading_is_refused_by_the_rule() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if std::fs::metadata("/proc/self").unwrap().uid() == 0 {
        crate::bind::fixture::not_run("root reads a directory of mode 0o300");
        return;
    }
    let base = owner_lock_scratch("unread-ancestor");
    let state = state_dir(&base, 0o755);
    let mode = |mode: u32| {
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o300);
    let listed = std::fs::read_dir(&base)
        .map(drop)
        .map_err(|error| error.kind());
    let refused = super::bound::owner_lock(&state.join("mappings")).map(|_| ());
    crate::bind::CALLS.set(0);
    let overflow = crate::bind::overflow_uid()
        .map(drop)
        .map_err(|error| error.kind());
    let read = crate::bind::CALLS.replace(0);
    let pinned = super::bound::unread(&state).map_err(|error| error.kind());
    let opened = crate::bind::CALLS.replace(0);
    let ancestors = std::fs::canonicalize(&state).map(|state| state.ancestors().count());
    mode(0o700);
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        (listed, refused),
        (
            Err(std::io::ErrorKind::PermissionDenied),
            Err(format!("{RULE}: StateDirectory"))
        ),
        "(a listing of the ancestor, the refusal of a 0755 state directory below it): the refusal's pins of \
         the ancestors are `O_PATH` opens, which need no read permission; an open for reading of the \
         ancestor fails, and the refusal then names that error in the rule's place"
    );
    let beyond = opened
        .checked_sub(read)
        .and_then(|opens| usize::try_from(opens).ok());
    assert_eq!(
        (overflow, pinned, beyond),
        (Ok(()), Ok(()), ancestors.ok()),
        "(the overflow user ID's read, the refusal's read of the state directory's ancestors, the bind \
         module's bounded opens of that read beyond the overflow read's, on this thread). The opens are one \
         for each ancestor of the directory's canonical path by hand, the directory itself and the root \
         among them. The counter holds that module's opens alone, so pins made through the standard \
         library's options leave none. On a GNU target the refusal above shows no such pin, since the flag \
         reaches the kernel there"
    );
}

#[test]
fn the_owner_lock_refuses_a_state_directory_whose_owner_reads_as_the_overflow_user_id() {
    use std::os::unix::fs::MetadataExt;
    let owner = std::fs::metadata("/proc/self").unwrap().uid();
    let base = owner_lock_scratch("overflow");
    let state = state_dir(&base, 0o700);
    let locked = |overflow: u32| {
        let stand_in =
            crate::bind::fixture::StandInOverflow::holding(&base, &format!("{overflow}\n"));
        let locked = super::bound::owner_lock(&state.join("mappings"))
            .map(|lock| lock.state_dir().to_owned());
        drop(stand_in);
        let listed: Vec<String> = entries(&state)
            .into_iter()
            .map(|name| name.into_string().unwrap())
            .collect();
        if state.join("bind.lock").exists() {
            std::fs::remove_file(state.join("bind.lock")).unwrap();
        }
        (locked, listed)
    };
    // The walk refuses the first entry on the way from the root that this user owns.
    let mut above: Vec<&Path> = state.ancestors().collect();
    above.reverse();
    let own = |entry: &&Path| std::fs::symlink_metadata(entry).unwrap().uid() == owner;
    let carrier = above.into_iter().find(own).unwrap();
    assert_eq!(
        [locked(owner), locked(u32::MAX)],
        [
            (
                Err(format!("{RULE}: {carrier:?}")),
                vec!["mappings".to_owned()]
            ),
            (
                Ok(state.clone()),
                vec!["bind.lock".to_owned(), "mappings".to_owned()]
            )
        ],
        "(the lock's state directory, the state directory's entries) with the overflow user ID set to this \
         user, then to one no file carries"
    );
    std::fs::remove_file(state.join("mappings")).unwrap();
    for dir in [&state, &base] {
        std::fs::remove_dir(dir).unwrap();
    }
}

#[test]
fn the_owner_lock_names_the_overflow_user_id_file_it_could_not_read_and_the_error() {
    let base = owner_lock_scratch("no-overflow");
    let state = state_dir(&base, 0o700);
    let absent = base.join("overflowuid");
    let locked = {
        let _stand_in = crate::bind::fixture::StandInOverflow::reading(&absent);
        super::bound::owner_lock(&state.join("mappings")).map(drop)
    };
    let listed = entries(&state);
    std::fs::remove_dir_all(&base).unwrap();
    let cause = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        locked,
        Err(format!(
            "state directory: {}: {}: {cause}",
            state.display(),
            absent.display()
        )),
        "the refusal names the file the overflow user ID is read from and the read's error"
    );
    assert_eq!(listed, ["mappings"], "the refused start made no lock file");
}

#[test]
fn the_owner_lock_names_the_entry_whose_type_read_failed_and_the_error() {
    let base = owner_lock_scratch("unread-type");
    let state = state_dir(&base, 0o700);
    let locked = {
        let _typed = crate::bind::authority_tests::Typed::new(&state, Err(libc::EIO));
        super::bound::owner_lock(&state.join("mappings")).map(drop)
    };
    let listed = entries(&state);
    std::fs::remove_dir_all(&base).unwrap();
    let cause = std::io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        locked,
        Err(format!("state directory: {state:?}: {cause}")),
        "the refusal names the entry and the error of the walk's failed type read"
    );
    assert_eq!(listed, ["mappings"], "the refused start made no lock file");
}

#[test]
fn the_exit_status_is_0_accepted_1_refused_2_for_an_error_and_3_for_a_failed_print_with_their_lines()
 {
    assert_eq!(exit_status(Ok(Judged::Accepted)), (0, None));
    assert_eq!(exit_status(Ok(Judged::Refused)), (1, None));
    assert_eq!(
        exit_status(unprinted("owner lock: held")),
        (2, Some("kestrike-soak: owner lock: held".to_owned()))
    );
    assert_eq!(
        exit_status(undelivered("standard output: broken pipe")),
        (
            3,
            Some("kestrike-soak: standard output: broken pipe".to_owned())
        )
    );
    assert_eq!(
        (
            Unjudged::from("the current CPU"),
            Unjudged::from("mappings: Instance".to_owned())
        ),
        (
            Unjudged::Error("the current CPU".to_owned()),
            Unjudged::Error("mappings: Instance".to_owned())
        ),
        "an error of the mode's composition reads status 2"
    );
}

#[test]
fn the_no_iommu_input_reads_set_only_as_1() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use super::inputs::no_iommu;
    let given = |value| Given { value, given: true };
    assert_eq!(no_iommu(Some(OsStr::new("1"))), given(true));
    for value in [&b""[..], b"0", b"true", b"1 ", b" 1", b"11", b"1\xff"] {
        let read = no_iommu(Some(OsStr::from_bytes(value)));
        assert_eq!(read, given(false), "{}", value.escape_ascii());
    }
    assert_eq!(no_iommu(None), OFF);
}

#[test]
fn the_mode_s_reservation_limits_are_two_registrants_and_two_commands() {
    let limits = limits().unwrap();
    assert_eq!(
        (
            limits.registrants(),
            limits.commands(),
            limits.report_timeout(),
            limits.preempt_timeout()
        ),
        (2, 2, 10, 10)
    );
    assert_eq!(
        limits,
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap()
    );
}

struct Blocked {
    release: std::sync::mpsc::Receiver<()>,
    limit: Duration,
    taken: Arc<Mutex<Vec<u8>>>,
}

impl std::io::Write for Blocked {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let _ = self.release.recv_timeout(self.limit);
        self.taken.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

type Blocking = (Threaded, std::sync::mpsc::Sender<()>, Arc<Mutex<Vec<u8>>>);

fn blocking(bound: Duration, limit: Duration) -> Blocking {
    let (release, held) = std::sync::mpsc::channel();
    let taken = Arc::new(Mutex::new(Vec::new()));
    let blocked = Blocked {
        release: held,
        limit,
        taken: Arc::clone(&taken),
    };
    (Threaded::new(blocked, bound).unwrap(), release, taken)
}

const BOUND: Duration = Duration::from_millis(100);
const LATE: &str = "standard output: the write did not end within 100ms";

struct Lingering {
    write_for: Duration,
    maker: std::thread::ThreadId,
    gate: std::sync::mpsc::Receiver<()>,
    closing: Arc<Mutex<Option<String>>>,
    closed: Arc<AtomicBool>,
}

impl std::io::Write for Lingering {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        std::thread::sleep(self.write_for);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Lingering {
    fn drop(&mut self) {
        let thread = std::thread::current();
        *self.closing.lock().unwrap() = Some(thread.name().unwrap_or("unnamed").to_owned());
        if thread.id() != self.maker {
            let _ = self.gate.recv();
        }
        self.closed.store(true, Ordering::SeqCst);
    }
}

pub(super) type Lingered = (
    Threaded,
    std::sync::mpsc::Sender<()>,
    Arc<Mutex<Option<String>>>,
    Arc<AtomicBool>,
);

pub(super) fn lingering(write_for: Duration) -> Lingered {
    let (release, gate) = std::sync::mpsc::channel();
    let closing = Arc::new(Mutex::new(None));
    let closed = Arc::new(AtomicBool::new(false));
    let writer = Lingering {
        write_for,
        maker: std::thread::current().id(),
        gate,
        closing: Arc::clone(&closing),
        closed: Arc::clone(&closed),
    };
    (
        Threaded::new(writer, BOUND).unwrap(),
        release,
        closing,
        closed,
    )
}

pub(super) fn until(what: &str, reached: impl Fn() -> bool) {
    let waiting = Instant::now();
    while !reached() {
        assert!(waiting.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::yield_now();
    }
}

#[test]
fn a_close_of_the_output_that_blocks_runs_on_the_writer_thread_and_the_step_still_stops_and_tears_down()
 {
    child(
        "a_close_of_the_output_that_blocks_runs_on_the_writer_thread_and_the_step_still_stops_and_tears_down",
        || {
            let writer = Some("soak-output".to_owned());
            let (mut out, release, closing, closed) = lingering(BOUND * 3);
            let (began, ended) = (Arc::clone(&closing), Arc::clone(&closed));
            let late = hooked(0, Live::Recorded, "0000:5c:1c.0", &mut out, || {
                on_detach(Box::new(move || {
                    until("the close never began", || began.lock().unwrap().is_some());
                    assert!(
                        !ended.load(Ordering::SeqCst),
                        "the close ended ahead of the detach"
                    );
                }));
            });
            assert_eq!(late.printed, undelivered(LATE));
            assert_eq!(late.calls.last(), Some(&Call::Detach), "{:?}", late.calls);
            assert_eq!(late.log, TORN);
            assert_eq!(
                exit_status(late.outcome),
                (3, Some(format!("kestrike-soak: {LATE}")))
            );
            assert_eq!(*closing.lock().unwrap(), writer);
            assert!(
                !closed.load(Ordering::SeqCst),
                "the stop and the teardown ran while the close was held"
            );
            drop(release);
            until("the close never ended", || closed.load(Ordering::SeqCst));
            drop(out);

            let (mut out, release, closing, closed) = lingering(Duration::ZERO);
            let delivered = run(0, Live::Recorded, "0000:5c:1c.1", &mut out);
            assert_eq!(delivered.printed, Ok(()));
            assert_eq!(
                delivered.calls.last(),
                Some(&Call::Detach),
                "{:?}",
                delivered.calls
            );
            assert_eq!(delivered.log, TORN);
            assert_eq!(exit_status(delivered.outcome), (0, None));
            assert_eq!(*closing.lock().unwrap(), None);
            let dropping = Instant::now();
            drop(out);
            until("the close never began", || {
                closing.lock().unwrap().is_some()
            });
            assert!(
                dropping.elapsed() < Duration::from_secs(5),
                "the sink's drop waited for the close: {:?}",
                dropping.elapsed()
            );
            assert_eq!(*closing.lock().unwrap(), writer);
            assert!(!closed.load(Ordering::SeqCst));
            drop(release);
            until("the close never ended", || closed.load(Ordering::SeqCst));
        },
    );
}

#[test]
fn a_write_that_blocks_ends_as_an_output_error_at_the_bound_and_the_driver_still_stops() {
    child(
        "a_write_that_blocks_ends_as_an_output_error_at_the_bound_and_the_driver_still_stops",
        || {
            let limit = Duration::from_secs(60);
            let line = (3, Some(format!("kestrike-soak: {LATE}")));
            let (mut out, _attached_release, _) = blocking(BOUND, limit);
            let stepping = Instant::now();
            let attached = run(0, Live::Recorded, "0000:5c:1b.1", &mut out);
            assert_eq!(attached.printed, undelivered(LATE));
            assert!(stepping.elapsed() < limit, "{:?}", stepping.elapsed());
            assert_eq!((attached.judged, attached.armed), (Judged::Accepted, true));
            assert_eq!(
                attached.calls.last(),
                Some(&Call::Detach),
                "{:?}",
                attached.calls
            );
            assert_eq!(exit_status(attached.outcome), line);
            let (mut out, _unsupplied_release, _) = blocking(BOUND, limit);
            let unsupplied = run(2, Live::Recorded, "0000:5c:1b.2", &mut out);
            assert_eq!(unsupplied.printed, undelivered(LATE));
            assert_eq!(
                (unsupplied.judged, unsupplied.armed),
                (Judged::Refused, true)
            );
            assert_eq!(unsupplied.log, TORN);
            assert_eq!(
                unsupplied.calls.last(),
                Some(&Call::Detach),
                "{:?}",
                unsupplied.calls
            );
            assert_eq!(exit_status(unsupplied.outcome), line);
            let (mut out, _coded_release, _) = blocking(BOUND, limit);
            let serial = Live::Serial("vol0fedcba9876543210");
            let coding = Instant::now();
            let coded = run(0, serial, "0000:5c:1b.5", &mut out);
            assert_eq!(coded.printed, undelivered(LATE));
            assert!(coding.elapsed() < limit, "{:?}", coding.elapsed());
            assert_eq!(coded.judged, Judged::Refused);
            assert_eq!(coded.log, TORN);
            assert_eq!(coded.calls.last(), Some(&Call::Detach), "{:?}", coded.calls);
            assert_eq!(exit_status(coded.outcome), line);
            let setup = recorded_attach(0, Live::DetachRefused, "0000:5c:1b.3");
            let mappings = setup.lock.mappings().unwrap();
            let provenance = Provenance {
                instance: &mappings.instance,
                boot: &mappings.boot,
            };
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let (registration, _) = registration_tests::registered_counted(&env, &arena);
            let (mut out, _failed_release, _) = blocking(BOUND, limit);
            let stepped = step::<Scripted>(
                setup.host(),
                &setup.lock,
                registration,
                provenance,
                (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                limits().unwrap(),
                &mut out,
                reserved,
            );
            assert_eq!(
                stepped.err(),
                Some(Unjudged::Undelivered(format!(
                    "{LATE}; the controller stayed attached"
                )))
            );
            assert_eq!(calls().last(), Some(&Call::Detach));
        },
    );
}

#[test]
fn a_write_that_ends_late_inside_the_bound_prints_the_whole_record_once() {
    let record = format!("{}\n", "r".repeat(9000));
    let (mut out, release, taken) = blocking(Duration::from_secs(20), Duration::from_secs(20));
    let releasing = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        drop(release);
    });
    assert_eq!(
        out.print(record.clone()).map_err(|error| error.kind()),
        Ok(())
    );
    releasing.join().unwrap();
    assert_eq!(*taken.lock().unwrap(), record.as_bytes());
    let mut closed = Threaded::new(Closed, Duration::from_secs(20)).unwrap();
    assert_eq!(
        closed.print(record.clone()).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::BrokenPipe)
    );
    let mut unflushed = Threaded::new(Unflushed(Vec::new()), Duration::from_secs(20)).unwrap();
    assert_eq!(
        unflushed.print(record).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::StorageFull)
    );
}

/// Sets `SIGXFSZ` to its default action, unblocks it on the calling thread, and lowers the soft file size limit to
/// zero bytes, so a write of one byte to a regular file raises the signal.
fn cap_file_size() {
    let signal = crate::net::serving::only(libc::SIGXFSZ);
    let mut limit = MaybeUninit::<libc::rlimit>::zeroed();
    // SAFETY: `SIG_DFL` installs no handler. `signal` is an initialized set and a null old mask is valid. `limit` is
    // writable storage for one `rlimit`, which `getrlimit` fills before `assume_init` reads it, and `setrlimit`
    // reads the lowered copy.
    unsafe {
        assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_DFL), libc::SIG_ERR);
        let unblocked = libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut());
        assert_eq!(unblocked, 0);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, limit.as_mut_ptr()), 0);
        let mut limit = limit.assume_init();
        limit.rlim_cur = 0;
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
    }
}

const CAPPED_CHILD: &str = "soak::acceptance_tests::a_capped_notice_child";
const CAPPED_DIR: &str = "KESTRIKE_CAPPED_NOTICE_DIR";
const UNCAPPED: &str = "KESTRIKE_UNCAPPED_NOTICE";
const CAPPED_BDF: &str = "0000:5d:06.0";
const EXPIRED: &str = "the deadline expired";

#[test]
fn a_capped_notice_child() {
    use std::os::fd::AsRawFd;
    if !crate::exact_child::is_child(CAPPED_CHILD) {
        return;
    }
    crate::exact_child::report(&crate::exact_child::entered(CAPPED_CHILD));
    let dir = std::env::var_os(CAPPED_DIR).expect("the parent names the directory");
    let dir = Path::new(&dir);
    let _custody = DeviceLock::acquire(dir, CAPPED_BDF).unwrap();
    let notices = std::fs::File::create(dir.join("notices")).unwrap();
    // SAFETY: `notices` is a live descriptor, and this child process reserves descriptor 2 for the redirection.
    assert_eq!(unsafe { libc::dup2(notices.as_raw_fd(), 2) }, 2);
    if std::env::var_os(UNCAPPED).is_none_or(|mode| mode != "1") {
        cap_file_size();
    }
    let watchdog = parking_watchdog(Duration::from_millis(20), EXPIRED).unwrap();
    let expiring = Instant::now();
    while !watchdog.expired() {
        assert!(expiring.elapsed() < SETTLED, "the deadline passed");
        std::thread::sleep(Duration::from_millis(1));
    }
    crate::exact_child::report(EXPIRED);
    drop(watchdog);
    crate::exact_child::report("the drop returned");
}

#[test]
fn a_notice_past_the_file_size_limit_leaves_the_parked_process_alive_with_its_custody() {
    let notice = format!(
        "kestrike: {EXPIRED}; custody stays held until the host is contained\n\
         kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n"
    );
    for (capped, written) in [(true, String::new()), (false, notice)] {
        let dir = owner_lock_scratch("capped-notice");
        let named = dir.as_os_str();
        let mode = std::ffi::OsStr::new(if capped { "0" } else { "1" });
        let given = [(CAPPED_DIR, named), (UNCAPPED, mode)];
        let mut child = crate::exact_child::ExactChild::spawn(CAPPED_CHILD, &given).unwrap();
        let until = Instant::now() + SETTLED;
        let reports: Vec<String> = (0..2).map_while(|_| child.next_report(until)).collect();
        assert_eq!(
            reports,
            [
                crate::exact_child::entered(CAPPED_CHILD),
                EXPIRED.to_owned()
            ],
            "capped {capped}"
        );
        let writing = Instant::now();
        while !capped && std::fs::read_to_string(dir.join("notices")).unwrap() != written {
            assert!(
                writing.elapsed() < SETTLED,
                "the uncapped child wrote its whole notice"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_secs(1));
        assert!(
            claimed(&dir, CAPPED_BDF),
            "capped {capped}: the parked child holds its device lock"
        );
        let outcome = child.finish(Instant::now() + Duration::from_secs(1));
        assert!(
            matches!(outcome, crate::exact_child::Outcome::Stalled { .. }),
            "capped {capped}: the child stays parked until the supervisor ends it: {outcome:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("notices")).unwrap(),
            written,
            "capped {capped}: the bytes of the notice that the file on descriptor 2 took"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn a_record_past_the_file_size_limit_is_an_output_error_and_the_process_lives() {
    child(
        "a_record_past_the_file_size_limit_is_an_output_error_and_the_process_lives",
        || {
            let path = owner_lock_scratch("capped-record").join("record");
            let file = std::fs::File::create(&path).unwrap();
            cap_file_size();
            let mut out = Threaded::new(Descriptor::new(file), SETTLED).unwrap();
            let refused = printed(&mut out, &"record").unwrap_err();
            assert!(
                text(&refused).starts_with("standard output: File too large"),
                "{refused:?}"
            );
            assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        },
    );
}

/// The child starts with `SIGXFSZ` at its default action and unblocked, the soft file size limit at zero and
/// descriptor 2 on a regular file, so one byte written there ends the process. The mode refuses a path that names
/// no mappings file, its first refusal behind its block of the signal, and the block stays on the calling thread.
/// The step that thread then runs reaches the stop's admin
/// poll, a native call that writes to descriptor 2 with the controller attached and the device lock held. The
/// write fails with `EFBIG`, the watchdog workers started behind the block hold it too, and the step goes on to
/// detach its driver and release the lock.
#[test]
fn a_native_call_s_write_past_the_file_size_limit_fails_on_the_mode_s_owner_thread_and_the_step_stops_its_driver()
 {
    child(
        "a_native_call_s_write_past_the_file_size_limit_fails_on_the_mode_s_owner_thread_and_the_step_stops_its_driver",
        || {
            use std::os::fd::AsFd;
            const BDF: &str = "0000:5d:07.0";
            let setup = recorded_attach(0, Live::Recorded, BDF);
            let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
            let log = owner_lock_scratch("capped-native-log").join("log");
            let file = std::fs::File::create(&log).unwrap();
            let wrote = std::rc::Rc::new(std::cell::Cell::new(None));
            let (writing, probed) = (wrote.clone(), locks.clone());
            let (refused, outcome) = crate::exact_child::on_standard_error(file.as_fd(), || {
                cap_file_size();
                let before = tasks();
                let refused =
                    super::acceptance::device_acceptance(&setup.state.join("sibling"), OFF);
                Scripted::on_admin_poll(Box::new(move || {
                    // SAFETY: the byte at the pointer is readable through the call.
                    let written = unsafe { libc::write(2, b"x".as_ptr().cast(), 1) };
                    let errno = std::io::Error::last_os_error().raw_os_error();
                    let started: Vec<bool> = tasks()
                        .difference(&before)
                        .filter_map(|task| blocks(task, libc::SIGXFSZ))
                        .collect();
                    let held = (claimed(&probed, BDF), scripted_attached(BDF));
                    writing.set(Some((written, errno, held, started)));
                }));
                let mappings = setup.lock.mappings().unwrap();
                let provenance = Provenance {
                    instance: &mappings.instance,
                    boot: &mappings.boot,
                };
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    (Named::of(mappings.nvme.as_ref().unwrap()).unwrap(), None),
                    limits().unwrap(),
                    &mut Vec::new(),
                    reserved,
                );
                (
                    refused,
                    stepped.map(|stepped| ended(env, arena, stepped).outcome),
                )
            })
            .unwrap();
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|error| text(error).starts_with("a mappings path")),
                "the mode refused the path at its owner lock: {refused:?}"
            );
            let (written, errno, held, started) =
                wrote.take().expect("the stop's admin poll ran its hook");
            assert_eq!(
                (written, errno),
                (-1, Some(libc::EFBIG)),
                "the native call's write to descriptor 2"
            );
            assert_eq!(
                held,
                (true, true),
                "the write ran with the device lock held and the controller attached"
            );
            assert!(
                started.len() >= 2 && started.iter().all(|&blocked| blocked),
                "the stop's and the teardown's workers block the signal: {started:?}"
            );
            assert_eq!(outcome, Ok(Ok(Judged::Accepted)));
            assert_eq!(calls().last(), Some(&Call::Detach));
            assert!(!scripted_attached(BDF), "the step detached its driver");
            let released = device_acquired_once_free(&locks, BDF);
            assert_eq!(
                released.map(drop).map_err(|error| error.kind()),
                Ok(()),
                "the step released the lock"
            );
            assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
        },
    );
}

#[test]
fn a_notice_past_the_file_size_limit_fails_on_the_soak_run_s_owner_thread_and_the_process_lives() {
    child(
        "a_notice_past_the_file_size_limit_fails_on_the_soak_run_s_owner_thread_and_the_process_lives",
        || {
            use std::os::fd::AsFd;
            let scratch = owner_lock_scratch("capped-soak-notice");
            let log = scratch.join("log");
            let file = std::fs::File::create(&log).unwrap();
            let (refused, blocked, concluded) =
                crate::exact_child::on_standard_error(file.as_fd(), || {
                    cap_file_size();
                    let sibling = scratch.join("sibling");
                    let refused = soak_bound(&sibling, SMOKE, SMOKE_BOUND, |_| {
                        Err("the case opens no receipt".to_owned())
                    });
                    let me = std::fs::read_link("/proc/thread-self").unwrap();
                    let me = me.file_name().expect("the thread-self link names its task");
                    let blocked = blocks(me, libc::SIGXFSZ);
                    let failure = Some(super::SoakFailure::Inconclusive);
                    let concluded = conclude(Ok(failure), Err("drain: blocked".to_owned()));
                    (refused.map(|_| ()), blocked, concluded)
                })
                .unwrap();
            assert!(refused.is_err(), "the run refused: {refused:?}");
            assert_eq!(
                blocked,
                Some(true),
                "the refused run leaves the signal blocked on its thread"
            );
            assert_eq!(
                concluded,
                Ok(Some(super::SoakFailure::Inconclusive)),
                "the notice's refused write leaves the run's result"
            );
            assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
        },
    );
}

/// Takes `left` bytes over its writes, then refuses every write.
struct Partial {
    left: usize,
    cap: usize,
    taken: Option<Arc<Mutex<Vec<u8>>>>,
}

impl std::io::Write for Partial {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        let taken = bytes.len().min(self.left).min(self.cap);
        self.left -= taken;
        if let Some(captured) = &self.taken {
            captured.lock().unwrap().extend_from_slice(&bytes[..taken]);
        }
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The step's claim stands ahead of its environment, whose initialization is given the recorded address. Another
/// device took that address: the claim refuses under the device lock with the pair the host read, the step's
/// refusal is printed as a refused attach's is, and the step ends refused with no native call, so no environment
/// was initialized and nothing connected; the device lock is free behind it. With the recorded pair at the
/// address the claim is taken, prints nothing, and holds the device lock for the step's attach.
#[test]
fn the_step_s_claim_ends_the_step_refused_ahead_of_its_environment_where_another_device_took_the_address()
 {
    use super::acceptance::claimed;
    use crate::storage::device::DeviceClaim;
    const BDF: &str = "0000:5c:1f.4";
    child(
        "the_step_s_claim_ends_the_step_refused_ahead_of_its_environment_where_another_device_took_the_address",
        || {
            let setup = recorded_attach(0, Live::Recorded, BDF);
            let Recorded {
                instance,
                boot,
                nvme,
                ..
            } = recorded(setup.host(), &setup.lock).unwrap();
            let provenance = Provenance {
                instance: &instance,
                boot: &boot,
            };
            let device = Named::of(&nvme).unwrap();
            let stamp = |device: u16| {
                let file = setup.host().pci(BDF).join("device");
                std::fs::write(file, format!("{device:#06x}\n")).unwrap();
            };
            stamp(0x0011);
            let mut out = Watched::default();
            let ended = claimed(setup.host(), provenance, device, &mut out).err();
            assert_eq!(ended, Some(Ok(Judged::Refused)));
            let (text, at_flush) = out.flushed.expect("the refusal was printed and flushed");
            assert!(
                text.ends_with(
                    "verdict=refused reason=SpdkAttachError::Identity part=pci read=1d0f:0011\n"
                ),
                "{text}"
            );
            assert!(
                at_flush.is_empty() && calls().is_empty(),
                "the refusal precedes every native call: {:?}",
                calls()
            );
            let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
            assert!(
                device_acquired_once_free(&locks, BDF).is_ok(),
                "the refusal released the device lock"
            );
            let unprinted = claimed(setup.host(), provenance, device, &mut Closed).err();
            assert!(
                matches!(unprinted, Some(Err(Unjudged::Undelivered(_)))),
                "a refusal whose print fails ends the step undelivered: {unprinted:?}"
            );
            assert_eq!(
                unprinted.map(|ended| exit_status(ended).0),
                Some(3),
                "the exit status of an undelivered record"
            );
            assert!(
                device_acquired_once_free(&locks, BDF).is_ok(),
                "the refusal whose print failed released the device lock"
            );
            stamp(nvme.pci.1);
            let shows = |mark: &str| {
                let file = setup.host().pci(BDF).join(crate::bind::INSTANCE_MARK);
                std::fs::write(file, mark).unwrap();
            };
            let marked = device.marked(Some(crate::bind::InstanceMark::of(41)));
            shows("7\n");
            let mut out = Watched::default();
            let ended = claimed(setup.host(), provenance, marked, &mut out).err();
            assert_eq!(ended, Some(Ok(Judged::Refused)));
            let (text, at_flush) = out.flushed.expect("the refusal was printed and flushed");
            assert!(
                text.ends_with("verdict=refused reason=SpdkAttachError::Identity part=instance\n"),
                "{text}"
            );
            assert!(
                at_flush.is_empty() && calls().is_empty(),
                "the refusal of another mark precedes every native call: {:?}",
                calls()
            );
            assert!(
                device_acquired_once_free(&locks, BDF).is_ok(),
                "the refusal of another mark released the device lock"
            );
            shows("41\n");
            let own = claimed(setup.host(), provenance, marked, &mut Watched::default());
            assert!(own.is_ok(), "the function of the recorded mark is claimed");
            drop(own);
            shows("7\n");
            let mut out = Watched::default();
            let claim = claimed(setup.host(), provenance, device, &mut out);
            assert!(claim.is_ok(), "the recorded pair is claimed");
            assert!(out.bytes.is_empty(), "a claim that is taken prints nothing");
            assert!(
                matches!(
                    DeviceClaim::acquire(setup.host(), &nvme),
                    Err(SpdkAttachError::DeviceLock(_))
                ),
                "the step holds the device lock for its attach"
            );
        },
    );
}

#[test]
fn the_mode_over_a_marked_record_ends_refused_at_its_claim_where_another_volume_took_the_address() {
    use super::acceptance::claimed;
    const BDF: &str = "0000:5c:1f.6";
    child(
        "the_mode_over_a_marked_record_ends_refused_at_its_claim_where_another_volume_took_the_address",
        || {
            let setup = recorded_attach(0, Live::Recorded, BDF);
            let recorded = Some(crate::bind::InstanceMark::of(41));
            let mut file = setup.lock.mappings().unwrap();
            file.marks.nvme = recorded;
            file.write(&setup.state.join("mappings")).unwrap();
            let shows = |mark: &str| {
                let file = setup.host().pci(BDF).join(crate::bind::INSTANCE_MARK);
                std::fs::write(file, mark).unwrap();
            };
            let dir = crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-mark", 0o700);
            let report = std::fs::File::create(dir.join("out")).unwrap();
            shows("7\n");
            // The mode ends at its claim, ahead of its check and of its environment: a read of the posture fails
            // the case, and the process's one environment start is held, so a mode that went on would end with that
            // stage's refusal.
            let start = Environment::reserve()
                .expect("the process's environment start is unspent ahead of the mode");
            let ended = on_standard_output(&report, || {
                ordered(
                    setup.host(),
                    OFF,
                    || Ok::<_, String>(&setup.lock),
                    |lock, provenance, device, out| {
                        let host = setup.host();
                        let observed = || -> DmaObserved {
                            panic!("a mode that ends at its claim reads no posture")
                        };
                        super::acceptance::opened(
                            host, lock, provenance, device, OFF.value, observed, out,
                        )
                    },
                )
            });
            drop(start);
            assert_eq!(ended, Ok(Judged::Refused), "the mode ends at its claim");
            let printed = std::fs::read_to_string(dir.join("out")).unwrap();
            assert!(
                printed
                    .ends_with("verdict=refused reason=SpdkAttachError::Identity part=instance\n"),
                "the refusal of another mark is printed: {printed}"
            );
            let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
            assert!(
                device_acquired_once_free(&locks, BDF).is_ok(),
                "the refusal released the device lock"
            );
            shows("41\n");
            let own = ordered(
                setup.host(),
                OFF,
                || Ok::<_, String>(&setup.lock),
                |_, provenance, device, out| {
                    assert_eq!(device.mark(), recorded, "the open's device");
                    let claim = claimed(setup.host(), provenance, device, out);
                    assert!(
                        claim.is_ok(),
                        "the function of the recorded mark is claimed"
                    );
                    Ok(Judged::Accepted)
                },
            );
            assert_eq!(own, Ok(Judged::Accepted));
            std::fs::remove_dir_all(&dir).unwrap();
        },
    );
}

#[test]
fn the_mode_prints_its_inputs_in_force_on_standard_error_ahead_of_a_claim_that_refuses() {
    const BDF: &str = "0000:5c:1f.5";
    child(
        "the_mode_prints_its_inputs_in_force_on_standard_error_ahead_of_a_claim_that_refuses",
        || {
            use std::os::fd::AsFd;
            let setup = recorded_attach(0, Live::Recorded, BDF);
            std::fs::write(setup.host().pci(BDF).join("device"), "0x0011\n").unwrap();
            let dir = crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-inputs", 0o700);
            let log = dir.join("standard-error");
            let file = std::fs::File::create(&log).unwrap();
            let report = std::fs::File::create(dir.join("out")).unwrap();
            let on = Given {
                value: true,
                given: true,
            };
            let line = "kestrike-soak: inputs in force: mode acceptance; KESTRIKE_ALLOW_NO_IOMMU=on (given)\n";
            let reads = std::cell::Cell::new(0);
            let mode = |state: std::path::PathBuf| {
                crate::exact_child::on_standard_error(file.as_fd(), || {
                    on_standard_output(&report, || {
                        ordered(
                            setup.host(),
                            on,
                            || match state.exists() {
                                true => Ok(&setup.lock),
                                false => Err("owner lock: absent".to_owned()),
                            },
                            |lock, provenance, device, out| {
                                assert_eq!(std::fs::read_to_string(&log).unwrap(), line);
                                let host = setup.host();
                                // No policy admits an address mode for an IOMMU class that cannot be read, so a
                                // mode that held its policy to the posture ahead of its claim would end on the
                                // posture's line.
                                let observed = || {
                                    reads.set(reads.get() + 1);
                                    DmaObserved {
                                        guest_iommu: None,
                                        vfio_no_iommu: Some(false),
                                        movable: None,
                                    }
                                };
                                super::acceptance::opened(
                                    host, lock, provenance, device, on.value, observed, out,
                                )
                            },
                        )
                    })
                })
            };
            assert_eq!(
                mode(setup.state.join("absent")).ok(),
                Some(Err(Unjudged::Error("owner lock: absent".to_owned())))
            );
            assert_eq!(
                std::fs::read_to_string(&log).unwrap(),
                "",
                "a mode refused at its lock states no inputs"
            );
            assert_eq!(
                mode(setup.state.clone()).ok(),
                Some(Ok(Judged::Refused)),
                "the mode ends at its claim"
            );
            assert_eq!(
                reads.get(),
                0,
                "a mode that ends at its claim reads no posture"
            );
            assert_eq!(std::fs::read_to_string(&log).unwrap(), line);
            let printed = std::fs::read_to_string(dir.join("out")).unwrap();
            assert!(
                printed.contains("verdict=refused"),
                "the refused claim is printed: {printed}"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        },
    );
}

/// The mode holds its DMA policy to the host's posture behind its claim and ahead of its arena. In the first row
/// the host shows no guest IOMMU and VFIO in no-IOMMU mode under the policy that allows no host without an IOMMU;
/// in the second the IOMMU class cannot be read under the policy that allows one. The registration's rule admits
/// neither address mode for either row, so the mode ends with the line of that posture, which names the row's
/// policy and both readings as the row set them, behind one read. The read finds the device lock held, so it
/// stands behind the mode's claim. No record is printed, and the device lock is free behind the end.
///
/// The case holds the process's one environment start across the mode, so no initialization can be entered: a
/// mode that went on to its environment would end with that stage's refusal. The mode's arena has no stand-in.
/// The returned line separates the two orders only where the arena was asked ahead of the check and failed, as
/// it does on a host with no hugepages; on a host whose arena stands the case does not separate a check placed
/// behind the arena.
///
/// A premise stands ahead of the rows: the child's thread may use a CPU below the native environment's limit on a
/// core's number. The mode asks for such a CPU behind its claim and ahead of its check, and a thread with none
/// ends there in every row, with no read of the posture, which the case does not take for an end of a row.
///
/// In the third row the policy admits the posture: no guest IOMMU with VFIO in no-IOMMU mode, under the policy
/// that allows such a host. The mode goes on past its check, behind one read. It ends at its arena on a host
/// whose arena fails, as on one with no hugepages, and at its environment, whose one start the case holds, on a
/// host whose arena stands. The row shows that the mode went on past the check and no more: the stages behind
/// the check have no stand-in.
///
/// In the fourth row the policy allows the posture, and the reading shows a road on which the kernel moves a huge
/// page. The mode ends at its check on the registration's own line for such a host, behind the same one read:
/// the check holds FRAME-HELD to the seam's reading. A mode that read the host itself for that rule would pass it
/// on a host that shows no such road, and end on the posture's line, since the rule of the address modes refuses
/// a reading that holds a road.
#[test]
fn the_mode_ends_ahead_of_its_arena_where_its_policy_admits_no_address_mode_for_the_host_s_posture()
{
    const BDF: &str = "0000:5c:1f.6";
    child(
        "the_mode_ends_ahead_of_its_arena_where_its_policy_admits_no_address_mode_for_the_host_s_posture",
        || {
            let setup = recorded_attach(0, Live::Recorded, BDF);
            let Recorded {
                instance,
                boot,
                nvme,
                mark,
            } = recorded(setup.host(), &setup.lock).unwrap();
            let provenance = Provenance {
                instance: &instance,
                boot: &boot,
            };
            let device = Named::of(&nvme).unwrap().marked(mark);
            let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
            let allowed = crate::storage::CpuSet::current()
                .expect("premise: the child's affinity mask reads");
            let limit = spdk_sys::RTE_MAX_LCORE as usize;
            assert!(
                allowed.cpus().any(|cpu| cpu < limit),
                "premise: the child's thread may use a CPU below {limit}, the native environment's limit on a \
                 core's number: the mode asks for one ahead of its check, and ends there without one"
            );
            let physical = DmaObserved {
                guest_iommu: Some(false),
                vfio_no_iommu: Some(true),
                movable: None,
            };
            let rows = [
                (
                    false,
                    physical,
                    Some(
                        "DMA policy: DmaPolicy { allow_no_iommu: false } admits no address mode for \
                         DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: None }",
                    ),
                ),
                (
                    true,
                    DmaObserved {
                        guest_iommu: None,
                        vfio_no_iommu: Some(false),
                        movable: None,
                    },
                    Some(
                        "DMA policy: DmaPolicy { allow_no_iommu: true } admits no address mode for \
                         DmaObserved { guest_iommu: None, vfio_no_iommu: Some(false), movable: None }",
                    ),
                ),
                (true, physical, None),
                (
                    true,
                    DmaObserved {
                        movable: Some(OpenRoads(
                            OpenRoad::ContiguousMemory { bytes: 128 << 20 },
                            None,
                        )),
                        ..physical
                    },
                    Some(
                        "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a \
                         device addresses: CmaTotal: 131072 kB: take numa_cma= off the kernel's command line, add \
                         cma=0 there and boot the host",
                    ),
                ),
            ];
            let iommu = DmaObserved {
                guest_iommu: Some(true),
                vfio_no_iommu: Some(false),
                movable: None,
            };
            let marked = super::bound_tests::marked_tests::MARKED;
            let rows = rows.map(|row| (row, false)).into_iter().chain([
                ((true, physical, Some(marked)), true),
                ((true, iommu, None), true),
            ]);
            for ((allow_no_iommu, shown, line), marked) in rows {
                let laid = marked.then(|| setup.lock.lay_boot_mark(&boot).unwrap());
                let row = format!("{shown:?} under allow_no_iommu={allow_no_iommu}");
                let reads = std::cell::Cell::new(0);
                let observed = || {
                    reads.set(reads.get() + 1);
                    assert!(
                        claimed(&locks, BDF),
                        "{row}: the mode reads the posture under its device claim"
                    );
                    shown
                };
                let mut out = Watched::default();
                let _start = Environment::reserve()
                    .expect("the process's environment start is unspent ahead of the mode");
                let ended = super::acceptance::opened(
                    setup.host(),
                    &setup.lock,
                    provenance,
                    device,
                    allow_no_iommu,
                    observed,
                    &mut out,
                );
                match line {
                    Some(line) => assert_eq!(
                        ended,
                        unprinted(&super::bound_tests::refusal_of(line, allow_no_iommu)),
                        "the mode ends with the posture's line"
                    ),
                    None => assert!(
                        matches!(
                            &ended,
                            Err(Unjudged::Error(stage))
                                if stage.starts_with("arena: ")
                                    || stage.starts_with("the start's directory under the hugepage pool ")
                                    || stage.starts_with("the hugepage pool ")
                                    || stage.starts_with("environment: AlreadyInitialized")
                        ),
                        "{row}: the mode goes on past its check to its arena or its environment: {ended:?}"
                    ),
                }
                assert_eq!(reads.get(), 1, "{row}: the mode reads the posture once");
                let mark = setup.state.join(crate::bind::BOOT_MARK_NAME);
                assert_eq!(mark.exists(), marked, "{row}: the mark behind the end");
                if let Some(laid) = laid {
                    setup.lock.lift_boot_mark(laid).unwrap();
                }
                assert_eq!(
                    exit_status(ended).0,
                    2,
                    "{row}: the exit status of an error"
                );
                assert!(
                    out.bytes.is_empty() && out.flushed.is_none(),
                    "{row}: the mode printed {:?}",
                    String::from_utf8_lossy(&out.bytes)
                );
                let released = device_acquired_once_free(&locks, BDF);
                assert_eq!(
                    released.map(drop).map_err(|error| error.kind()),
                    Ok(()),
                    "{row}: the end released the device lock"
                );
            }
        },
    );
}

#[test]
fn a_startup_log_whose_reader_has_stopped_is_dropped_at_its_bound_and_the_startup_s_result_returns()
{
    use std::os::fd::AsFd;

    use super::bound::started_within as started;
    use super::output_tests::{FILL, drained, filled, pipe};
    const BOUND: Duration = Duration::from_millis(100);
    const SLACK: Duration = Duration::from_secs(5);
    const LOG: &str = "EAL: a line of the startup\nEAL: its last line\n";
    let (reader, writer, fill) = filled(0);
    let (ended, heard) = std::sync::mpsc::channel();
    let startup = std::thread::spawn(move || {
        let starting = Instant::now();
        let initialized = started(writer.as_fd(), BOUND, |log| {
            log.push_str(LOG);
            Ok::<_, String>("the startup's result")
        });
        let _ = ended.send((initialized, starting.elapsed()));
    });
    let Ok((initialized, took)) = heard.recv_timeout(SLACK) else {
        // Closing the last read end wakes a writer blocked on the full pipe.
        drop(reader);
        let _ = startup.join();
        panic!("the startup's log waited on its reader past {SLACK:?}, with a bound of {BOUND:?}");
    };
    startup.join().unwrap();
    assert_eq!(initialized, Ok("the startup's result"));
    assert!(
        took >= BOUND,
        "the log's write ended {took:?} into a bound of {BOUND:?}"
    );
    assert_eq!(
        drained(reader),
        vec![FILL; fill],
        "no byte of the log lands behind its bound"
    );
    let (reader, writer) = pipe();
    let failed = started(writer.as_fd(), SLACK, |log| {
        log.push_str(LOG);
        Err::<(), _>("the startup's error")
    });
    assert_eq!(failed, Err("the startup's error"));
    let unended = started(writer.as_fd(), SLACK, |log| {
        log.push_str("a log with no line feed");
        Ok::<_, String>(())
    });
    let silent = started(writer.as_fd(), SLACK, |_| Ok::<_, String>(()));
    assert_eq!((unended, silent), (Ok(()), Ok(())));
    drop(writer);
    assert_eq!(
        String::from_utf8(drained(reader)).unwrap(),
        format!("{LOG}a log with no line feed\n"),
        "a live reader takes each log whole, and an empty log writes nothing"
    );
    let lines = format!("{}\n", "l".repeat(libc::PIPE_BUF - 1)).repeat(4);
    let (reader, writer) = pipe();
    super::output::AHEAD.set(Some(Box::new(|attempt| {
        if attempt == super::output::Attempt::Part {
            std::thread::sleep(BOUND / 2);
        }
        Ok(())
    })));
    let slowed = started(writer.as_fd(), BOUND, |log| {
        log.push_str(&lines);
        Ok::<_, String>("the startup's result")
    });
    assert_eq!(slowed, Ok("the startup's result"));
    drop(writer);
    let landed = drained(reader);
    assert!(
        landed.len() < lines.len() && lines.as_bytes().starts_with(&landed),
        "{} of {} bytes landed: the log's lines share one bound, which two parts held for half of it each use up",
        landed.len(),
        lines.len()
    );
}

#[test]
fn a_writer_that_fails_behind_any_part_of_the_record_ends_the_print_with_status_3() {
    let record = "device kind=ebs serial=vol0 volume=vol-0 verdict=refused reason=SpdkAttachError::Identity part=serial read=\"vol1\"";
    let line = (
        3,
        Some("kestrike-soak: standard output: no storage space".to_owned()),
    );
    for left in 0..=record.len() {
        let mut out = Threaded::new(
            Partial {
                left,
                cap: usize::MAX,
                taken: None,
            },
            Duration::from_secs(20),
        )
        .unwrap();
        assert_eq!(
            exit_status(concluding(
                Judged::Refused,
                printed(&mut out, &record),
                |_| Ok(()),
                || Ok(())
            )),
            line,
            "{left}"
        );
    }
    let taken = Arc::default();
    let mut whole = Threaded::new(
        Partial {
            left: record.len() + 1,
            cap: 3,
            taken: Some(Arc::clone(&taken)),
        },
        Duration::from_secs(20),
    )
    .unwrap();
    assert_eq!(printed(&mut whole, &record), Ok(()));
    assert_eq!(*taken.lock().unwrap(), format!("{record}\n").as_bytes());
}

#[test]
fn a_write_that_outlasts_the_bound_ends_the_print_and_lands_the_record_when_its_reader_wakes() {
    let (bound, limit) = (Duration::from_secs(1), Duration::from_secs(20));
    let (mut out, release, taken) = blocking(bound, limit);
    let printing = Instant::now();
    let printed = out.print("record\n".to_owned());
    assert_eq!(
        printed.map_err(|error| (error.kind(), error.to_string())),
        Err((
            std::io::ErrorKind::TimedOut,
            "the write did not end within 1s".to_owned()
        ))
    );
    assert!(
        printing.elapsed() >= bound && printing.elapsed() < limit,
        "{:?}",
        printing.elapsed()
    );
    assert!(taken.lock().unwrap().is_empty());
    let again = out.print("second\n".to_owned());
    assert_eq!(
        again.map_err(|error| error.to_string()),
        Err("an earlier write outlasted its bound".to_owned())
    );
    drop(release);
    let landing = Instant::now();
    while taken.lock().unwrap().is_empty() {
        assert!(
            landing.elapsed() < Duration::from_secs(20),
            "the write never landed"
        );
        std::thread::yield_now();
    }
    assert_eq!(*taken.lock().unwrap(), b"record\n");
}

macro_rules! always_ready {
    ($($writer:ty),*) => {$(
        impl Output for $writer {
            fn ready(&self, _: Instant) -> std::io::Result<bool> {
                Ok(true)
            }
        }
    )*};
}

always_ready!(Blocked, Lingering, Closed, Unflushed, Partial);

#[test]
fn the_mode_s_own_sink_bounds_its_print_by_the_stop_s_patience_of_30_seconds() {
    assert_eq!(output().unwrap().patience(), SMOKE.patience);
    assert_eq!(SMOKE.patience, Duration::from_secs(30));
}

#[test]
fn a_writer_thread_that_cannot_start_returns_the_start_s_error_and_drops_the_writer_on_the_calling_thread()
 {
    child(
        "a_writer_thread_that_cannot_start_returns_the_start_s_error_and_drops_the_writer_on_the_calling_thread",
        || {
            let (release, gate) = std::sync::mpsc::channel();
            let closing = Arc::new(Mutex::new(None));
            let writer = Lingering {
                write_for: Duration::ZERO,
                maker: std::thread::current().id(),
                gate,
                closing: Arc::clone(&closing),
                closed: Arc::default(),
            };
            let refused = under_soft_limit(libc::RLIMIT_NPROC, 1, || {
                match std::thread::Builder::new().spawn(|| ()) {
                    Ok(probe) => {
                        probe.join().unwrap();
                        None
                    }
                    Err(_) => Some(Threaded::new(writer, BOUND).err()),
                }
            });
            let Some(refused) = refused else {
                eprintln!("not run: this process starts a thread under a thread limit of one");
                return;
            };
            assert_eq!(
                refused.map(|error| error.kind()),
                Some(std::io::ErrorKind::WouldBlock),
                "a process at its thread limit starts no output thread"
            );
            assert_eq!(
                closing.lock().unwrap().as_deref(),
                std::thread::current().name(),
                "the thread that dropped the writer"
            );
            drop(release);
        },
    );
}

#[test]
fn a_sigterm_at_the_start_of_the_mode_s_native_half_reaches_the_mode_s_guard_and_ends_with_status_2()
 {
    child(
        "a_sigterm_at_the_start_of_the_mode_s_native_half_reaches_the_mode_s_guard_and_ends_with_status_2",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:1e.3");
            let log = RefCell::new(Vec::new());
            let unprinted =
                crate::scratch::own_dir(&std::env::temp_dir(), "acceptance-term", 0o700);
            let report = std::fs::File::create(unprinted.join("out")).unwrap();
            let outcome = on_standard_output(&report, || {
                ordered(
                    setup.host(),
                    OFF,
                    || Ok::<_, String>(&setup.lock),
                    |lock, provenance, device, out| {
                        // SAFETY: `raise` sends `SIGTERM` to the calling thread.
                        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
                        assert!(
                            crate::net::serving::Serving::requested(),
                            "the mode's guard took the signal"
                        );
                        let ended = stepped(setup.host(), lock, provenance, device, out)?;
                        log.borrow_mut().extend(ended.log);
                        ended.outcome
                    },
                )
            });
            assert!(calls().is_empty(), "{:?}", calls());
            assert_eq!(log.take(), TORN);
            assert_eq!(
                exit_status(outcome),
                (2, Some(format!("kestrike-soak: SIGTERM: {STOPPED}")))
            );
            assert_eq!(
                std::fs::read(unprinted.join("out")).unwrap(),
                b"",
                "the stopped mode wrote to its standard output"
            );
            drop(report);
            std::fs::remove_dir_all(&unprinted).unwrap();
        },
    );
}

#[test]
fn a_sigterm_guard_that_cannot_install_ends_the_mode_with_status_2_ahead_of_its_native_half() {
    child(
        "a_sigterm_guard_that_cannot_install_ends_the_mode_with_status_2_ahead_of_its_native_half",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:1e.4");
            let held = crate::net::serving::Serving::claimed().unwrap();
            let mut opened = false;
            let outcome = ordered(
                setup.host(),
                OFF,
                || Ok::<_, String>(&setup.lock),
                |_, _, _, _| {
                    opened = true;
                    Ok(Judged::Accepted)
                },
            );
            drop(held);
            assert!(!opened, "the mode went on with no guard");
            let line = "kestrike-soak: the stop signals: one serving loop owns SIGTERM at a time";
            assert_eq!(exit_status(outcome), (2, Some(line.to_owned())));
        },
    );
}

#[test]
fn a_disposition_of_sigxfsz_that_cannot_be_installed_is_the_selection_s_error_ahead_of_every_word()
{
    use super::acceptance::selected_behind;
    for selector in [None, Some(std::ffi::OsStr::new("1"))] {
        let mut ran = (false, false);
        let unread = std::iter::from_fn(|| -> Option<std::ffi::OsString> {
            panic!("the selection read a word behind the failed install")
        });
        let refused = selected_behind(
            || Err(std::io::Error::from_raw_os_error(libc::EINVAL)),
            unread,
            || selector.map(std::ffi::OsStr::to_os_string),
            || ran.0 = true,
            |_| ran.1 = true,
        );
        assert_eq!(
            refused.map_err(|error| error.raw_os_error()),
            Err(Some(libc::EINVAL)),
            "the selection under {selector:?}"
        );
        assert_eq!(ran, (false, false), "a mode ran behind the failed install");
    }
}

#[test]
fn each_run_starts_with_sigxfsz_ignored_by_the_process() {
    child(
        "each_run_starts_with_sigxfsz_ignored_by_the_process",
        || {
            let ignored = || {
                let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
                holds(libc::SIGXFSZ, &status, "SigIgn:")
            };
            let default = || {
                // SAFETY: `SIG_DFL` selects the kernel's default disposition for `SIGXFSZ` alone.
                let set = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
                assert_ne!(set, libc::SIG_ERR);
                assert!(
                    !ignored(),
                    "the premise: the case set SIGXFSZ to its default"
                );
            };
            default();
            let soak = selected(
                std::iter::empty(),
                || None,
                ignored,
                |_| panic!("the acceptance mode started"),
            );
            assert_eq!(
                soak.map_err(|error| error.to_string()),
                Ok(Selected::Ran(true)),
                "the soak run's start"
            );
            default();
            let selector = std::ffi::OsStr::new("2");
            let acceptance = selected(
                std::iter::empty(),
                || Some(selector.to_owned()),
                || panic!("the soak run started"),
                |given| (given == selector, ignored()),
            );
            assert_eq!(
                acceptance.map_err(|error| error.to_string()),
                Ok(Selected::Ran((true, true))),
                "the acceptance mode's start, with its selector"
            );
        },
    );
}

#[test]
fn the_clock_word_starts_neither_the_soak_nor_the_device_acceptance() {
    let mut soak = false;
    let mut acceptance = false;
    let clock = selected(
        std::iter::once(std::ffi::OsString::from("clock-reading")),
        || None,
        || {
            soak = true;
            0
        },
        |_| {
            acceptance = true;
            0
        },
    )
    .expect("SIGXFSZ");
    assert!(!soak, "the word started the soak");
    assert!(!acceptance, "the word started the device acceptance");
    assert_eq!(clock, Selected::Clock);
    let refused = selected(
        [
            std::ffi::OsString::from("clock-reading"),
            std::ffi::OsString::from("again"),
        ],
        || None,
        || panic!("the soak started"),
        |_| panic!("the acceptance started"),
    )
    .expect("SIGXFSZ");
    assert_eq!(refused, Selected::Refused("again".to_owned()));
}

#[test]
fn the_mode_blocks_sigxfsz_sigpipe_and_sigttou_on_its_owner_thread_ahead_of_its_owner_lock() {
    child(
        "the_mode_blocks_sigxfsz_sigpipe_and_sigttou_on_its_owner_thread_ahead_of_its_owner_lock",
        || {
            const SIGNALS: [libc::c_int; 3] = [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU];
            let setup = recorded_attach(0, Live::Recorded, "0000:5d:07.1");
            let me = std::fs::read_link("/proc/thread-self").unwrap();
            let me = me.file_name().expect("the thread-self link names its task");
            let blocked = || SIGNALS.map(|signal| blocks(me, signal));
            assert_eq!(
                blocked(),
                [Some(false); 3],
                "the premise: the thread starts with the three signals open"
            );
            let refused = super::acceptance::device_acceptance(&setup.state.join("sibling"), OFF);
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|error| text(error).starts_with("a mappings path")),
                "the mode refused the path at its owner lock: {refused:?}"
            );
            assert_eq!(
                blocked(),
                [Some(true); 3],
                "the mode's owner thread behind the refusal"
            );
        },
    );
}

fn stalled_start(term: bool) {
    use std::io::Read;
    use std::os::fd::AsFd;

    use super::output_tests::{drained, filled};
    use crate::net::serving::Serving;
    const SLACK: Duration = Duration::from_secs(10);
    let setup = recorded_attach(0, Live::Recorded, "0000:5d:07.2");
    let (mut reader, writer, fill) = filled(0);
    let (returned, heard) = std::sync::mpsc::channel();
    let reading = std::thread::spawn(move || {
        let unwaited = heard.recv_timeout(SLACK).is_ok();
        reader.read_exact(&mut vec![0; fill]).unwrap();
        (unwaited, reader)
    });
    let starting = Instant::now();
    let outcome = crate::exact_child::on_standard_error(writer.as_fd(), || {
        ordered(
            setup.host(),
            OFF,
            || Ok::<_, String>(&setup.lock),
            |_, _, _, _| {
                let started = super::acceptance::environment(|log| {
                    let at_init = move || {
                        // SAFETY: `raise` sends `SIGTERM` to the calling thread.
                        assert!(!term || unsafe { libc::raise(libc::SIGTERM) } == 0);
                    };
                    // SAFETY: the child's sole thread uses SPDK's and DPDK's log.
                    let started = unsafe { crate::native::held_start(None, log, at_init) };
                    assert_eq!(
                        Serving::requested(),
                        term,
                        "the mode's guard took the signal"
                    );
                    let _ = returned.send(());
                    started
                });
                Err(started.unwrap_err().into())
            },
        )
    });
    let took = starting.elapsed();
    drop(writer);
    let (unwaited, reader) = reading.join().unwrap();
    assert!(
        unwaited,
        "the start's native lines waited on standard error's reader past {SLACK:?}"
    );
    assert_eq!(
        exit_status(outcome.unwrap()),
        (
            2,
            Some("kestrike-soak: environment: Timers(-12)".to_owned())
        )
    );
    assert!(
        took < SMOKE.patience,
        "the mode ended {took:?} into its bound"
    );
    let landed = String::from_utf8(drained(reader)).unwrap();
    let lines: Vec<&str> = landed.lines().collect();
    let [ahead, error, captured, behind] = lines[..] else {
        panic!("the reader that reads again gets the start's four lines: {landed}");
    };
    assert_eq!(
        (ahead, captured, behind),
        (
            "EAL: ahead of the init",
            "probe report",
            "EAL: behind the init"
        )
    );
    assert!(
        error.ends_with("start.c:   7:start: *ERROR*: the init failed"),
        "{error}"
    );
}

#[test]
fn a_failed_start_s_native_lines_wait_on_no_reader_of_standard_error_and_reach_the_reader_that_reads_again()
 {
    child(
        "a_failed_start_s_native_lines_wait_on_no_reader_of_standard_error_and_reach_the_reader_that_reads_again",
        || stalled_start(false),
    );
}

#[test]
fn a_sigterm_during_a_failed_start_whose_standard_error_takes_no_byte_ends_the_mode_with_status_2()
{
    child(
        "a_sigterm_during_a_failed_start_whose_standard_error_takes_no_byte_ends_the_mode_with_status_2",
        || stalled_start(true),
    );
}
/// The one word `format-set` is selected behind the `SIGXFSZ` disposition, with no read of the selector and no
/// start of a mode: the words' iterator finds the signal ignored at its first read, the selector and both
/// modes panic where they are called, and the result is [`Selected::FormatSet`]. A word behind `format-set`
/// other than `--version` and `-V`, which select the version, is refused by that word, again with no selector
/// read, and the word `build` is refused as any word the program does not take. A `selected` that read the
/// selector ahead of the words, or ran a mode for the word, panics here.
#[test]
fn the_word_format_set_is_selected_behind_the_sigxfsz_disposition_with_no_selector_read_and_no_mode()
 {
    child(
        "the_word_format_set_is_selected_behind_the_sigxfsz_disposition_with_no_selector_read_and_no_mode",
        || {
            let ignored = || {
                let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
                holds(libc::SIGXFSZ, &status, "SigIgn:")
            };
            // SAFETY: `SIG_DFL` selects the kernel's default disposition for `SIGXFSZ` alone.
            let set = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
            assert_ne!(set, libc::SIG_ERR);
            assert!(
                !ignored(),
                "the premise: the case set SIGXFSZ to its default"
            );
            let read = |words: &'static [&'static str]| {
                let words = words.iter().map(move |word| {
                    assert!(ignored(), "a word is read behind the disposition");
                    std::ffi::OsString::from(word)
                });
                let result: std::io::Result<Selected<()>> = selected(
                    words,
                    || panic!("the selector was read"),
                    || panic!("the soak run started"),
                    |_| panic!("the acceptance mode started"),
                );
                result.map_err(|error| error.to_string())
            };
            assert_eq!(read(&["format-set"]), Ok(Selected::FormatSet));
            assert!(ignored(), "the word leaves SIGXFSZ ignored");
            assert_eq!(
                read(&["format-set", "check"]),
                Ok(Selected::Refused("check".to_owned()))
            );
            assert_eq!(read(&["build"]), Ok(Selected::Refused("build".to_owned())));
        },
    );
}
