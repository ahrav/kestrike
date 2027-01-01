//! The native layer of the non-holder's runs: every call a driver makes passes through to the layer below, and the
//! layer counts what the driver asked of it.
//!
//! - COUNTS-AT-THE-SEAM: each reservation command, read, write, Set Features, Get Features and Get Log Page the
//!   driver hands the native layer is counted by kind before the layer below sees it, so a count of zero says the
//!   driver handed the library no command of that kind. The library's own commands inside a connect, its
//!   initialization's and a Set Features Host Identifier the connect's options ask for among them, never cross
//!   this seam and are not counted.
//! - BARRED-AHEAD-OF-THE-LIBRARY: a run states how many calls of each kind it may make. A call past that number
//!   answers `-EPERM` with no call of the layer below, which that layer's contract permits: no command reached
//!   it, so it holds no pointer of the call and runs no callback for it.
//! - Every other call passes through unchanged. The layer keeps the CC and CSTS words of the register reads, which
//!   on these runs are the stop's, and the controller ID of the Identify data the driver read.
//!
//! The tally is per thread, as a driver is: a run opens it with [`open`] before its attach.

use std::cell::RefCell;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr::NonNull;

use spdk_sys as sys;

use super::super::super::limits::NamespaceFacts;
use super::super::super::native::{Native, Pointers};

/// A count for each kind of command a driver can hand the native layer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) register: u32,
    pub(super) report: u32,
    pub(super) acquire: u32,
    pub(super) read: u32,
    pub(super) write: u32,
    pub(super) set_features: u32,
    pub(super) get_features: u32,
    pub(super) log_page: u32,
}

/// The register reads a run made: how many, and the CC and CSTS words of the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Registers {
    pub(super) reads: u64,
    pub(super) cc: u32,
    pub(super) csts: u32,
}

/// What the layer saw of one run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Tally {
    /// The calls of each kind the driver made, the refused ones included.
    pub(super) asked: Counts,
    /// The calls the layer refused ahead of the library.
    pub(super) refused: u32,
    /// Every native call of the run, of any kind.
    pub(super) calls: u64,
    pub(super) registers: Option<Registers>,
    /// The controller ID of the Identify data the driver last read.
    pub(super) controller: Option<u16>,
    /// The calls of each kind the run may hand the library.
    allowed: Counts,
    plant: u64,
}

thread_local! {
    static TALLY: RefCell<Tally> = RefCell::default();
}

/// Starts this thread's tally for a run that may hand the library `allowed` calls of each kind.
pub(super) fn open(allowed: Counts) {
    TALLY.set(Tally {
        allowed,
        ..Tally::default()
    });
}

pub(in crate::storage::device::spdk) const PLANTED: &str =
    "the seam ends its thread behind an accepted command";

pub(in crate::storage::device::spdk) fn open_wide() {
    let all = u32::MAX;
    open(Counts {
        register: all,
        report: all,
        acquire: all,
        read: all,
        write: all,
        set_features: all,
        get_features: all,
        log_page: all,
    });
}

pub(in crate::storage::device::spdk) fn plant(behind: u64) -> u64 {
    TALLY.with_borrow_mut(|tally| std::mem::replace(&mut tally.plant, behind))
}

fn planted(rc: i32) -> i32 {
    let due = TALLY.with_borrow_mut(|tally| {
        if rc != 0 || tally.plant == 0 {
            return false;
        }
        tally.plant -= 1;
        tally.plant == 0
    });
    assert!(!due, "{PLANTED}");
    rc
}

/// This thread's tally as it stands.
pub(super) fn tally() -> Tally {
    TALLY.with_borrow(|tally| *tally)
}

/// Counts one native call that hands the library no command.
fn passed() {
    TALLY.with_borrow_mut(|tally| tally.calls += 1);
}

/// Counts one command of the kind `of` selects, and says whether the run may hand it to the library. The counts
/// saturate, so no number of calls wraps a kind's count back under its allowance.
fn admitted(of: fn(&mut Counts) -> &mut u32) -> bool {
    TALLY.with_borrow_mut(|tally| {
        tally.calls = tally.calls.saturating_add(1);
        let asked = of(&mut tally.asked);
        *asked = asked.saturating_add(1);
        let asked = *asked;
        let admitted = asked <= *of(&mut tally.allowed);
        tally.refused = tally.refused.saturating_add(u32::from(!admitted));
        admitted
    })
}

/// The result of a call the layer refused.
const BARRED: i32 = -libc::EPERM;

/// `N` behind the counting seam.
pub(in crate::storage::device::spdk) struct Seam<N>(PhantomData<N>);

// SAFETY: each method either answers a nonzero result with no call of `N`, so that no command reached the library
// and it holds no pointer of the call, or calls the method of the same name on `N` with the arguments it was
// given, under the caller's contract for that method. The reads of `controller_data` and `registers` look at what
// `N` returned and keep no pointer: the Identify data is read inside the driver's own call, on its thread, before
// the driver reads it.
unsafe impl<N: Native> Native for Seam<N> {
    unsafe fn connect_options(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>) {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::connect_options(opts, exhid) }
    }

    unsafe fn connect(
        trid: &sys::spdk_nvme_transport_id,
        opts: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::connect(trid, opts) }
    }

    fn kept_controllers() -> u64 {
        passed();
        N::kept_controllers()
    }

    fn one_controller() -> bool {
        N::one_controller()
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
        if !admitted(|counts| &mut counts.register) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        unsafe { N::reservation_register(ns, qpair, payload, action, cptpl, callback, arg) }
    }

    unsafe fn reservation_report(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        if !admitted(|counts| &mut counts.report) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        unsafe { N::reservation_report(ns, qpair, payload, len, callback, arg) }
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
        if !admitted(|counts| &mut counts.acquire) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        unsafe { N::reservation_acquire(ns, qpair, payload, action, rtype, callback, arg) }
    }

    unsafe fn controller_data(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> *const sys::spdk_nvme_ctrlr_data {
        passed();
        // SAFETY: the caller's contract.
        let data = unsafe { N::controller_data(ctrlr) };
        // SAFETY: `N` answered null or the controller's Identify data, which the caller's contract keeps live and
        // unwritten through this call.
        if let Some(identity) = unsafe { data.as_ref() } {
            TALLY.with_borrow_mut(|tally| tally.controller = Some(identity.cntlid));
        }
        data
    }

    unsafe fn pci_device(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> Option<(NonNull<sys::spdk_pci_device>, (u16, u16))> {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::pci_device(ctrlr) }
    }

    unsafe fn release_requested(device: *mut sys::spdk_pci_device) -> bool {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::release_requested(device) }
    }

    unsafe fn first_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr) -> u32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::first_active_namespace(ctrlr) }
    }

    unsafe fn next_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, previous: u32) -> u32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::next_active_namespace(ctrlr, previous) }
    }

    unsafe fn namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, nsid: u32) -> *mut sys::spdk_nvme_ns {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::namespace(ctrlr, nsid) }
    }

    unsafe fn namespace_data(ns: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::namespace_data(ns) }
    }

    unsafe fn namespace_facts(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        ns: *mut sys::spdk_nvme_ns,
        opts: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::namespace_facts(ctrlr, ns, opts) }
    }

    unsafe fn alloc_io_qpair(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        opts: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::alloc_io_qpair(ctrlr, opts) }
    }

    unsafe fn completion_ring(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        entries: u32,
    ) -> *mut sys::spdk_nvme_cpl {
        // SAFETY: The caller must satisfy `N::completion_ring`'s preconditions for `ctrlr`.
        unsafe { N::completion_ring(ctrlr, entries) }
    }

    unsafe fn free_completion_ring(ring: NonNull<sys::spdk_nvme_cpl>) {
        // SAFETY: The caller must satisfy `N::free_completion_ring`'s preconditions for `ring`.
        unsafe { N::free_completion_ring(ring) }
    }

    unsafe fn posted(status: *const u16, phase: u16) -> bool {
        // SAFETY: The caller must satisfy `N::posted`'s preconditions for `status`.
        unsafe { N::posted(status, phase) }
    }

    unsafe fn register_timeout(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        io_us: u64,
        admin_us: u64,
        callback: sys::spdk_nvme_timeout_cb,
        arg: *mut c_void,
    ) {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::register_timeout(ctrlr, io_us, admin_us, callback, arg) }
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
        if !admitted(|counts| &mut counts.read) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        planted(unsafe { N::read(ns, qpair, payload, lba, count, callback, arg) })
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
        if !admitted(|counts| &mut counts.write) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        planted(unsafe { N::write(ns, qpair, payload, lba, count, callback, arg) })
    }

    unsafe fn writev(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
        list: (
            sys::spdk_nvme_req_reset_sgl_cb,
            sys::spdk_nvme_req_next_sge_cb,
        ),
    ) -> i32 {
        if !admitted(|counts| &mut counts.write) {
            return BARRED;
        }
        // SAFETY: The caller must satisfy the safety requirements of `spdk_sys_nvme_ns_writev_whole`.
        unsafe { N::writev(ns, qpair, lba, count, callback, arg, list) }
    }

    unsafe fn pointers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> Pointers {
        // SAFETY: The caller must satisfy the safety requirements of `N::pointers` for `ctrlr`.
        unsafe { N::pointers(ctrlr) }
    }

    unsafe fn process_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::process_completions(qpair, limit) }
    }

    unsafe fn reap_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::reap_completions(qpair, limit) }
    }

    unsafe fn is_failed(ctrlr: *mut sys::spdk_nvme_ctrlr) -> bool {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::is_failed(ctrlr) }
    }

    unsafe fn disconnect(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::disconnect(ctrlr) }
    }

    unsafe fn process_admin_completions(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::process_admin_completions(ctrlr) }
    }

    unsafe fn registers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        passed();
        // SAFETY: the caller's contract.
        let (cc, csts) = unsafe { N::registers(ctrlr) };
        TALLY.with_borrow_mut(|tally| {
            let reads = tally.registers.map_or(0, |registers| registers.reads) + 1;
            tally.registers = Some(Registers { reads, cc, csts });
        });
        (cc, csts)
    }

    unsafe fn free_io_qpair(qpair: *mut sys::spdk_nvme_qpair) -> i32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::free_io_qpair(qpair) }
    }

    unsafe fn detach(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        passed();
        // SAFETY: the caller's contract.
        unsafe { N::detach(ctrlr) }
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
        if !admitted(|counts| &mut counts.get_features) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        unsafe { N::get_feature(ctrlr, feature, cdw11, payload, len, callback, arg) }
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
        if !admitted(|counts| &mut counts.set_features) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        unsafe { N::set_feature(ctrlr, feature, cdw11, payload, len, callback, arg) }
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
        if !admitted(|counts| &mut counts.log_page) {
            return BARRED;
        }
        // SAFETY: the caller's contract.
        unsafe { N::get_log_page(ctrlr, log_page, nsid, payload, len, callback, arg) }
    }
}

impl Counts {
    /// Each kind's name on a line, with its count, in the order the lines print them.
    fn named(&self) -> [(&'static str, u32); 8] {
        [
            ("register", self.register),
            ("report", self.report),
            ("acquire", self.acquire),
            ("read", self.read),
            ("write", self.write),
            ("set-features", self.set_features),
            ("get-features", self.get_features),
            ("log-page", self.log_page),
        ]
    }
}

impl Tally {
    /// The fields of a `counts` line: each kind's count, the refused calls and every call.
    pub(super) fn fields(&self) -> String {
        let mut fields = String::new();
        for (name, count) in self.asked.named() {
            fields.push_str(&format!("{name} {count} "));
        }
        fields.push_str(&format!("refused {} calls {}", self.refused, self.calls));
        fields
    }

    /// Holds the tally to `expected`, the calls of each kind the run's road makes.
    ///
    /// # Errors
    ///
    /// Each kind whose count is not the expected one, by name with both numbers, and the refused calls.
    pub(super) fn judged(&self, expected: Counts) -> Result<(), String> {
        let mut faults = Vec::new();
        for ((name, asked), (_, expected)) in self.asked.named().into_iter().zip(expected.named()) {
            if asked != expected {
                faults.push(format!("{name} {asked} where the run makes {expected}"));
            }
        }
        if self.refused != 0 {
            faults.push(format!("{} calls refused at the seam", self.refused));
        }
        if faults.is_empty() {
            Ok(())
        } else {
            Err(faults.join(", "))
        }
    }
}
