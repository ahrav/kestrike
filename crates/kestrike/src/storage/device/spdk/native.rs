//! [`SpdkDisk`](super::SpdkDisk) makes its controller calls through
//! [`Native`]: the connect, then configuration, submit, pick, service,
//! quiesce and detach. Attach parses the address through `spdk_sys`
//! directly, and `Native::connect_options` fills the controller options the
//! connect takes.

use std::ffi::c_void;
use std::ptr::NonNull;

use spdk_sys as sys;

use super::super::config::IO_UNIT;
use super::completion_ring::ring_bytes;
use super::limits::NamespaceFacts;

/// How the library points a controller's commands at memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointers {
    /// The controller takes scatter-gather lists.
    pub sgl: bool,
    /// The most segments of one scatter-gather list.
    pub sges: u16,
    /// The bytes of a page that an entry of a page list names.
    pub page: u32,
}

impl Pointers {
    /// The least count of pieces at which the driver refuses a write list, so that the library sends each accepted
    /// list as one command.
    ///
    /// A controller without scatter-gather lists takes a page list. `_nvme_ns_cmd_split_request_prp` of
    /// `lib/nvme/nvme_ns_cmd.c` keeps a list whole, whatever its count of pieces, where every piece behind the first
    /// starts on a page and every piece ahead of the last ends on one. The driver holds a list's inner edges to pages of
    /// `IO_UNIT` bytes, so a controller of another page size takes no list.
    pub(super) fn segments(self) -> u16 {
        match self.sgl {
            true => self.sges,
            false if self.page as usize == IO_UNIT => u16::MAX,
            false => 0,
        }
    }
}

/// The page size in the CC value `cc`: 4,096 bytes shifted by its field MPS, bits 7 to 10.
fn page_of(cc: u32) -> u32 {
    4096 << (cc >> 7 & 0xF)
}

/// # Safety
///
/// An implementation keeps the contract of the SPDK function each method
/// names, as SPDK v25.05.1, the install `spdk_sys` binds, defines it: a
/// nonzero submit result ends SPDK's access to the command and its callback
/// argument; each command a submit accepted gets exactly one callback, which
/// is SPDK's last use of that command's callback argument, and the driver
/// trusts this finality when it reuses the argument's staging record;
/// callbacks run on the calling thread, inside a submit,
/// a completion poll, an admin poll, a qpair free, which completes every
/// outstanding command with an abort status, or a detach; and the register
/// reads report the controller's live CC and CSTS values, or all ones when a
/// read failed. A connect, a disconnect, a completion poll and a detach may
/// unwind ahead of their first callback and of any effect of their own.
/// Every other call returns or ends the process. A later healthy poll would
/// certify what a callback of an unwound call staged, and a driver whose
/// qpair free unwound would free its earlier pairs again. [`Spdk`] unwinds
/// out of no call, since its functions and callbacks are `extern "C"`.
pub unsafe trait Native {
    /// `spdk_nvme_ctrlr_get_default_ctrlr_opts` fills defaults, then [`set_host_id`] writes `exhid`.
    ///
    /// # Safety
    ///
    /// `opts` is writable and fully sized.
    unsafe fn connect_options(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>);

    /// `spdk_nvme_connect` connects the controller at `trid` synchronously with `opts`, and returns it, or null when
    /// the connect failed. A non-null controller belongs to the caller, which ends it through
    /// [`detach`](Self::detach).
    ///
    /// # Safety
    ///
    /// `trid` and `opts` are valid, fully sized structures, `opts` filled by
    /// [`connect_options`](Self::connect_options). The SPDK environment is initialized, the caller does not
    /// connect concurrently from another thread, and no other driver of this process holds the controller at
    /// `trid`. When [`one_controller`](Self::one_controller) returns `true`, the caller must release every other
    /// controller address of this layer before calling `connect`. When this implementation's admin poll runs
    /// SPDK's notice handler, the caller must set
    /// `opts.disable_read_changed_ns_list_log_page` to 1 after `connect_options`: SPDK
    /// then skips the Changed Namespace List read when an admin poll processes a Namespace Attribute Changed notice,
    /// a read whose late completion can write into a freed list.
    unsafe fn connect(
        trid: &sys::spdk_nvme_transport_id,
        opts: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr;

    /// `spdk_nvme_kept_ctrlr_count`.
    fn kept_controllers() -> u64;

    /// A `true` result limits the process to one controller address of this layer at a time.
    fn one_controller() -> bool;

    /// `spdk_nvme_ns_cmd_reservation_register` checks the current key (`ignore_key` false) and preserves PTPL (`cptpl` 0).
    ///
    /// # Safety
    ///
    /// `ns` and `qpair` belong to the live controller on this thread, and `cptpl` preserves PTPL (0). `payload` has 16 readable bytes, the current key and then the new key, and `action` is one of two:
    ///
    /// - Register (0): the host registers the new key.
    /// - Unregister (1): the host ends its registration using its registered key as the current key. The new key is zero.
    ///
    /// A nonzero submit result ends SPDK's access to the command and callback argument. On a zero result, the buffer stays exclusive and alive until a certified terminal or proven stop. SPDK invokes the callback once on this thread inside a `Native` call. The callback argument stays exclusive and alive until the callback returns. The driver delivers the terminal only after a healthy poll observes it.
    unsafe fn reservation_register(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut sys::spdk_nvme_reservation_register_data,
        action: u32,
        cptpl: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `spdk_nvme_ns_cmd_reservation_report` selects EDS from CTRATT bit 0; the caller qualifies that bit before submitting.
    /// SPDK uses a 4096-aligned DMA bounce buffer for reservation commands; bounce or request allocation can return -ENOMEM. Report copies reach the destination before callbacks, including failed statuses; evidence requires Success.
    ///
    /// # Safety
    ///
    /// The queue, callback and finality contract is the Register contract. `payload` has `len` exclusive writable bytes, with `len` positive and divisible by four; they stay alive through the command's terminal or proven stop.
    unsafe fn reservation_report(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `spdk_nvme_ns_cmd_reservation_acquire` checks the current key (`ignore_key` false) for Acquire, Preempt or Preempt-and-Abort with Exclusive Access, type 2.
    ///
    /// # Safety
    ///
    /// The queue, buffer, callback and finality contract is the Register contract. The 16 payload bytes contain current and preempt keys; `action` is Acquire (0), Preempt (1) or Preempt-and-Abort (2), and `rtype` is Exclusive Access (2).
    unsafe fn reservation_acquire(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut sys::spdk_nvme_reservation_acquire_data,
        action: u32,
        rtype: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `spdk_nvme_ctrlr_get_data`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn controller_data(ctrlr: *mut sys::spdk_nvme_ctrlr)
    -> *const sys::spdk_nvme_ctrlr_data;

    /// The device of `spdk_nvme_ctrlr_get_pci_device` with its PCI vendor and device IDs, or `None` when the
    /// controller reports no PCI device.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK functions' requirements.
    unsafe fn pci_device(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> Option<(NonNull<sys::spdk_pci_device>, (u16, u16))>;

    /// `spdk_pci_device_is_removed`.
    ///
    /// # Safety
    ///
    /// `device` is the device [`pci_device`](Self::pci_device) returned for a controller that has not detached.
    unsafe fn release_requested(device: *mut sys::spdk_pci_device) -> bool;

    /// `spdk_nvme_ctrlr_get_first_active_ns`.
    ///
    /// # Safety
    ///
    /// The caller must meet the requirements of
    /// `spdk_nvme_ctrlr_get_first_active_ns` and serialize this call with
    /// other walks, lookups, and polls on `ctrlr`.
    unsafe fn first_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr) -> u32;

    /// `spdk_nvme_ctrlr_get_next_active_ns`.
    ///
    /// # Safety
    ///
    /// The caller must meet the requirements of
    /// `spdk_nvme_ctrlr_get_next_active_ns` and serialize this call with
    /// other walks, lookups, and polls on `ctrlr`.
    unsafe fn next_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, previous: u32) -> u32;

    /// `spdk_nvme_ctrlr_get_ns`.
    ///
    /// # Safety
    ///
    /// The caller must meet the requirements of `spdk_nvme_ctrlr_get_ns` and
    /// serialize this call with other walks, lookups, and polls on `ctrlr`.
    /// The caller passes the returned handle to `namespace_facts` before a
    /// read, write or reservation command names it, and may pass it to
    /// `namespace_data` ahead of `namespace_facts`: `spdk_nvme_ns_get_data`
    /// accepts the handle until `ctrlr` is reset or detached.
    unsafe fn namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, nsid: u32) -> *mut sys::spdk_nvme_ns;

    /// `spdk_nvme_ns_get_data`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn namespace_data(ns: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data;

    /// Fills `opts` with `spdk_nvme_ctrlr_get_default_io_qpair_opts` and
    /// reads the namespace through the `spdk_nvme_ns_get_*` accessors and
    /// `spdk_nvme_ns_is_active`.
    ///
    /// # Safety
    ///
    /// The caller must satisfy the preconditions of each SPDK function that
    /// `namespace_facts` calls. `ns` is a handle that `namespace` returned for
    /// this controller. It may name a namespace that is not active.
    unsafe fn namespace_facts(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        ns: *mut sys::spdk_nvme_ns,
        opts: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts;

    /// `spdk_nvme_ctrlr_alloc_io_qpair`. The driver assumes that the call takes admin completions for its own commands
    /// and leaves the library's copy of each namespace as it was, so that a namespace notice that arrives inside it
    /// waits for the next [`process_admin_completions`](Self::process_admin_completions). No check holds the library to
    /// that.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn alloc_io_qpair(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        opts: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair;

    /// `completion_ring` returns zeroed memory for `entries` completion entries, or null if allocation fails.
    ///
    /// # Safety
    ///
    /// `ctrlr` is attached.
    unsafe fn completion_ring(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        entries: u32,
    ) -> *mut sys::spdk_nvme_cpl;

    /// # Safety
    ///
    /// `ring` must still denote the live allocation returned by [`completion_ring`](Self::completion_ring), and the
    /// controller that received it must be detached.
    unsafe fn free_completion_ring(ring: NonNull<sys::spdk_nvme_cpl>);

    /// Whether the phase tag of the status word at `status` equals `phase`.
    ///
    /// # Safety
    ///
    /// `status` points to a status word of a live completion ring.
    unsafe fn posted(status: *const u16, phase: u16) -> bool;

    /// `spdk_nvme_ctrlr_register_timeout_callback`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn register_timeout(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        io_us: u64,
        admin_us: u64,
        callback: sys::spdk_nvme_timeout_cb,
        arg: *mut c_void,
    );

    /// `spdk_nvme_ns_cmd_read` with I/O flags `0`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn read(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `spdk_nvme_ns_cmd_write` with I/O flags `0`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn write(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `writev` submits each accepted list as one NVMe Write command.
    ///
    /// # Safety
    ///
    /// The caller must satisfy the safety requirements of `spdk_sys_nvme_ns_writev_whole`.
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
    ) -> i32;

    /// How the library points a command of `ctrlr` at memory: `spdk_nvme_ctrlr_get_flags`,
    /// `spdk_nvme_ctrlr_get_max_sges` and the page size in CC.MPS.
    ///
    /// # Safety
    ///
    /// The caller meets the requirements of the named SPDK functions and of [`registers`](Self::registers).
    unsafe fn pointers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> Pointers;

    /// `spdk_nvme_qpair_process_completions`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn process_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32;

    /// `spdk_nvme_qpair_reap_completions`, which the crate's twelfth native patch adds: the completion poll of
    /// [`process_completions`](Self::process_completions) that releases no submission on an I/O queue pair made
    /// with delayed submission, live through the call and polled by one thread, whose callbacks neither free
    /// the pair nor poll it again. It writes the completion queue's head doorbell as any poll does and no
    /// submission doorbell: each entry written since the last ring stays unrung until the next
    /// `process_completions`, one that the poll itself writes again for a completion the library retries among
    /// them. Every connect of the shipped driver sets the transport's retry count to 0, so the library writes no
    /// command again on a controller the product connects.
    ///
    /// # Safety
    ///
    /// The caller meets the requirements of `spdk_nvme_qpair_process_completions`. `qpair` stays live through
    /// the call and is polled by this thread alone, and no completion callback the poll runs frees `qpair` or
    /// polls it again.
    unsafe fn reap_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32;

    /// `spdk_nvme_ctrlr_is_failed`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn is_failed(ctrlr: *mut sys::spdk_nvme_ctrlr) -> bool;

    /// `spdk_nvme_ctrlr_disconnect`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn disconnect(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32;

    /// `spdk_nvme_ctrlr_process_admin_completions`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn process_admin_completions(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32;

    /// The raw CC and CSTS values from `spdk_nvme_ctrlr_get_regs_cc` and
    /// `spdk_nvme_ctrlr_get_regs_csts`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK functions' requirements.
    unsafe fn registers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> (u32, u32);

    /// `spdk_nvme_ctrlr_free_io_qpair`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn free_io_qpair(qpair: *mut sys::spdk_nvme_qpair) -> i32;

    /// `spdk_nvme_detach`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn detach(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32;

    /// `spdk_nvme_ctrlr_cmd_get_feature`: Get Features for `feature` with `cdw11`, reading `len` bytes into
    /// `payload`.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements. `callback` is `Some`, `payload` stays writable for
    /// `len` bytes, and `arg` stays alive until the callback ran or the controller detached. A nonzero submit result
    /// ends SPDK's access to the payload and callback argument. The callback runs under the trait-level rules,
    /// which include a qpair free and a detach.
    unsafe fn get_feature(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        feature: u8,
        cdw11: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `spdk_nvme_ctrlr_cmd_set_feature`: Set Features for `feature` with `cdw11` and a zero `cdw12`, sending `len`
    /// bytes of `payload` to the controller.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements. `callback` is `Some`, `payload` is readable for
    /// `len` bytes through the call, and `arg` stays alive until the callback ran or the controller detached. SPDK
    /// copies the payload into a buffer of its own inside the submit and reads the caller's bytes no later. A nonzero
    /// submit result ends SPDK's access to the callback argument. The callback runs under the trait-level rules,
    /// which include a qpair free and a detach.
    unsafe fn set_feature(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        feature: u8,
        cdw11: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;

    /// `spdk_nvme_ctrlr_cmd_get_log_page` at offset 0.
    ///
    /// # Safety
    ///
    /// The caller meets the named SPDK function's requirements.
    unsafe fn get_log_page(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        log_page: u8,
        nsid: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32;
}

pub(super) fn set_host_id(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>) {
    match exhid {
        Some(exhid) => opts.extended_host_id = exhid,
        None => {
            opts.host_id = [0; 8];
            opts.extended_host_id = [0; 16];
        }
    }
}

#[derive(Debug)]
pub struct Spdk;

// SAFETY: each method calls only the SPDK functions it names.
unsafe impl Native for Spdk {
    unsafe fn connect_options(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>) {
        // SAFETY: the caller supplies a fully sized writable options structure.
        unsafe {
            sys::spdk_nvme_ctrlr_get_default_ctrlr_opts(opts, size_of_val(opts));
        }
        set_host_id(opts, exhid);
    }

    unsafe fn connect(
        trid: &sys::spdk_nvme_transport_id,
        opts: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        // SAFETY: the caller supplies valid, fully sized structures.
        unsafe { sys::spdk_nvme_connect(trid, opts, size_of_val(opts)) }
    }

    fn kept_controllers() -> u64 {
        sys::spdk_nvme_kept_ctrlr_count()
    }

    fn one_controller() -> bool {
        true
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
        // SAFETY: the caller meets the queue, payload and callback lifetime contract.
        unsafe {
            sys::spdk_nvme_ns_cmd_reservation_register(
                ns, qpair, payload, false, action, cptpl, callback, arg,
            )
        }
    }

    unsafe fn reservation_report(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        // SAFETY: the caller qualifies CTRATT and meets the queue, payload and callback lifetime contract.
        unsafe { sys::spdk_nvme_ns_cmd_reservation_report(ns, qpair, payload, len, callback, arg) }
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
        // SAFETY: the caller meets the queue, payload and callback lifetime contract.
        unsafe {
            sys::spdk_nvme_ns_cmd_reservation_acquire(
                ns, qpair, payload, false, action, rtype, callback, arg,
            )
        }
    }

    unsafe fn controller_data(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> *const sys::spdk_nvme_ctrlr_data {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_get_data(ctrlr) }
    }

    unsafe fn pci_device(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> Option<(NonNull<sys::spdk_pci_device>, (u16, u16))> {
        // SAFETY: the caller meets the SPDK functions' requirements, and the device is read only when SPDK returned one.
        unsafe {
            let device = NonNull::new(sys::spdk_nvme_ctrlr_get_pci_device(ctrlr))?;
            let ids = (
                sys::spdk_pci_device_get_vendor_id(device.as_ptr()),
                sys::spdk_pci_device_get_device_id(device.as_ptr()),
            );
            Some((device, ids))
        }
    }

    #[inline(always)]
    unsafe fn release_requested(device: *mut sys::spdk_pci_device) -> bool {
        // SAFETY: the caller supplies the `device` that `pci_device` returned for a still-attached controller.
        unsafe { sys::spdk_pci_device_is_removed(device) }
    }

    unsafe fn first_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr) -> u32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_get_first_active_ns(ctrlr) }
    }

    unsafe fn next_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, previous: u32) -> u32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_get_next_active_ns(ctrlr, previous) }
    }

    unsafe fn namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, nsid: u32) -> *mut sys::spdk_nvme_ns {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_get_ns(ctrlr, nsid) }
    }

    unsafe fn namespace_data(ns: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ns_get_data(ns) }
    }

    unsafe fn namespace_facts(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        ns: *mut sys::spdk_nvme_ns,
        opts: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        // SAFETY: the caller meets the SPDK functions' requirements, and `opts` is sized.
        unsafe {
            sys::spdk_nvme_ctrlr_get_default_io_qpair_opts(ctrlr, opts, size_of_val(opts));
            if !sys::spdk_nvme_ns_is_active(ns) {
                // For an inactive namespace, zeroes stand in for unqueried namespace properties; `max_queue_size` still comes from the controller.
                return NamespaceFacts {
                    active: false,
                    sector_size: 0,
                    sectors: 0,
                    metadata_size: 0,
                    protection_type: 0,
                    max_transfer: 0,
                    boundary: 0,
                    max_queue_size: opts.io_queue_size,
                };
            }
            NamespaceFacts {
                active: true,
                sector_size: sys::spdk_nvme_ns_get_sector_size(ns),
                sectors: sys::spdk_nvme_ns_get_num_sectors(ns),
                metadata_size: sys::spdk_nvme_ns_get_md_size(ns),
                protection_type: sys::spdk_nvme_ns_get_pi_type(ns),
                max_transfer: sys::spdk_nvme_ns_get_max_io_xfer_size(ns),
                boundary: sys::spdk_nvme_ns_get_optimal_io_boundary(ns),
                max_queue_size: opts.io_queue_size,
            }
        }
    }

    unsafe fn alloc_io_qpair(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        opts: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        // SAFETY: the caller meets the SPDK function's requirements, and `opts` is sized.
        unsafe { sys::spdk_nvme_ctrlr_alloc_io_qpair(ctrlr, opts, size_of_val(opts)) }
    }

    unsafe fn completion_ring(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        entries: u32,
    ) -> *mut sys::spdk_nvme_cpl {
        let len = ring_bytes(entries);
        // SAFETY: The caller supplies an attached `ctrlr`.
        unsafe {
            let align = len.next_power_of_two().max(IO_UNIT);
            let node = sys::spdk_nvme_ctrlr_get_numa_id(ctrlr);
            sys::spdk_zmalloc(len, align, std::ptr::null_mut(), node, sys::SPDK_MALLOC_DMA).cast()
        }
    }

    unsafe fn free_completion_ring(ring: NonNull<sys::spdk_nvme_cpl>) {
        // SAFETY: The caller supplies the live allocation that `spdk_zmalloc` returned.
        unsafe { sys::spdk_free(ring.as_ptr().cast()) }
    }

    #[inline(always)]
    unsafe fn posted(status: *const u16, phase: u16) -> bool {
        // SAFETY: The caller supplies a status word of a live completion ring.
        unsafe { status.read_volatile() & 1 == phase }
    }

    unsafe fn register_timeout(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        io_us: u64,
        admin_us: u64,
        callback: sys::spdk_nvme_timeout_cb,
        arg: *mut c_void,
    ) {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe {
            sys::spdk_nvme_ctrlr_register_timeout_callback(ctrlr, io_us, admin_us, callback, arg);
        }
    }

    #[inline(always)]
    unsafe fn read(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ns_cmd_read(ns, qpair, payload, lba, count, callback, arg, 0) }
    }

    #[inline(always)]
    unsafe fn write(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ns_cmd_write(ns, qpair, payload, lba, count, callback, arg, 0) }
    }

    #[inline(always)]
    unsafe fn writev(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        lba: u64,
        count: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
        (reset, next): (
            sys::spdk_nvme_req_reset_sgl_cb,
            sys::spdk_nvme_req_next_sge_cb,
        ),
    ) -> i32 {
        // SAFETY: The caller must satisfy the safety requirements of `spdk_sys_nvme_ns_writev_whole`.
        unsafe {
            sys::spdk_sys_nvme_ns_writev_whole(ns, qpair, lba, count, callback, arg, reset, next)
        }
    }

    #[inline(always)]
    unsafe fn pointers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> Pointers {
        // SAFETY: The caller meets the requirements of `spdk_nvme_ctrlr_get_flags`, `spdk_nvme_ctrlr_get_max_sges` and the register reads.
        unsafe {
            Pointers {
                sgl: sys::spdk_nvme_ctrlr_get_flags(ctrlr) & sys::SPDK_NVME_CTRLR_SGL_SUPPORTED
                    != 0,
                sges: sys::spdk_nvme_ctrlr_get_max_sges(ctrlr),
                page: page_of(Self::registers(ctrlr).0),
            }
        }
    }

    #[inline(always)]
    unsafe fn process_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_qpair_process_completions(qpair, limit) }
    }

    #[inline(always)]
    unsafe fn reap_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        // SAFETY: the caller meets the patched function's requirements.
        unsafe { sys::spdk_nvme_qpair_reap_completions(qpair, limit) }
    }

    #[inline(always)]
    unsafe fn is_failed(ctrlr: *mut sys::spdk_nvme_ctrlr) -> bool {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_is_failed(ctrlr) }
    }

    #[inline(always)]
    unsafe fn disconnect(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_disconnect(ctrlr) }
    }

    #[inline(always)]
    unsafe fn process_admin_completions(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_process_admin_completions(ctrlr) }
    }

    #[inline(always)]
    unsafe fn registers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        // SAFETY: the caller meets the SPDK functions' requirements.
        unsafe {
            (
                sys::spdk_nvme_ctrlr_get_regs_cc(ctrlr).raw,
                sys::spdk_nvme_ctrlr_get_regs_csts(ctrlr).raw,
            )
        }
    }

    #[inline(always)]
    unsafe fn free_io_qpair(qpair: *mut sys::spdk_nvme_qpair) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_ctrlr_free_io_qpair(qpair) }
    }

    #[inline(always)]
    unsafe fn detach(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe { sys::spdk_nvme_detach(ctrlr) }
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
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe {
            sys::spdk_nvme_ctrlr_cmd_get_feature(ctrlr, feature, cdw11, payload, len, callback, arg)
        }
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
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe {
            sys::spdk_nvme_ctrlr_cmd_set_feature(
                ctrlr, feature, cdw11, 0, payload, len, callback, arg,
            )
        }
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
        // SAFETY: the caller meets the SPDK function's requirements.
        unsafe {
            sys::spdk_nvme_ctrlr_cmd_get_log_page(
                ctrlr, log_page, nsid, payload, len, 0, callback, arg,
            )
        }
    }
}
