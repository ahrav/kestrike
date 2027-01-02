//! Driver tests over per-thread scripted [`Native`] calls: submits queue
//! their callbacks, and a completion poll runs them with a success status.
//! The fixture records submit arguments and callback origins, including the
//! enclosing native call and the submission each callback belongs to.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use spdk_sys as sys;

use super::super::disk::{CommandToken, Completion, CompletionSink, Disk, DmaRange, QuiesceStatus};
use super::super::geometry::DeviceRange;
use super::super::status::DeviceStatus;
use super::disk::{CanaryError, SCRIPTED_DEVICE, SCRIPTED_QPAIR, SpdkDisk, attached};
use super::limits::{Limits, NamespaceFacts, completion_cap};
use super::native::{Native, Pointers, Spdk};
use super::statistics::StatisticsFailure;
use super::statistics_tests;
use crate::failover::identity::Key;
use crate::native::{Environment, Unregistered, registration_tests};
use crate::storage::device::disk::RefusalReason;
use crate::storage::{
    CommandTable, EngineBudget, PoolKind, QuiesceProgress, Quiesced, ReservationCommand,
    ReservationLimits, Terminal,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Call {
    ConnectOptions,
    Connect,
    Register,
    Report,
    Acquire,
    ControllerData,
    Pci,
    ActiveNamespace,
    Namespace,
    NamespaceData,
    NamespaceFacts,
    AllocQpair,
    RegisterTimeout,
    Submit,
    Poll,
    /// `spdk_nvme_qpair_reap_completions`: the completion poll that rings no submission doorbell.
    Reap,
    Failed,
    Disconnect,
    Admin,
    Registers,
    Free,
    Detach,
    LogPage,
    /// The driver's own Get Log Page of the Changed Namespace List.
    ChangedList,
    GetFeature,
    SetFeature,
    Requested,
}

impl Call {
    /// Whether `self` is a call a pick may make: an I/O-queue submit or completion poll, the controller's
    /// failure-flag read, or the PCI device's removal-flag read.
    pub(super) fn of_an_io_pick(self) -> bool {
        matches!(
            self,
            Self::Submit | Self::Poll | Self::Reap | Self::Failed | Self::Requested
        )
    }
}

/// One I/O-queue submit as the driver called it: the operation, the namespace, qpair and host pointer it passed, the sector address and count, the callback and its argument, and the result the script answered. A reservation command logs as a non-write with a zero sector range.
#[derive(Debug, Clone, Copy)]
pub(super) struct Submitted {
    pub(super) write: bool,
    pub(super) ns: usize,
    pub(super) qpair: usize,
    pub(super) payload: usize,
    pub(super) lba: u64,
    pub(super) count: u32,
    callback: sys::spdk_nvme_cmd_cb,
    pub(super) arg: *mut c_void,
    pub(super) rc: i32,
}

/// One callback the fixture ran: the native call it ran inside, by position in the call log and by kind, the submission it belongs to, fixed when the fixture queued or replayed it and read independently of the driver's staging record, and its raw status, or `None` for a null completion. A log-page callback's submission is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Origin {
    pub(super) call: usize,
    pub(super) inside: Call,
    pub(super) submission: Option<usize>,
    pub(super) status: Option<u16>,
}

/// What a native call answered: a result code, a failure-flag read or a register read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    Rc(i32),
    Failed(bool),
    Registers(u32, u32),
}

#[derive(Default)]
pub(super) struct Script {
    calls: Vec<Call>,
    pub(super) pointers: Option<Pointers>,
    /// The handle address each native call named, by position in the call log; zero for a call that names none.
    pub(super) handles: Vec<usize>,
    pub(super) answers: Vec<(usize, Answer)>,
    /// Every I/O-queue submit, accepted or refused, in call order: reads, writes and reservation commands. A reservation command logs as a non-write with a zero sector range.
    pub(super) submits: Vec<Submitted>,
    /// Every callback the fixture ran, in run order.
    pub(super) origins: Vec<Origin>,
    /// Results for the next I/O-queue submits; an empty queue answers 0.
    pub(super) submit_rc: VecDeque<i32>,
    /// When set, each I/O-queue submit takes requests of its pair until a poll ends the command: one, and for a
    /// command longer than the namespace's largest transfer one more for each part. A submit that finds fewer left
    /// of the count its own pair was allocated with is refused `-ENOMEM`.
    pub(super) bounded: bool,
    /// The `io_queue_requests` option of each qpair's allocation, by its handle.
    pub(super) requests: BTreeMap<usize, u32>,
    /// The callback and the argument of the last timeout registration.
    pub(super) timeout: Option<(sys::spdk_nvme_timeout_cb, *mut c_void)>,
    /// When set, an accepted I/O-queue submit runs its own callback with the next scripted status before it answers, and an accepted Get Features submit does the same with its scripted status.
    pub(super) submit_inline: bool,
    /// When set, a refused I/O-queue submit runs its own callback with the next scripted status before it answers its nonzero result.
    pub(super) refused_inline: bool,
    /// Queued callbacks, oldest first, the next I/O-queue submit runs with success status before it answers.
    pub(super) submit_runs_io: usize,
    /// When set, a refused submit queues its callback as an accepted one does: an invalid-contract control, since a nonzero result ends SPDK's access to the command.
    pub(super) queue_refused: bool,
    /// Callbacks of earlier submissions, each with its status or `None` for a null completion, the next completion poll runs before its own.
    pub(super) replay: VecDeque<(usize, Option<u16>)>,
    /// Accepted submissions awaiting a completion poll, oldest first: the callbacks SPDK still owes.
    pub(super) queued: VecDeque<usize>,
    /// Each reservation command as the driver called it: the call, its two action words, the payload length and the first 16 payload bytes.
    pub(super) reservation_calls: Vec<(Call, u32, u32, u32, [u8; 16])>,
    /// The bytes an accepted reservation Report's callback finds in its payload, zero-padded to the payload length.
    pub(super) report_bytes: Vec<u8>,
    /// Accepted reservation Reports awaiting their callback: the submission, its payload and the bytes the callback finds there.
    reports: Vec<(usize, *mut c_void, Vec<u8>)>,
    /// Results for the next detaches; an empty queue answers 0.
    pub(super) detach: VecDeque<i32>,
    /// The next detach runs the callback before taking its result.
    pub(super) detaching: Option<Box<dyn FnOnce()>>,
    /// The next connect runs the callback once it has recorded its options, before it answers.
    pub(super) connecting: Option<Box<dyn FnOnce()>>,
    /// The next disconnect, the call that starts a controller's disable, runs the callback before it answers.
    disconnecting: Option<Box<dyn FnOnce()>>,
    /// The next call matching the stored `Call` waits on [`Paused`] after `record` logs it.
    entering: Option<(Call, Paused)>,
    /// Raw NVMe status words for the next completions; an empty queue answers success.
    pub(super) status: VecDeque<u16>,
    /// Accepted log-page commands awaiting an admin poll: callback, argument and payload.
    admin: VecDeque<(sys::spdk_nvme_cmd_cb, *mut c_void, *mut c_void)>,
    /// When `log_page_held` is true, admin polls leave accepted log-page commands queued. A successful detach runs
    /// their callbacks.
    pub(super) log_page_held: bool,
    /// The page an admin poll copies into each completed log-page command's payload.
    pub(super) page: Option<Box<[u8; 4096]>>,
    /// Results for the next log-page submits; an empty queue answers 0.
    pub(super) log_page_rc: VecDeque<i32>,
    /// Raw NVMe status words for the next log-page completions; an empty queue answers success.
    pub(super) admin_status: VecDeque<u16>,
    /// Results for the next admin polls in place of the completed count.
    pub(super) admin_rc: VecDeque<i32>,
    /// Queued I/O callbacks, oldest first, each admin poll runs with success status; the count persists across polls until a test resets it.
    pub(super) admin_runs_io: usize,
    /// Queued I/O callbacks, oldest first, the next log-page submit runs with success status before it answers.
    pub(super) log_page_runs_io: usize,
    /// Results for the next completion polls in place of the completed count, each with whether the poll runs its callbacks first; an empty queue runs them and answers the count.
    pub(super) poll: VecDeque<(i32, bool)>,
    pub(super) poll_limits: Vec<u32>,
    /// `children` is a scripted count of completion entries that a poll reaps ahead of the queued callbacks. A callback-running poll reaps up to its limit or its pair's completion cap of them, whichever is less. Each contributes one to the default return count; a scripted `rc` overrides that count.
    pub(super) children: u32,
    pub(super) poll_returns: Vec<i32>,
    /// When set, completion polls that run callbacks model abort fanout beyond the native polling limit: the callback of every queued command the device has finished runs, each past the limit with an abort status.
    pub(super) fanout: bool,
    /// Commands the device has finished by each of the next completion polls that run callbacks, oldest first; an empty queue finishes every queued command.
    pub(super) finished: VecDeque<usize>,
    /// How many of the commands it reaps, oldest first, each of the next completion polls that reaps a queued command retries in place of running its callback; an empty queue retries none.
    pub(super) retries: VecDeque<usize>,
    /// Commands a poll wrote again for a retry that no `Call::Poll` has rung since, oldest first. The end of a command's queue pair and a successful detach end it as they end a queued one.
    pub(super) unrung: Vec<usize>,
    /// For each `Call::Poll`, in order, the retried commands its ring released.
    pub(super) rings: Vec<usize>,
    pub(super) posts: bool,
    /// Answers for the next failure-flag reads; an empty queue answers false.
    pub(super) failed: VecDeque<bool>,
    /// Each removal-flag read on this thread returns `requested`, which defaults to `false`.
    pub(super) requested: bool,
    /// `one_controller()` returns this thread's scripted value.
    pub(super) one_controller: bool,
    /// When set, the next completion poll clears the flag and unwinds after the call log records it.
    pub(super) poll_unwinds: bool,
    /// Results for the next disconnects; an empty queue answers 0.
    pub(super) disconnect: VecDeque<i32>,
    /// CC and CSTS words for the next register reads; an empty queue reads a disabled controller.
    pub(super) registers: VecDeque<(u32, u32)>,
    /// The controller Identify data attach reads; `None` answers a null pointer.
    pub(super) controller: Option<Box<sys::spdk_nvme_ctrlr_data>>,
    /// Whether a connect that answers null adds one to `kept`.
    pub(super) keeps: bool,
    pub(super) kept: u64,
    /// The namespace Identify data attach reads; `None` answers a null pointer.
    pub(super) namespace_data: Option<Box<sys::spdk_nvme_ns_data>>,
    /// The PCI vendor and device IDs attach reads.
    pub(super) pci: Option<(u16, u16)>,
    /// The namespace accessors' answers attach reads.
    pub(super) facts: Option<NamespaceFacts>,
    /// Whether the qpair allocation fails.
    pub(super) no_qpair: bool,
    /// Whether the namespace lookup answers a null pointer.
    pub(super) no_namespace: bool,
    /// The IDs the active-namespace walk returns, in order.
    pub(super) active: Vec<u32>,
    /// `namespace_count` models Identify Controller's `NN`. While `no_namespace` is false, the namespace lookup answers a handle for each ID in `1..=namespace_count`, active or inactive, and a null pointer for every other ID.
    pub(super) namespace_count: u32,
    /// The namespace ID each namespace lookup named, in call order.
    pub(super) lookups: Vec<u32>,
    /// The previous ID each `next_active_namespace` call named, in call order.
    pub(super) cursors: Vec<u32>,
    /// `looked_up` records the returned handle address and the input controller address, in that order, for the last
    /// successful namespace lookup.
    looked_up: Option<(usize, usize)>,
    /// The host identifier each Get Features completion writes into its payload.
    pub(super) feature_host_id: [u8; 16],
    /// The raw status word of each Get Features completion.
    pub(super) feature_status: u16,
    /// The Get Features submit result.
    pub(super) feature_rc: i32,
    /// Whether admin polls hold accepted Get Features commands; a successful detach completes them with an abort
    /// status.
    pub(super) feature_held: bool,
    /// Accepted Get Features commands awaiting an admin poll: callback, argument and payload.
    pub(super) features: VecDeque<(sys::spdk_nvme_cmd_cb, *mut c_void, *mut c_void)>,
    /// The 16 payload bytes of each Set Features Host Identifier submit, accepted or refused, in call order.
    pub(super) set_host_ids: Vec<[u8; 16]>,
    /// The Set Features submit result.
    pub(super) set_feature_rc: i32,
    /// The raw status word of each Set Features completion.
    pub(super) set_feature_status: u16,
    /// Whether a Set Features completion with a success status leaves the identifier Get Features reads as it
    /// was: a controller that takes the command and keeps another identifier.
    pub(super) set_feature_ignored: bool,
    /// Whether admin polls hold accepted Set Features commands; a successful detach completes them with an abort
    /// status.
    pub(super) set_feature_held: bool,
    /// Accepted Set Features commands awaiting an admin poll: callback, argument and the identifier sent.
    set_features: VecDeque<(sys::spdk_nvme_cmd_cb, *mut c_void, [u8; 16])>,
    /// When set, the script models a medium whose sectors are the size of the namespace facts the attach read, the
    /// size the attached driver counts its transfers in: a write the script will accept copies its `count` sectors of
    /// payload into `media`, and a read it will accept fills each sector of its range from `media`, or with zeros for
    /// a sector `media` lacks, both before the submit runs any callback. With `medium` unset and the driver's
    /// sector size known, an accepted read fills its whole range with zeros.
    pub(super) medium: bool,
    /// The modeled medium's written sectors, by LBA, each one sector long; a sector it lacks reads as zeros.
    pub(super) media: Sectors,
    shared: Option<Medium>,
    /// The sectors that writes replaced in `media`, oldest first: the write's position in `submits`, the LBA, and the
    /// bytes `media` held there before the write. `None` marks an LBA that was absent from `media`.
    replaced: Vec<(usize, u64, Option<Vec<u8>>)>,
    pub(super) gathered: Vec<Vec<u8>>,
    /// The sector size of the namespace facts the last attach read.
    attached_sector: Option<usize>,
    /// The bytes each read filled, oldest first: the script chooses a read's length ahead of its write into the payload.
    pub(super) fills: Vec<usize>,
    /// The extended host identifier and transport address of the last connect.
    pub(super) connected: Option<([u8; 16], String)>,
    /// The `disable_read_changed_ns_list_log_page` byte of the last connect's options.
    pub(super) connected_list_option: Option<u8>,
    /// The `transport_retry_count` byte of the last connect's options.
    pub(super) connected_retries: Option<u8>,
    /// The callback the next admin poll runs after the poll's own completions.
    pub(super) polling: Option<Box<dyn FnOnce()>>,
    /// Whether each Changed Namespace List read stays outstanding past the handler's wait, so the handler frees the
    /// list and the read's late completion writes into the freed list.
    pub(super) list_held: bool,
    pub(super) notices: Notices,
    /// The namespace IDs the controller's Changed Namespace List holds: each change the script makes at an admin
    /// poll adds the namespaces it names, served or not, and a read of the list empties it.
    pub(super) changed: Vec<u32>,
    /// Whether a namespace notice stands uncleared on the connection: an admin poll served it and the list has
    /// not been read since. While it stands the controller reports no further notice, so a change the script
    /// makes then reaches the list alone and SPDK's cache keeps what it held.
    uncleared: bool,
    /// Accepted reads of the Changed Namespace List by the driver, awaiting an admin poll: callback, argument and
    /// payload. A successful detach runs their callbacks with an abort status.
    lists: VecDeque<(sys::spdk_nvme_cmd_cb, *mut c_void, *mut c_void)>,
    /// While set, admin polls leave the driver's accepted reads of the Changed Namespace List queued: the
    /// controller has not completed them.
    pub(super) lists_held: bool,
    /// Results for the driver's next submits of a Changed Namespace List read; an empty queue answers 0.
    pub(super) list_rc: VecDeque<i32>,
    /// Raw NVMe status words for the next completions of those reads; an empty queue answers success.
    pub(super) list_status: VecDeque<u16>,
    /// The `io_queue_requests` default that each facts read writes into the qpair options.
    pub(super) default_requests: u32,
    /// The `io_queue_size`, `io_queue_requests` and `delay_cmd_submit` options of the last qpair allocation.
    pub(super) allocated: Option<(u32, u32, bool)>,
    pub(super) connected_host_id: Option<[u8; 8]>,
    pub(super) connected_queue_size: Option<u32>,
    pub(super) largest_queue: Option<u32>,
    pub(super) granted_pairs: Option<u32>,
    pub(super) live_pairs: Vec<usize>,
    /// The controller address the last successful connect answered.
    pub(super) connected_ctrlr: Option<usize>,
    /// The notices the admin poll in progress has served; each adds 1 to that poll's unscripted result.
    noticed: u32,
    lookup_counts: BTreeMap<u32, usize>,
    admin_polls: usize,
    /// Each entry identifies the admin poll that served its notice by its 1-based poll number.
    pub(super) noticed_in: Vec<usize>,
    /// The host identifier of this controller's host and the type that a table with no holder left reads. While set,
    /// `report_bytes` is the registrant table.
    registrant_host: Option<([u8; 16], u8)>,
    /// For `Some((call, n))` with `n > 0`, each newly queued reservation command matching `call` becomes eligible for completion on the nth poll of its qpair.
    late: Option<(Call, usize)>,
    /// [`scripted_pause`]: the call, its submissions to pass over, where it stands still and the pause.
    pause: Option<(Call, usize, Stands, std::time::Duration)>,
    /// The submission whose end waits for a pause inside the poll that takes it.
    paused: Option<(usize, std::time::Duration)>,
    /// [`scripted_after`]: the call and the time from its submission to its end.
    after: Option<(Call, std::time::Duration)>,
    /// The submissions that stay out, each until its instant.
    due: Vec<(usize, std::time::Instant)>,
    held_back: Vec<(usize, usize)>,
    freed: Option<Box<dyn FnOnce(usize)>>,
}

impl Script {
    fn sectors<R>(&mut self, act: impl FnOnce(&mut Sectors) -> R) -> R {
        match &self.shared {
            Some(shared) => act(&mut shared.lock().unwrap()),
            None => act(&mut self.media),
        }
    }

    /// The answer to a submit of `count` sectors to `qpair` with no result scripted for it.
    fn room_for(&self, qpair: usize, count: u32) -> i32 {
        let most = self.requests.get(&qpair).filter(|_| self.bounded);
        let Some((facts, &most)) = self.facts.zip(most) else {
            return 0;
        };
        let takes = |count: u32| match count.div_ceil(facts.max_transfer / facts.sector_size) {
            0 | 1 => 1,
            parts => 1 + parts,
        };
        let out = self.queued.iter().map(|&at| &self.submits[at]);
        let out = out.filter(|submitted| submitted.qpair == qpair);
        let held: u32 = out.map(|submitted| takes(submitted.count)).sum();
        match held + takes(count) <= most {
            true => 0,
            false => -libc::ENOMEM,
        }
    }

    /// Whether the next accepted command completes with success.
    fn succeeds(&self) -> bool {
        self.submit_rc.front().is_none_or(|rc| *rc == 0)
            && self.status.front().is_none_or(|raw| *raw == 0)
    }

    fn end_rows(&mut self, gone: impl Fn(&[u8], [u8; 16]) -> bool) {
        let Some((host, vacant)) = self.registrant_host.filter(|_| self.succeeds()) else {
            return;
        };
        let (rows, _) = self.report_bytes[64..].as_chunks::<64>();
        let kept: Vec<[u8; 64]> = (rows.iter().copied())
            .filter(|row| !gone(row, host))
            .collect();
        self.report_bytes.truncate(64);
        self.report_bytes[5..7].copy_from_slice(&(kept.len() as u16).to_le_bytes());
        if !kept.iter().any(|row| row[2] & 1 != 0) {
            self.report_bytes[4] = vacant;
        }
        self.report_bytes.extend(kept.iter().flatten());
    }

    fn hold(&mut self, call: Call) {
        if let (Some((late, polls)), Some(&last)) = (self.late, self.queued.back())
            && late == call
        {
            self.held_back.push((last, polls));
        }
        if let (Some((after, time)), Some(&last)) = (self.after, self.queued.back())
            && after == call
        {
            self.due.push((last, std::time::Instant::now() + time));
        }
        match self.pause {
            Some((paused, 0, stands, pause)) if paused == call => {
                match stands {
                    Stands::Submit => std::thread::sleep(pause),
                    Stands::Poll => self.paused = self.queued.back().map(|&last| (last, pause)),
                }
                self.pause = None;
            }
            Some((paused, over, stands, pause)) if paused == call => {
                self.pause = Some((paused, over - 1, stands, pause));
            }
            _ => {}
        }
    }
}

/// Scripts this thread's registrant table: `report` is the Report it answers, and with `host` set an unregister
/// ends the row of `host` under its current key and a preempt ends each other host's row under its second key.
pub(crate) fn scripted_registrants(host: Option<([u8; 16], u8)>, report: Vec<u8>) {
    SCRIPT.with_borrow_mut(|script| {
        script.registrant_host = host;
        script.report_bytes = report;
    });
}

/// One reservation call with its two action words and its 16 payload bytes.
pub(crate) type Reserved = (Call, u32, u32, [u8; 16]);

/// This thread's reservation calls and the Report the script answers now.
pub(crate) fn scripted_reservations() -> (Vec<Reserved>, Vec<u8>) {
    SCRIPT.with_borrow(|script| {
        let calls = (script.reservation_calls.iter())
            .map(|&(call, action, word, _, keys)| (call, action, word, keys))
            .collect();
        (calls, script.report_bytes.clone())
    })
}

pub(crate) fn scripted_answers(statuses: &[u16], late: Option<(Call, usize)>) {
    SCRIPT.with_borrow_mut(|script| {
        script.status.extend(statuses);
        script.late = late;
    });
}

/// The native call in which [`scripted_pause`] stands still.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Stands {
    /// The submission itself, which returns `pause` late with the command accepted.
    Submit,
    /// The poll that takes the submission's end, `pause` ahead of handing the end over.
    Poll,
}

/// `call`'s submission behind its next `over` stands still for `pause` at `stands`.
pub(crate) fn scripted_pause(call: Call, over: usize, stands: Stands, pause: std::time::Duration) {
    SCRIPT.with_borrow_mut(|script| script.pause = Some((call, over, stands, pause)));
}

/// Each later submission of `call` stays out for `time`: a poll ahead of that finds no end of it.
pub(crate) fn scripted_after(call: Call, time: std::time::Duration) {
    SCRIPT.with_borrow_mut(|script| script.after = Some((call, time)));
}

pub(crate) fn scripted_finished(counts: &[usize]) {
    SCRIPT.with_borrow_mut(|script| script.finished.extend(counts));
}

/// This thread's next qpair free passes `hook` the number of commands it aborted, once their callbacks ran.
pub(crate) fn scripted_freed(hook: Box<dyn FnOnce(usize)>) {
    SCRIPT.with_borrow_mut(|script| script.freed = Some(hook));
}

pub(crate) fn scripted_medium() {
    SCRIPT.with_borrow_mut(|script| script.medium = true);
}

/// `scripted_finishes_by_address` sorts this thread's queue by `lba`; commands with the same `lba` retain their
/// relative queue order. `counts` appends per-poll completion counts after any previously scripted counts.
pub(crate) fn scripted_finishes_by_address(counts: &[usize]) {
    SCRIPT.with_borrow_mut(|script| {
        let mut queued: Vec<usize> = script.queued.drain(..).collect();
        queued.sort_by_key(|&at| script.submits[at].lba);
        script.queued.extend(queued);
    });
    scripted_finished(counts);
}

type Sectors = BTreeMap<u64, Vec<u8>>;

pub(crate) type Medium = Arc<Mutex<Sectors>>;

pub(crate) fn scripted_drive(drive: Medium) {
    SCRIPT.with_borrow_mut(|script| (script.medium, script.shared) = (true, Some(drive)));
}

pub(crate) fn scripted_range(drive: Medium, sector: usize) {
    RINGS_ELSEWHERE.set(true);
    scripted_drive(drive);
    SCRIPT.with_borrow_mut(|script| {
        script.attached_sector = Some(sector);
        script.registers.clear();
        script.registers.resize(1 << 12, ready_masks());
    });
}

pub(crate) fn scripted_written() -> Vec<(u64, u32)> {
    SCRIPT.with_borrow(|script| {
        let taken = |sent: &&Submitted| sent.write && sent.rc == 0;
        let sent = script.submits.iter().filter(taken);
        sent.map(|sent| (sent.lba, sent.count)).collect()
    })
}

pub(crate) fn scripted_loss() {
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, false)));
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Notices {
    pub(super) served: u32,
    pub(super) list_reads: u32,
    pub(super) freed_writes: u32,
}

/// Models one change of the namespaces `named` at an admin poll: the controller adds them to its Changed
/// Namespace List, and raises a Namespace Attribute Changed notice unless one stands uncleared on the connection,
/// since it reports an uncleared notice at most once. A raised notice is served: it counts, counts a Changed
/// Namespace List read by SPDK's handler, which clears the notice, when the last connect carried
/// `disable_read_changed_ns_list_log_page` as 0, counts a write into the freed list when [`Script::list_held`]
/// holds that read, and then applies `change` to the script, which is SPDK's refresh of its cache. A change the
/// controller raises no notice for is hidden from the cache: `change` is dropped.
fn serve_notice(named: &[u32], change: impl FnOnce(&mut Script)) {
    SCRIPT.with_borrow_mut(|script| {
        script.changed.extend_from_slice(named);
        if script.uncleared {
            return;
        }
        script.notices.served += 1;
        script.noticed += 1;
        script.noticed_in.push(script.admin_polls);
        let option = script
            .connected_list_option
            .expect("a notice is served on a recorded connect");
        if option == 0 {
            script.notices.list_reads += 1;
            script.changed.clear();
            if script.list_held {
                script.notices.freed_writes += 1;
            }
        } else {
            script.uncleared = true;
        }
        change(script);
    });
}

/// A change of the namespace the driver last looked up, at the next admin poll ([`serve_notice`]).
pub(super) fn notice_at_next_admin_poll(change: impl FnOnce(&mut Script) + 'static) {
    SCRIPT.with_borrow_mut(|script| {
        script.polling = Some(Box::new(move || {
            let own = SCRIPT.with_borrow(|script| script.lookups.last().copied().unwrap_or(1));
            serve_notice(&[own], change);
        }));
    });
}

/// A change of the namespaces `named` at the next admin poll ([`serve_notice`]): `change` is what SPDK's refresh
/// behind the notice brings into its cache.
pub(super) fn notice_of_at_next_admin_poll(
    named: &'static [u32],
    change: impl FnOnce(&mut Script) + 'static,
) {
    SCRIPT.with_borrow_mut(|script| {
        script.polling = Some(Box::new(move || serve_notice(named, change)));
    });
}

thread_local! {
    pub(super) static SCRIPT: RefCell<Script> = RefCell::default();
    static SCRIPTED_SECTORS: RefCell<Vec<([usize; 2], usize)>> = const { RefCell::new(Vec::new()) };
    static RINGS: RefCell<Vec<DeviceRing>> = const { RefCell::new(Vec::new()) };
    static RINGS_ELSEWHERE: Cell<bool> = const { Cell::new(false) };
}

struct DeviceRing {
    base: NonNull<sys::spdk_nvme_cpl>,
    entries: u32,
    qpair: usize,
    tail: u32,
    phase: u16,
    posted: usize,
}

fn zeroed_ring(entries: u32) -> NonNull<sys::spdk_nvme_cpl> {
    let ring = vec![sys::spdk_nvme_cpl::default(); entries as usize].into_boxed_slice();
    let base = NonNull::from(Box::leak(ring)).cast();
    RINGS.with_borrow_mut(|rings| {
        rings.push(DeviceRing {
            base,
            entries,
            qpair: 0,
            tail: 0,
            phase: 1,
            posted: 0,
        });
    });
    base
}

fn name_ring(base: *mut sys::spdk_nvme_cpl, qpair: usize) {
    RINGS.with_borrow_mut(|rings| {
        let ring = rings.iter_mut().find(|ring| ring.base.as_ptr() == base);
        ring.expect("the queue pair takes a live completion ring")
            .qpair = qpair;
    });
}

pub(super) fn scripted_rings(pairs: u32, entries: u32) -> Vec<NonNull<sys::spdk_nvme_cpl>> {
    (0..pairs as usize)
        .map(|pair| {
            let base = zeroed_ring(entries);
            name_ring(base.as_ptr(), SCRIPTED_QPAIR + pair);
            base
        })
        .collect()
}

fn take_posted(qpair: usize, most: usize) -> usize {
    RINGS.with_borrow_mut(|rings| {
        let ring = rings.iter_mut().rfind(|ring| ring.qpair == qpair);
        if ring.is_none() && RINGS_ELSEWHERE.get() {
            return most;
        }
        let ring = ring.expect("a poll names a live completion ring");
        let taken = ring.posted.min(most);
        ring.posted -= taken;
        taken
    })
}

pub(super) fn live_rings() -> usize {
    RINGS.with_borrow(Vec::len)
}

pub(super) fn post(qpair: usize, count: u32) {
    RINGS.with_borrow_mut(|rings| {
        let ring = rings.iter_mut().rfind(|ring| ring.qpair == qpair);
        if ring.is_none() && RINGS_ELSEWHERE.get() {
            return;
        }
        let ring = ring.expect("the device posts to a live completion ring");
        for _ in 0..count {
            let entry = sys::spdk_nvme_cpl {
                __bindgen_anon_1: sys::spdk_nvme_cpl__bindgen_ty_1 {
                    status_raw: ring.phase,
                },
                ..Default::default()
            };
            unsafe { ring.base.as_ptr().add(ring.tail as usize).write(entry) };
            ring.tail += 1;
            if ring.tail == ring.entries {
                ring.tail = 0;
                ring.phase = 1 - ring.phase;
            }
            ring.posted += 1;
        }
    });
}

/// Records the sector size of the driver whose first and last completion contexts stand at `contexts`. A read
/// names its driver by the context it passes as its callback argument.
pub(super) fn scripted_sector(contexts: [usize; 2], sector: u32) {
    let sector = usize::try_from(sector).unwrap();
    SCRIPTED_SECTORS.with_borrow_mut(|sectors| {
        sectors.retain(|&([first, last], _)| last < contexts[0] || contexts[1] < first);
        sectors.push((contexts, sector));
    });
}

fn sector_of(arg: *mut c_void) -> Option<usize> {
    let holds = |&&([first, last], _): &&([usize; 2], usize)| (first..=last).contains(&arg.addr());
    SCRIPTED_SECTORS.with_borrow(|sectors| sectors.iter().find(holds).map(|&(_, sector)| sector))
}

static CONNECTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A controller that takes 250 segments of a scatter-gather list, over pages of 4,096 bytes.
pub(super) const GATHERS: Pointers = Pointers {
    sgl: true,
    sges: 250,
    page: 4096,
};

impl Script {
    pub(super) fn pointers(&self) -> Pointers {
        self.pointers.unwrap_or(GATHERS)
    }

    /// The walk returns IDs from `active`. Namespace lookup uses `count` as its inclusive upper ID bound; a scripted Identify Controller page reports `count` in `nn`.
    pub(super) fn list_namespaces(&mut self, active: &[u32], count: u32) {
        self.active = active.to_vec();
        self.namespace_count = count;
        if let Some(page) = self.controller.as_mut() {
            page.nn = count;
        }
    }

    /// # Panics
    ///
    /// `names_looked_up` panics if `looked_up` is `None` or `ns.addr()` differs from the recorded address.
    fn names_looked_up(&self, ns: *mut sys::spdk_nvme_ns, accessor: &str) {
        assert_eq!(
            Some(ns.addr()),
            self.looked_up.map(|(handle, _)| handle),
            "`{accessor}` takes the handle of the last successful namespace lookup"
        );
    }
}

/// The scripted lookup returns a distinct handle address for each `nsid`.
pub(super) fn namespace_handle(nsid: u32) -> usize {
    usize::try_from(nsid).unwrap() << 32
}

/// The scripted PCI read returns `SCRIPTED_DEVICE + ctrlr`, so an attached driver's device handle differs from the
/// `SCRIPTED_DEVICE` the scripted constructors install. The fixture treats the handle as an address token.
pub(super) fn device_handle(ctrlr: usize) -> usize {
    SCRIPTED_DEVICE + ctrlr
}

/// Each log entry pairs `call` with the handle address it named: controller, namespace, qpair or PCI device.
fn record(call: Call, handle: usize) {
    let paused = SCRIPT.with_borrow_mut(|script| {
        script.calls.push(call);
        script.handles.push(handle);
        script.entering.take_if(|(at, _)| *at == call)
    });
    if let Some((_, paused)) = paused {
        paused.wait();
    }
}

const PAUSE: Duration = Duration::from_secs(60);

/// The test's half of a one-shot pause of one scripted native call.
pub(crate) struct Pause {
    entered: Receiver<()>,
    resume: Sender<()>,
}

/// The script's half of a [`Pause`], which [`Scripted::entering`] installs.
pub(crate) struct Paused {
    entered: Sender<()>,
    resume: Receiver<()>,
}

pub(crate) fn pause() -> (Pause, Paused) {
    let (entering, entered) = channel();
    let (resuming, resume) = channel();
    let pause = Pause {
        entered,
        resume: resuming,
    };
    let paused = Paused {
        entered: entering,
        resume,
    };
    (pause, paused)
}

impl Pause {
    pub(crate) fn entered(&self) {
        self.entered
            .recv_timeout(PAUSE)
            .expect("the selected scripted call entered its pause");
    }

    pub(crate) fn resume(self) {
        self.resume
            .send(())
            .expect("the paused call waits for its resume");
    }
}

impl Paused {
    fn wait(self) {
        self.entered
            .send(())
            .expect("the test holds the pause of this call");
        self.resume
            .recv_timeout(PAUSE)
            .expect("the test resumed the paused call");
    }
}

/// Logs `answer` for the call recorded last and returns it.
fn answered<T>(value: T, answer: Answer) -> T {
    SCRIPT.with_borrow_mut(|script| {
        let call = script.calls.len() - 1;
        script.answers.push((call, answer));
    });
    value
}

pub(crate) fn calls() -> Vec<Call> {
    SCRIPT.with_borrow(|script| script.calls.clone())
}

/// Whether this thread's scripted controller may still write host memory. The script holds the form that runs on a
/// device showed of a volume's controller: it takes no notice of its bus master bit, goes on writing the pages of
/// the reads it holds, and ends that at its own disable alone. So this reads true until the last register read
/// stands behind a disconnect and shows CC.EN and CSTS.RDY clear.
pub(crate) fn scripted_writes() -> bool {
    let (enabled, ready) = ready_masks();
    SCRIPT.with_borrow(|script| {
        let stopping = (script.calls.iter()).rposition(|call| *call == Call::Disconnect);
        let read = script.answers.iter().rev().find_map(|&(call, answer)| {
            let Answer::Registers(cc, csts) = answer else {
                return None;
            };
            Some((call, cc & enabled == 0 && csts & ready == 0))
        });
        !matches!((stopping, read), (Some(stopping), Some((call, true))) if call > stopping)
    })
}

/// Runs `submission`'s callback inside the native call recorded last, logging its origin first. A reservation Report's first callback finds its scripted bytes in its payload.
fn run_io(submission: usize, status: Option<u16>) {
    let (callback, arg, report) = SCRIPT.with_borrow_mut(|script| {
        let call = script.calls.len() - 1;
        script.origins.push(Origin {
            call,
            inside: script.calls[call],
            submission: Some(submission),
            status,
        });
        let submitted = script.submits[submission];
        let report = script
            .reports
            .iter()
            .position(|&(reported, ..)| reported == submission)
            .map(|at| script.reports.swap_remove(at));
        (submitted.callback, submitted.arg, report)
    });
    if let Some((_, payload, bytes)) = report {
        // SAFETY: the driver keeps an accepted Report's destination, which holds `bytes.len()` bytes, exclusive until this first callback.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), payload.cast(), bytes.len()) };
    }
    let mut cpl = sys::spdk_nvme_cpl::default();
    cpl.__bindgen_anon_1.status_raw = status.unwrap_or(0);
    let cpl = status.map_or(std::ptr::null(), |_| &raw const cpl);
    if let Some(callback) = callback {
        // SAFETY: `arg` is the driver's context for a command it submitted, and its slots stay alive while the driver lives.
        unsafe { callback(arg, cpl) };
    }
}

/// Completes one accepted Set Features Host Identifier with the scripted status: a success status makes `host_id`
/// the identifier Get Features reads, unless the script ignores the set.
fn complete_set_feature(callback: sys::spdk_nvme_cmd_cb, arg: *mut c_void, host_id: [u8; 16]) {
    let raw = SCRIPT.with_borrow_mut(|script| {
        if script.set_feature_status == 0 && !script.set_feature_ignored {
            script.feature_host_id = host_id;
        }
        script.set_feature_status
    });
    run_admin(callback, arg, raw);
}

/// Runs an admin command's callback inside the native call recorded last, logging its origin first.
fn run_admin(callback: sys::spdk_nvme_cmd_cb, arg: *mut c_void, status: u16) {
    SCRIPT.with_borrow_mut(|script| {
        let call = script.calls.len() - 1;
        script.origins.push(Origin {
            call,
            inside: script.calls[call],
            submission: None,
            status: Some(status),
        });
    });
    let mut cpl = sys::spdk_nvme_cpl::default();
    cpl.__bindgen_anon_1.status_raw = status;
    if let Some(callback) = callback {
        // SAFETY: `arg` is the driver's context for an admin command it holds outstanding.
        unsafe { callback(arg, &cpl) };
    }
}

/// The modeled medium's sector size when the script models one and will accept the next I/O-queue submit: the size
/// recorded for the driver that owns the completion context `arg`, or else the size the last attach read from the
/// namespace facts. The driver counts its transfers in that size.
///
/// # Panics
///
/// `modeled` panics if the script models a medium, will accept the next I/O-queue submit, and finds neither a sector
/// size for `arg` nor a fallback size in `script.attached_sector`.
fn modeled(script: &Script, arg: *mut c_void) -> Option<usize> {
    if !script.medium || script.submit_rc.front().is_some_and(|&rc| rc != 0) {
        return None;
    }
    Some(
        sector_of(arg)
            .or(script.attached_sector)
            .expect("a modeled medium takes its sector size from the attach's namespace facts"),
    )
}

/// Logs an I/O-queue submit, runs the reentrant callbacks the script asks for, and answers the scripted result. An accepted submission joins the queue, or under `submit_inline` runs its own callback first. A refused submission runs its own callback first under `refused_inline`. `report` holds the bytes an accepted reservation Report's callback finds in `payload`.
fn submit(
    write: bool,
    (ns, qpair, payload): (
        *mut sys::spdk_nvme_ns,
        *mut sys::spdk_nvme_qpair,
        *mut c_void,
    ),
    (lba, count): (u64, u32),
    (callback, arg): (sys::spdk_nvme_cmd_cb, *mut c_void),
    report: Option<Vec<u8>>,
) -> i32 {
    record(Call::Submit, qpair.addr());
    let (index, rc, reentry) = SCRIPT.with_borrow_mut(|script| {
        let scripted = script.submit_rc.pop_front();
        let rc = scripted.unwrap_or_else(|| script.room_for(qpair.addr(), count));
        script.submits.push(Submitted {
            write,
            ns: ns.addr(),
            qpair: qpair.addr(),
            payload: payload.addr(),
            lba,
            count,
            callback,
            arg,
            rc,
        });
        let index = script.submits.len() - 1;
        if let Some(bytes) = report.filter(|_| rc == 0) {
            script.reports.push((index, payload, bytes));
        }
        let reentry = std::mem::take(&mut script.submit_runs_io).min(script.queued.len());
        let reentry: Vec<usize> = script.queued.drain(..reentry).collect();
        (index, rc, reentry)
    });
    for submission in reentry {
        run_io(submission, Some(0));
    }
    let inline = SCRIPT.with_borrow_mut(|script| {
        let own = if rc == 0 {
            script.submit_inline
        } else {
            script.refused_inline
        };
        if own {
            return Some(script.status.pop_front().unwrap_or(0));
        }
        if rc == 0 || script.queue_refused {
            script.queued.push_back(index);
        }
        None
    });
    if let Some(raw) = inline {
        run_io(index, Some(raw));
    }
    answered(rc, Answer::Rc(rc))
}

fn land(script: &mut Script, lba: u64, bytes: Vec<u8>) {
    let replaced = script.sectors(|media| media.insert(lba, bytes));
    let submission = script.submits.len();
    script.replaced.push((submission, lba, replaced));
}

pub(super) fn cut_power(lands: impl Fn(u64) -> bool) -> Vec<(u64, u32)> {
    SCRIPT.with_borrow_mut(|script| {
        let waiting = script.queued.clone();
        for (submission, lba, held) in std::mem::take(&mut script.replaced).into_iter().rev() {
            if !waiting.contains(&submission) || lands(lba) {
                continue;
            }
            script.sectors(|media| match held {
                Some(bytes) => media.insert(lba, bytes),
                None => media.remove(&lba),
            });
        }
        (waiting.iter().map(|&at| &script.submits[at]))
            .filter(|sent| sent.write)
            .map(|sent| (sent.lba, sent.count))
            .collect()
    })
}

/// The raw NVMe status word with generic status type, aborted by request, and do-not-retry set.
pub(super) const ABORTED_BY_REQUEST: u16 = 0x8000 | (0x0007 << 1);

pub(crate) struct Scripted;

impl Scripted {
    /// `hook` runs on this thread's next scripted connect, before the connect answers.
    pub(crate) fn on_connect(hook: Box<dyn FnOnce()>) {
        SCRIPT.with_borrow_mut(|script| script.connecting = Some(hook));
    }

    /// Subsequent scripted connects on this thread return null.
    pub(crate) fn unconnected(keeps: bool) {
        SCRIPT.with_borrow_mut(|script| {
            script.controller = None;
            script.keeps = keeps;
        });
    }

    /// `hook` runs inside this thread's next scripted disconnect, the call that starts a controller's disable,
    /// before the disconnect answers.
    pub(crate) fn on_disconnect(hook: Box<dyn FnOnce()>) {
        SCRIPT.with_borrow_mut(|script| script.disconnecting = Some(hook));
    }

    /// `hook` runs inside this thread's next scripted admin poll, after the poll's own completions and before the
    /// poll answers. A hook that never returns models a poll that stays inside the native layer.
    pub(crate) fn on_admin_poll(hook: Box<dyn FnOnce()>) {
        SCRIPT.with_borrow_mut(|script| script.polling = Some(hook));
    }

    /// After logging, this thread's next call matching `call` signals entry and waits on `paused` for the test
    /// to resume it.
    pub(crate) fn entering(call: Call, paused: Paused) {
        SCRIPT.with_borrow_mut(|script| script.entering = Some((call, paused)));
    }
}

// SAFETY: accepted submits queue their callback; completion polls, admin
// polls, submits, qpair frees and detaches run queued or replayed callbacks
// with the scripted status on the calling thread. A replayed callback, or a
// refused submit's callback queued under `queue_refused`, breaches SPDK's
// one-final-callback finality on purpose; it stays memory-safe because each
// context and the staging it points into live until the driver detaches and
// drops. Under `refused_inline` a refused submit runs its own callback inside
// the submit, before its nonzero result ends the native layer's access to
// the callback argument; the context the driver passed is live through that
// call. Read and write payloads are recorded as opaque addresses unless
// `Script::medium` models a medium: then a write the script accepts reads
// its `count` sectors of payload, and a read it accepts fills each sector of
// its range from the medium or with zeros, both inside the submit and sized by
// the sector size of the namespace facts the attach read, the size the driver
// counts transfers in. A
// reservation Register or Acquire payload is read for 16 bytes inside its
// submit, as a Set Features payload is, and a Report payload is written once, inside the command's first
// callback. Admin log-page payloads remain allocated for a 4,096-byte page,
// and Get Features payloads for 16 bytes, until their callback or proven
// stop, and the fixture writes only those bytes. Register reads
// answer the scripted words or a disabled controller, the Identify reads
// return null or a pointer into the script's boxed fixture, which stays in
// place until a test replaces it outside a native call or inside the
// `Script::polling` callback of an admin poll, which runs after the driver's
// last use of each pointer an earlier Identify read returned. Methods treat
// controller, namespace, qpair and PCI device pointers as opaque handles.
// On the next call matching the pause set by `Scripted::entering`, `record`
// blocks the calling thread on `paused` until the test resumes the call.
// `process_completions` panics under `poll_unwinds` ahead of its first `run_io`.
unsafe impl Native for Scripted {
    unsafe fn connect_options(opts: &mut sys::spdk_nvme_ctrlr_opts, exhid: Option<[u8; 16]>) {
        record(Call::ConnectOptions, 0);
        opts.host_id = [0xa5; 8];
        opts.extended_host_id = [0xa5; 16];
        super::native::set_host_id(opts, exhid);
        opts.disable_read_changed_ns_list_log_page = 0;
        opts.transport_retry_count = DEFAULT_RETRIES;
        opts.io_queue_size = DEFAULT_QUEUE_ENTRIES;
    }

    /// Records the options' extended host identifier and the transport address, and connects whenever the script
    /// holds controller Identify data, to a controller handle no method dereferences.
    unsafe fn connect(
        trid: &sys::spdk_nvme_transport_id,
        opts: &sys::spdk_nvme_ctrlr_opts,
    ) -> *mut sys::spdk_nvme_ctrlr {
        record(Call::Connect, 0);
        let address: String = trid
            .traddr
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| char::from(byte.to_ne_bytes()[0]))
            .collect();
        SCRIPT.with_borrow_mut(|script| {
            script.connected = Some((opts.extended_host_id, address));
            script.connected_list_option = Some(opts.disable_read_changed_ns_list_log_page);
            script.connected_retries = Some(opts.transport_retry_count);
            script.connected_host_id = Some(opts.host_id);
            script.connected_queue_size = Some(opts.io_queue_size);
            script.uncleared = false;
        });
        if let Some(connecting) = SCRIPT.with_borrow_mut(|script| script.connecting.take()) {
            connecting();
        }
        if SCRIPT.with_borrow(|script| script.controller.is_some()) {
            let connect = CONNECTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let address = 0x10_0000 + (connect << 12);
            assert!(
                u32::try_from(address).is_ok(),
                "a controller address stays below the namespace handles"
            );
            SCRIPT.with_borrow_mut(|script| script.connected_ctrlr = Some(address));
            std::ptr::without_provenance_mut(address)
        } else {
            SCRIPT.with_borrow_mut(|script| script.kept += u64::from(script.keeps));
            std::ptr::null_mut()
        }
    }

    fn kept_controllers() -> u64 {
        SCRIPT.with_borrow(|script| script.kept)
    }

    fn one_controller() -> bool {
        SCRIPT.with_borrow(|script| script.one_controller)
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
        record(Call::Register, qpair.addr());
        // SAFETY: the driver supplied 16 readable payload bytes for this call.
        let bytes = unsafe { payload.cast::<[u8; 16]>().read() };
        SCRIPT.with_borrow_mut(|s| {
            s.reservation_calls
                .push((Call::Register, action, cptpl, 16, bytes));
            if action == 1 {
                s.end_rows(|row, host| row[16..32] == host && row[8..16] == bytes[..8]);
            }
        });
        let rc = submit(
            false,
            (ns, qpair, payload.cast()),
            (0, 0),
            (callback, arg),
            None,
        );
        SCRIPT.with_borrow_mut(|s| s.hold(Call::Register));
        rc
    }

    unsafe fn reservation_report(
        ns: *mut sys::spdk_nvme_ns,
        qpair: *mut sys::spdk_nvme_qpair,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        record(Call::Report, qpair.addr());
        let bytes = SCRIPT.with_borrow_mut(|s| {
            s.reservation_calls.push((Call::Report, 0, 0, len, [0; 16]));
            assert!(s.report_bytes.len() <= len as usize);
            let mut bytes = s.report_bytes.clone();
            bytes.resize(len as usize, 0);
            bytes
        });
        let rc = submit(
            false,
            (ns, qpair, payload),
            (0, 0),
            (callback, arg),
            Some(bytes),
        );
        SCRIPT.with_borrow_mut(|s| s.hold(Call::Report));
        rc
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
        record(Call::Acquire, qpair.addr());
        // SAFETY: the driver supplied 16 readable payload bytes for this call.
        let bytes = unsafe { payload.cast::<[u8; 16]>().read() };
        SCRIPT.with_borrow_mut(|s| {
            s.reservation_calls
                .push((Call::Acquire, action, rtype, 16, bytes));
            if action != 0 {
                s.end_rows(|row, host| row[16..32] != host && row[8..16] == bytes[8..]);
            }
        });
        submit(
            false,
            (ns, qpair, payload.cast()),
            (0, 0),
            (callback, arg),
            None,
        )
    }

    unsafe fn controller_data(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> *const sys::spdk_nvme_ctrlr_data {
        record(Call::ControllerData, ctrlr.addr());
        SCRIPT.with_borrow(|script| {
            script
                .controller
                .as_deref()
                .map_or(std::ptr::null(), std::ptr::from_ref)
        })
    }

    unsafe fn pci_device(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
    ) -> Option<(NonNull<sys::spdk_pci_device>, (u16, u16))> {
        record(Call::Pci, ctrlr.addr());
        let device = NonNull::new(std::ptr::without_provenance_mut(device_handle(
            ctrlr.addr(),
        )))
        .expect("a device handle address is nonzero");
        SCRIPT.with_borrow(|script| script.pci.map(|ids| (device, ids)))
    }

    unsafe fn release_requested(device: *mut sys::spdk_pci_device) -> bool {
        record(Call::Requested, device.addr());
        SCRIPT.with_borrow(|script| script.requested)
    }

    unsafe fn first_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr) -> u32 {
        record(Call::ActiveNamespace, ctrlr.addr());
        SCRIPT.with_borrow(|script| script.active.first().copied().unwrap_or(0))
    }

    unsafe fn next_active_namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, previous: u32) -> u32 {
        record(Call::ActiveNamespace, ctrlr.addr());
        SCRIPT.with_borrow_mut(|script| {
            script.cursors.push(previous);
            let ids = &script.active;
            let at = ids.iter().position(|&id| id == previous);
            at.and_then(|at| ids.get(at + 1).copied()).unwrap_or(0)
        })
    }

    unsafe fn namespace(ctrlr: *mut sys::spdk_nvme_ctrlr, nsid: u32) -> *mut sys::spdk_nvme_ns {
        record(Call::Namespace, ctrlr.addr());
        let handle = SCRIPT.with_borrow_mut(|script| {
            script.lookups.push(nsid);
            let held = !script.no_namespace && (1..=script.namespace_count).contains(&nsid);
            // Repeated successful lookups of the same `nsid` return distinct handles.
            let count = script.lookup_counts.entry(nsid).or_insert(0);
            let earlier = *count;
            *count += 1;
            assert!(
                u32::try_from(earlier).is_ok(),
                "a lookup's position fits 32 bits"
            );
            let handle = held.then(|| namespace_handle(nsid) + earlier);
            if let Some(handle) = handle {
                script.looked_up = Some((handle, ctrlr.addr()));
            }
            handle
        });
        handle.map_or(std::ptr::null_mut(), std::ptr::without_provenance_mut)
    }

    unsafe fn namespace_data(ns: *mut sys::spdk_nvme_ns) -> *const sys::spdk_nvme_ns_data {
        record(Call::NamespaceData, ns.addr());
        SCRIPT.with_borrow(|script| {
            script.names_looked_up(ns, "namespace_data");
            script
                .namespace_data
                .as_deref()
                .map_or(std::ptr::null(), std::ptr::from_ref)
        })
    }

    unsafe fn namespace_facts(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        ns: *mut sys::spdk_nvme_ns,
        opts: &mut sys::spdk_nvme_io_qpair_opts,
    ) -> NamespaceFacts {
        record(Call::NamespaceFacts, ctrlr.addr());
        let (facts, requests) = SCRIPT.with_borrow_mut(|script| {
            script.names_looked_up(ns, "namespace_facts");
            assert_eq!(
                Some(ctrlr.addr()),
                script.looked_up.map(|(_, ctrlr)| ctrlr),
                "`namespace_facts` takes the controller of the last successful namespace lookup"
            );
            let mut facts = script.facts.expect("scripted namespace facts");
            if let Some(largest) = script.largest_queue {
                let asked = script.connected_queue_size.expect("a recorded connect");
                facts.max_queue_size = asked.min(largest);
            }
            script.attached_sector = Some(usize::try_from(facts.sector_size).unwrap());
            (facts, script.default_requests)
        });
        *opts = sys::spdk_nvme_io_qpair_opts::default();
        opts.io_queue_size = facts.max_queue_size;
        opts.io_queue_requests = requests;
        facts
    }

    unsafe fn alloc_io_qpair(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        opts: &sys::spdk_nvme_io_qpair_opts,
    ) -> *mut sys::spdk_nvme_qpair {
        record(Call::AllocQpair, ctrlr.addr());
        // SAFETY: both union fields are `bool`s at offset 0, and the driver writes `delay_cmd_submit`.
        let delayed = unsafe { opts.__bindgen_anon_1.delay_cmd_submit };
        SCRIPT.with_borrow_mut(|script| {
            script.allocated = Some((opts.io_queue_size, opts.io_queue_requests, delayed));
            let held = script.live_pairs.len();
            let granted = script
                .granted_pairs
                .is_none_or(|granted| held < granted as usize);
            if script.no_qpair || !granted {
                return std::ptr::null_mut();
            }
            let first = NonNull::<sys::spdk_nvme_qpair>::dangling().as_ptr().addr();
            let lowest = (first..).find(|handle| !script.live_pairs.contains(handle));
            let handle = lowest.expect("a free handle");
            name_ring(opts.cq.vaddr, handle);
            script.requests.insert(handle, opts.io_queue_requests);
            script.live_pairs.push(handle);
            std::ptr::without_provenance_mut(handle)
        })
    }

    unsafe fn completion_ring(
        _: *mut sys::spdk_nvme_ctrlr,
        entries: u32,
    ) -> *mut sys::spdk_nvme_cpl {
        zeroed_ring(entries).as_ptr()
    }

    unsafe fn free_completion_ring(ring: NonNull<sys::spdk_nvme_cpl>) {
        let freed = RINGS.with_borrow_mut(|rings| {
            let at = rings.iter().position(|held| held.base == ring);
            rings.swap_remove(at.expect("a completion ring is freed once"))
        });
        let memory = std::ptr::slice_from_raw_parts_mut(ring.as_ptr(), freed.entries as usize);
        drop(unsafe { Box::from_raw(memory) });
    }

    unsafe fn posted(status: *const u16, phase: u16) -> bool {
        !SCRIPT.with_borrow(|script| script.posts) || unsafe { Spdk::posted(status, phase) }
    }

    unsafe fn register_timeout(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        _: u64,
        _: u64,
        callback: sys::spdk_nvme_timeout_cb,
        arg: *mut c_void,
    ) {
        record(Call::RegisterTimeout, ctrlr.addr());
        SCRIPT.with_borrow_mut(|script| script.timeout = Some((callback, arg)));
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
        SCRIPT.with_borrow_mut(|script| {
            let refused = script.submit_rc.front().is_some_and(|&rc| rc != 0);
            if let Some(sector) = modeled(script, arg) {
                let zeros = vec![0; sector];
                script.fills.push(usize::try_from(count).unwrap() * sector);
                script.sectors(|media| {
                    for at in 0..u64::from(count) {
                        let bytes = media.get(&(lba + at)).unwrap_or(&zeros);
                        assert_eq!(bytes.len(), sector, "a modeled sector holds one sector");
                        let offset = usize::try_from(at).unwrap() * sector;
                        // SAFETY: the driver supplied `count` sectors of writable payload for this read, and
                        // `offset + sector` lies within them; `bytes` holds `sector` bytes.
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                bytes.as_ptr(),
                                payload.cast::<u8>().add(offset),
                                sector,
                            )
                        };
                    }
                });
            } else if let (false, Some(sector)) =
                (refused, sector_of(arg).or(script.attached_sector))
            {
                let len = usize::try_from(count).unwrap() * sector;
                script.fills.push(len);
                // SAFETY: the driver supplied `count` sectors of writable payload for this read.
                unsafe { std::ptr::write_bytes(payload.cast::<u8>(), 0, len) };
            }
        });
        submit(
            false,
            (ns, qpair, payload),
            (lba, count),
            (callback, arg),
            None,
        )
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
        SCRIPT.with_borrow_mut(|script| {
            if let Some(sector) = modeled(script, arg) {
                for at in 0..u64::from(count) {
                    let offset = usize::try_from(at).unwrap() * sector;
                    let mut bytes = vec![0; sector];
                    // SAFETY: the driver supplied `count` sectors of readable payload for this write, and
                    // `offset + sector` lies within them.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            payload.cast::<u8>().add(offset),
                            bytes.as_mut_ptr(),
                            sector,
                        )
                    };
                    land(script, lba + at, bytes);
                }
            }
        });
        submit(
            true,
            (ns, qpair, payload),
            (lba, count),
            (callback, arg),
            None,
        )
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
        let (Some(reset), Some(next)) = list else {
            return -libc::EINVAL;
        };
        let sector = SCRIPT.with_borrow(|script| modeled(script, arg));
        let mut bytes = Vec::new();
        let mut first: *mut c_void = std::ptr::null_mut();
        // SAFETY: the driver passed its own list callbacks with the record's context, and each piece they name is readable for its length.
        unsafe {
            reset(arg, 0);
            let (mut address, mut length) = (std::ptr::null_mut(), 0u32);
            while next(arg, &mut address, &mut length) == 0 {
                if first.is_null() {
                    first = address;
                }
                let piece = std::slice::from_raw_parts(address.cast::<u8>(), length as usize);
                bytes.extend_from_slice(piece);
            }
        }
        if let Some(sector) = sector {
            SCRIPT.with_borrow_mut(|script| {
                for (at, bytes) in bytes.chunks(sector).enumerate() {
                    land(script, lba + at as u64, bytes.to_vec());
                }
            });
        }
        SCRIPT.with_borrow_mut(|script| script.gathered.push(bytes));
        submit(
            true,
            (ns, qpair, first),
            (lba, count),
            (callback, arg),
            None,
        )
    }

    unsafe fn pointers(_: *mut sys::spdk_nvme_ctrlr) -> Pointers {
        SCRIPT.with_borrow(Script::pointers)
    }

    unsafe fn process_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        completion_poll(Call::Poll, qpair, limit)
    }

    unsafe fn reap_completions(qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
        completion_poll(Call::Reap, qpair, limit)
    }

    unsafe fn is_failed(ctrlr: *mut sys::spdk_nvme_ctrlr) -> bool {
        record(Call::Failed, ctrlr.addr());
        let failed = SCRIPT.with_borrow_mut(|script| script.failed.pop_front().unwrap_or(false));
        answered(failed, Answer::Failed(failed))
    }

    unsafe fn disconnect(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        record(Call::Disconnect, ctrlr.addr());
        if let Some(disconnecting) = SCRIPT.with_borrow_mut(|script| script.disconnecting.take()) {
            disconnecting();
        }
        let rc = SCRIPT.with_borrow_mut(|script| script.disconnect.pop_front().unwrap_or(0));
        answered(rc, Answer::Rc(rc))
    }

    unsafe fn process_admin_completions(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        record(Call::Admin, ctrlr.addr());
        let (io, rc): (Vec<usize>, _) = SCRIPT.with_borrow_mut(|script| {
            let count = script.admin_runs_io.min(script.queued.len());
            script.noticed = 0;
            script.admin_polls += 1;
            (
                script.queued.drain(..count).collect(),
                script.admin_rc.pop_front(),
            )
        });
        for submission in io {
            run_io(submission, Some(0));
        }
        let sets: Vec<_> = SCRIPT.with_borrow_mut(|script| {
            if script.set_feature_held {
                Vec::new()
            } else {
                script.set_features.drain(..).collect()
            }
        });
        let set = sets.len();
        for (callback, arg, host_id) in sets {
            complete_set_feature(callback, arg, host_id);
        }
        let features: Vec<_> = SCRIPT.with_borrow_mut(|script| {
            if script.feature_held {
                Vec::new()
            } else {
                script.features.drain(..).collect()
            }
        });
        let reaped = set + features.len();
        for (callback, arg, payload) in features {
            let (host_id, raw) =
                SCRIPT.with_borrow(|script| (script.feature_host_id, script.feature_status));
            // SAFETY: the driver keeps the Get Features request, whose payload holds 16 bytes, allocated until this
            // callback.
            unsafe { payload.cast::<[u8; 16]>().write(host_id) };
            run_admin(callback, arg, raw);
        }
        let ready: Vec<_> = SCRIPT.with_borrow_mut(|script| {
            if script.log_page_held {
                Vec::new()
            } else {
                script.admin.drain(..).collect()
            }
        });
        for &(callback, arg, payload) in &ready {
            let (page, raw) = SCRIPT.with_borrow_mut(|script| {
                (
                    script.page.as_deref().copied(),
                    script.admin_status.pop_front().unwrap_or(0),
                )
            });
            if let Some(page) = page {
                // SAFETY: the driver submitted `payload` with room for one 4,096-byte page.
                unsafe { payload.cast::<[u8; 4096]>().write(page) };
            }
            run_admin(callback, arg, raw);
        }
        let lists: Vec<_> = SCRIPT.with_borrow_mut(|script| match script.lists_held {
            true => Vec::new(),
            false => script.lists.drain(..).collect(),
        });
        for &(callback, arg, payload) in &lists {
            let (list, raw) = SCRIPT.with_borrow_mut(|script| {
                let raw = script.list_status.pop_front().unwrap_or(0);
                let mut list = [0u8; 4096];
                if raw == 0 {
                    // A read that succeeds clears the list and the notice.
                    let mut named = std::mem::take(&mut script.changed);
                    script.uncleared = false;
                    named.sort_unstable();
                    named.dedup();
                    if named.len() > 1024 {
                        named = vec![u32::MAX];
                    }
                    for (entry, id) in list.as_chunks_mut::<4>().0.iter_mut().zip(named) {
                        *entry = id.to_le_bytes();
                    }
                }
                (list, raw)
            });
            // SAFETY: the driver submitted `payload` with room for one 4,096-byte list.
            unsafe { payload.cast::<[u8; 4096]>().write(list) };
            run_admin(callback, arg, raw);
        }
        if let Some(polling) = SCRIPT.with_borrow_mut(|script| script.polling.take()) {
            polling();
        }
        let rc = rc.unwrap_or_else(|| {
            let noticed = SCRIPT.with_borrow(|script| script.noticed);
            (reaped + ready.len() + lists.len()) as i32 + noticed as i32
        });
        answered(rc, Answer::Rc(rc))
    }

    unsafe fn registers(ctrlr: *mut sys::spdk_nvme_ctrlr) -> (u32, u32) {
        record(Call::Registers, ctrlr.addr());
        let (cc, csts) =
            SCRIPT.with_borrow_mut(|script| script.registers.pop_front().unwrap_or((0, 0)));
        answered((cc, csts), Answer::Registers(cc, csts))
    }

    /// Completes every command of the queue pair with an abort status, however many there are: the queued ones,
    /// then the ones a poll wrote again for a retry that no ring has released.
    unsafe fn free_io_qpair(qpair: *mut sys::spdk_nvme_qpair) -> i32 {
        record(Call::Free, qpair.addr());
        let freed = qpair.addr();
        let aborted: Vec<usize> = SCRIPT.with_borrow_mut(|script| {
            script.live_pairs.retain(|&held| held != freed);
            let (aborted, kept): (VecDeque<usize>, VecDeque<usize>) = (script.queued.drain(..))
                .partition(|&submission| script.submits[submission].qpair == freed);
            script.queued = kept;
            let (written, kept): (Vec<usize>, Vec<usize>) = (script.unrung.drain(..))
                .partition(|&submission| script.submits[submission].qpair == freed);
            script.unrung = kept;
            aborted.into_iter().chain(written).collect()
        });
        let count = aborted.len();
        for submission in aborted {
            run_io(submission, Some(ABORTED_BY_REQUEST));
        }
        if let Some(freed) = SCRIPT.with_borrow_mut(|script| script.freed.take()) {
            freed(count);
        }
        answered(0, Answer::Rc(0))
    }

    /// A detach that succeeds completes every command still queued, on the I/O queue or the admin queue, with an abort status, and with the queued ones each command a poll wrote again for a retry that no ring has released.
    unsafe fn detach(ctrlr: *mut sys::spdk_nvme_ctrlr) -> i32 {
        record(Call::Detach, ctrlr.addr());
        if let Some(detaching) = SCRIPT.with_borrow_mut(|script| script.detaching.take()) {
            detaching();
        }
        let rc = SCRIPT.with_borrow_mut(|script| script.detach.pop_front().unwrap_or(0));
        if rc == 0 {
            let (io, admin): (Vec<usize>, Vec<_>) = SCRIPT.with_borrow_mut(|script| {
                let sets: Vec<_> = (script.set_features.drain(..))
                    .map(|(callback, arg, _)| (callback, arg, std::ptr::null_mut()))
                    .collect();
                (
                    (script.queued.drain(..))
                        .chain(std::mem::take(&mut script.unrung))
                        .collect(),
                    (sets.into_iter())
                        .chain(script.features.drain(..))
                        .chain(script.admin.drain(..))
                        .chain(script.lists.drain(..))
                        .collect(),
                )
            });
            for submission in io {
                run_io(submission, Some(ABORTED_BY_REQUEST));
            }
            for (callback, arg, _) in admin {
                run_admin(callback, arg, ABORTED_BY_REQUEST);
            }
        }
        answered(rc, Answer::Rc(rc))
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
        assert_eq!(
            (feature, cdw11, len),
            (0x81, 1, 16),
            "Get Features Host Identifier, EXHID"
        );
        record(Call::GetFeature, ctrlr.addr());
        let (rc, inline, host_id, raw) = SCRIPT.with_borrow_mut(|script| {
            let rc = script.feature_rc;
            if rc == 0 && !script.submit_inline {
                script.features.push_back((callback, arg, payload));
            }
            (
                rc,
                script.submit_inline,
                script.feature_host_id,
                script.feature_status,
            )
        });
        if rc == 0 && inline {
            // SAFETY: the driver keeps the Get Features request, whose payload holds 16 bytes, allocated through the submit.
            unsafe { payload.cast::<[u8; 16]>().write(host_id) };
            run_admin(callback, arg, raw);
        }
        answered(rc, Answer::Rc(rc))
    }

    /// Reads the 16 payload bytes inside the submit, as SPDK copies a Set Features payload there, and records them.
    unsafe fn set_feature(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        feature: u8,
        cdw11: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        assert_eq!(
            (feature, cdw11, len),
            (0x81, 1, 16),
            "Set Features Host Identifier, EXHID"
        );
        record(Call::SetFeature, ctrlr.addr());
        // SAFETY: the driver supplied 16 readable payload bytes for this call.
        let host_id = unsafe { payload.cast::<[u8; 16]>().read() };
        let (rc, inline) = SCRIPT.with_borrow_mut(|script| {
            script.set_host_ids.push(host_id);
            let rc = script.set_feature_rc;
            if rc == 0 && !script.submit_inline {
                script.set_features.push_back((callback, arg, host_id));
            }
            (rc, script.submit_inline)
        });
        if rc == 0 && inline {
            complete_set_feature(callback, arg, host_id);
        }
        answered(rc, Answer::Rc(rc))
    }

    /// The script completes a log page command by writing a whole page of 4,096 bytes into its payload, and it
    /// scripts two log pages: the Changed Namespace List, 04h, and the statistics page, D0h.
    ///
    /// # Panics
    ///
    /// Ahead of every record of the call: when `len` is not a whole page's, and when `log_page` is a third
    /// identifier.
    unsafe fn get_log_page(
        ctrlr: *mut sys::spdk_nvme_ctrlr,
        log_page: u8,
        nsid: u32,
        payload: *mut c_void,
        len: u32,
        callback: sys::spdk_nvme_cmd_cb,
        arg: *mut c_void,
    ) -> i32 {
        assert_eq!(len, 4096, "a log page is asked whole, as 4,096 bytes");
        assert!(
            matches!(log_page, 0x04 | 0xD0),
            "the double scripts the log pages 04h and D0h, and is asked {log_page:#04x}"
        );
        if log_page == 0x04 {
            assert_eq!(
                nsid,
                u32::MAX,
                "the Changed Namespace List is the controller's"
            );
            record(Call::ChangedList, ctrlr.addr());
            let rc = SCRIPT.with_borrow_mut(|script| {
                let rc = script.list_rc.pop_front().unwrap_or(0);
                if rc == 0 {
                    script.lists.push_back((callback, arg, payload));
                }
                rc
            });
            return answered(rc, Answer::Rc(rc));
        }
        record(Call::LogPage, ctrlr.addr());
        let io: Vec<usize> = SCRIPT.with_borrow_mut(|script| {
            let count = std::mem::take(&mut script.log_page_runs_io).min(script.queued.len());
            script.queued.drain(..count).collect()
        });
        for submission in io {
            run_io(submission, Some(0));
        }
        let rc = SCRIPT.with_borrow_mut(|script| {
            let rc = script.log_page_rc.pop_front().unwrap_or(0);
            if rc == 0 {
                script.admin.push_back((callback, arg, payload));
            }
            rc
        });
        answered(rc, Answer::Rc(rc))
    }
}

/// The completion poll both native calls make, logged as `call`: [`Call::Poll`] for
/// `spdk_nvme_qpair_process_completions` and [`Call::Reap`] for `spdk_nvme_qpair_reap_completions`.
///
/// Both reap alike. Where the script retries, the layer takes the completion entry of the oldest finished
/// commands, runs no callback for them and writes each command again, unrung, as the library does for a status it
/// retries; each counts in the poll's result. A [`Call::Poll`] then rings: it returns unrung commands to
/// the queued ones, for a later poll to finish, and notes how many it released. A [`Call::Reap`] rings nothing.
/// Either poll takes entries from the pair's scripted completion ring. With `posts` set it reaps no more
/// commands than the ring holds posted entries and takes one entry for each, so the ring and the driver's place,
/// which moves by a positive return, stay in step where the return is the count of those commands. A return
/// that a case scripts through `poll`, and the part of a return that counts `children`, take no entry from the
/// scripted ring, and under `fanout` a command reaped past the limit takes an entry the return leaves out. The
/// driver's place, which a positive return alone moves, and the scripted ring stand apart behind a poll that
/// took another count of entries than its return moved the place by. With `posts` unset a poll with a positive
/// return posts and takes as many entries as it returns, whatever the return counts.
fn completion_poll(call: Call, qpair: *mut sys::spdk_nvme_qpair, limit: u32) -> i32 {
    record(call, qpair.addr());
    if SCRIPT.with_borrow_mut(|script| std::mem::take(&mut script.poll_unwinds)) {
        panic!("the scripted completion poll unwinds");
    }
    SCRIPT.with_borrow_mut(|script| script.poll_limits.push(limit));
    let replay: Vec<_> = SCRIPT.with_borrow_mut(|script| script.replay.drain(..).collect());
    for (submission, status) in replay {
        run_io(submission, status);
    }
    let polled = qpair.addr();
    let cap = qpair_cap(polled);
    let budget = limit.min(cap);
    let (scripted, ready, children, room): (Option<i32>, Vec<usize>, u32, u32) = SCRIPT
        .with_borrow_mut(|script| {
            let (rc, runs) = script
                .poll
                .pop_front()
                .map_or((None, true), |(rc, runs)| (Some(rc), runs));
            let children = if runs { script.children.min(budget) } else { 0 };
            script.children -= children;
            let room = budget - children;
            script.held_back.retain_mut(|(submission, polls)| {
                *polls -= usize::from(script.submits[*submission].qpair == polled);
                *polls > 0
            });
            let now = std::time::Instant::now();
            script.due.retain(|&(_, due)| due > now);
            let held = |at| {
                script.held_back.iter().any(|&(back, _)| back == at)
                    || script.due.iter().any(|&(out, _)| out == at)
            };
            let mine: Vec<usize> = (script.queued.iter().copied())
                .filter(|&at| script.submits[at].qpair == polled && !held(at))
                .collect();
            let count = if runs {
                let finished = script.finished.pop_front().unwrap_or(usize::MAX);
                let reaped = if script.fanout {
                    usize::MAX
                } else {
                    room as usize
                };
                let count = mine.len().min(reaped).min(finished);
                match script.posts {
                    true => take_posted(polled, count),
                    false => count,
                }
            } else {
                0
            };
            let ready = mine[..count].to_vec();
            script
                .queued
                .retain(|submission| !ready.contains(submission));
            (rc, ready, children, room)
        });
    let pause = SCRIPT.with_borrow_mut(|script| {
        (script.paused).take_if(|(submission, _)| ready.contains(submission))
    });
    if let Some((_, pause)) = pause {
        std::thread::sleep(pause);
    }
    let reaped = ready.len().min(room as usize);
    let retried = match ready.is_empty() {
        true => 0,
        false => SCRIPT.with_borrow_mut(|script| script.retries.pop_front().unwrap_or(0)),
    };
    for (position, &submission) in ready.iter().enumerate() {
        if position < retried.min(reaped) {
            SCRIPT.with_borrow_mut(|script| script.unrung.push(submission));
            continue;
        }
        let raw = if position < reaped {
            SCRIPT.with_borrow_mut(|script| script.status.pop_front().unwrap_or(0))
        } else {
            ABORTED_BY_REQUEST
        };
        run_io(submission, Some(raw));
    }
    if call == Call::Poll {
        SCRIPT.with_borrow_mut(|script| {
            let (released, kept): (Vec<usize>, Vec<usize>) = (script.unrung.drain(..))
                .partition(|&submission| script.submits[submission].qpair == polled);
            script.unrung = kept;
            script.rings.push(released.len());
            script.queued.extend(released);
        });
    }
    let rc = scripted.unwrap_or(i32::try_from(children).unwrap() + reaped as i32);
    within_the_cap(limit, cap, rc);
    SCRIPT.with_borrow_mut(|script| script.poll_returns.push(rc));
    if rc > 0 && !SCRIPT.with_borrow(|script| script.posts) {
        post(polled, rc.unsigned_abs());
        take_posted(polled, rc.unsigned_abs() as usize);
    }
    answered(rc, Answer::Rc(rc))
}

pub(super) fn limits(depth: u32) -> Limits {
    facts().limits(depth).unwrap()
}

fn qpair_cap(qpair: usize) -> u32 {
    let entries = RINGS.with_borrow(|rings| {
        let ring = rings.iter().rfind(|ring| ring.qpair == qpair);
        ring.map(|ring| ring.entries)
    });
    completion_cap(entries.unwrap_or(facts().max_queue_size))
}

fn within_the_cap(limit: u32, cap: u32, rc: i32) {
    let most = if limit == 0 { cap } else { limit.min(cap) };
    assert!(
        i64::from(rc) <= i64::from(most),
        "a completion poll of limit {limit} on a qpair whose completion cap is {cap} returns at most {most}, and the script returns {rc}"
    );
}

/// Scripts the namespace a driver from `SpdkDisk::scripted` accepted, so the read of SPDK's cache behind a
/// statistics admin poll finds it as the attach left it: zeroed Identify pages, namespace 1 alone on the active
/// list, and the geometry and the transfer of [`facts`].
pub(super) fn script_accepted() {
    SCRIPT.with_borrow_mut(|script| {
        script.controller = Some(Box::default());
        script.namespace_data = Some(Box::default());
        (script.active, script.namespace_count) = (vec![1], 1);
        script.facts = Some(facts());
    });
}

/// `ScriptedAdmin` exposes a scripted driver's statistics path to tests.
#[derive(Debug)]
pub(crate) struct ScriptedAdmin(SpdkDisk<'static, Scripted>);

impl ScriptedAdmin {
    pub(crate) fn attached(address: &str, page: Option<[u8; 4096]>) -> Self {
        SCRIPT.take();
        let disk = SpdkDisk::scripted(address, limits(2));
        script_accepted();
        SCRIPT.with_borrow_mut(|script| {
            script.connected_list_option = Some(1);
            script.log_page_held = page.is_none();
            script.page = page.map(Box::new);
        });
        Self(disk)
    }

    pub(crate) fn grown(address: &str) -> Self {
        let mut admin = Self::attached(address, Some(statistics_tests::page(3, &[])));
        admin.0.statistics().request();
        admin.service();
        Self::resize_namespace_at_next_admin_poll(|sectors| 2 * sectors);
        admin.service();
        admin.service();
        admin
    }

    pub(crate) fn resize_namespace_at_next_admin_poll(sectors: fn(u64) -> u64) {
        notice_at_next_admin_poll(move |script| {
            let facts = script.facts.as_mut().expect("scripted facts");
            facts.sectors = sectors(facts.sectors);
        });
    }

    pub(crate) fn refuse_changed_list(status: u16) {
        SCRIPT.with_borrow_mut(|script| script.list_status.push_back(status));
    }

    pub(crate) fn fail_next_page(status: u16) {
        SCRIPT.with_borrow_mut(|script| script.admin_status.push_back(status));
    }

    pub(crate) fn refuse_next_page(rc: i32) {
        SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(rc));
    }

    pub(crate) fn service(&mut self) {
        self.0.service();
    }

    pub(crate) fn lost(&self) -> bool {
        self.0.lost()
    }

    pub(crate) fn waits(&self) -> bool {
        self.0.service_waits()
    }

    pub(crate) fn handle(&self) -> Option<super::statistics::StatisticsHandle> {
        self.0.statistics_handle()
    }
}

/// The two Identify pages of `raw` as the bindings the script's cache holds them in: the controller's and
/// the namespace's, each read from the page's bytes.
pub(super) fn identify_pages(
    raw: &crate::storage::IdentifyRaw,
) -> (Box<sys::spdk_nvme_ctrlr_data>, Box<sys::spdk_nvme_ns_data>) {
    let (controller, namespace) = (raw.controller().as_ptr(), raw.namespace().as_ptr());
    // SAFETY: both bindings are plain integer, array, bitfield and union fields of exactly a page's bytes, so
    // every byte pattern is a valid value, and the reads are unaligned.
    unsafe {
        (
            Box::new(
                controller
                    .cast::<sys::spdk_nvme_ctrlr_data>()
                    .read_unaligned(),
            ),
            Box::new(namespace.cast::<sys::spdk_nvme_ns_data>().read_unaligned()),
        )
    }
}

/// The namespace check behind a statistics admin poll holds the accepted facts of SPDK's cached Identify pages to
/// the attach's capture in place: a service call that polls an outstanding statistics command allocates nothing. The
/// fixture's call log can grow under a measured call, so the case holds the least of eight calls to zero.
#[test]
fn a_service_call_that_polls_an_outstanding_statistics_command_allocates_nothing() {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-heap", limits(2));
    script_accepted();
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let handle = disk.statistics();
    handle.request();
    disk.service();
    for _ in 0..40 {
        disk.service();
    }
    let mut least = (usize::MAX, usize::MAX);
    for _ in 0..8 {
        let logged = calls().len();
        let before = (
            crate::instrument::allocations(),
            crate::instrument::allocated_bytes(),
        );
        disk.service();
        let made = (
            crate::instrument::allocations() - before.0,
            crate::instrument::allocated_bytes().wrapping_sub(before.1),
        );
        assert!(
            calls()[logged..].contains(&Call::NamespaceFacts),
            "premise: the call polled the outstanding command and read the cached namespace"
        );
        least = least.min(made);
    }
    assert!(
        !disk.lost() && handle.latest().is_none(),
        "premise: the command stayed outstanding on a running driver"
    );
    assert_eq!(least, (0, 0), "allocations and bytes of one polling call");
}

pub(super) const DEFAULT_QUEUE_ENTRIES: u32 = 256;
/// The `transport_retry_count` that the pinned release fills by default.
const DEFAULT_RETRIES: u8 = 4;

/// A 1 GiB namespace of 512-byte sectors with a 128 KiB transfer limit.
pub(super) fn facts() -> NamespaceFacts {
    NamespaceFacts {
        active: true,
        sector_size: 512,
        sectors: 1 << 21,
        metadata_size: 0,
        protection_type: 0,
        max_transfer: 128 << 10,
        boundary: 0,
        max_queue_size: 256,
    }
}

/// SPDK services a namespace-change event inside an admin poll with
/// Identify commands it spins on until they complete, so a pick that polled
/// the admin queue could hold the owner thread for as long as the device
/// takes to answer.
#[test]
fn picks_poll_only_the_io_qpair() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:picks", limits(8));
    disk.statistics().request();
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    let mut out = Vec::with_capacity(1);
    for round in 0..4 {
        std::thread::sleep(Duration::from_millis(2));
        for pick in 0..64 {
            let token = CommandToken::from_raw(round * 64 + pick);
            // SAFETY: the scripted native layer never touches `memory`.
            unsafe { disk.submit_read(token, device, memory) }.unwrap();
            out.clear();
            disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].token, token);
        }
    }
    let calls = calls();
    assert!(calls.iter().copied().all(Call::of_an_io_pick), "{calls:?}");
    assert_eq!(
        count(Call::Requested),
        4 * 64 / super::disk::PICKS_PER_REMOVAL_READ as usize,
        "the removal-flag reads of 256 picks"
    );
}

#[test]
fn a_statistics_request_submits_one_log_page_command_and_publishes_its_reading() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics", limits(2));
    script_accepted();
    let expected = statistics_tests::page(3, &[(0, 512, 9)]);
    SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(expected)));
    let handle = disk.statistics();
    handle.request();
    disk.service();
    assert_eq!(
        calls(),
        [Call::LogPage, Call::Failed],
        "the submit reads the failure flag as a call outside a poll"
    );
    assert_eq!(handle.latest(), None);
    disk.service();
    let reading = handle.latest().expect("published");
    assert_eq!(reading.sequence, 1);
    assert_eq!(
        reading.outcome,
        Ok(super::statistics::parse(&expected).unwrap())
    );
    disk.service();
    disk.service();
    let calls = calls();
    assert_eq!(
        calls.iter().filter(|&&call| call == Call::Admin).count(),
        2,
        "one poll for the page and one for the driver's read of the Changed Namespace List; an idle call polls nothing"
    );
    let count = |kind: Call| calls.iter().filter(|&&call| call == kind).count();
    assert_eq!((count(Call::LogPage), count(Call::ChangedList)), (1, 1));
}

#[test]
fn a_request_during_an_outstanding_command_gets_the_next_command() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-again", limits(2));
    script_accepted();
    let handle = disk.statistics();
    handle.request();
    disk.service();
    handle.request();
    disk.service();
    assert_eq!(handle.latest().map(|reading| reading.sequence), Some(1));
    // The read of the Changed Namespace List behind the first page completes, then the second command is
    // submitted and polled.
    disk.service();
    disk.service();
    disk.service();
    assert_eq!(handle.latest().map(|reading| reading.sequence), Some(2));
    disk.service();
    let log_pages = calls()
        .iter()
        .filter(|&&call| call == Call::LogPage)
        .count();
    assert_eq!(log_pages, 2);
}

#[test]
fn a_request_from_another_thread_is_served_by_the_owner_thread() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-thread", limits(2));
    script_accepted();
    let handle = disk.statistics();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    std::thread::scope(|scope| {
        scope.spawn(|| handle.request());
        while handle.latest().is_none() {
            assert!(std::time::Instant::now() < deadline, "request not served");
            disk.service();
        }
    });
    let reading = handle.latest().unwrap();
    assert_eq!(reading.sequence, 1);
    assert!(
        !disk.lost() && !matches!(reading.outcome, Err(StatisticsFailure::DeviceGone(_))),
        "the request was served by a running driver, not answered for a lost one: {:?}",
        reading.outcome
    );
}

/// A log-page submit SPDK refuses, and a command that completes with an
/// error status, each publish their failure and leave the driver serving.
#[test]
fn a_refused_or_failed_log_page_command_publishes_its_failure() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-fail", limits(2));
    script_accepted();
    let handle = disk.statistics();
    SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENOMEM));
    handle.request();
    disk.service();
    assert_eq!(
        handle.latest().map(|reading| reading.outcome),
        Some(Err(StatisticsFailure::Refused(-libc::ENOMEM)))
    );
    let invalid_field = 0x0002u16 << 1;
    SCRIPT.with_borrow_mut(|script| script.admin_status.push_back(invalid_field));
    handle.request();
    disk.service();
    disk.service();
    let reading = handle.latest().unwrap();
    assert_eq!(
        (reading.sequence, reading.outcome),
        (2, Err(StatisticsFailure::Status(invalid_field)))
    );
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the scripted native layer never touches `memory`.
    unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap();
}

#[test]
fn a_terminal_staged_during_the_statistics_admin_poll_turns_the_driver_gone() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-stray", limits(2));
    script_accepted();
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the scripted native layer never touches `memory`.
    unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap();
    disk.statistics().request();
    disk.service();
    SCRIPT.with_borrow_mut(|script| script.admin_runs_io = usize::MAX);
    disk.service();
    assert_eq!(
        disk.statistics().latest().map(|reading| reading.outcome),
        Some(Err(StatisticsFailure::DeviceGone(None)))
    );
    let mut out = Vec::with_capacity(1);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
    assert!(out.is_empty(), "{out:?}");
    // SAFETY: the scripted native layer never touches `memory`.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(1), device, memory) }.unwrap_err();
    assert_eq!(
        (refusal.reason, refusal.code),
        (RefusalReason::DeviceGone, None)
    );
}

/// An I/O terminal staged inside the log-page submit, or a controller that fails during it, turns the driver gone: the statistics request answers `DeviceGone`, a later pick runs no poll that could certify the staged terminal although a read still awaits one, later submits refuse, and both reads stay accepted until the disable proof. An accepted log-page command stays allocated until its callback runs during the disable; a refused one is freed. The cases cross a stray I/O terminal and a failed controller with an accepted and a refused log-page submit.
#[test]
fn a_terminal_staged_during_the_statistics_submit_turns_the_driver_gone() {
    for (stray, failed, log_page_rc) in [
        (true, false, 0),
        (true, false, -libc::ENOMEM),
        (false, true, 0),
        (false, true, -libc::ENOMEM),
    ] {
        SCRIPT.with_borrow_mut(|script| *script = Script::default());
        let address = format!("scripted:statistics-submit-{stray}-{failed}-{log_page_rc}");
        let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits(2));
        let mut page = [0u8; 4096];
        let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
        disk.mark_verified(memory);
        let device = DeviceRange::new(0, 4096).unwrap();
        for token in 0..2 {
            // SAFETY: the scripted native layer never touches `memory`.
            unsafe { disk.submit_read(CommandToken::from_raw(token), device, memory) }.unwrap();
        }
        SCRIPT.with_borrow_mut(|script| {
            script.log_page_runs_io = usize::from(stray);
            script.failed.push_back(failed);
            script.log_page_rc.push_back(log_page_rc);
        });
        let handle = disk.statistics();
        handle.request();
        disk.service();
        let case = (stray, failed, log_page_rc);
        assert_eq!(
            handle.latest().map(|reading| reading.outcome),
            Some(Err(StatisticsFailure::DeviceGone(None))),
            "{case:?}"
        );
        let witness = disk.witness();
        assert_eq!(
            (witness.accepted, witness.staged),
            (2, usize::from(stray)),
            "{case:?}"
        );
        let polls = calls().iter().filter(|&&call| call == Call::Poll).count();
        let mut out = Vec::with_capacity(2);
        disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
        assert!(out.is_empty(), "{case:?}: {out:?}");
        assert_eq!(
            calls().iter().filter(|&&call| call == Call::Poll).count(),
            polls,
            "{case:?}: a gone driver polls nothing"
        );
        // SAFETY: the scripted native layer never touches `memory`.
        let refusal =
            unsafe { disk.submit_read(CommandToken::from_raw(2), device, memory) }.unwrap_err();
        assert_eq!(
            (refusal.reason, refusal.code),
            (RefusalReason::DeviceGone, None),
            "{case:?}"
        );
        handle.request();
        disk.service();
        assert_eq!(
            handle
                .latest()
                .map(|reading| (reading.sequence, reading.outcome)),
            Some((2, Err(StatisticsFailure::DeviceGone(None)))),
            "{case:?}: a gone driver submits no further log-page command"
        );
        assert_eq!(
            calls()
                .iter()
                .filter(|&&call| call == Call::LogPage)
                .count(),
            1,
            "{case:?}"
        );
        assert_eq!(
            SCRIPT.with_borrow(|script| script.admin.len()),
            usize::from(log_page_rc == 0),
            "{case:?}: SPDK holds only an accepted log-page command"
        );
        assert_eq!(disk.quiesce(), QuiesceStatus::Pending, "{case:?}");
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{case:?}");
        assert!(
            SCRIPT.with_borrow(|script| script.admin.is_empty()),
            "{case:?}: the disable ran the abandoned command's callback into its live request"
        );
        assert!(disk.detach(&Unregistered::scripted()).is_ok(), "{case:?}");
    }
}

#[test]
fn a_failed_statistics_admin_poll_turns_the_driver_gone_with_its_code() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-admin", limits(2));
    let handle = disk.statistics();
    handle.request();
    disk.service();
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    disk.service();
    assert_eq!(
        handle.latest().map(|reading| reading.outcome),
        Some(Err(StatisticsFailure::DeviceGone(Some(libc::ENXIO))))
    );
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the scripted native layer never touches `memory`.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap_err();
    assert_eq!(
        (refusal.reason, refusal.code),
        (RefusalReason::DeviceGone, Some(libc::ENXIO))
    );
}

/// A stopping driver's answer lets a control thread polling `latest` observe the next sequence.
#[test]
fn a_stopping_driver_answers_the_requests_it_cannot_serve() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-stop", limits(2));
    let handle = disk.statistics();
    handle.request();
    disk.service();
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    disk.service();
    let first = handle
        .latest()
        .expect("the outstanding command is answered");
    assert_eq!(first.outcome, Err(StatisticsFailure::DeviceGone(None)));
    disk.service();
    assert_eq!(handle.latest(), Some(first));
    handle.request();
    disk.service();
    let second = handle.latest().expect("a later request is answered");
    assert_eq!(
        (second.sequence, second.outcome),
        (first.sequence + 1, Err(StatisticsFailure::DeviceGone(None)))
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
}

/// SPDK can still write the payload after the driver abandons the log-page command, so the request must stay
/// allocated until detach succeeds. A refused detach keeps the request allocated when the driver drops.
#[test]
fn an_abandoned_log_page_request_stays_allocated_until_an_accepted_detach() {
    for (address, accepted) in [
        ("scripted:request-kept", false),
        ("scripted:request-freed", true),
    ] {
        SCRIPT.with_borrow_mut(|script| {
            *script = Script::default();
            script.log_page_held = true;
        });
        let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(2));
        let handle = disk.statistics();
        handle.request();
        disk.service();
        assert_eq!(
            handle.latest(),
            None,
            "premise: the log-page command is outstanding"
        );
        assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        assert_eq!(
            handle.latest().map(|reading| reading.outcome),
            Some(Err(StatisticsFailure::DeviceGone(None))),
            "premise: the stop abandoned the outstanding command"
        );
        let queued = || SCRIPT.with_borrow(|script| script.admin.len());
        assert_eq!(
            queued(),
            1,
            "{address} premise: the native layer holds the abandoned command's callback behind the stop"
        );
        let freed = super::disk::FREED.get();
        if !accepted {
            SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
        }
        let inside = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = std::rc::Rc::clone(&inside);
        SCRIPT.with_borrow_mut(|script| {
            script.detaching = Some(Box::new(move || {
                seen.set(Some(SCRIPT.with_borrow(|script| script.admin.len())));
            }));
        });
        let bytes = crate::instrument::deallocated_bytes();
        let detached = disk.detach(&Unregistered::scripted());
        let released = crate::instrument::deallocated_bytes().wrapping_sub(bytes);
        assert_eq!(detached.is_ok(), accepted, "{address}");
        assert_eq!(
            inside.get(),
            Some(1),
            "{address}: the native detach is entered with the callback queued"
        );
        if !accepted {
            assert!(
                released < size_of::<super::admin::AdminRequest<{ super::statistics::PAGE_LEN }>>(),
                "{address}: the refused detach freed {released} bytes on this thread, as many as the request the native layer still holds"
            );
        }
        drop(detached);
        assert_eq!(
            queued(),
            usize::from(!accepted),
            "{address}: an accepted detach alone runs the queued callback, inside the native call"
        );
        assert_eq!(
            super::disk::FREED.get(),
            freed + 2 * usize::from(accepted),
            "{address}: an accepted detach alone frees the staging and the request"
        );
    }
    SCRIPT.with_borrow_mut(|script| *script = Script::default());
}

#[test]
fn a_stopped_table_leaves_no_statistics_request_unanswered() {
    let arena = registration_tests::new_arena();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:statistics-table", limits(2));
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    disk.mark_verified(buffer.range(4096).unwrap());
    let handle = disk.statistics();
    let mut table = CommandTable::new(disk, &arena, 1, &mut EngineBudget::new(usize::MAX)).unwrap();
    let token = table
        .submit_read(buffer, DeviceRange::new(0, 4096).unwrap())
        .unwrap();
    handle.request();
    table.service_disk();
    handle.request();
    let mut none = Vec::new();
    assert_eq!(
        table.quiesce(&mut none),
        QuiesceProgress::Draining { outstanding: 1 }
    );
    assert_eq!(
        table.quiesce(&mut none),
        QuiesceProgress::Delivering { remaining: 1 }
    );
    let stopped = calls().len();
    table.service_disk();
    let first = handle
        .latest()
        .expect("the stop answers the outstanding command");
    assert_eq!(
        (first.sequence, first.outcome),
        (1, Err(StatisticsFailure::DeviceGone(None)))
    );
    handle.request();
    table.service_disk();
    let second = handle
        .latest()
        .expect("a request after the stop is answered");
    assert_eq!(
        (second.sequence, second.outcome),
        (2, Err(StatisticsFailure::DeviceGone(None)))
    );
    let mut out = Vec::with_capacity(1);
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    assert!(matches!(out.pop(), Some(Terminal::Quiesced { token: t, .. }) if t == token));
    assert_eq!(
        calls().len(),
        stopped,
        "the native call log ends at the stop"
    );
    drop((none, out, table));
    assert!(arena.release().is_ok());
}

/// The admin callbacks the scripted driver has run: a page command's or a list read's, one for each.
pub(super) fn admin_callbacks() -> usize {
    SCRIPT.with_borrow(|script| {
        let admin = script.origins.iter().filter(|ran| ran.submission.is_none());
        admin.count()
    })
}

/// A request's receipt ends at its page command's completion and no earlier, and requests coalesce. Two requests
/// made ahead of one service call hold different receipts and are answered by one page command: both read open
/// while it is outstanding and ended once its callback has run. A request made with that command outstanding
/// stays open across that completion and across the completion of the driver's list read, and ends at its own
/// command's. The script's record stands beside each reading of the receipts: the page commands the driver
/// submitted and the admin callbacks it ran.
#[test]
fn a_receipt_ends_at_its_page_command_s_completion_and_coalesced_requests_end_together() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:receipt-completion", limits(2));
    script_accepted();
    let handle = disk.statistics();
    let coalesced = [handle.request(), handle.request()];
    assert_ne!(
        coalesced[0], coalesced[1],
        "each request holds a receipt of its own"
    );
    let ended = || coalesced.map(|receipt| handle.ended(receipt));
    assert_eq!(ended(), [false, false], "no service call has run");
    disk.service();
    let later = handle.request();
    assert_eq!((count(Call::LogPage), admin_callbacks()), (1, 0));
    assert_eq!((ended(), handle.ended(later)), ([false, false], false));
    disk.service();
    assert_eq!((count(Call::LogPage), admin_callbacks()), (1, 1));
    assert_eq!(
        (ended(), handle.ended(later)),
        ([true, true], false),
        "the one command's completion ends the two requests made ahead of its submit, and no later one"
    );
    disk.service();
    assert_eq!(
        (count(Call::LogPage), admin_callbacks(), handle.ended(later)),
        (1, 2, false),
        "the list read's callback ran"
    );
    disk.service();
    assert_eq!(
        (count(Call::LogPage), admin_callbacks(), handle.ended(later)),
        (2, 2, false),
        "the later request's command is outstanding"
    );
    disk.service();
    assert_eq!((admin_callbacks(), handle.ended(later)), (3, true));
    assert_eq!(ended(), [true, true], "an ended receipt stays ended");
    assert_eq!(handle.latest().map(|reading| reading.sequence), Some(2));
    assert!(!disk.lost());
}

/// A submit SPDK refuses ends the receipt: the driver publishes the refusal with the receipt its consumption
/// returned and holds no command. The script's record shows the one refused submit and no admin callback, on a
/// driver that still runs, and the next request's command is submitted at the next service call.
#[test]
fn a_refused_submit_ends_the_receipt_with_no_command_outstanding() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:receipt-refused", limits(2));
    script_accepted();
    SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENOMEM));
    let handle = disk.statistics();
    let refused = handle.request();
    assert!(!handle.ended(refused));
    disk.service();
    assert_eq!(
        handle.latest().map(|reading| reading.outcome),
        Some(Err(StatisticsFailure::Refused(-libc::ENOMEM)))
    );
    assert!(handle.ended(refused), "the refusal ends the request");
    assert_eq!(
        (count(Call::LogPage), admin_callbacks(), disk.lost()),
        (1, 0, false)
    );
    let next = handle.request();
    disk.service();
    assert_eq!((count(Call::LogPage), handle.ended(next)), (2, false));
    disk.service();
    assert!(handle.ended(next));
}

/// An abandonment ends the receipt of the outstanding command and of the request coalesced behind it with one
/// `DeviceGone`. The script holds the page command, so its callback never runs; an admin poll that fails with
/// the code 6 turns the driver gone, which abandons the command. The script's record shows the command's
/// callback still queued and not run, and `FREED`, which counts the cleanups a driver's drop runs, stands as
/// it was: no drop's cleanup ran. A request of the gone driver ends at the next service call, by a
/// `DeviceGone` of its own.
#[test]
fn an_abandonment_ends_the_command_s_receipt_and_the_one_coalesced_behind_it() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:receipt-abandoned", limits(2));
    script_accepted();
    SCRIPT.with_borrow_mut(|script| script.log_page_held = true);
    let handle = disk.statistics();
    let outstanding = handle.request();
    disk.service();
    let behind = handle.request();
    disk.service();
    let ended = || [outstanding, behind].map(|receipt| handle.ended(receipt));
    assert_eq!((handle.latest(), ended()), (None, [false, false]));
    let freed = super::disk::FREED.get();
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    disk.service();
    let gone = Err(StatisticsFailure::DeviceGone(Some(libc::ENXIO)));
    assert_eq!(
        handle
            .latest()
            .map(|reading| (reading.sequence, reading.outcome)),
        Some((1, gone)),
        "one publication answers the command and the request behind it"
    );
    assert_eq!(ended(), [true, true]);
    let queued = SCRIPT.with_borrow(|script| script.admin.len());
    assert_eq!(
        (admin_callbacks(), queued, super::disk::FREED.get()),
        (0, 1, freed),
        "the abandoned command's callback is queued and has not run, and no cleanup of a driver's drop ran"
    );
    let late = handle.request();
    assert!(!handle.ended(late));
    disk.service();
    assert!(handle.ended(late));
    assert_eq!(
        handle
            .latest()
            .map(|reading| (reading.sequence, reading.outcome)),
        Some((2, gone))
    );
}

/// The stop ends every request. A request made while the driver stops, which no service call consumes, reads
/// open until the quiesce that proves the stop and ended behind it. A request made behind the stop publishes its
/// own `DeviceGone` and holds a receipt that reads ended when `request` returns, with no native call made.
#[test]
fn the_stop_ends_a_pending_request_and_a_request_behind_it_ends_on_its_return() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:receipt-stop", limits(2));
    let handle = disk.statistics();
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let pending = handle.request();
    assert!(!handle.ended(pending));
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert!(
        handle.ended(pending),
        "the stop answers the pending request"
    );
    let gone = Err(StatisticsFailure::DeviceGone(None));
    let published = || {
        let latest = handle.latest();
        latest.map(|reading| (reading.sequence, reading.outcome))
    };
    assert_eq!(published(), Some((1, gone)));
    let stopped = calls().len();
    let behind = handle.request();
    assert!(
        handle.ended(behind),
        "a request behind the stop is answered inside the request"
    );
    assert_eq!(published(), Some((2, gone)));
    assert_eq!(
        calls().len(),
        stopped,
        "the native call log ends at the stop"
    );
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
}

/// The completion of the driver's read of the Changed Namespace List ends no receipt. A request made while that
/// read is outstanding waits behind it: the read's callback runs, the request reads open and the driver has
/// submitted no page command for it. Its own page command, submitted at the next service call, ends it.
#[test]
fn a_request_behind_the_list_read_stays_open_across_that_read_s_completion() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:receipt-listing", limits(2));
    script_accepted();
    let handle = disk.statistics();
    let first = handle.request();
    disk.service();
    disk.service();
    assert!(handle.ended(first));
    assert_eq!(
        (
            count(Call::LogPage),
            count(Call::ChangedList),
            admin_callbacks()
        ),
        (1, 1, 1),
        "the list read stands outstanding behind the page"
    );
    let waiting = handle.request();
    disk.service();
    assert_eq!(
        (count(Call::LogPage), admin_callbacks()),
        (1, 2),
        "the list read's callback ran, and no page command followed it in that call"
    );
    assert!(
        !handle.ended(waiting),
        "the list read's completion ends no request"
    );
    disk.service();
    assert_eq!(
        (
            count(Call::LogPage),
            admin_callbacks(),
            handle.ended(waiting)
        ),
        (2, 2, false)
    );
    disk.service();
    assert_eq!((admin_callbacks(), handle.ended(waiting)), (3, true));
}

/// `spdk_nvme_detach` returns `-ENOMEM` and leaves the controller attached
/// when it cannot allocate its teardown context. The controller still holds
/// the staging's timeout argument, so the driver stays stopped with its
/// address reserved, and a later detach can succeed.
#[test]
fn a_refused_detach_keeps_the_driver_stopped_and_its_address_reserved() {
    let address = "scripted:detach";
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(2));
    let freed = super::disk::FREED.get();
    let start = calls().len();
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert!(
        !calls()[start..].contains(&Call::Detach),
        "the two quiesces make no native detach"
    );
    SCRIPT.with_borrow_mut(|script| script.detach.push_back(-libc::ENOMEM));
    let before = calls().len();
    let disk = disk.detach(&Unregistered::scripted()).unwrap_err();
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![Call::Detach], true),
        "the refused detach makes one native detach and keeps the address"
    );
    let before = calls().len();
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![Call::Detach], false),
        "the accepted detach makes one native detach and frees the address"
    );
    assert_eq!(
        super::disk::FREED.get(),
        freed + 1,
        "the accepted detach frees the driver's staging"
    );
}

/// Given a matching proof, `detach` returns a running, gone, or stopping driver and preserves both its address reservation and the native call log.
/// Once its quiesce returns `Stopped`, the same driver detaches.
#[test]
fn detach_refuses_a_driver_short_of_its_proven_stop_with_no_native_call() {
    let address = "scripted:early-detach";
    let disk = SpdkDisk::<Scripted>::scripted(address, limits(2));
    let before = calls().len();
    let mut disk = disk
        .detach(&Unregistered::scripted())
        .expect_err("a running driver comes back");
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![], true),
        "the refused detach of a running driver makes no native call"
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let before = calls().len();
    let mut disk = disk
        .detach(&Unregistered::scripted())
        .expect_err("a stopping driver comes back");
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![], true),
        "the refused detach of a stopping driver makes no native call"
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    let before = calls().len();
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![Call::Detach], false),
        "the stopped driver's detach makes one native detach"
    );

    let address = "scripted:gone-detach";
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(2));
    let handle = disk.statistics();
    handle.request();
    disk.service();
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    disk.service();
    assert_eq!(
        handle.latest().map(|reading| reading.outcome),
        Some(Err(StatisticsFailure::DeviceGone(Some(libc::ENXIO)))),
        "premise: the failed admin poll turned the driver gone"
    );
    let before = calls().len();
    let mut disk = disk
        .detach(&Unregistered::scripted())
        .expect_err("a gone driver comes back");
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![], true),
        "the refused detach of a gone driver makes no native call"
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    let before = calls().len();
    assert!(disk.detach(&Unregistered::scripted()).is_ok());
    assert_eq!(
        (calls()[before..].to_vec(), attached().contains(address)),
        (vec![Call::Detach], false),
        "the stopped driver's detach makes one native detach"
    );

    let address = "scripted:stopping-drop";
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(2));
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let (before, freed) = (calls().len(), super::disk::FREED.get());
    drop(disk);
    assert_eq!(
        (
            calls()[before..].to_vec(),
            attached().contains(address),
            super::disk::FREED.get()
        ),
        (vec![], true, freed),
        "a dropped stopping driver makes no native call and keeps its address and the staging the controller still holds"
    );
}

/// A canary that completes with a failing NVMe status proves nothing about the
/// device's range isolation, so the driver serves nothing after it.
#[test]
fn a_failed_canary_status_turns_the_driver_gone() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk =
        SpdkDisk::<Scripted>::scripted_leased("scripted:canary", limits(2), &mut registration);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let internal_error = 0x0006u16 << 1;
    SCRIPT.with_borrow_mut(|script| script.status.push_back(internal_error));
    let word = (disk.loss_word()).expect("a driver hands out its loss handle");
    assert!(!word.is_lost(), "a driver before its canary reads no loss");
    let failed = disk
        .canary(&registration, buffer, Duration::from_secs(1))
        .unwrap_err();
    assert_eq!(
        failed,
        CanaryError::Status(DeviceStatus::Nvme(internal_error))
    );
    assert!(
        word.is_lost(),
        "the handle taken before the canary reads its loss"
    );
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the scripted native layer never touches `memory`.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::DeviceGone);
    let freed = super::disk::FREED.get();
    drop(disk);
    assert_eq!(
        super::disk::FREED.get(),
        freed,
        "a dropped gone driver keeps the staging the controller still holds"
    );
}

/// Attach leases the device before the registration maps and verifies, so
/// a driver without an attach authority serves commands only once its
/// registered arena is verified, here by a canary that certified the
/// device's range isolation, and then only over memory inside that arena.
#[test]
fn commands_are_refused_until_the_canary_passes() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let mut disk =
        SpdkDisk::<Scripted>::scripted_leased("scripted:unverified", limits(2), &mut registration);
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the scripted native layer never touches `memory`.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::NotVerified);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    let buffer = disk
        .canary(&registration, buffer, Duration::from_secs(1))
        .unwrap();
    // SAFETY: as above.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(1), device, memory) }.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::InvalidRange);
    let inside = buffer.range(4096).unwrap();
    // SAFETY: as above.
    unsafe { disk.submit_read(CommandToken::from_raw(2), device, inside) }.unwrap();
}

/// The unregistration proof names its registration, so a stopped driver
/// detaches only after the registration that leased its device was undone.
#[test]
fn detach_requires_the_proof_of_the_leasing_registration() {
    let (env, arena_a, arena_b) = (
        Environment::detached(),
        registration_tests::new_arena(),
        registration_tests::new_arena(),
    );
    let mut a = registration_tests::ready(&env, &arena_a);
    let b = registration_tests::ready(&env, &arena_b);
    let mut disk = SpdkDisk::<Scripted>::scripted_leased("scripted:proof", limits(2), &mut a);
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    a.device_stopped(disk.stop_proof().unwrap()).unwrap();
    let other = registration_tests::undone(b);
    let before = calls().len();
    let disk = disk
        .detach(&other)
        .expect_err("another registration's proof does not detach");
    assert_eq!(
        calls()[before..].to_vec(),
        Vec::<Call>::new(),
        "a foreign proof reaches no native call"
    );
    assert!(attached().contains("scripted:proof"));
    let before = calls().len();
    assert!(disk.detach(&registration_tests::undone(a)).is_ok());
    assert_eq!(
        calls()[before..].to_vec(),
        [Call::Detach],
        "the leasing registration's proof makes one native detach"
    );
    assert!(!attached().contains("scripted:proof"));
}

/// The canary binds the device to one arena, so it accepts only the
/// registration that leased the device.
#[test]
fn the_canary_refuses_a_registration_that_did_not_lease_the_device() {
    let (env, arena_a, arena_b) = (
        Environment::detached(),
        registration_tests::new_arena(),
        registration_tests::new_arena(),
    );
    let mut a = registration_tests::ready(&env, &arena_a);
    let b = registration_tests::ready(&env, &arena_b);
    let mut disk = SpdkDisk::<Scripted>::scripted_leased("scripted:other", limits(2), &mut a);
    let buffer = arena_b.acquire(PoolKind::ReceiveWrite).unwrap();
    let failed = disk.canary(&b, buffer, Duration::from_secs(1)).unwrap_err();
    assert_eq!(failed, CanaryError::NotReady);
    let buffer = arena_a.acquire(PoolKind::ReceiveWrite).unwrap();
    disk.canary(&a, buffer, Duration::from_secs(1)).unwrap();
}

/// The canary's own submission is selected inside the driver, so a caller's
/// token value never reaches the canary path.
#[test]
fn the_canary_token_value_grants_no_bypass() {
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:token", limits(2));
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the scripted native layer never touches `memory`.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(u64::MAX), device, memory) }.unwrap_err();
    assert_eq!(refusal.reason, RefusalReason::NotVerified);
}

#[test]
fn a_submit_admits_only_whole_sector_lengths_inside_the_limits() {
    SCRIPT.take();
    let limits = NamespaceFacts {
        sector_size: 4096,
        sectors: 1 << 18,
        ..facts()
    }
    .limits(2)
    .unwrap();
    assert_eq!((limits.sector_size, limits.sector_shift), (4096, 12));
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:sectors", limits);
    let mut page = [0u8; 3 * 4096];
    let backing = NonNull::from(&mut page).cast::<u8>();
    let memory = |len: u32| DmaRange::new(backing, 0, len);
    disk.mark_verified(memory(4096));
    let refused = [
        (DeviceRange::new(0, 512).unwrap(), memory(512)),
        (DeviceRange::new(0, 1536).unwrap(), memory(1536)),
        (DeviceRange::new(0, 4096 + 512).unwrap(), memory(4096 + 512)),
        (
            DeviceRange::new(0, limits.transfer + 4096).unwrap(),
            memory(limits.transfer + 4096),
        ),
        (
            DeviceRange::new(limits.capacity - 4096, 8192).unwrap(),
            memory(8192),
        ),
        (DeviceRange::new(0, 4096).unwrap(), memory(8192)),
    ];
    for (n, (device, memory)) in refused.into_iter().enumerate() {
        // SAFETY: the scripted native layer never touches `memory`.
        let refusal = unsafe { disk.submit_read(CommandToken::from_raw(n as u64), device, memory) }
            .unwrap_err();
        assert_eq!(
            (refusal.reason, refusal.code),
            (RefusalReason::InvalidRange, None),
            "{device:?}"
        );
    }
    assert!(calls().is_empty(), "a refused range makes no native call");
    let mut out = Vec::with_capacity(1);
    for (n, len) in [4096, 8192, 3 * 4096].into_iter().enumerate() {
        let token = CommandToken::from_raw(100 + n as u64);
        let device = DeviceRange::new(limits.capacity - u64::from(len), len).unwrap();
        // SAFETY: as above.
        unsafe { disk.submit_read(token, device, memory(len)) }.unwrap();
        out.clear();
        disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
        assert_eq!(out.len(), 1, "{len} bytes reach the device");
        assert_eq!(out[0].token, token);
    }
    let mut fine =
        SpdkDisk::<Scripted>::scripted("scripted:sectors-512", super::disk_tests::limits(2));
    fine.mark_verified(memory(4096));
    for (n, len) in [512, 1536].into_iter().enumerate() {
        let token = CommandToken::from_raw(200 + n as u64);
        let device = DeviceRange::new(0, len).unwrap();
        // SAFETY: as above.
        unsafe { fine.submit_read(token, device, memory(len)) }.unwrap();
        out.clear();
        fine.pick_completions(&mut CompletionSink::new(&mut out, 1));
        assert_eq!(out.len(), 1, "{len} bytes reach a 512-byte-sector device");
        assert_eq!(out[0].token, token);
    }
    let wide = SpdkDisk::<Scripted>::scripted("scripted:sectors-last", limits);
    let mut drivers = [(disk, 4096), (fine, 512), (wide, 4096)];
    drivers[2].0.mark_verified(memory(4096));
    for (n, at) in [0, 1, 2, 1, 0, 1, 2, 0].into_iter().enumerate() {
        // For reads 5 through 7, the modeled medium must zero exactly the selected driver's requested range and leave
        // the guard bytes unchanged.
        SCRIPT.with_borrow_mut(|script| script.medium = n >= 5);
        let (driver, len) = &mut drivers[at];
        // SAFETY: no command holds `page`, and the pointer spans it.
        unsafe { backing.as_ptr().write_bytes(0xFF, 3 * 4096) };
        let token = CommandToken::from_raw(300 + n as u64);
        // SAFETY: `memory(len)` lies in `page`, which outlives the command.
        unsafe { driver.submit_read(token, DeviceRange::new(0, *len).unwrap(), memory(*len)) }
            .unwrap();
        out.clear();
        driver.pick_completions(&mut CompletionSink::new(&mut out, 1));
        assert_eq!(out.len(), 1, "read {n}");
        // SAFETY: the read ended, so no command holds `page`.
        let bytes = unsafe { std::slice::from_raw_parts(backing.as_ptr(), 3 * 4096) };
        let (range, guard) = bytes.split_at(*len as usize);
        assert!(
            range.iter().all(|&byte| byte == 0) && guard.iter().all(|&byte| byte == 0xFF),
            "read {n}: the scripted read fills the {len} bytes of its driver's range and none behind them"
        );
    }
}

#[test]
fn a_gone_driver_refuses_device_gone_before_the_range_checks() {
    SCRIPT.take();
    let limits = limits(2);
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:gone-first", limits);
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    // SAFETY: the scripted native layer never touches `memory`.
    let refusal =
        unsafe { disk.submit_read(CommandToken::from_raw(0), device, memory) }.unwrap_err();
    assert_eq!(
        (refusal.reason, refusal.code),
        (RefusalReason::DeviceGone, Some(libc::ENXIO))
    );
    let over = DeviceRange::new(0, limits.transfer + 4096).unwrap();
    // SAFETY: as above.
    let refusal = unsafe {
        disk.submit_read(
            CommandToken::from_raw(1),
            over,
            DmaRange::new(NonNull::from(&mut page).cast(), 0, limits.transfer + 4096),
        )
    }
    .unwrap_err();
    assert_eq!(
        (refusal.reason, refusal.code),
        (RefusalReason::DeviceGone, Some(libc::ENXIO))
    );
    assert_eq!(
        calls().iter().filter(|&&call| call == Call::Submit).count(),
        1,
        "the gone driver makes no further native call"
    );
}

/// The scripted driver's zeroed Identify pages decode a block size exponent
/// of zero, so the persistence profile's derivation refuses them as
/// malformed before any atomics check.
#[test]
fn the_scripted_driver_s_zeroed_identify_refuses_the_profile_as_malformed() {
    let disk = SpdkDisk::<Scripted>::scripted("scripted:profile", limits(2));
    let raw = disk.attach_facts().unwrap().identify.raw();
    assert!(
        raw.controller()
            .iter()
            .chain(raw.namespace())
            .all(|&byte| byte == 0),
        "the scripted pages are zeroed"
    );
    assert_eq!(
        super::super::PersistenceProfile::derive(disk.attach_facts().unwrap()),
        Err(super::super::DeriveRefusal::Ineligible(
            super::super::ProfileRefusal::Malformed(super::super::IdentifyMalformed::SectorSize(0))
        ))
    );
}

/// Submits one read through `disk`, picks its completion, and returns the refusal of the next submit, if any.
fn read_then_submit(disk: &mut SpdkDisk<'_, Scripted>) -> Option<RefusalReason> {
    submit_one(disk, 0).unwrap();
    let mut out = Vec::with_capacity(1);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
    submit_one(disk, 1).err().map(|refusal| refusal.reason)
}

#[test]
fn the_scripted_driver_s_word_reads_the_loss_a_refused_submit_latches_behind_its_stop() {
    let mut made = 0;
    super::super::loss_pairing::reports::<SpdkDisk<'_, Scripted>>(|| {
        SCRIPT.take();
        made += 1;
        let address = format!("scripted:loss-pairing-{made}");
        let disk = SpdkDisk::<Scripted>::scripted(&address, limits(4));
        super::super::loss_pairing::Subject::new(disk, refuse_submit_as_gone, |disk| disk.quiesce())
    });
}

pub(crate) fn refuse_submit_as_gone(disk: &mut SpdkDisk<'_, Scripted>) {
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    assert!(
        submit_one(disk, 0).is_err(),
        "the script refuses the submit"
    );
}

fn submit_one(
    disk: &mut SpdkDisk<'_, Scripted>,
    token: u64,
) -> Result<(), crate::storage::device::SubmitRefusal> {
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    unsafe { submit_into(disk, token, memory) }
}

unsafe fn submit_into(
    disk: &mut SpdkDisk<'_, Scripted>,
    token: u64,
    memory: DmaRange,
) -> Result<(), crate::storage::device::SubmitRefusal> {
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: the caller keeps `submit_read`'s requirements for `memory` and `token`.
    unsafe { disk.submit_read(CommandToken::from_raw(token), device, memory) }
}

/// Returns the CC.EN mask first and the CSTS.RDY mask second.
pub(super) fn ready_masks() -> (u32, u32) {
    // SAFETY: the mask accessors take no argument and read no memory.
    unsafe {
        (
            sys::spdk_sys_nvme_cc_en_mask(),
            sys::spdk_sys_nvme_csts_rdy_mask(),
        )
    }
}

/// A completion with an abort or queue-deletion status, and a failed completion poll, each record their
/// mid-tenure controller event and turn the driver gone, so the incarnation submits nothing after it; a success
/// records none and the next submit is accepted.
#[test]
fn a_mid_tenure_controller_event_ends_submission() {
    use crate::storage::ControllerEvent;
    let generic = |code: u16| code << 1;
    for (name, status, failed, event) in [
        ("success", Some(0), false, None),
        (
            "abort requested",
            Some(generic(0x07)),
            false,
            Some(ControllerEvent::Abort),
        ),
        (
            "sq deletion",
            Some(generic(0x08)),
            false,
            Some(ControllerEvent::QueueDelete),
        ),
        (
            "failed controller",
            None,
            true,
            Some(ControllerEvent::Reset),
        ),
    ] {
        SCRIPT.take();
        let mut disk = SpdkDisk::<Scripted>::scripted(&format!("scripted:event-{name}"), limits(2));
        SCRIPT.with_borrow_mut(|script| {
            script.status.extend(status);
            if failed {
                script.poll.push_back((-6, false));
            }
        });
        let refused = read_then_submit(&mut disk);
        assert_eq!(disk.controller_event(), event, "{name}");
        assert_eq!(
            refused,
            event.map(|_| RefusalReason::DeviceGone),
            "{name}: submission after the event"
        );
    }
}

/// The ready observation reads CC.EN and CSTS.RDY set; a disabled controller, or one whose register read failed and reads all ones, is not ready.
#[test]
fn ready_requires_an_enabled_ready_controller() {
    let (en, rdy) = ready_masks();
    for (registers, ready) in [
        ((en, rdy), true),
        ((en, 0), false),
        ((0, rdy), false),
        ((u32::MAX, rdy), false),
        ((en, u32::MAX), false),
        ((u32::MAX, u32::MAX), false),
    ] {
        SCRIPT.take();
        let disk =
            SpdkDisk::<Scripted>::scripted(&format!("scripted:ready-{registers:?}"), limits(2));
        SCRIPT.with_borrow_mut(|script| script.registers.push_back(registers));
        assert_eq!(disk.ready(), ready, "{registers:?}");
    }
}

#[test]
fn every_controller_event_site_records_the_first_event_and_ends_submission() {
    use crate::storage::ControllerEvent;
    type Drive = fn(&mut SpdkDisk<'_, Scripted>);
    let rows: [(&str, Drive, ControllerEvent, Option<i32>); 12] = [
        (
            "log-page submit refused as gone",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENXIO));
                disk.statistics().request();
                disk.service();
            },
            ControllerEvent::Reset,
            Some(libc::ENXIO),
        ),
        (
            "abort staged by a failing poll",
            |disk| {
                SCRIPT.with_borrow_mut(|script| {
                    script.status.push_back(0x07 << 1);
                    script.poll.push_back((-libc::ENXIO, true));
                });
                submit_one(disk, 0).unwrap();
                let mut out = Vec::with_capacity(1);
                disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
            },
            ControllerEvent::Abort,
            Some(libc::ENXIO),
        ),
        (
            "sq deletion then abort within one poll",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.status.extend([0x08 << 1, 0x07 << 1]));
                submit_one(disk, 0).unwrap();
                submit_one(disk, 1).unwrap();
                let mut out = Vec::with_capacity(2);
                disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
                assert_eq!(out.len(), 2, "the sink takes both terminals");
            },
            ControllerEvent::QueueDelete,
            None,
        ),
        (
            "terminal staged inside a submit",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.submit_inline = true);
                let _ = submit_one(disk, 0);
            },
            ControllerEvent::Reset,
            None,
        ),
        (
            "abort-requested terminal staged inside a submit",
            |disk| {
                SCRIPT.with_borrow_mut(|script| {
                    script.submit_inline = true;
                    script.status.push_back(0x07 << 1);
                });
                let _ = submit_one(disk, 0);
            },
            ControllerEvent::Abort,
            None,
        ),
        (
            "failure flag after an accepted submit",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.failed.push_back(true));
                let _ = submit_one(disk, 0);
            },
            ControllerEvent::Reset,
            None,
        ),
        (
            "abort-requested terminals staged beyond the sink's room",
            |disk| {
                SCRIPT.with_borrow_mut(|script| {
                    script.fanout = true;
                    script.status.extend([0, 0x07 << 1, 0x08 << 1]);
                });
                for token in 0..3 {
                    submit_one(disk, token).unwrap();
                }
                let mut out = Vec::with_capacity(1);
                disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
                assert_eq!(out.len(), 1, "the sink takes one terminal");
            },
            ControllerEvent::Abort,
            None,
        ),
        (
            "failure flag after a submit that SPDK refuses as gone",
            |disk| {
                SCRIPT.with_borrow_mut(|script| {
                    script.failed.push_back(true);
                    script.submit_rc.push_back(-libc::ENXIO);
                });
                assert!(submit_one(disk, 0).is_err());
            },
            ControllerEvent::Reset,
            Some(libc::ENXIO),
        ),
        (
            "submit refused as gone",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
                assert!(submit_one(disk, 0).is_err());
            },
            ControllerEvent::Reset,
            Some(libc::ENXIO),
        ),
        (
            "failed admin poll",
            |disk| {
                disk.statistics().request();
                disk.service();
                SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
                disk.service();
            },
            ControllerEvent::Reset,
            Some(libc::ENXIO),
        ),
        (
            "aborted log-page command",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.admin_status.push_back(0x07 << 1));
                disk.statistics().request();
                disk.service();
                disk.service();
            },
            ControllerEvent::Abort,
            None,
        ),
        (
            "removal flag read by a pick",
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.requested = true);
                let mut out = Vec::with_capacity(1);
                for _ in 0..super::disk::PICKS_PER_REMOVAL_READ {
                    disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
                }
            },
            ControllerEvent::DeviceRequest,
            None,
        ),
    ];
    let ready = ready_masks();
    for (name, drive, event, code) in rows {
        SCRIPT.take();
        script_accepted();
        let mut disk = SpdkDisk::<Scripted>::scripted(&format!("scripted:site-{name}"), limits(4));
        assert!(!disk.lost(), "{name}: a running driver reads no loss");
        let word = (disk.loss_word()).expect("a driver hands out its loss handle");
        assert!(
            !word.is_lost(),
            "{name}: a running driver's handle reads no loss"
        );
        drive(&mut disk);
        assert!(
            word.is_lost(),
            "{name}: the handle taken before the event reads the loss"
        );
        assert_eq!(disk.controller_event(), Some(event), "{name}");
        assert!(disk.lost(), "{name}: the driver reads the loss it latched");
        let refusal = submit_one(&mut disk, 9).unwrap_err();
        assert_eq!(
            (refusal.reason, refusal.code),
            (RefusalReason::DeviceGone, code),
            "{name}: submission after the event"
        );
        SCRIPT.with_borrow_mut(|script| script.registers.push_back(ready));
        assert!(!disk.ready(), "{name}: a gone driver is not ready");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Read,
    Write,
    Register,
}

/// A Register of a key no authority constrains.
pub(super) fn register() -> ReservationCommand {
    ReservationCommand::Register {
        new: Key::decode((2 << 32) | 2).unwrap(),
    }
}

/// Submits one command of `kind` and returns its refusal's reason and code.
pub(super) fn submit_kind(
    disk: &mut SpdkDisk<'_, Scripted>,
    kind: Kind,
    token: u64,
    page: &mut [u8; 4096],
) -> Result<(), (RefusalReason, Option<i32>)> {
    let token = CommandToken::from_raw(token);
    let device = DeviceRange::new(0, 4096).unwrap();
    let len = if kind == Kind::Register { 16 } else { 4096 };
    let memory = DmaRange::new(NonNull::from(page).cast(), 0, len);
    // SAFETY: the scripted native layer never touches `memory` after the submit returns, and `page` outlives the
    // driver's use of it within this call.
    unsafe {
        match kind {
            Kind::Read => disk.submit_read(token, device, memory),
            Kind::Write => disk.submit_write(token, device, memory),
            Kind::Register => disk.submit_reservation(token, register(), memory),
        }
    }
    .map_err(|refusal| (refusal.reason, refusal.code))
}

pub(super) fn count(call: Call) -> usize {
    calls().iter().filter(|&&made| made == call).count()
}

/// A healthy poll can report `0x8004` for an accepted write: generic NVMe Invalid Field in Command with Do Not Retry
/// set. The driver withholds the terminal, keeps the write's record accepted, records a `Reset` event, and
/// refuses the next write as `DeviceGone`. With Do Not Retry clear (`0x0004`), the driver delivers the terminal
/// with its status and accepts the next write.
#[test]
fn a_write_ended_with_the_unsent_status_word_gets_no_terminal_and_the_driver_submits_no_more() {
    use crate::storage::ControllerEvent;

    for (status, delivered, event) in [
        (0x8004u16, vec![], Some(ControllerEvent::Reset)),
        (0x0004, vec![(0, DeviceStatus::Nvme(0x0004))], None),
    ] {
        SCRIPT.take();
        let address = format!("scripted:unsent-{status:04x}");
        let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits(2));
        let mut page = [0u8; 4096];
        disk.mark_verified(DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096));
        SCRIPT.with_borrow_mut(|script| script.status.push_back(status));
        submit_kind(&mut disk, Kind::Write, 0, &mut page).unwrap();
        let mut out = Vec::with_capacity(2);
        disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
        let picked: Vec<_> = (out.iter())
            .map(|completion| (completion.token.raw(), completion.status))
            .collect();
        assert_eq!(
            picked, delivered,
            "{status:#06x}: the terminals of the pick"
        );
        let witness = disk.witness();
        assert_eq!(
            (witness.accepted, witness.staged, witness.certified),
            (usize::from(event.is_some()), 0, 0),
            "{status:#06x}: the write's record"
        );
        assert_eq!(
            (disk.controller_event(), disk.lost()),
            (event, event.is_some()),
            "{status:#06x}"
        );
        assert_eq!(
            submit_kind(&mut disk, Kind::Write, 1, &mut page).err(),
            event.map(|_| (RefusalReason::DeviceGone, None)),
            "{status:#06x}: the write behind it"
        );
        assert_eq!(
            count(Call::Submit),
            1 + usize::from(event.is_none()),
            "{status:#06x}: the writes the native layer was handed"
        );
    }
}

/// SPDK ends a command that it could not hand to the device inside the submit that accepted it, with the unsent
/// status. The driver keeps the write's record and stages no terminal, so the event alone tells of it.
#[test]
fn a_write_that_ends_unsent_inside_its_submit_turns_the_driver_gone_ahead_of_any_pick() {
    use crate::storage::ControllerEvent;

    for list in [true, false] {
        SCRIPT.take();
        let address = format!("scripted:unsent-inside-{list}");
        let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits(2));
        let mut pages = [0u64; 1024];
        let whole = NonNull::from(&mut pages).cast::<u8>();
        disk.mark_verified(DmaRange::new(whole, 0, 8192));
        // SAFETY: both pages lie inside `pages`.
        let page = |at: usize| DmaRange::new(unsafe { whole.add(at) }, at, 4096);
        let (memory, spare) = (page(0), page(4096));
        SCRIPT.with_borrow_mut(|script| {
            script.submit_inline = true;
            script.status.push_back(0x8004);
        });
        let (token, device) = (
            CommandToken::from_raw(0),
            DeviceRange::new(0, 4096).unwrap(),
        );
        // SAFETY: the page is this write's alone until the proven stop below.
        let taken = unsafe {
            match list {
                true => disk.submit_write_list(token, device, &[memory]),
                false => disk.submit_write(token, device, memory),
            }
        };
        assert_eq!(taken, Ok(()), "list {list}: SPDK accepted the write");
        let word = disk.loss_word().unwrap();
        assert!(word.is_lost(), "list {list}: other threads read the loss");
        assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
        let witness = disk.witness();
        assert_eq!((witness.accepted, witness.staged), (1, 0), "list {list}");
        // SAFETY: the second page is this write's alone until the proven stop below.
        let next = unsafe { disk.submit_write(CommandToken::from_raw(1), device, spare) };
        let refused = next.map_err(|refusal| refusal.reason);
        assert_eq!(refused, Err(RefusalReason::DeviceGone), "list {list}");
        assert_eq!((count(Call::Submit), count(Call::Poll)), (1, 0));
        super::pairs_tests::stopped(&mut disk);
    }
}

#[test]
fn a_terminal_staged_inside_a_refused_submit_is_held_until_the_proven_stop() {
    use crate::storage::ControllerEvent;

    for kind in [Kind::Read, Kind::Write, Kind::Register] {
        for rc in [-libc::EINVAL, -libc::ENOMEM] {
            let case = (kind, rc);
            SCRIPT.take();
            let mut disk = SpdkDisk::<Scripted>::scripted(
                &format!("scripted:inline-refused-{kind:?}-{rc}"),
                limits(1),
            );
            disk.set_reservation_limits(ReservationLimits::new(3, 2, 10, 20).unwrap());
            let mut page = [0u8; 4096];
            register().encode(&mut page[..16]);
            disk.mark_verified(DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096));
            let submit_call = if kind == Kind::Register {
                Call::Register
            } else {
                Call::Submit
            };

            SCRIPT.with_borrow_mut(|script| {
                script.submit_rc.push_back(rc);
                script.refused_inline = true;
            });
            assert_eq!(
                submit_kind(&mut disk, kind, 0, &mut page),
                Err((RefusalReason::DeviceGone, Some(-rc))),
                "{case:?}: a refused call that latched the loss answers DeviceGone with the native code"
            );
            assert_eq!(count(submit_call), 1, "{case:?}");
            let ran = SCRIPT.with_borrow(|script| script.origins.clone());
            assert_eq!(ran.len(), 1, "{case:?}: one callback ran");
            assert_eq!(
                (ran[0].inside, ran[0].submission, ran[0].status),
                (Call::Submit, Some(0), Some(0)),
                "{case:?}: the refused command's callback ran inside its submit with a success status"
            );
            assert_eq!(
                disk.witness().staged,
                1,
                "{case:?}: the callback staged its terminal inside the refused submit"
            );
            assert_eq!(
                disk.controller_event(),
                Some(ControllerEvent::Reset),
                "{case:?}: a terminal staged during a submit ends the incarnation"
            );
            let accepted = disk.witness().accepted;

            for token in 1..3 {
                assert_eq!(
                    submit_kind(&mut disk, kind, token, &mut page),
                    Err((RefusalReason::DeviceGone, None)),
                    "{case:?}: submit {token} after the refused one"
                );
            }
            assert_eq!(
                count(submit_call),
                1,
                "{case:?}: a gone driver hands the native layer no further command"
            );
            assert_eq!(
                disk.witness().accepted,
                accepted,
                "{case:?}: the accepted count stays as the refused submit left it"
            );

            // The staged terminal is never certified: a pick polls nothing and delivers nothing.
            let mut out = Vec::with_capacity(2);
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert!(out.is_empty(), "{case:?}: {out:?}");
            assert_eq!(count(Call::Poll), 0, "{case:?}");
            assert_eq!(disk.witness().staged, 1, "{case:?}: held after the pick");

            // The first quiesce call starts the disable and proves nothing, so the terminal stays held.
            assert_eq!(disk.quiesce(), QuiesceStatus::Pending, "{case:?}");
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert!(out.is_empty(), "{case:?}: {out:?}");
            let witness = disk.witness();
            assert_eq!(
                (witness.staged, witness.stop.map(|stop| stop.proven)),
                (1, None),
                "{case:?}: held until the registers prove the stop"
            );
            assert_eq!(count(Call::Free), 0, "{case:?}");

            // The register proof discards the staging once.
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{case:?}");
            let witness = disk.witness();
            assert_eq!(
                (
                    witness.accepted,
                    witness.staged,
                    witness.stop.map(|stop| stop.proven)
                ),
                (0, 0, Some(true)),
                "{case:?}: the proven stop leaves no record accepted or staged"
            );
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{case:?}");
            assert_eq!(
                count(Call::Free),
                1,
                "{case:?}: one qpair free, one discard"
            );
            disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
            assert!(out.is_empty(), "{case:?}: {out:?}");
            assert_eq!(
                submit_kind(&mut disk, kind, 3, &mut page),
                Err((RefusalReason::DeviceGone, None)),
                "{case:?}: a stopped driver accepts nothing"
            );
            assert_eq!(count(Call::Poll), 0, "{case:?}");
        }
    }
}

#[test]
fn the_double_answers_a_distinct_handle_for_every_namespace_id_and_lookup_position() {
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| script.namespace_count = u32::MAX);
    let ctrlr = NonNull::<sys::spdk_nvme_ctrlr>::dangling().as_ptr();
    let mut handles = std::collections::BTreeSet::new();
    let mut lookups = 0;
    for nsid in [1, 2, 3, 4096, 4097, 1 << 20, u32::MAX] {
        for _ in 0..4097 {
            // SAFETY: `Scripted::namespace` treats the dangling controller handle as opaque.
            handles.insert(unsafe { Scripted::namespace(ctrlr, nsid) }.addr());
            lookups += 1;
        }
    }
    assert_eq!(handles.len(), lookups);
    assert!(!handles.contains(&0));
}

#[test]
#[should_panic(
    expected = "`namespace_facts` takes the controller of the last successful namespace lookup"
)]
fn the_double_refuses_a_facts_read_on_another_controller_than_the_lookup_named() {
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| {
        script.controller = Some(Box::default());
        script.namespace_count = 1;
    });
    let opts = sys::spdk_nvme_ctrlr_opts::default();
    let trid = sys::spdk_nvme_transport_id::default();
    let mut defaults = sys::spdk_nvme_io_qpair_opts::default();
    // SAFETY: `opts` and `trid` are valid, sized structures, and `Scripted` treats each handle as opaque.
    unsafe {
        let ctrlr = Scripted::connect(&trid, &opts);
        let other = Scripted::connect(&trid, &opts);
        assert!(!ctrlr.is_null() && !other.is_null() && ctrlr != other);
        let ns = Scripted::namespace(ctrlr, 1);
        Scripted::namespace_facts(other, ns, &mut defaults);
    }
}

/// Asks the double for the log page `log_page` in `len` bytes, through a payload of a whole page. The double
/// refuses the request by its panic; where it takes the request, the helper takes the request's entry out of
/// the script again and ends the case with the double's answer.
fn refused_log_page(log_page: u8, len: u32) -> ! {
    let ctrlr = NonNull::<sys::spdk_nvme_ctrlr>::dangling().as_ptr();
    let mut page = [0u8; 4096];
    let payload: *mut c_void = page.as_mut_ptr().cast();
    // SAFETY: `Scripted` treats the controller handle as opaque and writes nothing through the payload inside
    // the call. A request it takes keeps the payload's address in the queue of its log page, and the lines
    // behind the call take that entry out while `page` lives: no address of the page stays in the script
    // behind the helper, so a caller that catches the helper's panic polls this thread's script safely.
    let taken = unsafe {
        Scripted::get_log_page(
            ctrlr,
            log_page,
            u32::MAX,
            payload,
            len,
            None,
            std::ptr::null_mut(),
        )
    };
    SCRIPT.with_borrow_mut(|script| {
        script.admin.retain(|request| request.2 != payload);
        script.lists.retain(|request| request.2 != payload);
    });
    panic!("the double took the request and answered {taken}");
}

/// A request the double takes leaves no address of the helper's page in the script. A whole page under each
/// identifier the double scripts is taken, the statistics page's into one queue and the list's into the other,
/// and behind the helper's caught panic neither queue holds an entry: a helper that panicked with the entry
/// queued would leave the address of its ended frame to this thread's next admin poll.
#[test]
fn a_log_page_request_the_double_takes_leaves_no_entry_behind_the_helper() {
    for log_page in [0xD0, 0x04] {
        let ended = std::panic::catch_unwind(|| -> () { refused_log_page(log_page, 4096) });
        let sentence = ended.unwrap_err().downcast::<String>().unwrap();
        assert_eq!(*sentence, "the double took the request and answered 0");
        let queued = SCRIPT.with_borrow(|script| (script.admin.len(), script.lists.len()));
        assert_eq!(queued, (0, 0), "behind a taken request of {log_page:#04x}");
    }
}

/// The double writes a whole page into the payload of each log page command it completes, so it takes a
/// request of a whole page alone: one of a byte less ends the case.
#[test]
#[should_panic(expected = "a log page is asked whole, as 4,096 bytes")]
fn the_double_refuses_a_log_page_request_shorter_than_a_whole_page() {
    refused_log_page(0xD0, 4095);
}

/// The double answers the Changed Namespace List and the statistics page, each from a queue of its own, and
/// holds no answer for another log page. A request of a third, here the SMART page 02h in a whole page's
/// bytes, ends the case.
#[test]
#[should_panic(expected = "the double scripts the log pages 04h and D0h, and is asked 0x02")]
fn the_double_refuses_a_third_log_page() {
    refused_log_page(0x02, 4096);
}

#[test]
fn a_refused_submit_whose_call_latched_the_loss_answers_device_gone() {
    for kind in [Kind::Read, Kind::Write, Kind::Register] {
        for (rc, reason) in [
            (-libc::EINVAL, RefusalReason::InvalidRange),
            (-libc::ENOMEM, RefusalReason::QueueFull),
        ] {
            for latched in [false, true] {
                let case = (kind, rc, latched);
                SCRIPT.take();
                let mut disk = SpdkDisk::<Scripted>::scripted(
                    &format!("scripted:refused-latched-{kind:?}-{rc}-{latched}"),
                    limits(1),
                );
                disk.set_reservation_limits(ReservationLimits::new(3, 2, 10, 20).unwrap());
                let mut page = [0u8; 4096];
                register().encode(&mut page[..16]);
                disk.mark_verified(DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096));
                SCRIPT.with_borrow_mut(|script| {
                    script.submit_rc.push_back(rc);
                    script.failed.push_back(latched);
                });
                let expected = if latched {
                    RefusalReason::DeviceGone
                } else {
                    reason
                };
                assert_eq!(
                    submit_kind(&mut disk, kind, 0, &mut page),
                    Err((expected, Some(-rc))),
                    "{case:?}: the refusal's reason and the native code"
                );
                assert_eq!(disk.lost(), latched, "{case:?}");
            }
        }
    }
}

fn drained_pick(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> (usize, bool) {
    let mut out = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    (out.len(), disk.drained())
}

fn polls() -> usize {
    calls().iter().filter(|call| **call == Call::Poll).count()
}

fn admin_polls() -> usize {
    calls().iter().filter(|call| **call == Call::Admin).count()
}

fn stop_and_detach(mut disk: SpdkDisk<'_, Scripted>, address: &str) {
    assert!(
        (0..4).any(|_| disk.quiesce() == QuiesceStatus::Stopped),
        "{address}: the driver proves its stop"
    );
    assert!(
        disk.detach(&Unregistered::scripted()).is_ok() && !attached().contains(address),
        "the stopped driver detaches and its address leaves the attached set"
    );
}

/// Control: a submit makes no native poll, and each of this case's two picks makes one. Two submits and two picks
/// reach the native layer's I/O queue as two submits and then two completion polls, in that order. The queue pair
/// defers its submission doorbell to the ordinary completion poll, which reaps and then rings what was written
/// since the last ring, so this order is the one the reserving double's pick models: it hands completions over
/// and then releases the commands submitted since the pick before. The first pick polls because both commands
/// stand unrung. The second finds its one command rung and polls because the script leaves `posts` unset, where
/// the scripted `posted` answers true: a pick that reads no removal flag passes over a pair whose commands are
/// all rung and whose completion ring shows no posted entry. A driver that polled inside a submit would release
/// a command between two picks, and one that skipped the first pick's poll would leave both commands unrung
/// behind it.
#[test]
fn two_submits_and_two_picks_reach_the_native_layer_as_two_submits_and_then_two_polls() {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:call-order", limits(8));
    let before = calls().len();
    submit_one(&mut disk, 0).unwrap();
    submit_one(&mut disk, 1).unwrap();
    // The first poll finds one of the two commands finished, so a command still awaits its terminal at the
    // second pick.
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(1));
    let picked = [(); 2].map(|()| drained_pick(&mut disk, 8).0);
    let queue: Vec<Call> = (calls()[before..].iter().copied())
        .filter(|call| matches!(call, Call::Submit | Call::Poll | Call::Reap))
        .collect();
    assert_eq!(
        (picked, queue.as_slice()),
        (
            [1, 1],
            &[Call::Submit, Call::Submit, Call::Poll, Call::Poll][..]
        ),
        "(the completions each pick handed over, the driver's calls on the I/O queue)"
    );
    stop_and_detach(disk, "scripted:call-order");
}

/// The driver's reaping pick polls through the library's reap alone, which rings nothing, and in this case a
/// command the library writes again inside that reap stays unrung until the poll of the next ordinary pick. Two
/// commands are out, neither rung by an ordinary poll, and both have finished; the library retries the older
/// one. The first reaping pick takes both completion entries and hands over the newer command's terminal alone:
/// a reap that took two and delivered one. The second finds nothing, since the retried command stands written
/// and unrung. The ordinary pick behind them polls the pair, since the staging cell counts the command that is
/// out as unrung, and that poll rings it. The pick behind that hands its terminal over: the command is rung by
/// then, and the pick polls because the script leaves `posts` unset, where the scripted `posted` answers true.
/// The driver's calls on the I/O queue read reap, reap, poll, poll, and the one ring that released a command is
/// the first ordinary poll's. A reaping pick that polled through the ordinary poll would ring the retried
/// command at once, and the second pick would hand its terminal over, two picks ahead of the pick that does.
/// Where the cell counts every command out on a pair as rung and the pair's completion ring shows no posted
/// entry, a pick that reads no removal flag passes over the pair, and while that stays so an entry the library
/// wrote again there waits for an ordinary pick that reads the removal flag, which passes over no pair; a
/// reaping pick that reads the flag polls through the reap and rings nothing. The scripted layer retries by its
/// script; the shipped driver's connect asks the library for no retry.
///
/// The second order stops ahead of the ring. One command is out and has finished, the library retries it inside
/// a reaping pick, and the driver's stop is proven with no ordinary pick between. The end of the queue pair
/// then ends the command that stands written and unrung, once, with an abort status, as it ends a queued one,
/// and the scripted layer keeps no request of the ended driver behind the stop or behind the detach. A layer
/// that ended the queued commands alone would keep the retried one, with the context of a driver that has
/// ended, for the thread's next ordinary poll.
///
/// The test calls the scripted layer's detach before the driver frees the queue pair.
#[test]
fn the_reaping_pick_polls_through_the_reap_alone_and_a_retry_it_writes_waits_for_an_ordinary_pick()
{
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:reap", limits(8));
    submit_one(&mut disk, 0).unwrap();
    submit_one(&mut disk, 1).unwrap();
    SCRIPT.with_borrow_mut(|script| script.retries.push_back(1));
    let before = calls().len();
    let reap = |disk: &mut SpdkDisk<'_, Scripted>| {
        let mut out = Vec::with_capacity(8);
        let took = disk.pick_arrived(&mut CompletionSink::new(&mut out, 8));
        let tokens: Vec<u64> = out.iter().map(|done| done.token.raw()).collect();
        (took, tokens)
    };
    let first = reap(&mut disk);
    let second = reap(&mut disk);
    let unrung = SCRIPT.with_borrow(|script| script.unrung.len());
    assert_eq!(
        (first, second, unrung),
        ((2, vec![1]), (0, vec![]), 1),
        "(what each reaping pick took and handed over, the commands that stand unrung behind them)"
    );
    let picked = [(); 2].map(|()| drained_pick(&mut disk, 8).0);
    let queue: Vec<Call> = (calls()[before..].iter().copied())
        .filter(|call| matches!(call, Call::Submit | Call::Poll | Call::Reap))
        .collect();
    let rings = SCRIPT.with_borrow(|script| script.rings.clone());
    assert_eq!(
        (picked, queue.as_slice(), rings.as_slice()),
        (
            [0, 1],
            &[Call::Reap, Call::Reap, Call::Poll, Call::Poll][..],
            &[1, 0][..]
        ),
        "(the completions each ordinary pick handed over, the driver's calls on the I/O queue, the retried \
         commands each ordinary poll's ring released)"
    );
    stop_and_detach(disk, "scripted:reap");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:reap-stop", limits(8));
    submit_one(&mut disk, 0).unwrap();
    let submission = SCRIPT.with_borrow(|script| script.submits.len()) - 1;
    SCRIPT.with_borrow_mut(|script| script.retries.push_back(1));
    let retried = reap(&mut disk);
    let ran = SCRIPT.with_borrow(|script| script.origins.len());
    let kept = || SCRIPT.with_borrow(|script| script.queued.len() + script.unrung.len());
    let written = kept();
    assert!(
        (0..4).any(|_| disk.quiesce() == QuiesceStatus::Stopped),
        "the driver proves its stop with no ordinary pick behind the reap"
    );
    let aborts = || {
        SCRIPT.with_borrow(|script| {
            let ended = script.origins[ran..].iter();
            let aborted = |origin: &&Origin| {
                (origin.inside, origin.submission, origin.status)
                    == (Call::Free, Some(submission), Some(ABORTED_BY_REQUEST))
            };
            (ended.clone().filter(aborted).count(), ended.count())
        })
    };
    let stopped = (aborts(), kept());
    assert!(
        disk.detach(&Unregistered::scripted()).is_ok(),
        "the stopped driver detaches"
    );
    assert_eq!(
        (retried, written, stopped, (aborts(), kept())),
        ((1, vec![]), 1, ((1, 1), 0), ((1, 1), 0)),
        "(what the reaping pick took and handed over, the requests the layer held written behind it, behind \
         the stop and then behind the detach: the retried command's aborts inside the queue pair's end among \
         the callbacks run since the reap, and the requests the layer still holds)"
    );

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:reap-detach", limits(8));
    submit_one(&mut disk, 0).unwrap();
    let submission = SCRIPT.with_borrow(|script| script.submits.len()) - 1;
    SCRIPT.with_borrow_mut(|script| script.retries.push_back(1));
    let retried = reap(&mut disk);
    let ran = SCRIPT.with_borrow(|script| script.origins.len());
    let written = SCRIPT.with_borrow(|script| (script.queued.len(), script.unrung.len()));
    let made = calls().len();
    let ctrlr = std::ptr::without_provenance_mut(super::disk::SCRIPTED_CTRLR);
    // SAFETY: the scripted layer treats the controller handle as opaque. The call runs one callback, the retried
    // command's `staging::complete`, whose context and staging cell the live driver keeps allocated, and the
    // case holds no reference into that cell across the call.
    let detached = unsafe { Scripted::detach(ctrlr) };
    let ended = || {
        SCRIPT.with_borrow(|script| {
            let ended = script.origins[ran..].iter();
            ended
                .map(|origin| (origin.inside, origin.submission, origin.status))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        (
            retried,
            written,
            (detached, calls()[made..].to_vec()),
            ended(),
            kept()
        ),
        (
            (1, vec![]),
            (0, 1),
            (0, vec![Call::Detach]),
            vec![(Call::Detach, Some(submission), Some(ABORTED_BY_REQUEST))],
            0
        ),
        "(what the reaping pick took and handed over, the requests the layer held queued and written unrung \
         behind it, the detach's result and the native calls it made, the callbacks run since the reap, each \
         with the call it ran inside, its submission and its status, and the requests the layer still holds)"
    );
    stop_and_detach(disk, "scripted:reap-detach");
    assert_eq!(
        (ended().len(), kept()),
        (1, 0),
        "(the callbacks run since the reap, behind the driver's stop and its own detach, and the requests the \
         layer still holds)"
    );
}

#[test]
fn drained_reads_true_only_for_a_healthy_poll_below_its_effective_budget_that_delivers_everything()
{
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-true", limits(8));
    assert_eq!(limits(8).io_queue_size, 256, "premise: the queue's entries");
    assert!(!disk.drained(), "a driver that has not picked reads false");
    submit_one(&mut disk, 0).unwrap();
    submit_one(&mut disk, 1).unwrap();
    let before = polls();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (2, true),
        "a poll of limit 8 that reaps 2 entries and delivers both reads true"
    );
    assert_eq!(
        (polls() - before, last_poll_limit()),
        (1, Some(8)),
        "premise: one native poll ran with limit 8"
    );
    assert_eq!(
        drained_pick(&mut disk, 8),
        (0, false),
        "behind a true pick, a pick with no command awaiting a terminal polls nothing and reads false"
    );
    submit_one(&mut disk, 2).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    submit_one(&mut disk, 3).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 0),
        (0, false),
        "behind a true pick, a pick with no room polls nothing and reads false"
    );
    assert_eq!(polls() - before, 2, "premise: neither false pick polled");
    stop_and_detach(disk, "scripted:drained-true");
}

fn last_poll_limit() -> Option<u32> {
    SCRIPT.with_borrow(|script| script.poll_limits.last().copied())
}

fn picked(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> (Vec<Completion>, bool) {
    let mut out = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    (out, disk.drained())
}

fn native_polls() -> (Vec<u32>, Vec<i32>) {
    SCRIPT.with_borrow(|script| (script.poll_limits.clone(), script.poll_returns.clone()))
}

fn succeeded(token: u64) -> Completion {
    Completion {
        token: CommandToken::from_raw(token),
        status: DeviceStatus::Nvme(0),
    }
}

#[test]
fn a_poll_that_spends_its_effective_budget_reads_false() {
    for (entries, cap, depth, room, native) in [
        (256, 64, 100, 100, 100),
        (256, 64, 8, 4, 4),
        (256, 64, 4, 16, 4),
        (32, 8, 16, 16, 16),
        (1024, 128, 200, 200, 200),
    ] {
        SCRIPT.take();
        let limits = NamespaceFacts {
            max_queue_size: entries,
            ..facts()
        }
        .limits(depth)
        .unwrap();
        assert_eq!(
            (limits.io_queue_size, limits.depth),
            (entries, depth),
            "premise: the driver's queue holds {entries} entries and accepts {depth} commands"
        );
        let address = format!("scripted:drained-budget-{entries}-{depth}");
        let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits);
        let budget: usize = native.min(cap);
        let spent = i32::try_from(budget).unwrap();
        submit_one(&mut disk, 0).unwrap();
        assert_eq!(
            picked(&mut disk, room),
            (vec![succeeded(0)], true),
            "{entries} entries, depth {depth}: premise: a true pick that delivers token 0's success"
        );
        submit_one(&mut disk, 1).unwrap();
        assert_eq!(
            picked(&mut disk, 0),
            (Vec::new(), false),
            "{entries} entries, depth {depth}: premise: a pick with no room reads false"
        );
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((spent - 1, false)));
        assert_eq!(
            picked(&mut disk, room),
            (Vec::new(), true),
            "{entries} entries, depth {depth}, room {room}: behind a pick that read false, a healthy poll that returns one below its effective budget {budget} and stages nothing reads true"
        );
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((spent, false)));
        assert_eq!(
            picked(&mut disk, room),
            (Vec::new(), false),
            "{entries} entries, depth {depth}, room {room}: behind a true pick, a poll that returns its effective budget {budget} and stages nothing reads false"
        );
        assert_eq!(
            picked(&mut disk, room),
            (vec![succeeded(1)], true),
            "{entries} entries, depth {depth}: the next poll below its budget delivers token 1's success once and reads true"
        );
        let limit = u32::try_from(native).unwrap();
        assert_eq!(
            native_polls(),
            (vec![limit; 4], vec![1, spent - 1, spent, 1]),
            "{entries} entries, depth {depth}: each of the four native polls ran with limit {native} (the effective budget {budget} against the cap {cap}) and returned 1, the budget less one, the budget, then 1"
        );
        stop_and_detach(disk, &address);
    }

    SCRIPT.take();
    let address = "scripted:drained-budget-delivered";
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(8));
    for token in 0..5 {
        submit_one(&mut disk, token).unwrap();
    }
    assert_eq!(
        picked(&mut disk, 4),
        ((0..4).map(succeeded).collect(), false),
        "a poll that delivers four of five completions into a room of four spends its effective budget and reads false"
    );
    assert_eq!(
        picked(&mut disk, 4),
        (vec![succeeded(4)], true),
        "the next poll delivers the fifth token's success and reads true"
    );
    assert_eq!(
        native_polls(),
        (vec![4, 4], vec![4, 1]),
        "premise: the two native polls ran with limit 4 and returned 4, the budget, then 1"
    );
    stop_and_detach(disk, address);
}

#[test]
fn a_poll_above_the_cap_of_a_pair_of_16_entries_takes_four_of_five_finished_commands_and_the_next_the_fifth()
 {
    SCRIPT.take();
    let limits = NamespaceFacts {
        max_queue_size: 16,
        ..facts()
    }
    .limits(8)
    .unwrap();
    assert_eq!(
        (limits.io_queue_size, limits.depth),
        (16, 8),
        "premise: the driver's queue holds 16 entries and accepts 8 commands"
    );
    let address = "scripted:cap-of-a-pair-of-16";
    let mut pages = vec![0xFF_u8; 5 * 4096];
    let backing = NonNull::from(&mut pages[..]).cast::<u8>();
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits);
    for token in 0..5 {
        let at = token as usize * 4096;
        unsafe { submit_into(&mut disk, token, DmaRange::new(backing.add(at), at, 4096)) }.unwrap();
    }
    assert_eq!(
        [picked(&mut disk, 8), picked(&mut disk, 8)],
        [
            ((0..4).map(succeeded).collect(), false),
            (vec![succeeded(4)], true)
        ],
        "(the completions a pick delivered, whether it read the queue empty) for two picks with room for eight over five finished commands"
    );
    assert_eq!(
        native_polls(),
        (vec![8, 8], vec![4, 1]),
        "the two native polls ran with limit 8 and returned 4, a quarter of the pair's 16 entries, then 1"
    );
    stop_and_detach(disk, address);
    assert!(
        pages.iter().all(|&byte| byte == 0),
        "each of the five reads filled the page it was lent"
    );
}

#[test]
fn two_pairs_of_unlike_size_polled_in_turn_each_take_up_to_the_cap_of_their_own_ring() {
    use super::super::identify_tests::SERIAL;
    use super::attach_tests::{CONFIG, configure_with, script, stop};
    let env = Environment::detached();
    for (sizes, expected) in [
        (
            [64, 16],
            [(0..5, true), (5..9, false), (0..0, false), (9..10, true)],
        ),
        (
            [16, 64],
            [(0..4, false), (5..10, true), (4..5, true), (0..0, false)],
        ),
    ] {
        SCRIPT.take();
        let arenas = [(); 2].map(|()| registration_tests::new_arena());
        let mut pages = vec![0xFF_u8; 10 * 4096];
        let backing = NonNull::from(&mut pages[..]).cast::<u8>();
        let mut drivers = [0, 1].map(|at| {
            let bdf = format!("scripted:unlike-{}-{at}", sizes[0]);
            script(&bdf, SERIAL, 9);
            SCRIPT.with_borrow_mut(|script| {
                script.facts = Some(NamespaceFacts {
                    max_queue_size: sizes[at],
                    ..facts()
                });
            });
            let mut registration = registration_tests::ready(&env, &arenas[at]);
            let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
            let mut disk = configure_with(&bdf, &mut registration, CONFIG, limits).unwrap();
            for token in 5 * at..5 * at + 5 {
                let at = token * 4096;
                unsafe {
                    let memory = DmaRange::new(backing.add(at), at, 4096);
                    submit_into(&mut disk, token as u64, memory)
                }
                .unwrap();
            }
            (disk, registration)
        });
        assert_eq!(
            [0, 1, 0, 1].map(|at| picked(&mut drivers[at].0, 8)),
            expected.map(|(tokens, drained)| (tokens.map(succeeded).collect(), drained)),
            "picks with room for eight, by turns over pairs of {sizes:?} entries with five finished commands each"
        );
        for (disk, registration) in drivers {
            stop(disk, registration);
        }
        assert!(
            pages.iter().all(|&byte| byte == 0),
            "{sizes:?}: each of the ten reads filled the page it was lent"
        );
    }
}

#[test]
fn a_failed_poll_a_stopping_driver_and_certified_work_left_in_staging_read_false() {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-failed", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    submit_one(&mut disk, 1).unwrap();
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((-6, false)));
    assert_eq!(
        drained_pick(&mut disk, 8),
        (0, false),
        "behind a true pick, a failed poll reads false"
    );
    assert!(
        disk.lost(),
        "premise: the failed poll turned the driver gone"
    );
    assert_eq!(
        drained_pick(&mut disk, 8),
        (0, false),
        "a gone driver polls nothing and reads false"
    );

    stop_and_detach(disk, "scripted:drained-failed");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-flagged", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    submit_one(&mut disk, 1).unwrap();
    SCRIPT.with_borrow_mut(|script| {
        script.poll.push_back((0, false));
        script.failed.push_back(true);
    });
    assert_eq!(
        drained_pick(&mut disk, 8),
        (0, false),
        "behind a true pick, a poll that returns below its budget while the controller's failure flag reads set reads false"
    );
    assert_eq!(
        (native_polls(), disk.lost()),
        ((vec![8, 8], vec![1, 0]), true),
        "premise: the second native poll returned 0, below its budget of 8, and the failure flag turned the driver gone"
    );

    stop_and_detach(disk, "scripted:drained-flagged");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-gone", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    submit_one(&mut disk, 1).unwrap();
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    assert!(
        submit_one(&mut disk, 2).is_err(),
        "premise: SPDK refuses the submit as gone"
    );
    assert!(
        disk.lost() && disk.drained(),
        "premise: the refused submit turned the driver gone behind a pick that read true"
    );
    let before = polls();
    assert_eq!(
        (drained_pick(&mut disk, 8), polls() - before),
        ((0, false), 0),
        "behind a true pick, a gone driver with a command outstanding polls nothing and reads false"
    );

    stop_and_detach(disk, "scripted:drained-gone");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-event", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    submit_one(&mut disk, 1).unwrap();
    SCRIPT.with_borrow_mut(|script| script.status.push_back(0x07 << 1));
    let (out, word) = picked(&mut disk, 8);
    assert_eq!(
        (
            out.iter()
                .map(|completion| completion.token.raw())
                .collect::<Vec<_>>(),
            word
        ),
        (vec![1], false),
        "behind a true pick, a healthy short poll that stages a controller event delivers its terminal and reads false"
    );
    assert_eq!(
        (native_polls(), disk.controller_event(), disk.lost()),
        (
            (vec![8, 8], vec![1, 1]),
            Some(crate::storage::ControllerEvent::Abort),
            true
        ),
        "premise: both native polls ran with limit 8 and returned 1, below the budget, and the second staged an abort that left the driver gone"
    );

    stop_and_detach(disk, "scripted:drained-event");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-left", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    for token in 1..4 {
        submit_one(&mut disk, token).unwrap();
    }
    SCRIPT.with_borrow_mut(|script| {
        let queued: Vec<usize> = script.queued.drain(..).collect();
        script
            .replay
            .extend(queued.into_iter().map(|at| (at, Some(0))));
        script.poll.push_back((0, false));
    });
    assert_eq!(
        drained_pick(&mut disk, 2),
        (2, false),
        "behind a true pick, a poll that leaves a certified terminal behind its delivery reads false"
    );
    let before = (native_polls(), admin_polls());
    assert_eq!(
        (drained_pick(&mut disk, 2), (native_polls(), admin_polls())),
        ((1, false), before),
        "delivering staged work alone reads false and adds no native poll and no admin poll to the trace"
    );

    stop_and_detach(disk, "scripted:drained-left");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-stopping", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    submit_one(&mut disk, 1).unwrap();
    assert_eq!(
        disk.quiesce(),
        QuiesceStatus::Pending,
        "premise: the stop is under way"
    );
    assert_eq!(
        drained_pick(&mut disk, 8),
        (0, false),
        "behind a true pick, a stopping driver polls nothing and reads false"
    );
    stop_and_detach(disk, "scripted:drained-stopping");

    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted("scripted:drained-stopped", limits(8));
    submit_one(&mut disk, 0).unwrap();
    assert_eq!(
        drained_pick(&mut disk, 8),
        (1, true),
        "premise: a true pick"
    );
    assert_eq!(
        (disk.quiesce(), disk.quiesce()),
        (QuiesceStatus::Pending, QuiesceStatus::Stopped),
        "premise: the stop is proved"
    );
    assert!(
        disk.drained(),
        "premise: the word still reads the last pick's true"
    );
    let before = (native_polls(), polls(), admin_polls());
    assert_eq!(
        (
            drained_pick(&mut disk, 8),
            (native_polls(), polls(), admin_polls())
        ),
        ((0, false), before),
        "behind a true pick, a pick with room on a driver past its proved stop makes no native poll and no admin poll and reads false"
    );
    assert!(
        disk.detach(&Unregistered::scripted()).is_ok(),
        "the stopped driver detaches"
    );
}
