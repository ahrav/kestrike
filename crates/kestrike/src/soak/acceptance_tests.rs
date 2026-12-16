use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::SMOKE;
use super::acceptance::{
    CHANGED, Deadline, Judged, PHASE, STOPPED, Sink, Stepped, Threaded, UNREAD, attach, concluded,
    exit_status, limits, moved, printed, reserved, step,
};
use super::bound::{Recorded, SMOKE_BOUND, conclude, names_mappings, recorded, soak_bound};
use crate::bind::{DEVICE_LOCKS, DeviceKind, DeviceLock, Host, NvmeBinding, format_pci};
use crate::failover::evidence::Pair;
use crate::failover::identity::{Exhid, Key};
use crate::native::watchdog_tests::{Scripted as Clocked, reserved_for};
use crate::native::{Environment, Reserved, Watchdog, registration_tests};
use crate::sim::fork::threads;
use crate::storage::device::connect::{
    HELD, Inspected, TEARDOWN, Within, parking_watchdog, stop, teardown_watchdog,
};
use crate::storage::device::{
    Call, Live, Scripted, calls, isolated, on_detach, recorded_attach, scripted_attached,
    scripted_connect_host_id, scripted_device_commanded,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BufferArena, CommandToken, DeviceRange, Disk, DmaRange, Provenance, RefusalReason,
    ReservationCommand, SpdkAttachError,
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
    printed: Result<(), String>,
    calls: Vec<Call>,
    /// The extended host identifier the connect's options carried.
    host_id: Option<[u8; 16]>,
    commanded: bool,
    maps: usize,
    state: (Vec<std::ffi::OsString>, Vec<std::ffi::OsString>),
    log: Vec<String>,
    outcome: Result<Judged, String>,
}

struct Ended {
    judged: Judged,
    /// `armed` records whether the watchdog was running before [`concluded`] began teardown.
    armed: bool,
    printed: Result<(), String>,
    log: Vec<String>,
    outcome: Result<Judged, String>,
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
        &nvme,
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
    attach::<Scripted>(host, lock, registration, provenance, nvme, limits, within)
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

fn accepted_ebs(bdf: &str) -> String {
    [
        &format!("{INSTANCE} address={bdf} kind=ebs serial=vol0123456789abcdef0 nsid=1"),
        EBS_MODEL,
        PAIR,
        "S1 Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
        "S2 Mechanism::IdentifyAtomicUnit sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=32 unit_source=both",
        "S3 Mechanism::NvmeReservations extended_host_id=true reservations=true share_fits=true shared_namespace=false",
        "S4 Mechanism::ControlPlaneListing reading=nothing-at-attach",
        "verdict=accepted",
        "",
    ]
    .join("\n")
}

fn refused_nvme(provenance: &str, bdf: &str) -> String {
    [
        &format!("{provenance} address={bdf} kind=nvme serial=AWS1F2E3D4C5B6A79801 nsid=1"),
        "model=\"Amazon EC2 NVMe Instance Storage\" pci=1d0f:cd01 sector_size=512 capacity=68719476736",
        PAIR,
        "S1 Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
        "S2 Mechanism::Sealed sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=1 unit_source=one-block",
        &format!(
            "S3 Mechanism::SingleReach extended_host_id=false reservations=false share_fits=true shared_namespace=false {FACTS}"
        ),
        "S4 SupplyRefusal::NoMechanism reading=nothing-at-attach",
        "verdict=refused",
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
fn the_nvme_and_each_hdd_step_print_each_supply_verdict_and_refuse() {
    child(
        "the_nvme_and_each_hdd_step_print_each_supply_verdict_and_refuse",
        || {
            let instance_model = "model=\"Amazon EC2 NVMe Instance Storage\"";
            let cases = [
                (
                    1,
                    "kind=nvme serial=AWS1F2E3D4C5B6A79801",
                    format!("{instance_model} pci=1d0f:cd01 sector_size=512"),
                    "Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
                    "Mechanism::Sealed sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=1 unit_source=one-block",
                    "extended_host_id=false reservations=false",
                ),
                (
                    2,
                    "kind=hdd serial=AWS1F2E3D4C5B6A79802",
                    format!("{instance_model} pci=1d0f:cd02 sector_size=512"),
                    "ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
                    "ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=0 namespace_atomics=false unit=none",
                    "extended_host_id=false reservations=false",
                ),
                (
                    3,
                    "kind=hdd serial=vol0123456789abcdef0",
                    "model=\"Amazon Elastic Block Store\" pci=1d0f:8061 sector_size=512".to_owned(),
                    "Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
                    "Mechanism::IdentifyAtomicUnit sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=32 unit_source=both",
                    "extended_host_id=false reservations=false",
                ),
            ];
            for (row, kind, model, durable, atomic, ownership) in cases {
                let bdf = format!("0000:5c:1b.{row}");
                let (out, ran, _) = printing(row, Live::Recorded, &bdf);
                let expected = [
                    format!("{INSTANCE} address={bdf} {kind} nsid=1"),
                    format!("{model} capacity=68719476736"),
                    PAIR.to_owned(),
                    format!("S1 {durable}"),
                    format!("S2 {atomic}"),
                    format!("S3 Mechanism::SingleReach {ownership} share_fits=true shared_namespace=false {FACTS}"),
                    "S4 SupplyRefusal::NoMechanism reading=nothing-at-attach".to_owned(),
                    "verdict=refused".to_owned(),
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
fn an_accepted_single_reach_step_prints_s3_single_reach_with_its_five_facts_then_stops() {
    child(
        "an_accepted_single_reach_step_prints_s3_single_reach_with_its_five_facts_then_stops",
        || {
            let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
            let (out, ran, _) = printing(1, Live::Recorded, "0000:5c:1b.4");
            let s3 = out.lines().find(|line| line.starts_with("S3 ")).unwrap();
            assert_eq!(
                s3,
                format!(
                    "S3 Mechanism::SingleReach extended_host_id=false reservations=false share_fits=true shared_namespace=false {FACTS}"
                )
            );
            assert_eq!(out.lines().nth(7), Some("verdict=accepted"), "{out}");
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert!(!ran.calls.contains(&Call::GetFeature), "{:?}", ran.calls);
            assert!(!ran.commanded, "{:?}", ran.calls);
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
                "kestrike-soak: attach: SpdkAttachError::Identity part=serial read=\"vol0fedcba9876543210\"\n"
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
            let worker = crate::storage::device::connect::teardown_reserved().unwrap();
            assert_eq!(
                threads().unwrap(),
                alone + 1,
                "a reserved worker runs one thread"
            );
            drop(worker);
            let cases = [
                (0, Live::Recorded, "0000:5c:16.0", Judged::Accepted),
                (1, Live::Recorded, "0000:5c:16.1", Judged::Refused),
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
    assert!(out.is_empty(), "the step printed {out:?}");
    assert_eq!(ran.judged, Judged::Refused);
    assert_eq!(ran.printed, Err(STOPPED.to_owned()));
    assert_eq!(ran.log, TORN);
    assert_eq!(
        exit_status(ran.outcome),
        (
            2,
            Some(
                "kestrike-soak: SIGTERM: the acceptance mode stopped before it printed a record"
                    .to_owned()
            )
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

#[test]
fn a_sigterm_during_a_refused_attach_s_rollback_prints_nothing_and_ends_with_status_2() {
    child(
        "a_sigterm_during_a_refused_attach_s_rollback_prints_nothing_and_ends_with_status_2",
        || {
            let cases = [
                (0, Live::Serial("vol0fedcba9876543210"), "0000:5c:1a.5"),
                (1, Live::Recorded, "0000:5c:1e.2"),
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
            for (row, bdf, verdict, status) in [
                (0, "0000:5c:1a.7", "verdict=accepted", 0),
                (1, "0000:5c:1b.6", "verdict=refused", 1),
            ] {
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
                    _ => refused_nvme(INSTANCE, bdf),
                };
                assert_eq!(text, whole, "row {row}: the sink took the record once");
                assert!(text.ends_with(&format!("{verdict}\n")), "row {row}: {text}");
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
                    mappings.nvme.as_ref().unwrap(),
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
                    stepped
                        .as_ref()
                        .is_err_and(|error| error.starts_with(prefix)),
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
            let expected = [
                &format!(
                    "{INSTANCE} address=0000:5c:1d.0 kind=ebs serial=vol0123456789abcdef0 nsid=1"
                ),
                EBS_MODEL,
                PAIR,
                "S1 ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
                "S2 ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=none",
                "S3 Mechanism::NvmeReservations extended_host_id=true reservations=true share_fits=true shared_namespace=false",
                "S4 Mechanism::ControlPlaneListing reading=nothing-at-attach",
                "verdict=refused",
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
                Err("standard output: no storage space".to_owned())
            );
            assert_eq!((ran.judged, ran.armed), (Judged::Accepted, true));
            assert_eq!(ran.calls.last(), Some(&Call::Detach), "{:?}", ran.calls);
            assert_eq!(
                ran.outcome,
                Err("standard output: no storage space".to_owned())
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
                Err("mappings: Instance".to_owned())
            );
            assert_eq!(
                other(|mappings| mappings.boot.push('1')),
                Err("mappings: Boot".to_owned())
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
            let refusal = Err("standard output: broken pipe".to_owned());
            let line = (
                2,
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
            let unsupplied = run(1, Live::Recorded, "0000:5c:1d.2", &mut Closed);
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
                mappings.nvme.as_ref().unwrap(),
                limits().unwrap(),
                &mut Closed,
                reserved,
            );
            assert_eq!(
                stepped.err(),
                Some("standard output: broken pipe; the controller stayed attached".to_owned())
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
                let setup = recorded_attach(1, Live::DetachRefused, BDF);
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
                    mappings.nvme.as_ref().unwrap(),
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
    printed: Result<(), String>,
    finish: impl FnOnce(&Watchdog) -> Result<(), &'static str>,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Judged, String> {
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
        (failed("output"), Ok(()), failed("output")),
        (Ok(()), failed("release"), failed("release")),
        (
            failed("output"),
            failed("release"),
            failed("output; release"),
        ),
    ];
    for (printed, released, expected) in cases {
        let concluded = concluding(Judged::Accepted, printed, finished, || released);
        assert_eq!(concluded, expected);
    }
    assert_eq!(
        concluding(Judged::Accepted, Ok(()), unfinished, unreleased),
        failed("environment finish: \"finish\"")
    );
    assert_eq!(
        concluding(Judged::Accepted, failed("output"), unfinished, unreleased),
        failed("output; environment finish: \"finish\"")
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
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let registration = registration_tests::registered(&env, &arena);
    let mut out = Vec::new();
    let stepped = step::<Scripted>(
        setup.host(),
        &setup.lock,
        registration,
        provenance,
        checked,
        limits().unwrap(),
        &mut out,
        reserved,
    )
    .unwrap();
    (out, ended(env, arena, stepped))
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
        ("serial", |nvme| nvme.serial.push('x')),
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
                assert_eq!(moved(&record, &nvme), Ok(()), "row {row}");
                for (name, differ) in differing() {
                    let mut checked = nvme.clone();
                    differ(&mut checked);
                    assert_eq!(
                        moved(&record, &checked),
                        Err(format!(
                            "mappings: the attach connected {}, the checked read records {}",
                            bound(&nvme),
                            bound(&checked)
                        )),
                        "row {row}, {name}"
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
                assert_eq!(ended.printed, Err(CHANGED.to_owned()), "row {row}, {name}");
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
                let setup = recorded_attach(1, Live::Recorded, &format!("0000:5c:17.{function}"));
                let Recorded {
                    instance,
                    boot,
                    nvme,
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
                    refused_nvme(&checked, &nvme.bdf),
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

#[test]
fn a_sibling_of_a_valid_mappings_record_is_refused_ahead_of_the_owner_lock() {
    child(
        "a_sibling_of_a_valid_mappings_record_is_refused_ahead_of_the_owner_lock",
        || {
            let setup = recorded_attach(0, Live::Recorded, "0000:5c:1f.2");
            let state = setup.lock.state_dir().to_path_buf();
            assert!(setup.lock.mappings().is_ok(), "the record is valid");
            for path in [
                state.join("sibling"),
                state.join("mappings/"),
                state.join("mappings/."),
            ] {
                let refused = super::acceptance::device_acceptance(&path, false);
                assert!(
                    refused
                        .as_ref()
                        .is_err_and(|error| error.starts_with("a mappings path")),
                    "{path:?}: {refused:?}"
                );
            }
            let held = super::acceptance::device_acceptance(&state.join("mappings"), false);
            assert!(
                held.as_ref()
                    .is_err_and(|error| error.starts_with("owner lock")),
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
    for path in [
        state.join("sibling"),
        state.join("mappings/"),
        state.join("mappings/."),
    ] {
        let refused = super::acceptance::device_acceptance(&path, false);
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.starts_with("a mappings path")),
            "{path:?}: {refused:?}"
        );
    }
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

fn allowed(deadline: Deadline) -> Duration {
    match deadline {
        Deadline::Attach | Deadline::Stop => PHASE,
        Deadline::Teardown => TEARDOWN,
    }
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
        let (reserved, clock) = reserved_for(allowed(deadline), supervisor.clone());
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

struct Stalled {
    deadlines: Deadlines,
    supervisor: Arc<Contained>,
    written: Arc<Mutex<Vec<u8>>>,
    stepping: std::thread::JoinHandle<()>,
    /// The native call log as the stalled call read it, sent from inside that call.
    entered: std::sync::mpsc::Receiver<Vec<Call>>,
    held: std::sync::mpsc::Receiver<(String, Vec<Call>)>,
    locks: std::path::PathBuf,
}

/// Puts a hook on the calling thread's script, to run inside one scripted native call.
type Install = fn(Box<dyn FnOnce()>);

struct Hooks {
    deadlines: Deadlines,
    entering: std::sync::mpsc::Sender<Vec<Call>>,
    unregistering: Box<dyn FnOnce()>,
}

fn apart(bdf: &'static str, hooks: impl FnOnce(&mut Hooks) + Send + 'static) -> Stalled {
    let (deadlines, supervisor) = (Deadlines::default(), Arc::new(Contained::default()));
    let written = Arc::new(Mutex::new(Vec::new()));
    let (entering, entered) = std::sync::mpsc::channel();
    let (holding, held) = std::sync::mpsc::channel();
    let (locating, located) = std::sync::mpsc::channel();
    let (armed, containing, out) = (deadlines.clone(), supervisor.clone(), written.clone());
    let stepping = std::thread::spawn(move || {
        let setup = recorded_attach(0, Live::Recorded, bdf);
        let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
        locating.send(locks).unwrap();
        let mut installed = Hooks {
            deadlines: armed.clone(),
            entering,
            unregistering: Box::new(|| {}),
        };
        hooks(&mut installed);
        HELD.set(Some(Box::new(move |why: &str| {
            holding.send((why.to_owned(), calls())).unwrap();
        })));
        let mappings = setup.lock.mappings().unwrap();
        let provenance = Provenance {
            instance: &mappings.instance,
            boot: &mappings.boot,
        };
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let registration =
            registration_tests::unregistering_behind(&env, &arena, installed.unregistering);
        drop(step::<Scripted>(
            setup.host(),
            &setup.lock,
            registration,
            provenance,
            mappings.nvme.as_ref().unwrap(),
            limits().unwrap(),
            &mut Shared(out),
            arming(armed, containing),
        ));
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

    fn held(&self) -> (String, Vec<Call>) {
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
        assert_eq!(allowed(which), bound, "the bound of {which:?}");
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
        let containing = Instant::now();
        while self.contained() == 0 {
            assert!(
                containing.elapsed() < SETTLED,
                "the expiry asked for no containment"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(self.contained(), 1, "the supervisor contained once");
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
                ("attach", Deadline::Attach, refused, "0000:5c:1e.7"),
                ("stop", Deadline::Stop, Live::Recorded, "0000:5c:1f.0"),
                ("stop", Deadline::Stop, Live::DetachRefused, "0000:5c:1f.1"),
            ];
            for (phase, which, live, bdf) in rows {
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
                let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                let (registration, _) = registration_tests::registered_counted(&env, &arena);
                let mut out = Vec::new();
                let stepped = step::<Scripted>(
                    setup.host(),
                    &setup.lock,
                    registration,
                    provenance,
                    mappings.nvme.as_ref().unwrap(),
                    limits().unwrap(),
                    &mut out,
                    arming(deadlines.clone(), supervisor.clone()),
                );
                assert_eq!(
                    stepped.map(|stepped| stepped.judged),
                    Err(format!("{phase}: the phase outlived its deadline"))
                );
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 1, "{phase}");
                assert_eq!(calls().last(), Some(&Call::Detach), "{:?}", calls());
                assert_eq!(scripted_attached(bdf), !detached, "{phase}: {bdf}");
                let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
                assert!(
                    claimed(&locks, bdf),
                    "{phase}: the device lock stays held behind the late detach"
                );
                let (began, out) = (began(&deadlines), String::from_utf8(out));
                if phase == "attach" {
                    assert_eq!((began, out.as_deref()), (vec![Deadline::Attach], Ok("")));
                    assert!(!calls().contains(&Call::Disconnect), "{:?}", calls());
                } else {
                    let all = vec![Deadline::Attach, Deadline::Stop, Deadline::Teardown];
                    assert_eq!((began, out), (all, Ok(accepted_ebs(bdf))));
                }
            }
        },
    );
}

#[test]
fn a_step_that_ends_inside_its_deadlines_releases_the_device_lock() {
    child(
        "a_step_that_ends_inside_its_deadlines_releases_the_device_lock",
        || {
            let rows = [
                (Live::Serial("vol0fedcba9876543210"), "0000:5d:03.0"),
                (Live::Recorded, "0000:5d:03.1"),
            ];
            for (live, bdf) in rows {
                let setup = recorded_attach(0, live, bdf);
                let (deadlines, supervisor) =
                    (Deadlines::default(), Arc::new(Contained::default()));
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
                    mappings.nvme.as_ref().unwrap(),
                    limits().unwrap(),
                    &mut Vec::new(),
                    arming(deadlines.clone(), supervisor.clone()),
                );
                assert!(stepped.is_ok(), "{bdf}: {:?}", stepped.err());
                assert_eq!(supervisor.0.load(Ordering::SeqCst), 0, "{bdf}");
                let locks = setup.host().under_root(Path::new(DEVICE_LOCKS));
                assert!(!claimed(&locks, bdf), "{bdf}: the step released the lock");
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
    let (reason, log) = step.held();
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
    log
}

#[test]
fn a_connect_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_configuration() {
    child(
        "a_connect_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_configuration",
        || {
            for (bdf, (how, late)) in ["0000:5d:02.0", "0000:5d:02.1"].into_iter().zip(LATENESS) {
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
            for (bdf, (how, late)) in ["0000:5d:08.0", "0000:5d:08.1"].into_iter().zip(LATENESS) {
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
                        within,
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
                assert!(
                    !claimed(&locks, bdf),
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
            let bdfs = [
                "0000:5d:04.0",
                "0000:5d:04.1",
                "0000:5d:04.2",
                "0000:5d:04.3",
            ];
            let stages = [false, false, true, true];
            let lates = LATENESS.into_iter().chain(LATENESS);
            for ((bdf, unregistering), (how, late)) in bdfs.into_iter().zip(stages).zip(lates) {
                let step = apart(bdf, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    let crossing = Box::new(move || clocked(&deadlines, Deadline::Stop, late));
                    if unregistering {
                        hooks.unregistering = crossing;
                    } else {
                        Scripted::on_admin_poll(crossing);
                    }
                });
                let (why, armed) = if unregistering {
                    (
                        "the stop outlived its deadline at its unregistration",
                        vec![Deadline::Attach, Deadline::Stop, Deadline::Teardown],
                    )
                } else {
                    (
                        "the stop outlived its deadline at its proven disable",
                        vec![Deadline::Attach, Deadline::Stop],
                    )
                };
                let log = parked(&step, bdf, why);
                assert!(
                    log.contains(&Call::Free),
                    "{how}: the disable was proven: {log:?}"
                );
                assert!(!log.contains(&Call::Detach), "{how}: {log:?}");
                assert_eq!(
                    began(&step.deadlines),
                    armed,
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
                    mappings.nvme.as_ref().unwrap(),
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
                        assert_eq!((nth, refused), (0, error), "the teardown's worker");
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
                            (Judged::Refused, Err(error.clone())),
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
                    mappings.nvme.as_ref().unwrap(),
                    limits().unwrap(),
                    &mut Vec::new(),
                    arming(deadlines.clone(), supervisor.clone()),
                );
                assert_eq!(
                    stepped.err(),
                    Some("the controller stayed attached".to_owned()),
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
                    mappings.nvme.as_ref().unwrap(),
                    limits().unwrap(),
                    &mut Vec::new(),
                    arming(deadlines.clone(), supervisor.clone()),
                );
                let error = stepped.err().expect("a refused unregistration is an error");
                assert!(error.starts_with("unregister: "), "{bdf}: {error}");
                assert_eq!(
                    supervisor.0.load(Ordering::SeqCst),
                    usize::from(late),
                    "{bdf}: the containment requests"
                );
                let stopped = calls().contains(&Call::Disconnect);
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

/// The tail of a refused guard install or registration over the detached environment: the finish, then the release.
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
    let (error, log) = unstepped_on(env, arena, armed);
    assert_eq!(
        (error.as_str(), log),
        ("refused", TORN.map(str::to_owned).to_vec())
    );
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

const RULE: &str = "state directory: a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run";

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
        (through.join("mappings"), through.as_path()),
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

/// Removes `base` at its end.
fn through_a_proc_mount(base: &Path) {
    let state = state_dir(base, 0o700);
    let mount = base.join("else where");
    std::fs::create_dir_all(mount.join("self/fd")).unwrap();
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
        (through.join("mappings"), through.as_path()),
        (base.join("link/mappings"), mount.as_path()),
    ] {
        assert_eq!(
            super::bound::owner_lock_on(&mounted, &path).map(|_| ()),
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
fn the_exit_status_is_0_accepted_1_refused_and_2_with_its_line_for_an_error() {
    use super::acceptance::exit_status;
    assert_eq!(exit_status(Ok(Judged::Accepted)), (0, None));
    assert_eq!(exit_status(Ok(Judged::Refused)), (1, None));
    assert_eq!(
        exit_status(Err("owner lock: held".to_owned())),
        (2, Some("kestrike-soak: owner lock: held".to_owned()))
    );
}

#[test]
fn the_no_iommu_input_reads_set_only_as_1() {
    use std::env::VarError;

    use super::bound::allows_no_iommu;
    assert!(allows_no_iommu(Ok("1".to_owned())));
    for value in ["", "0", "true", "1 ", " 1", "11"] {
        assert!(!allows_no_iommu(Ok(value.to_owned())), "{value:?}");
    }
    assert!(!allows_no_iommu(Err(VarError::NotPresent)));
    assert!(!allows_no_iommu(Err(VarError::NotUnicode("1".into()))));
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

type Blocking = (
    Threaded<Blocked>,
    std::sync::mpsc::Sender<()>,
    Arc<Mutex<Vec<u8>>>,
);

fn blocking(bound: Duration, limit: Duration) -> Blocking {
    let (release, held) = std::sync::mpsc::channel();
    let taken = Arc::new(Mutex::new(Vec::new()));
    let blocked = Blocked {
        release: held,
        limit,
        taken: Arc::clone(&taken),
    };
    (Threaded::new(blocked, bound), release, taken)
}

const BOUND: Duration = Duration::from_millis(100);
const LATE: &str = "standard output: the write did not end within 100ms";

#[test]
fn a_write_that_blocks_ends_as_an_output_error_at_the_bound_and_the_driver_still_stops() {
    child(
        "a_write_that_blocks_ends_as_an_output_error_at_the_bound_and_the_driver_still_stops",
        || {
            let limit = Duration::from_secs(60);
            let line = (2, Some(format!("kestrike-soak: {LATE}")));
            let (mut out, _attached_release, _) = blocking(BOUND, limit);
            let stepping = Instant::now();
            let attached = run(0, Live::Recorded, "0000:5c:1b.1", &mut out);
            assert_eq!(attached.printed, Err(LATE.to_owned()));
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
            let unsupplied = run(1, Live::Recorded, "0000:5c:1b.2", &mut out);
            assert_eq!(unsupplied.printed, Err(LATE.to_owned()));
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
            assert_eq!(coded.printed, Err(LATE.to_owned()));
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
                mappings.nvme.as_ref().unwrap(),
                limits().unwrap(),
                &mut out,
                reserved,
            );
            assert_eq!(
                stepped.err(),
                Some(format!("{LATE}; the controller stayed attached"))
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
    let mut closed = Threaded::new(Closed, Duration::from_secs(20));
    assert_eq!(
        closed.print(record.clone()).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::BrokenPipe)
    );
    let mut unflushed = Threaded::new(Unflushed(Vec::new()), Duration::from_secs(20));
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
    cap_file_size();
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
    let dir = owner_lock_scratch("capped-notice");
    let named = dir.to_str().expect("the scratch path is UTF-8");
    let mut child =
        crate::exact_child::ExactChild::spawn(CAPPED_CHILD, &[(CAPPED_DIR, named)]).unwrap();
    let until = Instant::now() + SETTLED;
    let reports: Vec<String> = (0..2).map_while(|_| child.next_report(until)).collect();
    assert_eq!(
        reports,
        [
            crate::exact_child::entered(CAPPED_CHILD),
            EXPIRED.to_owned()
        ]
    );
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        claimed(&dir, CAPPED_BDF),
        "the parked child holds its device lock"
    );
    let outcome = child.finish(Instant::now() + Duration::from_secs(1));
    assert!(
        matches!(outcome, crate::exact_child::Outcome::Stalled { .. }),
        "the child stays parked until the supervisor ends it: {outcome:?}"
    );
    let written = std::fs::metadata(dir.join("notices")).unwrap().len();
    assert_eq!(written, 0, "the capped file took no byte of the notice");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_record_past_the_file_size_limit_is_an_output_error_and_the_process_lives() {
    child(
        "a_record_past_the_file_size_limit_is_an_output_error_and_the_process_lives",
        || {
            let path = owner_lock_scratch("capped-record").join("record");
            let file = std::fs::File::create(&path).unwrap();
            cap_file_size();
            let mut out = Threaded::new(file, SETTLED);
            let refused = printed(&mut out, &"record").unwrap_err();
            assert!(
                refused.starts_with("standard output: File too large"),
                "{refused}"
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
                    super::acceptance::device_acceptance(&setup.state.join("sibling"), false);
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
                    mappings.nvme.as_ref().unwrap(),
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
                    .is_err_and(|error| error.starts_with("a mappings path")),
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
            assert!(
                !scripted_attached(BDF) && !claimed(&locks, BDF),
                "the step detached its driver and released the lock"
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
                    let refused = soak_bound(&sibling, SMOKE, SMOKE_BOUND, |_| Ok(Vec::new()));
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

#[test]
fn a_writer_that_fails_behind_any_part_of_the_record_ends_the_print_with_status_2() {
    let record = "kestrike-soak: attach: SpdkAttachError::Identity part=serial read=\"vol0\"";
    let line = (
        2,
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
        );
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
    );
    assert_eq!(printed(&mut whole, &record), Ok(()));
    assert_eq!(*taken.lock().unwrap(), format!("{record}\n").as_bytes());
}

#[test]
fn a_write_that_outlasts_the_bound_ends_the_print_and_lands_the_record_when_its_reader_wakes() {
    let (mut out, release, taken) = blocking(BOUND, Duration::from_secs(3));
    let printing = Instant::now();
    let printed = out.print("record\n".to_owned());
    assert_eq!(
        printed.map_err(|error| (error.kind(), error.to_string())),
        Err((
            std::io::ErrorKind::TimedOut,
            "the write did not end within 100ms".to_owned()
        ))
    );
    assert!(
        printing.elapsed() >= BOUND && printing.elapsed() < Duration::from_secs(3),
        "{:?}",
        printing.elapsed()
    );
    assert!(taken.lock().unwrap().is_empty());
    let again = out.print("second\n".to_owned());
    assert_eq!(
        again.map_err(|error| error.to_string()),
        Err("an earlier write is still in flight".to_owned())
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
