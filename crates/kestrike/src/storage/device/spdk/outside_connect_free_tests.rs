//! The live tests run `attach_restart` against a controller that fails inside its connect or its queue creation.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::super::acceptance::assume_supplies;
use super::connect::{HELD, attach_or_hold, proven};
use super::disk::{ROLLBACK_FREED, SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::ready_masks;
use super::limits::NamespaceFacts;
use super::native::{Native, Spdk};
use super::reach_tests::relocked;
use crate::bind::DeviceKind;
use crate::failover::records::Reach;
use crate::native::{Environment, RegistrationStep, Watchdog, registration_tests};
use crate::storage::ReservationLimits;
use crate::storage::device::{Disk, Live, recorded_attach};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Connect(bool),
    GetFeature(i32),
    SetFeature(i32),
    Qpair(bool),
    Timeout,
    Disconnect(i32),
    Admin(i32),
    Registers(u32, u32),
    FreeQpair(i32),
    Detach(i32),
}

thread_local! {
    static EVENTS: RefCell<Vec<(Duration, Event)>> = const { RefCell::new(Vec::new()) };
    static BEGAN: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn note(event: Event) {
    let began = BEGAN.get().unwrap_or_else(|| {
        let now = Instant::now();
        BEGAN.set(Some(now));
        now
    });
    EVENTS.with_borrow_mut(|events| events.push((began.elapsed(), event)));
}

fn events() -> Vec<(Duration, Event)> {
    EVENTS.with_borrow(Clone::clone)
}

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn signal_target(name: &str) {
    let pid = setting("KESTRIKE_OUTSIDE_FREE_PID").expect("the target's process");
    let status = std::process::Command::new("kill")
        .args([name, &pid])
        .status()
        .expect("kill runs");
    assert!(status.success(), "kill {name} {pid}");
}

fn linked(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: `name` is a C string, and the lookup reads the process's symbol table.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}

/// The linked probe counts all ring frees and the subset for which it reads the controller as enabled.
fn ring_frees() -> Option<(u32, u32)> {
    let found = linked(c"standin_free_counts")?;
    let (mut frees, mut enabled) = (0_u32, 0_u32);
    // SAFETY: `standin_free_counts` must resolve to a function with `read`'s C ABI and signature, which writes
    // both words.
    unsafe {
        let read: unsafe extern "C" fn(*mut u32, *mut u32) = std::mem::transmute(found);
        read(&mut frees, &mut enabled);
    }
    Some((frees, enabled))
}

fn clock_us() -> u128 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a sized structure that the call fills.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    assert_eq!(read, 0, "the monotonic clock reads");
    u128::try_from(now.tv_sec).unwrap() * 1_000_000 + u128::try_from(now.tv_nsec).unwrap() / 1_000
}

#[derive(Debug)]
struct Library;

macro_rules! forward {
    ($method:ident($($argument:expr),*)) => {
        // SAFETY: the caller meets the contract of the `Native` method of the same name.
        unsafe { Spdk::$method($($argument),*) }
    };
}

// SAFETY: `forward!` calls the matching `Spdk` method. `connect` passes the caller's `opts` and a transport ID
// successfully parsed from `KESTRIKE_OUTSIDE_FREE`.
unsafe impl Native for Library {
    unsafe fn connect_options(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>) {
        forward!(connect_options(opts, exhid));
    }

    unsafe fn connect(
        _trid: &sys::spdk_nvme_transport_id,
        opts: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        let text = setting("KESTRIKE_OUTSIDE_FREE").expect("the target's transport ID");
        let text = CString::new(text).expect("a transport ID");
        let mut trid = sys::spdk_nvme_transport_id::default();
        // SAFETY: `trid` is a sized structure and `text` a C string.
        let parsed = unsafe { sys::spdk_nvme_transport_id_parse(&mut trid, text.as_ptr()) };
        assert_eq!(parsed, 0, "the transport ID parses");
        let (began, frees) = (clock_us(), ring_frees());
        let ctrlr = forward!(connect(&trid, opts));
        let ended = clock_us();
        note(Event::Connect(!ctrlr.is_null()));
        println!(
            "CONNECT began_us={began} ended_us={ended} took_us={} null={} admin_timeout_ms={} frees_ahead={frees:?} \
             frees_behind={:?}",
            ended - began,
            ctrlr.is_null(),
            opts.admin_timeout_ms,
            ring_frees()
        );
        if !ctrlr.is_null() {
            // SAFETY: `ctrlr` is the controller the connect returned.
            let cap = unsafe { spdk_nvme_ctrlr_get_regs_cap(ctrlr) };
            println!("CAP raw={cap:#018x} to={}", (cap >> 24) & 0xff);
        }
        if let Some(signal) = setting("KESTRIKE_OUTSIDE_FREE_AT_CONNECT") {
            signal_target(&signal);
            std::thread::sleep(Duration::from_millis(200));
        }
        ctrlr
    }

    unsafe fn reservation_register(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut sys::spdk_nvme_reservation_register_data,
        action: u32,
        cptpl: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(reservation_register(
            ns, qpair, payload, action, cptpl, callback, arg
        ))
    }

    unsafe fn reservation_report(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(reservation_report(ns, qpair, payload, len, callback, arg))
    }

    unsafe fn reservation_acquire(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut sys::spdk_nvme_reservation_acquire_data,
        action: u32,
        rtype: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(reservation_acquire(
            ns, qpair, payload, action, rtype, callback, arg
        ))
    }

    unsafe fn controller_data(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> *const sys::spdk_nvme_ctrlr_data {
        forward!(controller_data(ctrlr))
    }

    unsafe fn pci_ids(ctrlr: *mut sys::spdk_nvme_ctrlr) -> Option<(u16, u16)> {
        let read = forward!(pci_ids(ctrlr));
        match setting("KESTRIKE_OUTSIDE_FREE_PCI") {
            Some(pair) => {
                let (vendor, device) = pair.split_once(':').expect("a vendor and a device");
                let word = |text: &str| u16::from_str_radix(text, 16).expect("a hexadecimal word");
                Some((word(vendor), word(device)))
            }
            None => read,
        }
    }

    unsafe fn first_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr) -> u32 {
        forward!(first_active_namespace(ctrlr))
    }

    unsafe fn next_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, previous: u32) -> u32 {
        forward!(next_active_namespace(ctrlr, previous))
    }

    unsafe fn namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, nsid: u32) -> *mut sys::spdk_nvme_ns {
        forward!(namespace(ctrlr, nsid))
    }

    unsafe fn namespace_data(ns: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        forward!(namespace_data(ns))
    }

    unsafe fn namespace_facts(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        ns: *mut sys::spdk_nvme_ns,
        opts: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        forward!(namespace_facts(ctrlr, ns, opts))
    }

    unsafe fn alloc_io_qpair(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        opts: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        let (began, frees) = (clock_us(), ring_frees());
        println!("QPAIR starts_us={began}");
        let qpair = forward!(alloc_io_qpair(ctrlr, opts));
        let ended = clock_us();
        note(Event::Qpair(!qpair.is_null()));
        println!(
            "QPAIR began_us={began} ended_us={ended} took_us={} null={} frees_ahead={frees:?} frees_behind={:?}",
            ended - began,
            qpair.is_null(),
            ring_frees()
        );
        qpair
    }

    unsafe fn register_timeout(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        io_us: u64,
        admin_us: u64,
        callback: sys::spdk_nvme_timeout_cb,
        arg: *mut c_void,
    ) {
        note(Event::Timeout);
        forward!(register_timeout(ctrlr, io_us, admin_us, callback, arg));
    }

    unsafe fn read(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(read(ns, qpair, payload, lba, count, callback, arg))
    }

    unsafe fn write(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(write(ns, qpair, payload, lba, count, callback, arg))
    }

    unsafe fn process_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        forward!(process_completions(qpair, limit))
    }

    unsafe fn is_failed(ctrlr: *mut sys::spdk_nvme_ctrlr) -> bool {
        forward!(is_failed(ctrlr))
    }

    unsafe fn disconnect(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        let rc = forward!(disconnect(ctrlr));
        note(Event::Disconnect(rc));
        rc
    }

    unsafe fn process_admin_completions(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        let rc = forward!(process_admin_completions(ctrlr));
        note(Event::Admin(rc));
        rc
    }

    unsafe fn registers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        let (cc, csts) = forward!(registers(ctrlr));
        note(Event::Registers(cc, csts));
        (cc, csts)
    }

    unsafe fn free_io_qpair(qpair: *mut sys::spdk_nvme_qpair) -> i32 {
        let rc = forward!(free_io_qpair(qpair));
        note(Event::FreeQpair(rc));
        rc
    }

    unsafe fn detach(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        let rc = forward!(detach(ctrlr));
        note(Event::Detach(rc));
        rc
    }

    unsafe fn get_feature(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        feature: u8,
        cdw11: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        let rc = forward!(get_feature(
            ctrlr, feature, cdw11, payload, len, callback, arg
        ));
        note(Event::GetFeature(rc));
        rc
    }

    unsafe fn set_feature(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        feature: u8,
        cdw11: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        let rc = forward!(set_feature(
            ctrlr, feature, cdw11, payload, len, callback, arg
        ));
        note(Event::SetFeature(rc));
        rc
    }

    unsafe fn get_log_page(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        log_page: u8,
        nsid: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(get_log_page(
            ctrlr, log_page, nsid, payload, len, callback, arg
        ))
    }
}

unsafe extern "C" {
    fn spdk_dma_zmalloc(size: usize, align: usize, unused: *mut u64) -> *mut c_void;
    fn spdk_nvme_ctrlr_get_regs_cap(ctrlr: *mut sys::spdk_nvme_ctrlr) -> u64;
}

const TWO_MIB: usize = 2 << 20;

unsafe extern "C" fn register_segments(
    list: *const sys::rte_memseg_list,
    _arg: *mut c_void,
) -> i32 {
    // SAFETY: `rte_memseg_list_walk` passes a live list, whose `base_va` and `len` name its reserved range.
    let (base, len) = unsafe { ((*list).__bindgen_anon_1.base_va, (*list).len) };
    let first = base.addr().next_multiple_of(TWO_MIB);
    let whole = (base.addr() + len).saturating_sub(first) / TWO_MIB * TWO_MIB;
    // SAFETY: `first` and `whole` name the 2 MiB chunks that lie inside the list's reserved range.
    unsafe { sys::spdk_mem_register(base.with_addr(first), whole) }
}

fn start_environment() {
    let mut env = sys::spdk_env_opts {
        opts_size: size_of::<sys::spdk_env_opts>(),
        ..Default::default()
    };
    // SAFETY: `env.opts_size` matches the writable storage passed to `spdk_env_opts_init`.
    unsafe { sys::spdk_env_opts_init(&mut env) };
    env.name = c"kestrike-connect-free".as_ptr();
    env.core_mask = c"[1]".as_ptr();
    env.main_core = 1;
    env.shm_id = -1;
    env.mem_size = 1024;
    env.no_pci = true;
    env.no_huge = true;
    env.iova_mode = c"va".as_ptr();
    // SAFETY: `spdk_env_opts_init` initialized `env`, and its string pointers name constants.
    let started = unsafe { sys::spdk_env_init(&env) };
    assert_eq!(started, 0, "the environment starts");
    let text = setting("KESTRIKE_OUTSIDE_FREE").expect("the target's transport ID");
    if text.contains("VFIOUSER") {
        // SAFETY: `register_segments` reads the list it is given and takes no argument.
        let registered =
            unsafe { sys::rte_memseg_list_walk(Some(register_segments), std::ptr::null_mut()) };
        assert_eq!(registered, 0, "the environment's memory registers");
        // SAFETY: the environment started on this thread, and the call returns null or the bytes asked for.
        let tail = unsafe { spdk_dma_zmalloc(2 * TWO_MIB, 4096, std::ptr::null_mut()) };
        assert!(!tail.is_null(), "the tail allocates");
    }
}

fn config() -> SpdkConfig {
    let admin =
        setting("KESTRIKE_OUTSIDE_FREE_ADMIN_US").map(|text| text.parse().expect("a count"));
    SpdkConfig {
        queue_depth: 8,
        timeout_io_us: 1_000_000,
        timeout_admin_us: admin.unwrap_or(2_000_000),
    }
}

fn micros(at: Duration) -> u128 {
    at.as_micros()
}

fn print_trace() {
    let log = events();
    let ahead: Vec<Event> = log
        .iter()
        .map(|(_, event)| *event)
        .take_while(|event| !matches!(event, Event::Disconnect(_) | Event::Detach(_)))
        .collect();
    println!("AHEAD {ahead:?}");
    let rolling = |event: &Event| matches!(event, Event::Disconnect(_) | Event::Detach(_));
    let from = log
        .iter()
        .position(|(_, event)| rolling(event))
        .or_else(|| {
            log.iter()
                .position(|(_, event)| matches!(event, Event::Registers(..)))
        });
    let Some(from) = from else {
        println!("ROLLBACK none");
        return;
    };
    let rolled = &log[from..];
    let polls = rolled
        .iter()
        .filter(|(_, event)| matches!(event, Event::Admin(..)))
        .count();
    let reads: Vec<(Duration, u32, u32)> = rolled
        .iter()
        .filter_map(|(at, event)| match event {
            Event::Registers(cc, csts) => Some((*at, *cc, *csts)),
            _ => None,
        })
        .collect();
    let mut last = None;
    for (index, (at, cc, csts)) in reads.iter().enumerate() {
        if last != Some((*cc, *csts)) {
            println!(
                "READ index={index} at_us={} cc={cc:#010x} csts={csts:#010x}",
                micros(*at - rolled[0].0)
            );
            last = Some((*cc, *csts));
        }
    }
    let mut seen = None;
    let polled = rolled
        .iter()
        .filter_map(|(at, event)| match event {
            Event::Admin(rc) => Some((*at, *rc)),
            _ => None,
        })
        .enumerate();
    for (index, (at, rc)) in polled {
        if seen != Some(rc) {
            println!(
                "POLL index={index} at_us={} rc={rc}",
                micros(at - rolled[0].0)
            );
            seen = Some(rc);
        }
    }
    let admin: std::collections::BTreeMap<i32, usize> = rolled.iter().fold(
        std::collections::BTreeMap::new(),
        |mut counts, (_, event)| {
            if let Event::Admin(rc) = event {
                *counts.entry(*rc).or_default() += 1;
            }
            counts
        },
    );
    let other: Vec<(u128, Event)> = rolled
        .iter()
        .filter(|(_, event)| !matches!(event, Event::Admin(..) | Event::Registers(..)))
        .map(|(at, event)| (micros(*at - rolled[0].0), *event))
        .collect();
    let span = rolled[rolled.len() - 1].0 - rolled[0].0;
    println!(
        "ROLLBACK polls={polls} reads={} admin_answers={admin:?} calls={other:?} span_us={}",
        reads.len(),
        micros(span)
    );
}

/// When `KESTRIKE_OUTSIDE_FREE_RULE` is set and both probe samples exist, the check fails if any queue-pair ring
/// free between samples coincides with an enabled, ready, or unreadable controller register state.
fn held_to_the_rule(road: &str, ahead: Option<(u32, u32)>) {
    let (Some((frees_ahead, enabled_ahead)), Some((frees, enabled))) = (ahead, ring_frees()) else {
        println!("FREES probe=absent");
        return;
    };
    let (frees, enabled) = (frees - frees_ahead, enabled - enabled_ahead);
    println!("FREES road={road} rings={frees} while_enabled={enabled}");
    if setting("KESTRIKE_OUTSIDE_FREE_RULE").is_some() {
        assert_eq!(
            enabled, 0,
            "behind a {road} the library freed {enabled} of {frees} rings whose address the controller was given \
             while its registers read enabled, ready or unreadable"
        );
    }
}

fn attach(row: usize, bdf: &str, assumed: Option<DeviceKind>, single: bool) {
    start_environment();
    let setup = recorded_attach(row, Live::Recorded, bdf);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    println!(
        "FIXTURE row={row} kind={:?} serial={} pci={:04x}:{:04x} nsid={} sector={} capacity={}",
        entry.kind,
        entry.serial,
        entry.pci.0,
        entry.pci.1,
        entry.nsid,
        entry.sector_size,
        entry.capacity
    );
    let _assumed = assumed.map(assume_supplies);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let (before, freed) = (registration.devices(), ROLLBACK_FREED.get());
    let rings = ring_frees();
    let config = config();
    let began = Instant::now();
    let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
    let record = crate::failover::assignment_tests::record();
    let outcome = if single {
        let held = (record, Reach::Instance, &entry);
        if setting("KESTRIKE_OUTSIDE_FREE_HOLD").is_some() {
            HELD.set(Some(Box::new(|why: &str| {
                println!("HELD {}", why.replace('\n', " | "));
                std::process::exit(0);
            })));
            attach_or_hold(&mut registration, |registration| {
                SpdkDisk::<Library>::attach_single_restart(
                    setup.host(),
                    &setup.lock,
                    registration,
                    config,
                    held,
                    limits,
                )
            })
        } else {
            SpdkDisk::<Library>::attach_single_restart(
                setup.host(),
                &setup.lock,
                &mut registration,
                config,
                held,
                limits,
            )
        }
    } else {
        SpdkDisk::<Library>::attach_restart(
            setup.host(),
            &setup.lock,
            &mut registration,
            config,
            record,
            limits,
        )
    };
    let took = began.elapsed();
    print_trace();
    let watchdog = Watchdog::arm(
        Duration::from_secs(60),
        Arc::new(registration_tests::Recorder::new()),
    )
    .unwrap();
    match outcome {
        Err(refusal) => {
            let text = format!("{refusal:?}");
            let refusal: SpdkAttachError = refusal;
            println!(
                "REFUSED took_us={} admin_timeout_us={} refusal={} said={refusal}",
                micros(took),
                config.timeout_admin_us,
                &text[..text.len().min(1600)]
            );
            let leases = registration.devices() - before;
            let kept = registration.kept();
            let named = attached().contains(bdf);
            let lock = relocked(&setup, bdf);
            let released = ROLLBACK_FREED.get() - freed;
            let undo = registration
                .unregister(&watchdog)
                .err()
                .map(|retained| retained.error.step);
            println!(
                "LEFT leases={leases} kept={kept:?} attached={named} lock={lock:?} freed={released} undo={undo:?}"
            );
            let log = events();
            let detach = log
                .iter()
                .position(|(_, event)| matches!(event, Event::Detach(_)));
            let proof = detach.and_then(|at| {
                log[..at].iter().rev().find_map(|(_, event)| match event {
                    Event::Registers(cc, csts) => Some((*cc, *csts)),
                    _ => None,
                })
            });
            let (en, rdy) = ready_masks();
            let proves = |(cc, csts): (u32, u32)| {
                cc != u32::MAX && csts != u32::MAX && cc & en == 0 && csts & rdy == 0
            };
            assert_eq!(
                detach.is_some(),
                proof.is_some_and(proves),
                "a rollback detaches behind a register read that proves the disable, and only there: {proof:x?}"
            );
            let ended = (leases, kept, named, lock, released, undo);
            let nothing = (0, None, false, Ok(()), 1, None);
            let unstarted = (0, None, false, Ok(()), 0, None);
            let held = Err(std::io::ErrorKind::WouldBlock);
            let all = (1, kept, true, held, 0, Some(RegistrationStep::DeviceStop));
            let what = if ended == nothing {
                "nothing, behind a rollback"
            } else if ended == unstarted {
                "nothing, with no rollback"
            } else if ended == all && kept.is_some() {
                "all"
            } else {
                "a part"
            };
            println!("KEPT {what}");
            held_to_the_rule("refused attach", rings);
        }
        Ok(mut disk) => {
            println!(
                "ATTACHED took_us={} ready={} reach_ready={} lost={}",
                micros(took),
                disk.ready(),
                disk.reach_ready(),
                disk.lost()
            );
            held_to_the_rule("attach", rings);
            if let Some(signal) = setting("KESTRIKE_OUTSIDE_FREE_AT_STOP") {
                signal_target(&signal);
                std::thread::sleep(Duration::from_millis(200));
            }
            let stopping = Instant::now();
            let stopped = proven(&mut disk, Duration::from_secs(10));
            println!(
                "STOP proven={} took_us={} report={:?}",
                stopped.is_ok(),
                micros(stopping.elapsed()),
                disk.witness().stop
            );
            print_trace();
            let Ok(stopped) = stopped else {
                return;
            };
            registration.device_stopped(stopped).unwrap();
            let undone = registration.unregister(&watchdog);
            let Ok(undone) = undone else {
                println!("STOP undo refused");
                return;
            };
            let detached = disk.detach(&undone).is_ok();
            println!(
                "STOP detach={detached} attached={} lock={:?} last={:?}",
                attached().contains(bdf),
                relocked(&setup, bdf),
                events().last().map(|(_, event)| *event)
            );
            held_to_the_rule("stop and detach", rings);
        }
    }
}
const ROWS: [DeviceKind; 3] = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];

#[test]
fn a_live_attach_runs_where_the_environment_names_it() {
    let Some(name) = setting("KESTRIKE_OUTSIDE_FREE_CASE") else {
        return;
    };
    let (row, assumed, single) = match name.split_once(':') {
        Some((row, "assumed")) => (row, true, false),
        Some((row, "single")) => (row, true, true),
        Some(_) => panic!("KESTRIKE_OUTSIDE_FREE_CASE names a row and, behind a colon, a mode"),
        None => (name.as_str(), false, false),
    };
    let row: usize = row.parse().expect("a row");
    let kind = ROWS[row];
    attach(row, "0000:5d:10.0", assumed.then_some(kind), single);
    println!("RAN {name}");
}
