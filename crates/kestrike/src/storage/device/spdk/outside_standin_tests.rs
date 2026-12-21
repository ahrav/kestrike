//! These cases run [`SpdkDisk`]'s submit, pick, timeout callback and stop through the pinned SPDK library on
//! one of two stand-ins: the library's NVMe-oF TCP target with a memory disk, or the library's vfio-user target,
//! which presents the same memory disk as a PCIe function. On the vfio-user target the client reads and writes
//! the controller's registers, rings its doorbells and shares its queue and data memory with the target.
//!
//! [`StandIn`] implements [`Native`] by mapping the scripted driver's handles to the live controller, namespace
//! and qpair in [`LIVE`] and calling [`Spdk`]. [`attach`] connects by the transport ID in
//! `KESTRIKE_OUTSIDE_STANDIN` and derives the limits with [`NamespaceFacts::limits`] from the live namespace.
//! It opens the qpair with `limits.io_queue_size` entries, or with `KESTRIKE_OUTSIDE_STANDIN_QUEUE` entries
//! when that variable is set. When the transport ID contains `VFIOUSER`, [`attach`] allocates the arena from
//! SPDK-registered memory that the target maps.
//!
//! `KESTRIKE_OUTSIDE_STANDIN_CASE` selects the live case. Each case runs alone because the SPDK environment
//! starts once per process.
//!
//! ```text
//! KESTRIKE_OUTSIDE_STANDIN='trtype:TCP adrfam:IPv4 traddr:127.0.0.1 trsvcid:4461 subnqn:<the target's NQN>' \
//! KESTRIKE_OUTSIDE_STANDIN_RPC=<the target's RPC socket> KESTRIKE_OUTSIDE_STANDIN_PID=<the target's process> \
//! KESTRIKE_OUTSIDE_STANDIN_CASE=the_driver_reads_back_what_it_wrote_on_a_live_controller \
//!     target/debug/deps/storage_unit-<hash> --exact --test-threads=1 --nocapture \
//!     storage::device::spdk::outside_standin_tests::a_live_case_runs_where_the_environment_names_it
//! ```
//!
//! `KESTRIKE_OUTSIDE_STANDIN_SPLIT=1` sets [`SPLIT_AT_GRANT`] before [`attach`] computes the namespace limits.
//! `KESTRIKE_OUTSIDE_STANDIN_DEPTH` is the requested depth, 16 when unset.
//! `KESTRIKE_OUTSIDE_STANDIN_QUEUE` is the qpair's size in entries, `limits.io_queue_size` when unset.

use std::alloc::{Layout, alloc_zeroed};
use std::cell::Cell;
use std::ffi::{CString, c_void};
use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, QuiesceStatus, SubmitRefusal,
};
use super::super::geometry::DeviceRange;
use super::super::identify::TransferLimits;
use super::super::identify_fixture::{EBS, Fields, NVME_CD01, facts};
use super::super::profile::{AtomicsRefusal, DeriveRefusal, PersistenceProfile};
use super::super::status::{Classification, DeviceStatus};
use super::super::{BufferArena, BufferConfig, IO_UNIT, PoolKind, PoolSpec};
use super::admin::AdminRequest;
use super::disk::{SCRIPTED_CTRLR, SCRIPTED_NS, SCRIPTED_QPAIR, SpdkDisk};
use super::limits::{
    Limits, MAX_COMMAND, NamespaceFacts, SPLIT_AT_GRANT, children, completion_cap,
};
use super::native::{Native, Spdk};
use crate::native::Unregistered;
use crate::storage::ledger::EngineBudget;
use crate::storage::os::{HugepageSize, OsCode, Platform};
use crate::storage::placement::{NodeMask, Topology};
use crate::storage::test_platform::TestPlatform;

/// The live controller, namespace and qpair behind the scripted driver's handles.
#[derive(Clone, Copy)]
struct Handles {
    ctrlr: *mut sys::spdk_nvme_ctrlr,
    ns: *mut sys::spdk_nvme_ns,
    qpair: *mut sys::spdk_nvme_qpair,
}

thread_local! {
    static LIVE: Cell<Option<Handles>> = const { Cell::new(None) };
}

fn live() -> Handles {
    LIVE.get().expect("attach set the live handles")
}

fn ctrlr(handle: *mut sys::spdk_nvme_ctrlr) -> *mut sys::spdk_nvme_ctrlr {
    if handle.addr() == SCRIPTED_CTRLR {
        live().ctrlr
    } else {
        handle
    }
}

fn ns(handle: *mut sys::spdk_nvme_ns) -> *mut sys::spdk_nvme_ns {
    if handle.addr() == SCRIPTED_NS {
        live().ns
    } else {
        handle
    }
}

fn qpair(handle: *mut sys::spdk_nvme_qpair) -> *mut sys::spdk_nvme_qpair {
    if handle.addr() == SCRIPTED_QPAIR {
        live().qpair
    } else {
        handle
    }
}

/// [`StandIn`] maps scripted handles to live handles and forwards calls through [`Spdk`].
#[derive(Debug)]
struct StandIn;

macro_rules! forward {
    ($method:ident($($argument:expr),*)) => {
        // SAFETY: the caller meets the contract of the `Native` method of the same name, and `ctrlr`, `ns` and
        // `qpair` map handle arguments to their live counterparts.
        unsafe { Spdk::$method($($argument),*) }
    };
}

// SAFETY: `StandIn` preserves `Spdk`'s `Native` contract by forwarding each call to the matching method and
// mapping handle arguments to their live counterparts.
unsafe impl Native for StandIn {
    unsafe fn connect_options(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>) {
        forward!(connect_options(opts, exhid));
    }

    unsafe fn connect(
        trid: &sys::spdk_nvme_transport_id,
        opts: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        forward!(connect(trid, opts))
    }

    unsafe fn reservation_register(
        handle: *mut sys::spdk_nvme_ns,
        queue: *mut sys::spdk_nvme_qpair,
        payload: *mut sys::spdk_nvme_reservation_register_data,
        action: u32,
        cptpl: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(reservation_register(
            ns(handle),
            qpair(queue),
            payload,
            action,
            cptpl,
            callback,
            arg
        ))
    }

    unsafe fn reservation_report(
        handle: *mut sys::spdk_nvme_ns,
        queue: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(reservation_report(
            ns(handle),
            qpair(queue),
            payload,
            len,
            callback,
            arg
        ))
    }

    unsafe fn reservation_acquire(
        handle: *mut sys::spdk_nvme_ns,
        queue: *mut sys::spdk_nvme_qpair,
        payload: *mut sys::spdk_nvme_reservation_acquire_data,
        action: u32,
        rtype: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(reservation_acquire(
            ns(handle),
            qpair(queue),
            payload,
            action,
            rtype,
            callback,
            arg
        ))
    }

    unsafe fn controller_data(
        handle: *mut sys::spdk_nvme_ctrlr,
    ) -> *const sys::spdk_nvme_ctrlr_data {
        forward!(controller_data(ctrlr(handle)))
    }

    unsafe fn pci_ids(handle: *mut sys::spdk_nvme_ctrlr) -> Option<(u16, u16)> {
        forward!(pci_ids(ctrlr(handle)))
    }

    unsafe fn first_active_namespace(handle: *mut sys::spdk_nvme_ctrlr) -> u32 {
        forward!(first_active_namespace(ctrlr(handle)))
    }

    unsafe fn next_active_namespace(handle: *mut sys::spdk_nvme_ctrlr, previous: u32) -> u32 {
        forward!(next_active_namespace(ctrlr(handle), previous))
    }

    unsafe fn namespace(handle: *mut sys::spdk_nvme_ctrlr, nsid: u32) -> *mut sys::spdk_nvme_ns {
        forward!(namespace(ctrlr(handle), nsid))
    }

    unsafe fn namespace_data(handle: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        forward!(namespace_data(ns(handle)))
    }

    unsafe fn namespace_facts(
        handle: *mut sys::spdk_nvme_ctrlr,
        namespace: *mut sys::spdk_nvme_ns,
        opts: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        forward!(namespace_facts(ctrlr(handle), ns(namespace), opts))
    }

    unsafe fn alloc_io_qpair(
        handle: *mut sys::spdk_nvme_ctrlr,
        opts: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        forward!(alloc_io_qpair(ctrlr(handle), opts))
    }

    unsafe fn register_timeout(
        handle: *mut sys::spdk_nvme_ctrlr,
        io_us: u64,
        admin_us: u64,
        callback: sys::spdk_nvme_timeout_cb,
        arg: *mut c_void,
    ) {
        forward!(register_timeout(
            ctrlr(handle),
            io_us,
            admin_us,
            callback,
            arg
        ));
    }

    unsafe fn read(
        handle: *mut sys::spdk_nvme_ns,
        queue: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(read(
            ns(handle),
            qpair(queue),
            payload,
            lba,
            count,
            callback,
            arg
        ))
    }

    unsafe fn write(
        handle: *mut sys::spdk_nvme_ns,
        queue: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(write(
            ns(handle),
            qpair(queue),
            payload,
            lba,
            count,
            callback,
            arg
        ))
    }

    unsafe fn process_completions(queue: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        forward!(process_completions(qpair(queue), limit))
    }

    unsafe fn is_failed(handle: *mut sys::spdk_nvme_ctrlr) -> bool {
        forward!(is_failed(ctrlr(handle)))
    }

    unsafe fn disconnect(handle: *mut sys::spdk_nvme_ctrlr) -> i32 {
        forward!(disconnect(ctrlr(handle)))
    }

    unsafe fn process_admin_completions(handle: *mut sys::spdk_nvme_ctrlr) -> i32 {
        forward!(process_admin_completions(ctrlr(handle)))
    }

    unsafe fn registers(handle: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        forward!(registers(ctrlr(handle)))
    }

    unsafe fn free_io_qpair(queue: *mut sys::spdk_nvme_qpair) -> i32 {
        forward!(free_io_qpair(qpair(queue)))
    }

    unsafe fn detach(handle: *mut sys::spdk_nvme_ctrlr) -> i32 {
        forward!(detach(ctrlr(handle)))
    }

    unsafe fn get_feature(
        handle: *mut sys::spdk_nvme_ctrlr,
        feature: u8,
        cdw11: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(get_feature(
            ctrlr(handle),
            feature,
            cdw11,
            payload,
            len,
            callback,
            arg
        ))
    }

    unsafe fn get_log_page(
        handle: *mut sys::spdk_nvme_ctrlr,
        log_page: u8,
        nsid: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        forward!(get_log_page(
            ctrlr(handle),
            log_page,
            nsid,
            payload,
            len,
            callback,
            arg
        ))
    }
}

const ARENA_BYTES: usize = 16 << 20;
const TERMINAL_WAIT: Duration = Duration::from_secs(10);

unsafe extern "C" {
    /// Returns `size` zeroed bytes aligned to `align` from the memory the SPDK environment registered, or null.
    fn spdk_dma_zmalloc(size: usize, align: usize, unused: *mut u64) -> *mut c_void;
}

const TWO_MIB: usize = 2 << 20;

thread_local! {
    /// The start address and byte length from this thread's last call to `spdk_mem_register`, regardless of its
    /// return value.
    static REGISTERED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

unsafe extern "C" fn register_segments(
    list: *const sys::rte_memseg_list,
    _arg: *mut c_void,
) -> i32 {
    // SAFETY: `rte_memseg_list_walk` passes a live list, whose `base_va` and `len` name its reserved range.
    let (base, len) = unsafe { ((*list).__bindgen_anon_1.base_va, (*list).len) };
    let first = base.addr().next_multiple_of(TWO_MIB);
    let whole = (base.addr() + len).saturating_sub(first) / TWO_MIB * TWO_MIB;
    // SAFETY: `first` and `whole` name the 2 MiB chunks that lie inside the list's reserved range.
    let registered = unsafe { sys::spdk_mem_register(base.with_addr(first), whole) };
    println!(
        "MEMORY base={base:?} len={len} first={first:#x} whole={whole} registered={registered}"
    );
    REGISTERED.set((first, whole));
    registered
}

fn target_read_and_write_commands() -> (u64, u64) {
    let rpc = std::env::var("KESTRIKE_OUTSIDE_STANDIN_RPC").expect("the target's RPC socket");
    let mut stream = UnixStream::connect(rpc).expect("the RPC socket connects");
    let ask = r#"{"jsonrpc":"2.0","method":"bdev_get_iostat","id":1,"params":{"name":"Malloc0"}}"#;
    stream.write_all(ask.as_bytes()).expect("the request");
    let (mut text, mut depth, mut opened) = (String::new(), 0_i32, false);
    let mut byte = [0_u8; 1];
    while !(opened && depth == 0) {
        let read = stream.read(&mut byte).expect("the answer");
        assert_eq!(read, 1, "the answer ended early: {text}");
        match byte[0] {
            b'{' => (depth, opened) = (depth + 1, true),
            b'}' => depth -= 1,
            _ => {}
        }
        text.push(char::from(byte[0]));
    }
    let field = |name: &str| -> u64 {
        let key = format!("\"{name}\":");
        let at = text.find(&key).expect("the field is in the answer");
        let rest = text[at + key.len()..].trim_start();
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        rest[..end].parse().expect("the field is a number")
    };
    (field("num_read_ops"), field("num_write_ops"))
}

fn signal_target(name: &str) {
    let pid = std::env::var("KESTRIKE_OUTSIDE_STANDIN_PID").expect("the target's process");
    let status = std::process::Command::new("kill")
        .args([name, &pid])
        .status()
        .expect("kill runs");
    assert!(status.success(), "kill {name} {pid}");
}

fn answer(result: Result<(), SubmitRefusal>) -> String {
    match result {
        Ok(()) => "Ok".to_owned(),
        Err(refusal) => format!("{:?}/{:?}", refusal.reason, refusal.code),
    }
}

fn succeeded(terminals: &[Completion], len: u32) -> bool {
    terminals
        .iter()
        .all(|terminal| terminal.status.classify(len) == Classification::Success)
}

fn statuses(terminals: &[Completion]) -> Vec<DeviceStatus> {
    terminals.iter().map(|terminal| terminal.status).collect()
}

fn pick_until(disk: &mut SpdkDisk<'_, StandIn>, count: usize, within: Duration) -> Vec<Completion> {
    let mut out = Vec::with_capacity(count.max(1));
    let until = Instant::now() + within;
    while out.len() < count && Instant::now() < until {
        let room = count - out.len();
        disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    }
    out
}

struct Attached {
    disk: SpdkDisk<'static, StandIn>,
    facts: NamespaceFacts,
    limits: Limits,
    pool: u32,
    entries: u32,
    mapped: bool,
    arena: NonNull<u8>,
}

impl Attached {
    fn pointer(&self, at: usize, len: u32) -> NonNull<u8> {
        let end = at
            .checked_add(len as usize)
            .expect("the range's end fits usize");
        assert!(end <= ARENA_BYTES, "the range lies in the arena");
        // SAFETY: `at <= end <= ARENA_BYTES`, the arena's allocated length, so the offset stays within the allocation or one past its end.
        unsafe { self.arena.add(at) }
    }

    fn memory(&self, at: usize, len: u32) -> DmaRange {
        DmaRange::new(self.pointer(at, len), at, len)
    }

    fn fill(&self, at: usize, len: u32, seed: u64) {
        // SAFETY: `pointer` checked that `len` bytes at `at` lie in the arena, and the caller has no command outstanding on them.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(self.pointer(at, len).as_ptr(), len as usize) };
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
    }

    fn equal(&self, left: usize, right: usize, len: u32) -> bool {
        // SAFETY: `pointer` checked that `len` bytes at `left` and at `right` lie in the arena, and the caller has no command outstanding on either range.
        unsafe {
            std::slice::from_raw_parts(self.pointer(left, len).as_ptr(), len as usize)
                == std::slice::from_raw_parts(self.pointer(right, len).as_ptr(), len as usize)
        }
    }

    /// # Safety
    ///
    /// The caller reserves the `len` arena bytes at `at` for the command from submission until refusal or terminal completion.
    unsafe fn submit(
        &mut self,
        write: bool,
        token: u64,
        start: u64,
        len: u32,
        at: usize,
    ) -> Result<(), SubmitRefusal> {
        let range = DeviceRange::new(start, len).expect("a device range");
        let (token, memory) = (CommandToken::from_raw(token), self.memory(at, len));
        // SAFETY: The caller reserves the arena range for the command until refusal or terminal completion.
        unsafe {
            if write {
                self.disk.submit_write(token, range, memory)
            } else {
                self.disk.submit_read(token, range, memory)
            }
        }
    }
}

fn requested(name: &str) -> Option<u32> {
    std::env::var(name)
        .ok()
        .map(|value| value.parse().expect("a count"))
}

fn attach(name: &str) -> Attached {
    SPLIT_AT_GRANT.set(std::env::var("KESTRIKE_OUTSIDE_STANDIN_SPLIT").as_deref() == Ok("1"));
    let depth = requested("KESTRIKE_OUTSIDE_STANDIN_DEPTH").unwrap_or(16);
    let mut env = sys::spdk_env_opts {
        opts_size: size_of::<sys::spdk_env_opts>(),
        ..Default::default()
    };
    // SAFETY: `env.opts_size` matches the writable storage passed to `spdk_env_opts_init`.
    unsafe { sys::spdk_env_opts_init(&mut env) };
    env.name = c"kestrike-standin".as_ptr();
    env.core_mask = c"[1]".as_ptr();
    env.main_core = 1;
    env.shm_id = -1;
    env.mem_size = 1024;
    env.no_pci = true;
    env.no_huge = true;
    env.iova_mode = c"va".as_ptr();
    // SAFETY: `spdk_env_opts_init` initialized `env`, and its string pointers name constants that outlive the call.
    let started = unsafe { sys::spdk_env_init(&env) };
    assert_eq!(started, 0, "the environment starts");
    let text = std::env::var("KESTRIKE_OUTSIDE_STANDIN").expect("the target's transport ID");
    let mapped = text.contains("VFIOUSER");
    if mapped {
        // SAFETY: `register_segments` uses only the live list supplied by `rte_memseg_list_walk`, so the
        // callback argument may be null.
        let registered =
            unsafe { sys::rte_memseg_list_walk(Some(register_segments), std::ptr::null_mut()) };
        assert_eq!(registered, 0, "the environment's memory registers");
        // `register_segments` registers only complete, aligned 2 MiB chunks.
        // SAFETY: `spdk_dma_zmalloc` returns null on failure; a successful allocation remains live until freed.
        let tail = unsafe { spdk_dma_zmalloc(2 * TWO_MIB, 4096, std::ptr::null_mut()) };
        println!("MEMORY tail={tail:?}");
        assert!(!tail.is_null(), "the tail allocates");
    }
    let text = CString::new(text).expect("a transport ID");
    let mut trid = sys::spdk_nvme_transport_id::default();
    let mut opts = sys::spdk_nvme_ctrlr_opts::default();
    let mut defaults = sys::spdk_nvme_io_qpair_opts::default();
    // SAFETY: `spdk_env_init` returned 0 on this thread, each structure passed is fully sized, `text` is a
    // NUL-terminated string, and each returned handle is checked for null before its use.
    let (handles, facts, limits, pool) = unsafe {
        let parsed = sys::spdk_nvme_transport_id_parse(&mut trid, text.as_ptr());
        assert_eq!(parsed, 0, "the transport ID parses");
        Spdk::connect_options(&mut opts, Some([7; 16]));
        opts.keep_alive_timeout_ms = 0;
        opts.disable_read_changed_ns_list_log_page = 1;
        let ctrlr = Spdk::connect(&trid, &opts);
        assert!(!ctrlr.is_null(), "the controller connects");
        let ns = Spdk::namespace(ctrlr, Spdk::first_active_namespace(ctrlr));
        assert!(!ns.is_null(), "the controller has an active namespace");
        let facts = Spdk::namespace_facts(ctrlr, ns, &mut defaults);
        let limits = facts.limits(depth).expect("the namespace backs the driver");
        assert!(!SPLIT_AT_GRANT.get() || limits.transfer == MAX_COMMAND);
        let mut sized = defaults;
        sized.io_queue_size =
            requested("KESTRIKE_OUTSIDE_STANDIN_QUEUE").unwrap_or(limits.io_queue_size);
        sized.io_queue_requests = match requested("KESTRIKE_OUTSIDE_STANDIN_POOL") {
            Some(0) => limits.io_queue_requests,
            Some(pool) => pool,
            None => sized.io_queue_requests.max(limits.io_queue_requests),
        };
        sized.__bindgen_anon_1.delay_cmd_submit = true;
        let qpair = Spdk::alloc_io_qpair(ctrlr, &sized);
        assert!(!qpair.is_null(), "the qpair opens");
        (
            Handles { ctrlr, ns, qpair },
            facts,
            limits,
            (sized.io_queue_requests, sized.io_queue_size),
        )
    };
    let (pool, entries) = pool;
    LIVE.set(Some(handles));
    println!(
        "FACTS split={} grant={} boundary={} sector={} queue={} entries={entries} transfer={} depth={} reserved_requests={} pool={pool}",
        SPLIT_AT_GRANT.get(),
        facts.max_transfer,
        facts.boundary,
        facts.sector_size,
        facts.max_queue_size,
        limits.transfer,
        limits.depth,
        limits.io_queue_requests,
    );
    let layout = Layout::from_size_align(ARENA_BYTES, 4096).expect("a layout");
    let arena = if mapped {
        // SAFETY: the environment started on this thread, and the call returns null or `ARENA_BYTES` zeroed bytes
        // aligned to 4096 that stay allocated for the process's life.
        unsafe { spdk_dma_zmalloc(ARENA_BYTES, 4096, std::ptr::null_mut()) }.cast::<u8>()
    } else {
        // SAFETY: `layout` has the positive size `ARENA_BYTES`.
        unsafe { alloc_zeroed(layout) }
    };
    let arena = NonNull::new(arena).expect("the arena allocates");
    if mapped {
        let (first, whole) = REGISTERED.get();
        let at = arena.addr().get();
        println!("MEMORY arena={at:#x}");
        assert!(
            first <= at && at + ARENA_BYTES <= first + whole,
            "the arena lies in the registered chunks"
        );
    }
    let mut disk = SpdkDisk::<StandIn>::scripted(&format!("standin:{name}"), limits);
    disk.mark_verified(DmaRange::new(arena, 0, 4096));
    Attached {
        disk,
        facts,
        limits,
        pool,
        entries,
        mapped,
        arena,
    }
}

const READ_BACK_AT: usize = 1 << 20;
const CALLS: [(u64, u32); 8] = [
    (0, 4096),
    (4096, 16_384),
    (0, 131_072),
    (4096, 131_072),
    (0, 135_168),
    (0, 262_144),
    (126_976, 262_144),
    (1_048_576, 258_048),
];

fn the_driver_reads_back_what_it_wrote_on_a_live_controller() {
    let mut attached = attach("round-trip");
    let transfer = attached.limits.transfer;
    for (index, (start, len)) in CALLS.into_iter().enumerate() {
        let token = 2 * index as u64;
        attached.fill(0, len, token + 1);
        let before = target_read_and_write_commands();
        // SAFETY: After an accepted write, the assertion below requires its terminal before the case accesses the
        // source range again.
        let wrote = unsafe { attached.submit(true, token, start, len, 0) };
        let written = pick_until(
            &mut attached.disk,
            usize::from(wrote.is_ok()),
            TERMINAL_WAIT,
        );
        assert_eq!(written.len(), usize::from(wrote.is_ok()));
        // SAFETY: After an accepted read, the assertion below requires its terminal before the case accesses the
        // range at `READ_BACK_AT`.
        let read = unsafe { attached.submit(false, token + 1, start, len, READ_BACK_AT) };
        let read_back = pick_until(&mut attached.disk, usize::from(read.is_ok()), TERMINAL_WAIT);
        assert_eq!(read_back.len(), usize::from(read.is_ok()));
        let after = target_read_and_write_commands();
        attached.fill(2 * READ_BACK_AT, len, token + 1);
        let equal = attached.equal(0, READ_BACK_AT, len)
            && attached.equal(2 * READ_BACK_AT, READ_BACK_AT, len);
        println!(
            "CALL start={start} len={len} write={} write_terminals={:?} read={} read_terminals={:?} device_writes={} device_reads={} equal={equal}",
            answer(wrote),
            statuses(&written),
            answer(read),
            statuses(&read_back),
            after.1 - before.1,
            after.0 - before.0,
        );
        if len <= transfer {
            assert!(
                wrote.is_ok() && read.is_ok(),
                "the driver accepts {len} bytes"
            );
            assert!(succeeded(&written, len) && succeeded(&read_back, len));
            assert!(equal, "the read returns the written bytes");
            let runs = u64::from(len.div_ceil(attached.facts.max_transfer));
            if attached.facts.boundary == 0 {
                assert_eq!((after.1 - before.1, after.0 - before.0), (runs, runs));
            }
        } else {
            assert!(wrote.is_err() && read.is_err());
            assert_eq!(after, before, "a refused command reaches no device");
        }
    }
    let witness = attached.disk.witness();
    println!(
        "END lost={} event={:?} strays={}",
        attached.disk.lost(),
        attached.disk.controller_event(),
        witness.strays
    );
    assert!(!attached.disk.lost() && witness.strays == 0);
}

fn the_whole_depth_stands_outstanding_at_the_largest_command() {
    let mut attached = attach("depth");
    let (depth, transfer) = (attached.limits.depth as usize, attached.limits.transfer);
    let shift = u64::from(requested("KESTRIKE_OUTSIDE_STANDIN_SHIFT").unwrap_or(0));
    let before = target_read_and_write_commands();
    signal_target("-STOP");
    let mut answers = Vec::new();
    for index in 0..=depth {
        let at = index * transfer as usize;
        // SAFETY: Each accepted command has exclusive access to its `transfer`-byte arena range starting at `at` until completion.
        answers
            .push(unsafe { attached.submit(false, index as u64, at as u64 + shift, transfer, at) });
    }
    let accepted = answers.iter().filter(|answer| answer.is_ok()).count();
    let held = pick_until(&mut attached.disk, accepted, Duration::from_millis(300));
    let outstanding = attached.disk.witness();
    signal_target("-CONT");
    let terminals = pick_until(&mut attached.disk, accepted - held.len(), TERMINAL_WAIT);
    let after = target_read_and_write_commands();
    let refused: Vec<String> = answers
        .iter()
        .filter(|answer| answer.is_err())
        .map(|refusal| answer(*refusal))
        .collect();
    println!(
        "DEPTH depth={depth} transfer={transfer} shift={shift} pool={} submitted={} accepted={accepted} refused={refused:?} outstanding={} staged_while_stopped={} terminals_while_stopped={} terminals={} success={} device_reads={} lost={}",
        attached.pool,
        answers.len(),
        outstanding.accepted,
        outstanding.staged,
        held.len(),
        terminals.len(),
        succeeded(&terminals, transfer),
        after.0 - before.0,
        attached.disk.lost(),
    );
    assert_eq!(
        terminals.len(),
        accepted,
        "each accepted command ends in one terminal"
    );
    assert!(succeeded(&terminals, transfer) && !attached.disk.lost());
    let exact = attached.facts.boundary == 0 || attached.facts.boundary.is_power_of_two();
    if exact && attached.pool >= attached.limits.io_queue_requests {
        assert_eq!(
            accepted, depth,
            "the reserved requests carry the whole depth"
        );
        assert_eq!(
            refused,
            ["QueueFull/None"],
            "the driver refuses the command past its depth"
        );
    }
}

const IO_TIMEOUT_US: u64 = 300_000;
const ADMIN_TIMEOUT_US: u64 = 60_000_000;

thread_local! {
    static TIMED_OUT: std::cell::RefCell<Vec<u16>> = const { std::cell::RefCell::new(Vec::new()) };
}

extern "C" fn record_timeout(
    _arg: *mut c_void,
    _ctrlr: *mut sys::spdk_nvme_ctrlr,
    _qpair: *mut sys::spdk_nvme_qpair,
    cid: u16,
) {
    TIMED_OUT.with_borrow_mut(|reports| reports.push(cid));
}

fn a_stalled_command_draws_one_timeout_report_for_each_run() {
    let mut attached = attach("timeout");
    // SAFETY: the controller in `LIVE` is connected, this thread makes every call on it, and `record_timeout`
    // uses only `cid`.
    unsafe {
        Spdk::register_timeout(
            live().ctrlr,
            IO_TIMEOUT_US,
            ADMIN_TIMEOUT_US,
            Some(record_timeout),
            std::ptr::null_mut(),
        );
    }
    let transfer = attached.limits.transfer;
    let runs = transfer.div_ceil(attached.facts.max_transfer) as usize;
    signal_target("-STOP");
    // SAFETY: The command has exclusive access to the first `transfer` arena bytes until completion.
    let submitted = unsafe { attached.submit(false, 0, 0, transfer, 0) };
    let held = pick_until(
        &mut attached.disk,
        1,
        Duration::from_micros(4 * IO_TIMEOUT_US),
    );
    let reported = TIMED_OUT.take();
    for cid in &reported {
        attached.disk.report_timeout(*cid);
    }
    let (counted, last) = attached.disk.timeouts();
    let lost_while_stalled = attached.disk.lost();
    signal_target("-CONT");
    let terminals = pick_until(&mut attached.disk, 1 - held.len(), TERMINAL_WAIT);
    println!(
        "TIMEOUT transfer={transfer} runs={runs} threshold_us={IO_TIMEOUT_US} submit={} terminals_while_stopped={} reported_command_ids={reported:?} counted={counted} last_command_id={:?} lost_while_stalled={lost_while_stalled} terminals={:?} reports_at_end={} lost={}",
        answer(submitted),
        held.len(),
        last.map(|(_, cid)| cid),
        statuses(&terminals),
        TIMED_OUT.with_borrow(Vec::len),
        attached.disk.lost(),
    );
    assert!(submitted.is_ok() && held.is_empty());
    assert_eq!(
        reported.len(),
        runs,
        "one report for each run at the device"
    );
    assert_eq!(counted, runs as u64);
    assert!(terminals.len() == 1 && succeeded(&terminals, transfer) && !attached.disk.lost());
}

const STOP_CALLS: usize = 40;

fn stop_calls(disk: &mut SpdkDisk<'_, StandIn>) -> Vec<QuiesceStatus> {
    (0..STOP_CALLS)
        .map(|_| {
            let status = disk.quiesce();
            std::thread::sleep(Duration::from_millis(50));
            status
        })
        .collect()
}

fn a_killed_target_turns_the_driver_gone_with_its_commands_outstanding() {
    let mut attached = attach("lost");
    watch_timeouts();
    signal_target("-STOP");
    let mut answers = Vec::new();
    for index in 0..2_u64 {
        let at = index as usize * 4096;
        // SAFETY: Each accepted command has exclusive access to its 4096-byte arena range starting at `at` until completion.
        answers.push(unsafe { attached.submit(index == 1, index, at as u64, 4096, at) });
    }
    let sent = pick_until(&mut attached.disk, 2, Duration::from_millis(300));
    signal_target("-KILL");
    let delivered = pick_until(&mut attached.disk, 2 - sent.len(), Duration::from_secs(3));
    let reported = TIMED_OUT.take();
    for cid in &reported {
        attached.disk.report_timeout(*cid);
    }
    let (counted, _) = attached.disk.timeouts();
    println!(
        "LOST timeout_reports={} counted={counted} threshold_us={IO_TIMEOUT_US}",
        reported.len()
    );
    let witness = attached.disk.witness();
    // SAFETY: The command has exclusive access to the 4096 arena bytes at 8192 until refusal or completion.
    let later = unsafe { attached.submit(false, 2, 8192, 4096, 8192) };
    // SAFETY: the controller behind the scripted handle is connected and this thread makes every call on it.
    let (cc, csts) =
        unsafe { StandIn::registers(std::ptr::without_provenance_mut(SCRIPTED_CTRLR)) };
    let mut further = 0;
    let filled = loop {
        let at = (3 + further) * 4096;
        // SAFETY: the case leaves the 4096 arena bytes at `at` untouched from this submit on.
        let next = unsafe { attached.submit(false, 3 + further as u64, at as u64, 4096, at) };
        if next.is_err() || further == 64 {
            break next;
        }
        further += 1;
    };
    println!(
        "LOST further_accepts={further} then={} depth={} ready={}",
        answer(filled),
        attached.limits.depth,
        attached.disk.ready()
    );
    println!(
        "LOST answers={:?} terminals_before_kill={} terminals_after_kill={:?} lost={} event={:?} accepted={} staged={} certified={} strays={} later={} cc={cc:#x} csts={csts:#x}",
        answers
            .iter()
            .map(|result| answer(*result))
            .collect::<Vec<_>>(),
        sent.len(),
        statuses(&delivered),
        attached.disk.lost(),
        attached.disk.controller_event(),
        witness.accepted,
        witness.staged,
        witness.certified,
        witness.strays,
        answer(later),
    );
    let stops = stop_calls(&mut attached.disk);
    let stopped = stops
        .iter()
        .position(|status| *status == QuiesceStatus::Stopped);
    let after = attached.disk.witness();
    let late = pick_until(&mut attached.disk, 2, Duration::from_millis(100));
    println!(
        "LOST stop first={:?} last={:?} stopped_at={stopped:?} report={:?} accepted={} staged={} terminals_after_stop={}",
        stops[0],
        stops[STOP_CALLS - 1],
        after.stop,
        after.accepted,
        after.staged,
        late.len(),
    );
    let detached = attached.disk.detach(&Unregistered::scripted()).is_ok();
    println!("LOST detach={detached}");
    assert!(sent.is_empty() && delivered.is_empty());
    assert_eq!(
        later.is_err(),
        !attached.mapped,
        "the driver refuses the next submit over TCP and accepts it on the PCIe-shaped queue"
    );
}

fn a_stop_of_a_live_controller_reports_its_register_reads() {
    let mut attached = attach("stop");
    // SAFETY: The command has exclusive access to the first 4096 arena bytes until completion.
    let wrote = unsafe { attached.submit(true, 0, 0, 4096, 0) };
    let written = pick_until(&mut attached.disk, 1, TERMINAL_WAIT);
    let stops = stop_calls(&mut attached.disk);
    let stopped = stops
        .iter()
        .position(|status| *status == QuiesceStatus::Stopped);
    let witness = attached.disk.witness();
    println!(
        "STOP write={} terminals={:?} first={:?} last={:?} stopped_at={stopped:?} report={:?}",
        answer(wrote),
        statuses(&written),
        stops[0],
        stops[STOP_CALLS - 1],
        witness.stop,
    );
    let detached = attached.disk.detach(&Unregistered::scripted()).is_ok();
    println!("STOP detach={detached}");
    assert!(wrote.is_ok() && succeeded(&written, 4096));
    assert_eq!(detached, stopped.is_some());
}

const HEALTH_LOG_PAGE: u8 = 0x02;
const HEALTH_LEN: usize = 512;

fn counter(page: &[u8; HEALTH_LEN], at: usize) -> u128 {
    u128::from_le_bytes(page[at..at + 16].try_into().expect("sixteen bytes"))
}

fn the_health_log_page_reads_through_the_native_log_page_call() {
    let _attached = attach("health");
    let handle = std::ptr::without_provenance_mut(SCRIPTED_CTRLR);
    let request = NonNull::from(Box::leak(Box::new(AdminRequest::<HEALTH_LEN>::new())));
    // SAFETY: `request` is leaked, so SPDK's payload and callback pointers stay valid; this thread makes every call
    // on the controller, and the callback writes `status` inside the submit or an admin poll.
    let (submitted, status, page) = unsafe {
        let (payload, len, callback, arg) = AdminRequest::command(request);
        let submitted = StandIn::get_log_page(
            handle,
            HEALTH_LOG_PAGE,
            u32::MAX,
            payload,
            len,
            callback,
            arg,
        );
        let until = Instant::now() + TERMINAL_WAIT;
        while submitted == 0 && (*request.as_ptr()).status.is_none() && Instant::now() < until {
            StandIn::process_admin_completions(handle);
        }
        (
            submitted,
            (*request.as_ptr()).status,
            (*request.as_ptr()).payload,
        )
    };
    println!(
        "HEALTH submit={submitted} status={status:?} critical_warning={} temperature_k={} spare={} spare_threshold={} used={} units_read={} units_written={} read_commands={} write_commands={} media_errors={} nonzero_bytes={}",
        page[0],
        u16::from_le_bytes([page[1], page[2]]),
        page[3],
        page[4],
        page[5],
        counter(&page, 32),
        counter(&page, 48),
        counter(&page, 64),
        counter(&page, 80),
        counter(&page, 160),
        page.iter().filter(|byte| **byte != 0).count(),
    );
    assert_eq!(submitted, 0, "SPDK accepts the command");
    assert!(status.is_some(), "the command completes");
}

const CONTRACT_POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 8,
        buffer_len: 16_384,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 8,
        buffer_len: 16_384,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

struct Registered(TestPlatform);

// SAFETY: `map_hugepages` returns `len` zeroed bytes from `spdk_dma_zmalloc`, aligned to the hugepage size, and
// `unmap` leaves that allocation in place.
unsafe impl Platform for Registered {
    fn page_size(&self) -> Result<usize, OsCode> {
        self.0.page_size()
    }

    fn map_inaccessible(&self, len: usize) -> Result<NonNull<u8>, OsCode> {
        self.0.map_inaccessible(len)
    }

    fn map_hugepages(&self, len: usize, size: HugepageSize) -> Result<NonNull<u8>, OsCode> {
        // SAFETY: `spdk_dma_zmalloc` returns null on failure; a successful allocation remains live until freed.
        let base = unsafe { spdk_dma_zmalloc(len, size.bytes(), std::ptr::null_mut()) };
        NonNull::new(base.cast::<u8>()).ok_or(OsCode(12))
    }

    unsafe fn advise_huge_pages(&self, base: NonNull<u8>, len: usize) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::advise_huge_pages`'s preconditions for `base` and `len`.
        unsafe { self.0.advise_huge_pages(base, len) }
    }

    unsafe fn advise_normal_pages(&self, base: NonNull<u8>, len: usize) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::advise_normal_pages`'s preconditions for `base` and `len`.
        unsafe { self.0.advise_normal_pages(base, len) }
    }

    unsafe fn protect_read_write(&self, base: NonNull<u8>, len: usize) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::protect_read_write`'s preconditions for `base` and `len`.
        unsafe { self.0.protect_read_write(base, len) }
    }

    unsafe fn populate_write(&self, base: NonNull<u8>, len: usize) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::populate_write`'s preconditions for `base` and `len`.
        unsafe { self.0.populate_write(base, len) }
    }

    unsafe fn residency(
        &self,
        base: NonNull<u8>,
        len: usize,
        status: &mut [u8],
    ) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::residency`'s preconditions for `base`, `len` and `status`.
        unsafe { self.0.residency(base, len, status) }
    }

    unsafe fn unmap(&self, _base: NonNull<u8>, _len: usize) -> Result<(), OsCode> {
        Ok(())
    }

    fn topology(&self) -> Result<Topology, OsCode> {
        self.0.topology()
    }

    unsafe fn bind(&self, base: NonNull<u8>, len: usize, nodes: &NodeMask) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::bind`'s preconditions for `base` and `len`.
        unsafe { self.0.bind(base, len, nodes) }
    }

    unsafe fn check_bound(
        &self,
        base: NonNull<u8>,
        len: usize,
        nodes: &NodeMask,
    ) -> Result<(), OsCode> {
        // SAFETY: the caller satisfies `Platform::check_bound`'s preconditions for `base` and `len`.
        unsafe { self.0.check_bound(base, len, nodes) }
    }

    unsafe fn page_node(&self, page: NonNull<u8>) -> Result<usize, OsCode> {
        // SAFETY: the caller satisfies `Platform::page_node`'s preconditions for `page`.
        unsafe { self.0.page_node(page) }
    }

    fn clock_resolution(&self) -> Result<u64, OsCode> {
        self.0.clock_resolution()
    }

    fn now_ticks(&self) -> Option<u64> {
        self.0.now_ticks()
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    match (
        payload.downcast_ref::<&str>(),
        payload.downcast_ref::<String>(),
    ) {
        (Some(text), _) => (*text).to_owned(),
        (_, Some(text)) => text.clone(),
        _ => String::new(),
    }
}

fn contract_arena<P: Platform>(platform: P) -> &'static BufferArena<P> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).expect("node 0"),
        pools: &CONTRACT_POOLS,
    }
    .validate()
    .expect("a buffer configuration");
    let arena = BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX))
        .expect("the contract's arena");
    Box::leak(Box::new(arena))
}

fn contract_failure<P: Platform>(
    attached: &mut Attached,
    arena: &'static BufferArena<P>,
) -> Option<String> {
    let probe = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a write buffer");
    attached
        .disk
        .mark_verified(probe.range(IO_UNIT as u32).expect("a unit of the buffer"));
    drop(probe);
    let disk = &mut attached.disk;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `arena` is leaked, so its memory stays mapped behind an unwind, and the case acquires no
        // buffer after this call.
        unsafe {
            super::super::disk_contract::meets_the_disk_contract(
                disk,
                arena,
                Duration::ZERO,
                || {},
            );
        }
    }));
    outcome.err().map(|payload| panic_text(payload.as_ref()))
}

fn the_shared_disk_contract_runs_to_its_stop_proof_on_a_live_controller() {
    let mut attached = attach("contract");
    let failure = if attached.mapped {
        let arena = contract_arena(Registered(TestPlatform::heap(4096)));
        contract_failure(&mut attached, arena)
    } else {
        let arena = contract_arena(TestPlatform::heap(4096));
        contract_failure(&mut attached, arena)
    };
    let witness = attached.disk.witness();
    println!(
        "CONTRACT depth={} failure={failure:?} lost={} event={:?} accepted={} staged={} strays={} report={:?}",
        attached.limits.depth,
        attached.disk.lost(),
        attached.disk.controller_event(),
        witness.accepted,
        witness.staged,
        witness.strays,
        witness.stop,
    );
    if attached.mapped {
        assert_eq!(failure, None, "the contract holds whole");
    } else {
        assert_eq!(failure.as_deref(), Some("the device proved its stop"));
    }
}

fn watch_timeouts() {
    // SAFETY: `attach` connected the controller in `LIVE`, and `record_timeout` uses only its `cid` argument.
    unsafe {
        Spdk::register_timeout(
            live().ctrlr,
            IO_TIMEOUT_US,
            ADMIN_TIMEOUT_US,
            Some(record_timeout),
            std::ptr::null_mut(),
        );
    }
}

fn device_commands(start: u64, len: u32, grant: u32, boundary: u64) -> usize {
    let (mut at, end, mut count) = (start, start + u64::from(len), 0);
    while at < end {
        let piece = match boundary {
            0 => end,
            _ => ((at / boundary + 1) * boundary).min(end),
        };
        count += (piece - at).div_ceil(u64::from(grant)) as usize;
        at = piece;
    }
    count
}

fn each_run_of_the_whole_depth_holds_a_tracker() {
    let mut attached = attach("trackers");
    watch_timeouts();
    let (depth, transfer) = (attached.limits.depth as usize, attached.limits.transfer);
    let shift = u64::from(requested("KESTRIKE_OUTSIDE_STANDIN_SHIFT").unwrap_or(0));
    let boundary = u64::from(attached.facts.boundary) * u64::from(attached.facts.sector_size);
    let trackers = (attached.entries - completion_cap(attached.entries)) as usize;
    signal_target("-STOP");
    let (mut accepted, mut runs) = (0, 0);
    for index in 0..depth {
        let at = index * transfer as usize;
        // SAFETY: the case leaves the `transfer` arena bytes at `at` untouched until the command's terminal.
        let answer =
            unsafe { attached.submit(false, index as u64, at as u64 + shift, transfer, at) };
        accepted += usize::from(answer.is_ok());
        runs += device_commands(
            at as u64 + shift,
            transfer,
            attached.facts.max_transfer,
            boundary,
        );
    }
    let held = pick_until(
        &mut attached.disk,
        accepted,
        Duration::from_micros(4 * IO_TIMEOUT_US),
    );
    let reported = TIMED_OUT.take();
    for cid in &reported {
        attached.disk.report_timeout(*cid);
    }
    let (counted, _) = attached.disk.timeouts();
    signal_target("-CONT");
    let terminals = pick_until(&mut attached.disk, accepted - held.len(), TERMINAL_WAIT);
    println!(
        "TRACKERS entries={} trackers={trackers} depth={depth} shift={shift} runs={runs} accepted={accepted} terminals_while_stopped={} reported={} counted={counted} terminals={} success={} reports_at_end={} lost={}",
        attached.entries,
        held.len(),
        reported.len(),
        terminals.len(),
        succeeded(&terminals, transfer),
        TIMED_OUT.with_borrow(Vec::len),
        attached.disk.lost(),
    );
    assert!(accepted == depth && held.is_empty());
    assert_eq!(
        reported.len(),
        trackers.min(runs),
        "each run that holds a tracker draws one report"
    );
    if attached.entries == attached.limits.io_queue_size {
        assert_eq!(
            reported.len(),
            runs,
            "at the limits' queue size each run of the whole depth holds a tracker"
        );
    }
    assert!(
        terminals.len() == accepted && succeeded(&terminals, transfer) && !attached.disk.lost()
    );
}

fn a_stop_with_commands_outstanding_reports_what_it_leaves() {
    let mut attached = attach("held");
    watch_timeouts();
    let transfer = attached.limits.transfer;
    let mut answers = Vec::new();
    for (index, (write, len)) in [(true, 4096), (true, 4096), (false, transfer)]
        .into_iter()
        .enumerate()
    {
        let at = index * MAX_COMMAND as usize;
        // SAFETY: the case leaves the `len` arena bytes at `at` untouched from this submit on.
        answers.push(unsafe { attached.submit(write, index as u64, at as u64, len, at) });
    }
    let early = pick_until(&mut attached.disk, 3, Duration::from_millis(600));
    let reported = TIMED_OUT.take();
    println!(
        "HELD timeout_reports={} threshold_us={IO_TIMEOUT_US} ready={} lost={}",
        reported.len(),
        attached.disk.ready(),
        attached.disk.lost()
    );
    let before = attached.disk.witness();
    let started = Instant::now();
    let stops = stop_calls(&mut attached.disk);
    let stopped = stops
        .iter()
        .position(|status| *status == QuiesceStatus::Stopped);
    let after = attached.disk.witness();
    let late = pick_until(&mut attached.disk, 3, Duration::from_millis(300));
    println!(
        "HELD answers={:?} terminals_before_stop={} accepted_before={} first={:?} last={:?} stopped_at={stopped:?} stop_ms={} report={:?} accepted_after={} staged_after={} terminals_after_stop={:?}",
        answers
            .iter()
            .map(|result| answer(*result))
            .collect::<Vec<_>>(),
        early.len(),
        before.accepted,
        stops[0],
        stops[STOP_CALLS - 1],
        started.elapsed().as_millis(),
        after.stop,
        after.accepted,
        after.staged,
        statuses(&late),
    );
    let detached = attached.disk.detach(&Unregistered::scripted()).is_ok();
    println!("HELD detach={detached}");
    assert!(answers.iter().all(Result::is_ok));
    assert_eq!(detached, stopped.is_some());
}

type LiveCase = (&'static str, fn());

const LIVE_CASES: [LiveCase; 9] = [
    (
        "each_run_of_the_whole_depth_holds_a_tracker",
        each_run_of_the_whole_depth_holds_a_tracker,
    ),
    (
        "a_stop_with_commands_outstanding_reports_what_it_leaves",
        a_stop_with_commands_outstanding_reports_what_it_leaves,
    ),
    (
        "the_driver_reads_back_what_it_wrote_on_a_live_controller",
        the_driver_reads_back_what_it_wrote_on_a_live_controller,
    ),
    (
        "the_whole_depth_stands_outstanding_at_the_largest_command",
        the_whole_depth_stands_outstanding_at_the_largest_command,
    ),
    (
        "a_stalled_command_draws_one_timeout_report_for_each_run",
        a_stalled_command_draws_one_timeout_report_for_each_run,
    ),
    (
        "a_killed_target_turns_the_driver_gone_with_its_commands_outstanding",
        a_killed_target_turns_the_driver_gone_with_its_commands_outstanding,
    ),
    (
        "a_stop_of_a_live_controller_reports_its_register_reads",
        a_stop_of_a_live_controller_reports_its_register_reads,
    ),
    (
        "the_health_log_page_reads_through_the_native_log_page_call",
        the_health_log_page_reads_through_the_native_log_page_call,
    ),
    (
        "the_shared_disk_contract_runs_to_its_stop_proof_on_a_live_controller",
        the_shared_disk_contract_runs_to_its_stop_proof_on_a_live_controller,
    ),
];

#[test]
fn a_live_case_runs_where_the_environment_names_it() {
    let Ok(name) = std::env::var("KESTRIKE_OUTSIDE_STANDIN_CASE") else {
        return;
    };
    let (_, case) = LIVE_CASES
        .iter()
        .find(|(known, _)| *known == name)
        .expect("KESTRIKE_OUTSIDE_STANDIN_CASE names a live case");
    case();
    println!("RAN {name}");
}

fn planted(max_transfer: u32, boundary: u32) -> NamespaceFacts {
    NamespaceFacts {
        active: true,
        sector_size: 512,
        sectors: 1 << 27,
        metadata_size: 0,
        protection_type: 0,
        max_transfer,
        boundary,
        max_queue_size: 256,
    }
}

fn derived(
    fields: Fields,
    namespace: NamespaceFacts,
    command: u32,
) -> Result<PersistenceProfile, DeriveRefusal> {
    PersistenceProfile::derive(&facts(Fields {
        limits: TransferLimits {
            namespace_max: namespace.max_transfer,
            boundary: namespace.boundary,
            command,
        },
        ..fields
    }))
}

#[test]
fn the_profile_refuses_the_stripe_that_limits_accepts() {
    let namespace = planted(131_072, 100);
    let limits = namespace
        .limits(16)
        .expect("limits accepts a boundary of 100 sectors");
    assert_eq!((limits.transfer, limits.depth), (131_072, 16));
    for fields in [EBS, NVME_CD01] {
        assert_eq!(
            derived(fields, namespace, limits.transfer).err(),
            Some(DeriveRefusal::Atomics(
                AtomicsRefusal::StripeNotPowerOfTwo { stripe: 100 }
            ))
        );
        assert!(derived(fields, planted(131_072, 128), limits.transfer).is_ok());
    }
}

#[test]
fn under_the_split_the_profile_admits_a_unit_that_one_device_command_cannot_carry() {
    let namespace = planted(8192, 0);
    let present = namespace.limits(16).expect("the present limits").transfer;
    assert_eq!(
        derived(EBS, namespace, present).err(),
        Some(DeriveRefusal::Atomics(AtomicsRefusal::UnitExceedsCommand {
            unit_bytes: 16_384,
            command: 8192
        }))
    );
    SPLIT_AT_GRANT.set(true);
    let cut = namespace.limits(16).map(|limits| limits.transfer);
    SPLIT_AT_GRANT.set(false);
    let cut = cut.expect("the limits under the split");
    assert_eq!(cut, 262_144);
    let profile = derived(EBS, namespace, cut).expect("the profile under the split");
    let unit_bytes = profile.unit() * u64::from(profile.sector_size());
    assert_eq!(unit_bytes, 16_384);
    assert_eq!(children(16_384, namespace.max_transfer, 0), (2, 3));
}
