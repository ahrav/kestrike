//! The hosted runtime over the bring-up's scripted stages, where no owner answers, and over the simulated link beside an owner, with the polling thread and the callers on real threads.
//!
//! Every case bounds its waits: a deadline far above the case's own run time stands where a wake must come first, so a lost wake fails the case's time bound and does not hang it.

use std::convert::Infallible;
use std::fs::Permissions;
use std::net::Ipv4Addr;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::task::Poll;
use std::thread;
use std::time::{Duration, Instant};

use spdk_sys as sys;

use super::super::bringup::{self, ReleaseReport, ReleaseStage};
use super::super::bringup_tests::{
    self, Script, hosted_public_start, hosted_start, hosted_start_under, hosted_unwatched,
    process_latch, run_in_scratch,
};
use super::super::dataplane::DataplaneError;
use super::super::dataplane_tests::{REFUSED_VALUES, mappings, written_with};
use super::super::ena::{CAUSE_TURNS, Cadence, holds_frame};
use super::super::env::{EnvError, Reservation};
use super::super::hosted_tests::{
    LIVE, QUIET, WRITE_SIGNALS, private_scratch, write_signals_masked,
};
use super::super::mempool::{MempoolError, PacketMempool, mbuf_room};
use super::super::pin_tests::Made;
use super::super::watchdog::Supervisor;
use super::super::{RegistrationError, RegistrationStep};
use super::UNBLOCKED;
use super::config::{Charged, Config, ConfigError, DROPPED, FIXED_BYTES, PrincipalKey, Slot};
use super::config_tests::{self, config, whole};
use super::handle::{Completion, Handle, LeftBehind, PeerRow, Refusal, Shell, Taken, Ticket};
use super::lock::Tell;
use super::lock::probe::{self, Noted};
use super::runtime::{
    Failure, Observer, OnLoan, PLANT, Parts, Plant, Polling, Runtime, Silent, Stage, StageRefusal,
    StartError, StopReport, Told, Wire, driver_charge, native, placed, reserved, returned,
    route_places, serve, source_slots, spawn,
};
use super::trust::client_inventory;
use super::worded::Worded;
use crate::bind::fixture::Live;
use crate::bind::{Mappings, OwnerLock};
use crate::native::burst_tests::Containment;
use crate::native::mock::{self, Counted, MockPort};
use crate::native::{BurstError, Link, PortError, RecoveryStage, RecoveryWatch, WireError};
use crate::net::driver::table::{Started, Table};
use crate::net::driver::{DriverError, INVALIDATED_INBOX, Limits, Outcome, Request};
use crate::net::driver_tests::{Linked, heap_arena, linked, linked_client, linked_under, scenario};
use crate::net::link::{Counts, rx_drawn_stands};
use crate::net::owner_tests::FOUR_SLOTS;
use crate::net::ownership::Shard;
use crate::net::rules::Message;
use crate::net::{
    ClientConfigField, ClientError, ClientRequest, DatagramError, Datagrams, EndpointConfig,
    EndpointConfigError, EntropyError, FRAGMENT_LEN, FetchCore, FetchCoreError, KeyRing, Kind,
    Outgoing, PacketLease, PacketPool, PacketPoolError, Payload, PeerId, Received, Releases,
    SessionObserved, SessionState, Sessions, ShardRoutes, SourceSlot, SourcesError, Status,
};
use crate::storage::{
    ArenaFailure, Bomb, CpuSet, Dropped, EngineBudget, EngineBudgetExceeded, InitError, OsCode,
    PoolKind, PoolSpec,
};

mod boot_mark;
mod contained;
mod further_counts;
mod peer_turns;
mod port_counts;
mod rekeys;
mod slot_of_two;
mod upload_share;

use port_counts::{SIX, over_watched_mock_port};

const KEY: [u8; 32] = [9; 32];

/// A deadline no case reaches on the host's clock: one minute, in microseconds. [`expired_behind`] reads one as passed on the clock its caller holds ([`Held`]): the one source that the case's thread, the polling thread and the thread that stops the runtime read, which the case moves past the deadline.
const FAR_US: u64 = 60_000_000;

/// The time a case's wakes must arrive within.
const PROMPT: Duration = Duration::from_secs(30);

/// The seed of every link.
const SEED: u64 = 0x5EED_3102;

/// The libtest ID of the case whose linked start parks its polling thread for good, under which a child process runs its body, so the parked thread ends with that process.
const IN_REACH: &str = "native::hosted::runtime_tests::a_linked_start_whose_function_s_clear_is_not_shown_returns_contained_and_keeps_its_lock";

/// The libtest IDs of the two cases of a start whose claim of its recorded function is refused, under which a child process runs each body: a start that parks where it is to be refused keeps its polling thread to that process's end.
const UNBOUND: &str = "native::hosted::runtime_tests::a_start_whose_recorded_interface_stands_on_its_kernel_driver_is_refused_with_no_native_step";
const UNOPENED: &str = "native::hosted::runtime_tests::a_start_whose_function_s_config_refuses_its_open_is_refused_with_no_native_step";

const SWEEP: &str =
    "native::hosted::runtime_tests::a_failed_stage_returns_its_error_with_every_release_run";

const UNVALUED: &str = "native::hosted::runtime_tests::a_dataplane_value_the_bring_up_refuses_ends_the_start_unspent_at_its_thread_stage";

/// The libtest IDs of the two cases of a polling thread that unwinds and is then held, under which a child process runs each body: a polling thread parked for good ends with that process.
const UNWOUND: &str = "native::hosted::runtime_tests::a_bring_up_that_unwinds_reaches_its_starter_only_with_its_function_shown_stopped";
const UNWOUND_SERVING: &str = "native::hosted::runtime_tests::a_serving_thread_that_unwinds_is_held_by_its_supervisor_where_its_port_s_clear_is_not_shown";

/// The notice a thread writes where it parks for a start whose network function is in reach, as the bind's runbook quotes it.
const HELD_IN_REACH: &str = "the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending";

/// The release of a start that came up and handed its port back: every stage behind the burst's, in order.
const RELEASE: [ReleaseStage; 11] = [
    ReleaseStage::CallerStop,
    ReleaseStage::PortStop,
    ReleaseStage::ReceivePool,
    ReleaseStage::HeaderPool,
    ReleaseStage::PayloadPool,
    ReleaseStage::Undo,
    ReleaseStage::PortClose,
    ReleaseStage::CallerDetach,
    ReleaseStage::EnvironmentFinish,
    ReleaseStage::ViewDrop,
    ReleaseStage::ArenaRelease,
];

/// Where a case holds its polling thread between two turns, and what it counts there.
#[derive(Default)]
pub(crate) struct Gate {
    /// Whether the gate is shut, whether the polling thread waits at it, and the passes a shut gate still lets through.
    state: Mutex<(bool, bool, u32)>,
    changed: Condvar,
    /// The passes the polling thread made: one behind each turn.
    passes: AtomicU64,
    /// The allocations counted for the polling thread when it began its last pass. What the cases' own fixtures allocate on that thread is made unmeasured and stands outside the count.
    allocations: AtomicUsize,
    /// Whether the owner's side takes no turn.
    pub(crate) silent: AtomicBool,
    /// The `ReadResponse` buffers that were out of their pool at the last pass.
    sources: AtomicUsize,
    /// The PUT DATA frames the link took from the driver's sends.
    put_data: AtomicU64,
    /// The CANCEL frames the link took from the driver's sends.
    cancels: AtomicU64,
    /// The PUT CANCEL frames the link took from the driver's sends.
    put_cancels: AtomicU64,
    /// What a link's polling thread read in its hook behind its last turn: the runtime's clock, and the time that turn returned for the thread to wait to.
    asked: Mutex<(u64, u64)>,
    /// The cut a case armed: which of the owner's replies to a get of [`KEY`] the driver's transport withholds, and what it passed and withheld.
    cut: Mutex<Cut>,
    /// Whether the driver's transport answers the next INVALIDATE it is offered with an uncertain post: it hands the frame to the link, counts the frame in the prefix it returns, and sets the frame aside.
    uncertain: AtomicBool,
    /// The INVALIDATE frames the driver's transport handed to the link.
    invalidates: AtomicUsize,
    /// The request datagrams the link took from the driver's sends: each whose first frame is a GET, a PUT BEGIN or an INVALIDATE.
    pub(crate) requests: AtomicUsize,
    /// The READY frames the driver's transport handed in from the link.
    readies: AtomicUsize,
    /// The HELLO frames the link took from the driver's sends: the first of each opening and each resend of one.
    hellos: AtomicUsize,
    /// What a case asks of the owner's side, which the polling thread's hook carries out once, ahead of the owner's turn, with this lock held.
    order: Mutex<Option<Order>>,
    /// The recovery halves made on the lent transport: the loan's calls behind a turn.
    reclaims: AtomicU64,
    /// The sends the driver's transport refused while a frame stood set aside.
    refused: AtomicUsize,
    /// What a case armed for one turn's reclaim: a kind, and the act that the reclaim of the turn whose receive hands in the first frame of that kind runs.
    armed: Mutex<Option<(Kind, AtReclaim)>>,
    /// The cleanup halves made on the lent transport: the loan's calls at a poll's ask.
    returns: AtomicU64,
    /// Whether the driver's transport has one header buffer: a send takes one frame with it, and takes the next only behind a cleanup, where the device returns the buffer.
    one_header: AtomicBool,
    /// The frames set aside that a recovery half of the lent transport settled, each as a recovery of the port's burst settles one.
    settled: AtomicU64,
    /// What a case armed for the uncertain post: the send that makes it runs this once on the polling thread, inside its turn and ahead of that turn's publication.
    posted: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The receives made on the lent transport.
    receives: AtomicU64,
    /// The INVALIDATE frames the driver's transport saw, in order.
    purges: Mutex<Vec<Purge>>,
    /// What the driver's transport did since a case armed this trail, in order; nothing is recorded while it is not armed.
    trail: Mutex<Option<Vec<Did>>>,
    /// The entry a case named: the polling thread, in its hook ahead of its next turn, waits until a caller is parked on that entry's condition.
    parked: Mutex<Option<u32>>,
    /// Whether the driver's transport fails each call ahead of the link: a receive with the platform's `EIO`, a send with its `ESTALE`, so a poll's last failure tells which of the two came last. It wins over every other switch of the gate: a send it fails reaches neither the set-aside frame, the one header nor the uncertain post, and leaves an armed uncertain post armed.
    failing: AtomicBool,
    /// The receives the driver's transport failed while it was failing.
    failed_receives: AtomicUsize,
    /// The sends the driver's transport failed while it was failing.
    failed_sends: AtomicUsize,
    /// The sends of which the driver's transport took fewer frames than it was offered and one at least, with no error.
    short_sends: AtomicUsize,
    /// The sends of which the driver's transport took none while its one header buffer was out, with no error.
    empty_sends: AtomicUsize,
    /// A defect for the polling thread: the pass that takes it sets `PLANT` on that thread.
    planted: Mutex<Option<Plant>>,
    shares: AtomicBool,
    /// The runtime's clock where a case holds it ([`Held`]): the one source from which every thread of the case reads the production timer. `None` while every thread reads the host's clock.
    clock: Mutex<Option<Arc<AtomicU64>>>,
    /// A case's witness of wakes: what the wake probe noted on the polling thread, turn by turn, since the case asked for it ([`Held::waited`]); `None` while no case asks.
    woke: Mutex<Option<Vec<Noted>>>,
}

/// One INVALIDATE the driver's transport saw: whether the link took it, its key and the two ends of its interval. The link took each it accepted in a send and the one the uncertain post handed it; it did not take one that headed a send refused behind a frame set aside.
type Purge = (bool, [u8; 32], u64, u64);

/// One act of the driver's transport that a case's trail records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Did {
    /// The link took a PUT DATA frame.
    Data,
    /// The cleanup half ran, where the device returns the header buffer it finished with.
    Cleanup,
    /// The link took an INVALIDATE.
    Purge,
}

/// What an armed turn's reclaim runs on the polling thread, ahead of the link's own reclaim, where the port's burst runs its recovery. It is handed what the wake probe noted on that thread since the armed frame came in: the release of the turn's publication section and each wake that publication made.
type AtReclaim = Box<dyn FnOnce(Vec<Noted>) + Send>;

/// What a case asks of a link's owner side, each by a shard number.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Order {
    /// The owner ends and another starts at its address under the shard, at the shard generation the order names behind it.
    Relaunch(u32, u64),
    /// A HOLDER of the shard, sealed under the owner's key and carried by no session, is queued toward the driver.
    Holder(u32),
    /// The owner rekeys in place to [`rekeys::NEW_KEY`] at the key epoch.
    Rekey(u32),
}

/// The owner's replies to one get, each by its kind and its index.
type Replies = Vec<(Kind, u32)>;

/// A gate its case shut. The drop opens the gate: a case that fails while its polling thread waits at the shut gate unwinds through this, the thread passes, and the drop of the case's runtime, which joins that thread, returns, so the failure is reported. A case that holds it declares it behind its runtime, so it drops first.
#[must_use = "the gate opens where this is dropped"]
pub(crate) struct Shut<'g>(&'g Gate);

impl Drop for Shut<'_> {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// The runtime's clock in a case's hands, over a gate the case shut ([`Gate::held`]). ONE CLOCK: the handle's contract gives a runtime one clock, and from here on every thread of the case but one reads the production timer from one source, which the gate holds ([`super::lock::SHARED_US`]): the case's thread, the polling thread from where it leaves the gate, each waiter the case parks ([`parked_waiter`]) and the thread that stops the runtime ([`probed`]). A thread reads the source at each of its reads, a recheck behind a wake among them, so none of them reads a copy that the clock has passed. The one thread apart is the waiter of [`expired_behind`], which reads a copy of the held reading that the case never moves, for the reason that fixture states. The case alone moves the reading, with the polling thread at the shut gate and forward alone ([`at`](Self::at)), so no thread that reads the source reads an earlier time behind a later one. The clock moves by [`turn`](Self::turn) and by a case's one move past a deadline, and stands still while the case reads. The bounds of a case's own waits stay on the host's clock.
///
/// The drop takes the source off the case's thread and opens the gate. The polling thread keeps the source, which moves no more, for the rest of its life, and so does a thread that stops the runtime through [`probed`].
#[must_use = "the clock goes back to the host's, and the gate opens, where this is dropped"]
struct Held<'g> {
    gate: &'g Gate,
    /// The one source, which the gate holds as well.
    clock: Arc<AtomicU64>,
    _shut: Shut<'g>,
}

impl Held<'_> {
    /// Moves the one reading to `now_us`, with the polling thread at the shut gate. The clock runs forward alone: a reading below the one it holds fails the case here.
    fn at(&self, now_us: u64) {
        let held_us = self.clock.load(Ordering::SeqCst);
        assert!(
            held_us <= now_us,
            "the held clock runs forward alone: {now_us} behind {held_us}"
        );
        self.clock.store(now_us, Ordering::SeqCst);
    }

    /// One turn of the polling thread on the held clock: the clock moves to the time the turn before asked the thread to wait to, or by one microsecond where that time is not ahead, and the thread makes one turn there ([`Gate::step`]).
    fn turn(&self) {
        let now_us = self.clock.load(Ordering::SeqCst);
        let (_, until_us) = self.gate.asked();
        self.at(until_us.max(now_us + 1));
        self.gate.step();
    }

    /// `turns` turns of the polling thread on the held clock ([`turn`](Self::turn)) under one bound of the host's clock, as one [`Gate::passed`] holds a group of passes: [`PROMPT`] from ahead of the first turn, asked behind each turn, the last among them, so a group that ends past the bound fails as one that stands still does.
    fn turns(&self, turns: u32) {
        let began = Instant::now();
        for _ in 0..turns {
            self.turn();
            assert!(began.elapsed() < PROMPT, "the polling thread turns");
        }
    }

    /// The completion of `ticket`'s request, read through a wait on the held clock. A waiter of its own thread waits for it, and the polling thread makes no turn until that caller is parked on the ticket's entry ([`parked_waiter`]); the case then turns the polling thread until the waiter says that it read its completion.
    ///
    /// THE WAKE IS WITNESSED, AND THE RETURN IS NO TIMEOUT'S. The polling thread hands the gate what the lock's wake probe noted in each of these turns, and the probe of the turn that published the terminal names a wake of the ticket's entry: a caller that came back with no such wake told, by a stray signal, fails the case. And the request's deadline stands [`FAR_US`] behind a held reading, while the timer counts a park on the host's clock, so a waiter that no signal reached stays parked that long; [`PROMPT`] is shorter and is counted here, outside the waiting thread, from a reading of the host's clock ahead of the park, at each turn and once more where the waiter has said its word.
    ///
    /// THREE EVENTS OF THE WAITER stand apart. Its unit says that it read its completion, which it still holds. The completion's drop, which returns the terminal to the table, is the caller's own act behind this call. And a waiter that unwound sends no unit and closes its channel: its panic goes on here.
    fn waited(&self, handle: &Handle, ticket: Ticket) -> Completion {
        let began = Instant::now();
        *self.gate.woke.lock().unwrap() = Some(Vec::new());
        let (waiter, read) = parked_waiter(self.gate, handle, ticket);
        loop {
            match read.try_recv() {
                Ok(()) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let unwound = waiter.join().expect_err("a waiter with no unit unwound");
                    std::panic::resume_unwind(unwound);
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            assert!(
                began.elapsed() < PROMPT,
                "the terminal's publication wakes the caller parked on its entry"
            );
            self.turn();
        }
        assert!(
            began.elapsed() < PROMPT,
            "the parked caller read its completion inside the progress bound"
        );
        // The unit came behind a whole turn, whose pass handed the gate that turn's notes.
        let woke = self.gate.woke.lock().unwrap().take().unwrap_or_default();
        assert!(
            woke.contains(&Noted::Woke(ticket.entry)),
            "the publication of the terminal told a wake of the caller parked on entry {}: {woke:?}",
            ticket.entry
        );
        waiter.join().expect("the waiter hands over its completion")
    }

    /// [`fetched`] on the held clock: a get of `key` whose submit is tried again while the table is full, a turn of the polling thread between two tries, within the case's time bound; waited for to its completion ([`waited`](Self::waited)), with the completion's instants in order against the instant its submit was entered at and its deadline.
    fn fetched(&self, handle: &Handle, key: [u8; 32]) -> Completion {
        let deadline_us = handle.now_us() + FAR_US;
        let began = Instant::now();
        let submitted = loop {
            match handle.get(key, 0, deadline_us) {
                Ok(submitted) => break submitted,
                Err(refused) => assert_eq!(refused.cause, Refusal::Busy),
            }
            assert!(began.elapsed() < PROMPT, "the table frees an entry");
            self.turn();
        };
        let completion = self.waited(handle, submitted.ticket);
        in_order(&completion, submitted.attempted_us, deadline_us);
        completion
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        super::lock::SHARED_US.set(None);
    }
}

/// What `probe` read of `runtime`, and the report of the stop behind it. The stop runs on a thread of its own, on the clock the gate holds where a case held it, and [`stop_returned`] bounds it, whether the probe returned or unwound; a probe's panic goes on behind the stop's return. A case that asserts over a runtime it owns drops that runtime in a failed assertion's unwind, and the drop of a contained runtime parks the thread that drops it: a polling turn that unwound leaves such a runtime, and the failure would hang its case in the place of being reported.
///
/// A LIMIT: between the probe's last read and the stop's close of admission the gate stands open, and the polling thread turns unread. What it offers the table in those turns stands in no count a case read.
fn probed<R>(runtime: Runtime, gate: &Gate, probe: impl FnOnce(&Runtime) -> R) -> (R, StopReport) {
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| probe(&runtime)));
    let held = (gate.clock.lock().unwrap_or_else(PoisonError::into_inner)).clone();
    let stopper = contained::handed(runtime, move |runtime| {
        super::lock::SHARED_US.set(held);
        runtime.stop()
    });
    let report = stop_returned(gate, stopper);
    match read {
        Ok(read) => (read, report),
        Err(failed) => std::panic::resume_unwind(failed),
    }
}

/// A cut of the owner's replies to a get of [`KEY`]: the driver's transport drops each DATA and ERROR whose kind and index `withholds` names, ahead of the driver's receive. `crossed` and `withheld` hold each distinct kind and index that passed and that was dropped, in the order first seen.
#[derive(Default)]
struct Cut {
    withholds: Option<fn(Kind, u32) -> bool>,
    crossed: Replies,
    withheld: Replies,
}

/// A transport on loan from a link's end that drops, behind its receive, the datagrams the gate's armed cut withholds, so the driver never sees them, that answers the INVALIDATE the gate marked with an uncertain post, as the port's burst answers a post its device may have taken, that runs the act the gate armed in the reclaim of the turn that took the armed frame, and that fails each receive and each send while the gate says it is failing; with none of these armed and more than one header buffer it passes every call through.
struct Cutting<'t, D> {
    end: &'t mut D,
    gate: &'t Gate,
    /// Whether an uncertain post set a frame aside that no reclaim has settled: the transport then refuses each send, as a poisoned burst does.
    poisoned: bool,
    /// The armed act, from the receive that handed in the armed kind's first frame until the recovery half that runs it.
    due: Option<AtReclaim>,
    /// Whether the one header buffer is out with the device, from the send that took it until the next cleanup.
    spent: bool,
}

impl<D> Cutting<'_, D> {
    /// The cleanup half of the reclaim, in the burst's place: at each call the device returns the header buffer it finished with.
    fn tx_returns(&mut self) {
        self.gate.returns.fetch_add(1, Ordering::SeqCst);
        self.gate.did(Did::Cleanup);
        self.spent = false;
    }

    /// The recovery half of the reclaim, as the burst's. Where a recovery is due, an armed act or a frame set aside, and `withheld` does not answer that the loan's caller holds it back, it runs the armed act where the burst runs its recovery and settles the frame. It then makes the link's own reclaim, which the link has in one piece.
    fn recovery<'a>(&mut self, withheld: &dyn Fn() -> bool)
    where
        D: Datagrams<'a>,
    {
        self.gate.reclaims.fetch_add(1, Ordering::SeqCst);
        if (self.due.is_some() || self.poisoned) && !withheld() {
            if let Some(act) = self.due.take() {
                act(probe::noted());
            }
            // The recovery half behind the turn settles a frame set aside, as the burst's recovery does.
            let settled = u64::from(self.poisoned);
            self.gate.settled.fetch_add(settled, Ordering::SeqCst);
            self.poisoned = false;
        }
        self.end.reclaim();
    }
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Cutting<'_, D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        if self.gate.failing.load(Ordering::SeqCst) {
            self.gate.failed_receives.fetch_add(1, Ordering::SeqCst);
            let code = Some(libc::EIO);
            return Err(DatagramError::Failed { code });
        }
        let received = self.end.receive(pool, into, meta)?;
        self.gate.receives.fetch_add(1, Ordering::SeqCst);
        let carries = |lease: &Option<PacketLease<'_>>, kind: Kind| {
            let header =
                (lease.as_ref()).and_then(|lease| Message::decode(0, 0, 0, lease.bytes()).header);
            header.is_some_and(|header| header.kind == kind)
        };
        // A case's witness of the owner's READY: each READY frame among the datagrams the link handed in.
        let ready = |lease: &&Option<PacketLease<'_>>| carries(lease, Kind::Ready);
        let readies = into[..received].iter().filter(ready).count();
        self.gate.readies.fetch_add(readies, Ordering::SeqCst);
        // A case's armed turn: the first frame of the armed kind among the datagrams the link handed in gives this turn's reclaim the armed act.
        let mut armed = self.gate.armed.lock().unwrap();
        let handed = |kind| into[..received].iter().any(|lease| carries(lease, kind));
        if armed.as_ref().is_some_and(|(kind, _)| handed(*kind)) {
            self.due = armed.take().map(|(_, act)| act);
            // The armed act reads the wakes of this turn's publication: the probe notes them from here on.
            probe::arm(8);
        }
        drop(armed);
        if !self.gate.cuts() {
            return Ok(received);
        }
        let mut kept = 0;
        for at in 0..received {
            let lease = into[at].take();
            let crosses = |lease: &PacketLease<'_>| self.gate.crosses(lease.bytes());
            if lease.as_ref().is_none_or(crosses) {
                into[kept] = lease;
                meta[kept] = meta[at];
                kept += 1;
            }
        }
        Ok(kept)
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    /// The end's draws, the frames the gate cut among them.
    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    /// The whole reclaim, as the burst's order has it: the recovery half, which holds no recovery back, then the cleanup half. The loan calls the two halves apart and never this.
    fn reclaim(&mut self) {
        self.recovery(&|| false);
        self.tx_returns();
    }

    fn egress_exceeded(&mut self) -> Poll<Option<u64>> {
        self.end.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        if self.gate.failing.load(Ordering::SeqCst) {
            self.gate.failed_sends.fetch_add(1, Ordering::SeqCst);
            let code = Some(libc::ESTALE);
            return Err(DatagramError::Failed { code });
        }
        if self.poisoned {
            self.gate.refused.fetch_add(1, Ordering::SeqCst);
            if let Some((key, low, high)) = batch.first().and_then(purge_of) {
                (self.gate.purges.lock().unwrap()).push((false, key, low, high));
            }
            return Err(DatagramError::RecoveryDue);
        }
        // The one header: a send takes one frame while the buffer stands free, and none while the device holds it.
        let one = self.gate.one_header.load(Ordering::SeqCst);
        if one && (self.spent || batch.is_empty()) {
            let took_none = usize::from(!batch.is_empty());
            self.gate.empty_sends.fetch_add(took_none, Ordering::SeqCst);
            return Ok(0);
        }
        let offered = batch.len();
        let batch = if one { &batch[..1] } else { batch };
        // The uncertain post: the link gets the frame, the send counts it as the one frame of its prefix, and the transport stands poisoned with that frame set aside.
        if let Some((key, low, high)) = batch.first().and_then(purge_of)
            && self.gate.uncertain.swap(false, Ordering::SeqCst)
        {
            assert_eq!(
                self.end.send(&batch[..1]),
                Ok(1),
                "the link takes the frame"
            );
            self.gate.invalidates.fetch_add(1, Ordering::SeqCst);
            self.gate.requests.fetch_add(1, Ordering::SeqCst);
            (self.gate.purges.lock().unwrap()).push((true, key, low, high));
            self.poisoned = true;
            // A case's armed post: the act runs here, inside the turn, with the frame set aside.
            let armed = self.gate.posted.lock().unwrap().take();
            if let Some(act) = armed {
                act();
            }
            return Ok(1);
        }
        let taken = self.end.send(batch)?;
        self.spent = one && taken > 0;
        let short = usize::from(0 < taken && taken < offered);
        self.gate.short_sends.fetch_add(short, Ordering::SeqCst);
        // A case's witnesses of what the link took, in its order: each INVALIDATE with its key and interval, a payload send in each PUT DATA frame, a cancel sent in each CANCEL and each PUT CANCEL frame, and an opening in each HELLO.
        let gate = &self.gate;
        for frame in &batch[..taken] {
            if let Some((key, low, high)) = purge_of(frame) {
                gate.invalidates.fetch_add(1, Ordering::SeqCst);
                (gate.purges.lock().unwrap()).push((true, key, low, high));
                gate.did(Did::Purge);
                continue;
            }
            match kind_of(frame) {
                Some(Kind::PutData) => {
                    gate.put_data.fetch_add(1, Ordering::SeqCst);
                    gate.did(Did::Data);
                }
                Some(Kind::Cancel) => _ = gate.cancels.fetch_add(1, Ordering::SeqCst),
                Some(Kind::PutCancel) => _ = gate.put_cancels.fetch_add(1, Ordering::SeqCst),
                Some(Kind::Hello) => _ = gate.hellos.fetch_add(1, Ordering::SeqCst),
                _ => {}
            }
        }
        // A case's witness of a request offered to the owner: each datagram the link took whose first frame asks for a key.
        let asks = |datagram: &&Outgoing<'_, '_>| {
            let header = Message::decode(0, 0, 0, datagram.header).header;
            let asks = |kind| matches!(kind, Kind::Get | Kind::PutBegin | Kind::Invalidate);
            header.is_some_and(|header| asks(header.kind))
        };
        let requests = batch[..taken].iter().filter(asks).count();
        self.gate.requests.fetch_add(requests, Ordering::SeqCst);
        Ok(taken)
    }
}

/// The key of an INVALIDATE and the two ends of its interval, where `datagram` is one by its first frame.
fn purge_of(datagram: &Outgoing<'_, '_>) -> Option<([u8; 32], u64, u64)> {
    let header = Message::decode(0, 0, 0, datagram.header).header?;
    (header.kind == Kind::Invalidate).then_some((header.key, header.allocation, header.offset))
}

/// The kind of the frame `datagram` is, by its bytes as the link carries them: the header and each payload piece behind it. The copy it reads them from is the case's own, so it stays out of the polling thread's count of allocations.
fn kind_of(datagram: &Outgoing<'_, '_>) -> Option<Kind> {
    crate::instrument::unmeasured(|| {
        let mut bytes = datagram.header.to_vec();
        for piece in &datagram.payload {
            bytes.extend_from_slice(piece.bytes());
        }
        let header = Message::decode(0, 1, 0, &bytes).header;
        header.map(|header| header.kind)
    })
}

impl Gate {
    /// The gate's state. A poisoned lock is taken as it stands: a case that failed its bound at the gate held the lock, and what opens the gate behind that failure is not to fail in its turn.
    fn state(&self) -> MutexGuard<'_, (bool, bool, u32)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The polling thread's pass between two turns: it waits here while the gate is shut and lets no pass through.
    fn pass(&self) {
        self.passes.fetch_add(1, Ordering::SeqCst);
        (self.allocations).store(crate::instrument::allocations(), Ordering::SeqCst);
        // A case's witness of wakes: what the wake probe noted on this thread in the turn behind this pass goes to the gate, ahead of this thread's wait at it.
        if let Some(woke) = (self.woke.lock().unwrap_or_else(PoisonError::into_inner)).as_mut() {
            woke.extend(probe::noted());
        }
        let mut state = self.state();
        while state.0 && state.2 == 0 {
            state.1 = true;
            self.changed.notify_all();
            state = (self.changed.wait(state)).unwrap_or_else(PoisonError::into_inner);
        }
        state.2 = state.2.saturating_sub(1);
        state.1 = false;
        drop(state);
        // ONE CLOCK: the source a case holds is this thread's from the pass that follows the hold.
        let held = (self.clock.lock().unwrap_or_else(PoisonError::into_inner)).clone();
        if held.is_some() {
            super::lock::SHARED_US.set(held);
        }
        // The probe notes the wakes of the turn this pass lets through where a case asked for them.
        if (self.woke.lock().unwrap_or_else(PoisonError::into_inner)).is_some() {
            probe::arm(8);
        }
        let mut planted = self.planted.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(plant) = planted.take() {
            PLANT.set(Some(plant));
        }
    }

    /// Shuts the gate and returns once the polling thread waits at it. The gate stays shut until [`open`](Self::open) or the drop of the returned [`Shut`], whichever comes first.
    pub(crate) fn stall(&self) -> Shut<'_> {
        // The guard stands ahead of the wait, whose bound fails the case with the gate shut.
        let shut = Shut(self);
        let mut state = self.state();
        state.0 = true;
        drop(self.waited(state));
        shut
    }

    /// Returns once the polling thread waits at the shut gate.
    fn waited<'g>(
        &self,
        mut state: MutexGuard<'g, (bool, bool, u32)>,
    ) -> MutexGuard<'g, (bool, bool, u32)> {
        let began = Instant::now();
        while !state.1 {
            assert!(
                began.elapsed() < PROMPT,
                "the polling thread reaches the gate"
            );
            state = (self.changed.wait_timeout(state, PROMPT).unwrap()).0;
        }
        state
    }

    /// Lets the polling thread, which waits at the shut gate, make one turn, and returns once it waits there again: one poll of the driver and, behind it, one turn of the owner's side.
    pub(crate) fn step(&self) {
        let mut state = self.waited(self.state());
        (state.1, state.2) = (false, 1);
        self.changed.notify_all();
        drop(self.waited(state));
    }

    pub(crate) fn open(&self) {
        self.state().0 = false;
        self.changed.notify_all();
    }

    /// Shuts the gate, as [`stall`](Self::stall) does, and holds the runtime's clock from the reading `handle` takes of it there: the gate keeps the one source, and the calling thread reads it from here on. THE STALL COMES FIRST: with the polling thread at the shut gate no thread reads the clock while the case takes that reading, so it is one no thread has passed. A gate holds one clock for its life.
    fn held(&self, handle: &Handle) -> Held<'_> {
        let shut = self.stall();
        let clock = Arc::new(AtomicU64::new(handle.now_us()));
        let earlier = self.clock.lock().unwrap().replace(Arc::clone(&clock));
        assert!(earlier.is_none(), "a gate holds one clock");
        super::lock::SHARED_US.set(Some(Arc::clone(&clock)));
        Held {
            gate: self,
            clock,
            _shut: shut,
        }
    }

    /// What the link's polling thread read behind its last turn: the runtime's clock in the hook, which stands at or behind that turn's own time, and the time the turn returned for the thread to wait to. A case reads it behind a [`step`](Self::step), whose one turn it then names.
    fn asked(&self) -> (u64, u64) {
        *self.asked.lock().unwrap()
    }

    /// Returns once the polling thread made `more` further passes.
    fn passed(&self, more: u64) {
        let (from, began) = (self.passes.load(Ordering::SeqCst), Instant::now());
        while self.passes.load(Ordering::SeqCst) < from + more {
            assert!(began.elapsed() < PROMPT, "the polling thread turns");
            thread::sleep(Duration::from_micros(200));
        }
    }

    /// Arms the cut: from here on the driver's transport withholds each reply to a get of [`KEY`] that `withholds` names.
    fn cut(&self, withholds: fn(Kind, u32) -> bool) {
        self.cut.lock().unwrap().withholds = Some(withholds);
    }

    /// Whether a cut is armed.
    fn cuts(&self) -> bool {
        self.cut.lock().unwrap().withholds.is_some()
    }

    /// Whether `datagram` passes the armed cut. A DATA or an ERROR of [`KEY`] is noted as withheld where the cut names it and as crossed where it does not; every other datagram passes unnoted.
    fn crosses(&self, datagram: &[u8]) -> bool {
        let mut cut = self.cut.lock().unwrap();
        let reply = Message::decode(0, 0, 0, datagram).header;
        let reply = reply.filter(|reply| reply.key == KEY);
        let Some((withholds, reply)) = cut.withholds.zip(reply) else {
            return true;
        };
        let judged = matches!(reply.kind, Kind::Data | Kind::Error);
        if !judged {
            return true;
        }
        let reply = (reply.kind, reply.index);
        let withheld = withholds(reply.0, reply.1);
        let noted = if withheld {
            &mut cut.withheld
        } else {
            &mut cut.crossed
        };
        if !noted.contains(&reply) {
            noted.push(reply);
        }
        !withheld
    }

    /// The replies the armed cut passed and the replies it withheld, each kind and index once.
    fn noted(&self) -> (Replies, Replies) {
        let cut = self.cut.lock().unwrap();
        (cut.crossed.clone(), cut.withheld.clone())
    }

    /// Arms one turn's reclaim: the turn whose receive hands in the first frame of `kind` runs `act` in its reclaim, on the polling thread, with what the wake probe noted of that turn's publication.
    fn arm(&self, kind: Kind, act: impl FnOnce(Vec<Noted>) + Send + 'static) {
        *self.armed.lock().unwrap() = Some((kind, Box::new(act)));
    }

    /// Records `what` in the trail, where a case armed it.
    fn did(&self, what: Did) {
        if let Some(trail) = self.trail.lock().unwrap().as_mut() {
            trail.push(what);
        }
    }

    /// Arms a recovery of the client's own port that the case holds: the reclaim of the turn whose receive hands in the first frame of `kind` holds the polling thread, as the burst's recovery holds it, until `read` reports that the waiter read its result, and then until the runtime's clock stands behind `deadline_us`. Each of the two holds is bound by [`PROMPT`] on the wall clock, which only ends a hang. Returns where what the held recovery saw arrives once it is over.
    fn recovers(
        &self,
        kind: Kind,
        handle: &Handle,
        deadline_us: u64,
        read: mpsc::Receiver<()>,
    ) -> mpsc::Receiver<Recovered> {
        let (tell, told) = mpsc::channel();
        let handle = handle.clone();
        self.arm(kind, move |woke| {
            let began_us = handle.now_us();
            let reported = read.recv_timeout(PROMPT).is_ok();
            // The deadline's crossing is the runtime's own clock's, read here on the polling thread.
            let held = Instant::now();
            while handle.now_us() <= deadline_us && held.elapsed() < PROMPT {
                thread::sleep(Duration::from_millis(1));
            }
            let ended_us = handle.now_us();
            let _ = tell.send(Recovered {
                woke,
                reported,
                began_us,
                ended_us,
            });
        });
        told
    }
}

/// The wait of a request whose deadline a held recovery crosses: one second, in microseconds.
const WAIT_US: u64 = 1_000_000;

/// What a held recovery of the client's own port saw, on the polling thread.
struct Recovered {
    /// What the wake probe noted of the recovering turn's publication.
    woke: Vec<Noted>,
    /// Whether the waiter reported its read while the recovery held the thread.
    reported: bool,
    /// The runtime's clock where the recovery began, and where it ended.
    began_us: u64,
    ended_us: u64,
}

impl Recovered {
    /// Asserts that `answered`, the completion that the caller parked on `entry` read, reached that caller ahead of the recovery's end: the caller reported its read while the recovery held the polling thread; the publication of the recovering turn woke a caller parked on `entry`; that publication stands ahead of the recovery's beginning; and the recovery ended behind `deadline_us`. No reading of a clock behind the wait's return decides.
    fn behind(&self, answered: &Completion, entry: u32, deadline_us: u64) {
        assert!(
            self.reported,
            "the parked caller read no result while the recovery held the polling thread: {answered:?}"
        );
        assert!(
            self.woke.contains(&Noted::Woke(entry)),
            "the recovering turn's publication woke no caller parked on entry {entry}: {:?}",
            self.woke
        );
        let published_us = answered.end_us();
        assert!(
            published_us <= self.began_us && deadline_us < self.ended_us,
            "{answered:?} published at {published_us}, beside a recovery from {} to {} and a deadline of {deadline_us}",
            self.began_us,
            self.ended_us
        );
    }
}

/// A caller parked on `ticket`'s entry ahead of the polling thread's next turn. A thread of its own waits for the ticket's completion and, once it read it, says so through the returned channel; the gate holds the polling thread in its hook until that caller is parked. Returns the thread, whose result is the completion it read. ONE CLOCK: where the case holds the runtime's clock ([`Held`]), the waiter's thread reads the gate's one source, at each read.
fn parked_waiter(
    gate: &Gate,
    handle: &Handle,
    ticket: Ticket,
) -> (thread::JoinHandle<Completion>, mpsc::Receiver<()>) {
    let (report, read) = mpsc::channel();
    let waiting = handle.clone();
    let held = (gate.clock.lock().unwrap_or_else(PoisonError::into_inner)).clone();
    let waiter = thread::spawn(move || {
        super::lock::SHARED_US.set(held);
        let completion = done(waiting.wait(ticket));
        let _ = report.send(());
        completion
    });
    *gate.parked.lock().unwrap() = Some(ticket.entry);
    (waiter, read)
}

/// One scripted process: the latch its starts share, the gate of its polling threads, the starts whose polling thread reached its stages, the calls of its starts' reserve, and what the script of the last such start recorded.
struct Scripted {
    latch: &'static AtomicBool,
    gate: Arc<Gate>,
    reached: Arc<AtomicUsize>,
    /// The calls of the reserve a start of this process is given, each counted ahead of its take of the latch, so a take that a drop followed is counted too.
    reserves: Arc<AtomicUsize>,
    recorded: Arc<Mutex<Option<Arc<bringup_tests::Steps>>>>,
    /// The command register the scripted network function of each start reads from the environment's stage on, where a case sets one.
    function: Option<u16>,
    /// The acquisition stage that refuses in each start on the public start's path, where a case sets one.
    refuses: Option<bringup::Stage>,
    /// The driver the scripted host shows the recorded network function bound to in each start, where a case sets one: unset, `vfio-pci`.
    driver: Option<&'static str>,
    /// Whether the scripted network function of each start refuses its open.
    unopenable: bool,
    /// The fault the scripted stages plant in each start, where a case sets one.
    staged: Option<bringup_tests::Plant>,
    /// Whether the access each start claims to its scripted function's command register takes no write.
    unwritable: bool,
    /// The supervisor each start's rig gives the start, where a case sets one; else the bring-up's recording supervisor.
    supervisor: Option<Arc<dyn Supervisor>>,
    /// The made kernel and library each start's pin runs over, where a case sets them: the scripted host then stands in the physical-address posture, with no guest IOMMU.
    made: Option<Made>,
}

impl Scripted {
    fn new() -> Self {
        Self {
            latch: process_latch(),
            gate: Arc::default(),
            reached: Arc::default(),
            reserves: Arc::default(),
            recorded: Arc::default(),
            function: None,
            refuses: None,
            driver: None,
            unopenable: false,
            staged: None,
            unwritable: false,
            supervisor: None,
            made: None,
        }
    }

    /// The reserve of one start of this process: it counts its call and then takes the process's latch.
    fn reserve(&self) -> impl FnOnce() -> Option<Reservation<'static>> + use<> {
        let (latch, reserves) = (self.latch, Arc::clone(&self.reserves));
        move || {
            reserves.fetch_add(1, Ordering::SeqCst);
            Reservation::of(latch)
        }
    }

    /// The calls of the reserve and the starts whose polling thread reached its stages, so far.
    fn counts(&self) -> (usize, usize) {
        let reserves = self.reserves.load(Ordering::SeqCst);
        (reserves, self.reached.load(Ordering::SeqCst))
    }

    /// What the script of the last start whose polling thread reached its stages recorded: the opens of the scripted network function for a clear of its bus mastering, and that function's command register as the start's stages left it, among it.
    fn steps(&self) -> Arc<bringup_tests::Steps> {
        let recorded = self.recorded.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(recorded.as_ref().expect("a start reached its stages"))
    }

    /// A start from `config` over the process's scripted stages, whose acquisition stage `fail` refuses, with `plant` on its polling thread.
    fn start(
        &self,
        config: Config,
        fail: Option<bringup::Stage>,
        plant: Option<Plant>,
    ) -> Result<Runtime, StartError> {
        self.start_with(config, fail, plant, || {})
    }

    /// [`start`](Self::start) with `on_polling_thread` run on the start's polling thread ahead of its stages, where a case sets what a park of that thread tells.
    fn start_with(
        &self,
        config: Config,
        fail: Option<bringup::Stage>,
        plant: Option<Plant>,
        on_polling_thread: impl FnOnce() + Send + 'static,
    ) -> Result<Runtime, StartError> {
        let scripted = self.scripted(&config, fail, plant, on_polling_thread);
        hosted_start_under(config, self.latch, self.reserve(), scripted)
    }

    /// `unwatched` waits for the polling thread to finish, then returns the shell's final `Option<Told>`.
    fn unwatched(&self, config: Config, fail: Option<bringup::Stage>) -> Option<Told> {
        let scripted = self.scripted(&config, fail, None, || {});
        hosted_unwatched(config, self.latch, scripted)
    }

    /// Before acquisition begins, the polling thread invokes the returned closure to configure the script with the scene's values and `fail`, set `PLANT`, and run `on_polling_thread`, in that order.
    fn scripted<F: FnOnce() + Send + 'static>(
        &self,
        config: &Config,
        fail: Option<bringup::Stage>,
        plant: Option<Plant>,
        on_polling_thread: F,
    ) -> impl FnOnce(&Script) -> Box<dyn FnMut(u64)> + Send + 'static + use<F> {
        let (gate, reached) = (Arc::clone(&self.gate), Arc::clone(&self.reached));
        let recorded = Arc::clone(&self.recorded);
        let function = self.function;
        let (driver, unopenable) = (self.driver, self.unopenable);
        let (staged, unwritable) = (self.staged, self.unwritable);
        let (supervisor, made) = (self.supervisor.clone(), self.made.clone());
        // The scripted stages hold the ring's bound and the reserve they are given to the configuration's own.
        let dataplane = config.dataplane.config();
        let sized = (dataplane.receive, dataplane.reserve);
        let counts = (dataplane.descriptors, dataplane.batch);
        move |script: &Script| {
            reached.fetch_add(1, Ordering::SeqCst);
            let counted = Some(Arc::clone(&script.counted));
            *recorded.lock().unwrap_or_else(PoisonError::into_inner) = counted;
            script.fail.set(fail);
            script.function.set(function);
            script.driver.set(driver);
            script.unopenable.set(unopenable);
            script.plant.set(staged);
            script.unwritable.set(unwritable);
            script.sized.set(Some(sized));
            script.counts.set(Some(counts));
            script.supervisor.replace(supervisor);
            script.physical.set(made.is_some());
            script.made.replace(made);
            PLANT.set(plant);
            on_polling_thread();
            Box::new(move |_| gate.pass())
        }
    }
}

/// A get of `key` whose deadline no case reaches.
fn get(handle: &Handle, key: [u8; 32]) -> Ticket {
    let submitted = handle.get(key, 0, handle.now_us() + FAR_US);
    submitted.expect("the table takes the get").ticket
}

fn done(taken: Taken) -> Completion {
    match taken {
        Taken::Done(completion) => completion,
        other => panic!("the request has its completion: {other:?}"),
    }
}

/// Waits for the return of the stop that the thread `stopper` runs, by a call of [`Runtime::stop`] or by the drop of the runtime, and gives what the thread returned. The wait stands within [`PROMPT`] of this call, which a case that shut its gate makes directly behind the gate's opening. A stop still out at that bound fails the case with the count of the sends the driver's transport failed, so a stop that does not return fails its case where a bare join, or a stop on the case's own thread, would hang it.
pub(super) fn stop_returned<T>(gate: &Gate, stopper: thread::JoinHandle<T>) -> T {
    let began = Instant::now();
    while !stopper.is_finished() {
        assert!(
            began.elapsed() < PROMPT,
            "the stop returns inside the prompt time: the driver's transport has failed {} sends",
            gate.failed_sends.load(Ordering::SeqCst)
        );
        thread::sleep(Duration::from_micros(200));
    }
    stopper.join().expect("the stop returns")
}

/// The contract's order of a completion's instants, for a request whose submitting call was entered at `attempted_us` and whose deadline `deadline_us` lies behind its end: where present, the admission stands between the attempt and the decision, and each instant is a reading of the clock and not the deadline copied, so each stands before that deadline.
fn in_order(completion: &Completion, attempted_us: u64, deadline_us: u64) {
    assert_eq!(completion.attempted_us(), attempted_us);
    let admitted_us = completion.admitted_us().unwrap_or(attempted_us);
    let instants = [admitted_us, completion.decided_us(), completion.end_us()];
    assert!(
        instants.iter().all(|instant| *instant < deadline_us),
        "an instant of a completion is its deadline: {completion:?} with deadline {deadline_us}"
    );
    assert!(attempted_us <= admitted_us, "{completion:?}");
    assert!(admitted_us <= completion.decided_us(), "{completion:?}");
    assert!(
        completion.decided_us() <= completion.end_us(),
        "{completion:?}"
    );
}

/// The configuration of a runtime over the simulated link: the client the link's owner admits, eight entries of the scenario's caps, and an arena of packet buffers for the client's batch beside eight `ReadResponse` buffers.
pub(crate) fn link_config() -> Config {
    let (client, key, key_epoch) = linked_client(8);
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let mut config = config();
    config.dataplane.pools = vec![
        pool(PoolKind::ReadResponse, SOURCES, 16_384),
        pool(PoolKind::PacketReceive, client.batch + 24, 16_384),
        pool(PoolKind::PacketHeader, 8, 4_096),
    ];
    config.dataplane.reserve = client.batch;
    config.dataplane.engine_bytes = 1 << 26;
    config.principal = client.principal;
    (config.key, config.key_epoch) = (PrincipalKey::from_bytes(key), key_epoch);
    config.clients = vec![client];
    config.entries = 8;
    (config.metadata_cap, config.body_cap) = (64, 26 * FRAGMENT_LEN);
    config.idle_sleep_us = 1_000;
    // The session policy of the link's own scenes: four opening times of the linked client, and the retry interval of its fetch and its upload.
    let open_us = (u64::from(client.bootstrap_attempts) + 1) * client.bootstrap_retry_us;
    config.backoff_ceiling_us = 4 * open_us;
    config.silence_floor_us = client.fetch.retry_us.max(client.upload.retry_us);
    config
}

/// The `ReadResponse` buffers of a link's arena.
const SOURCES: u32 = 8;

/// What a link's polling thread does ahead of its runtime's body.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Custody {
    /// Nothing: the body runs at once.
    Lent,
    /// Two builds the driver refuses over the same transport, an early one and one behind the boot nonce's draws, ahead of the body's own.
    RefusedTwice,
    /// A planted defect: the body takes its source slots from another arena than the one the receive view stands over.
    ForeignSources,
    /// The thread reports a release that ran no stage, as one whose port stop was not proven.
    Unproven,
}

/// A runtime from `config` over the simulated link beside an owner: the polling thread builds the link, the owner and the driver's side, runs the runtime's body over the lent end, and turns the owner between two turns unless `gate` says it is silent. The link has no stage to release, so the thread reports a release of the port's proven stop alone, or of no stage under [`Custody::Unproven`].
pub(crate) fn link_start(
    config: Config,
    plant: Option<Plant>,
    gate: &Arc<Gate>,
    custody: Custody,
) -> Result<Runtime, StartError> {
    let (table, charged) = (config.validate().map_err(StartError::Config)?).table();
    let shell = Shell::new(table, charged.config.clients.len());
    let gate = Arc::clone(gate);
    let response = |pool: &&PoolSpec| pool.kind == PoolKind::ReadResponse;
    let sources =
        (charged.config.dataplane.pools.iter().find(response)).map_or(0, |pool| pool.count);
    spawn(shell, move |shell, tell| {
        PLANT.set(plant);
        let pools = charged.config.dataplane.pools.clone();
        let sizes = (
            charged.config.dataplane.reserve,
            charged.config.clients[0].batch,
        );
        let mut under = FOUR_SLOTS;
        under.put.ahead = 2 * u32::from(gate.shares.load(Ordering::SeqCst));
        let body_cap = charged.config.body_cap;
        linked_under(under, SEED, &pools, sizes, body_cap, |link| {
            let Linked {
                mut end,
                arena,
                view,
                releases,
                mut owner,
            } = link;
            let mut budget = charged.budget;
            let fixed = |nonce: &mut [u8; 16]| {
                *nonce = [0xC0; 16];
                Ok(())
            };
            let sourced = match custody {
                Custody::ForeignSources => {
                    let foreign = heap_arena(&pools, &mut EngineBudget::new(1 << 24));
                    &*Box::leak(Box::new(foreign))
                }
                Custody::Lent | Custody::RefusedTwice | Custody::Unproven => arena,
            };
            let parts = || Parts {
                view,
                releases: std::slice::from_ref(releases),
                arena: sourced,
            };
            assert_eq!(source_slots(arena.config(), 1), sources);
            if custody == Custody::RefusedTwice {
                let early = Charged {
                    config: Config {
                        entries: 0,
                        ..charged.config.clone()
                    },
                    endpoint: charged.endpoint,
                    budget: charged.budget,
                };
                let unlent = || panic!("a refused build lends nothing");
                let refused = serve(
                    &early,
                    shell,
                    OnLoan::new(&mut end),
                    parts(),
                    &mut budget,
                    fixed,
                    unlent,
                    |_| {},
                );
                let entries = Failure::Driver(DriverError::Entries);
                assert_eq!(refused, Err((Stage::Driver, entries)));
                let spent = |_: &mut [u8; 16]| Err(EntropyError::Zero);
                let refused = serve(
                    &charged,
                    shell,
                    OnLoan::new(&mut end),
                    parts(),
                    &mut budget,
                    spent,
                    unlent,
                    |_| {},
                );
                let entropy = DriverError::Client(ClientError::Entropy(EntropyError::Zero));
                assert_eq!(refused, Err((Stage::Driver, Failure::Driver(entropy))));
            }
            let free = || arena.pools().pool(PoolKind::ReadResponse).free_count();
            assert_eq!(free(), sources, "a refused build returned its source slots");
            let lent = || tell.send(Ok(Vec::new()));
            let mut cutting = Cutting {
                end: &mut end,
                gate: &gate,
                poisoned: false,
                due: None,
                spent: false,
            };
            let served = serve(
                &charged,
                shell,
                OnLoan::new(&mut cutting).halved(Cutting::tx_returns, Cutting::recovery),
                parts(),
                &mut budget,
                fixed,
                lent,
                |until_us| {
                    // The clock is read first, as close behind the turn as the hook stands.
                    *gate.asked.lock().unwrap() = (shell.lock.now_us(), until_us);
                    let mut order = gate.order.lock().unwrap();
                    match order.take() {
                        Some(Order::Relaunch(shard, generation)) => {
                            owner.relaunch((shard, generation), shell.lock.now_us());
                        }
                        Some(Order::Holder(shard)) => owner.holder(shard),
                        // An owner that still holds a request is asked again behind its next turn.
                        Some(Order::Rekey(epoch))
                            if !owner.rekey(&rekeys::NEW_KEY, epoch, shell.lock.now_us()) =>
                        {
                            *order = Some(Order::Rekey(epoch));
                        }
                        Some(Order::Rekey(_)) | None => {}
                    }
                    drop(order);
                    if !gate.silent.load(Ordering::SeqCst) {
                        owner.turn(shell.lock.now_us());
                    }
                    gate.sources
                        .store((sources - free()) as usize, Ordering::SeqCst);
                    gate.pass();
                    // A case's parked caller: the next turn starts only once a caller is parked on the entry the case named.
                    let awaited = gate.parked.lock().unwrap().take();
                    if let Some(entry) = awaited {
                        let began = Instant::now();
                        while shell.lock.sleepers(entry).1 == 0 {
                            assert!(began.elapsed() < PROMPT, "a caller parks on entry {entry}");
                            thread::sleep(Duration::from_micros(50));
                        }
                    }
                },
            );
            // The body has returned; the link's end, the view and the arena still stand.
            returned(shell, &charged, view, releases);
            if let Err((stage, cause)) = served {
                let release = Ok(ReleaseReport::default());
                let refused = StartError::stage(stage, cause, release, Vec::new());
                tell.send(Err(refused));
            }
            // Behind the body's run the body's own cutting transport gives its end's draws, the frames its gate cut among them. A second one over the end, under a gate of its own so that no counter of the case's gate moves, and a loan over it hold that count through calls that draw none.
            assert_eq!(cutting.rx_drawn(), cutting.end.rx_drawn());
            let (drawn, quiet) = (end.rx_drawn(), Gate::default());
            let mut cutting = Cutting {
                end: &mut end,
                gate: &quiet,
                poisoned: false,
                due: None,
                spent: false,
            };
            rx_drawn_stands(&mut cutting, view, drawn);
            rx_drawn_stands(&mut &OnLoan::new(&mut cutting), view, drawn);
            // THE TRANSPORT IS ON LOAN: the end is this frame's still, behind every build and the body's whole run.
            drop(end);
        });
        let stages = match custody {
            Custody::Unproven => Vec::new(),
            Custody::Lent | Custody::RefusedTwice | Custody::ForeignSources => {
                vec![ReleaseStage::PortStop]
            }
        };
        Ok(ReleaseReport { stages })
    })
}

/// A start over the scripted stages with every owner dark, under `plant`: it gives a runtime.
fn dark_start(scene: &Scripted, plant: Option<Plant>) -> Runtime {
    (scene.start(config(), None, plant)).expect("the start returned with no owner reachable")
}

/// Record `b-start-needs-no-owner-and-runs-once`: with no owner reachable the start returns behind the bring-up's sixteen stages, a request ends `OwnerUnavailable`, and the stop releases every stage in order behind the port's proven stop. The runtime of this start, the production one, reads its endpoint's one row behind the completion and behind the stop, which rejects a start that reserves no row for its endpoint.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_returns_with_no_owner_reachable_and_its_request_ends_owner_unavailable() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let stages: Vec<_> = runtime.stages().iter().map(|(stage, _)| *stage).collect();
    assert_eq!(stages, bringup_tests::UP);
    let handle = runtime.handle();
    let deadline_us = handle.now_us() + FAR_US;
    let submitted = handle
        .get(KEY, 7, deadline_us)
        .expect("the table takes the get");
    let completion = done(handle.wait(submitted.ticket));
    assert_eq!(completion.outcome(), Outcome::OwnerUnavailable);
    assert_eq!(
        (
            completion.status(),
            completion.endpoint(),
            completion.admitted_us()
        ),
        (None, None, None),
        "nothing was sent and no reply decided"
    );
    assert_eq!(completion.intended_us(), 7);
    in_order(&completion, submitted.attempted_us, deadline_us);
    drop(completion);
    let counters = handle.counters();
    assert!(
        counters.fetch.is_some(),
        "a turn finished and left its report"
    );
    // The production start reserved the rows' storage: the turn that decided the completion reported its one row ahead of it.
    let row = one_row(&handle);
    assert_eq!((row.slot, row.admitted, row.fault), (0, false, None));
    assert_eq!(
        (row.session.activations, row.session.active),
        (0, None),
        "no owner answered"
    );
    let report = runtime.stop();
    assert_eq!(report.outcome, Outcome::Stopped);
    let release = report
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
    assert_eq!(handle.lend().unwrap_err().cause, Refusal::Stopped);
    let behind = one_row(&handle);
    assert_eq!(
        (behind.slot, behind.session.active),
        (0, None),
        "the row stays readable behind the stop"
    );
    assert_eq!(scene.reached.load(Ordering::SeqCst), 1);
}

/// The control of `b-start-needs-no-owner-and-runs-once`: a start that waits for its first READY gives no runtime while every owner is dark.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the start returned with no owner reachable")]
fn negative_control_a_start_that_waits_for_its_first_ready_returns_none_with_every_owner_dark() {
    drop(dark_start(&Scripted::new(), Some(Plant::AwaitsReady)));
}

/// Record `b-start-needs-no-owner-and-runs-once`: a second start in the process reads `Started`, while the first runs and behind its stop, and reaches no stage.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_second_start_in_the_process_returns_started_also_behind_a_stop() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let second = scene.start(config(), None, None).err();
    assert_eq!(
        second,
        Some(StartError::Started),
        "beside a running runtime"
    );
    let release = runtime
        .stop()
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
    let third = scene.start(config(), None, None).err();
    assert_eq!(third, Some(StartError::Started), "behind a stop");
}

/// A second start reads `Started` on its calling thread, behind the configuration's checks and ahead of its completion table and its polling thread: it allocates less than one entry's buffer, where a table holds one for each entry, and builds no rig. The bytes are the calling thread's own count, and the entry's buffer is the configuration's two byte limits.
///
/// The case rejects a start that learns of the process's earlier start only on a polling thread it spawned behind a whole table, where a process short of memory fails that allocation or aborts in place of reading `Started`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_second_start_reads_started_ahead_of_its_table_and_its_polling_thread() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let second = config();
    let buffer = (second.metadata_cap + second.body_cap) as usize;
    let before = crate::instrument::allocated_bytes();
    let refused = scene.start(second, None, None).err();
    let allocated = crate::instrument::allocated_bytes().wrapping_sub(before);
    assert_eq!(refused, Some(StartError::Started));
    assert!(
        allocated < buffer,
        "a second start allocated {allocated} bytes on its calling thread, and one entry's buffer holds {buffer}"
    );
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        1,
        "a second start builds no rig on a thread of its own"
    );
    drop(runtime);
}

/// A start's first half holds the process's one reservation in the value it returns. While that value lives, a second first half whose configuration passes reads `Started`; once it is dropped unused the process's start is unspent, and a later start over the scripted stages comes up. The reserve is the scripted process's own latch.
///
/// The case rejects a first half that leaves the reservation to the second, where two calls would each hold a start, and a held start whose drop leaves the latch set, where a caller that gave its start up could start no more.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_held_start_reads_started_to_a_second_and_dropped_leaves_a_later_start_free() {
    let scene = Scripted::new();
    let latch = scene.latch;
    let reserve = || Reservation::of(latch);
    let Ok(held) = reserved(config(), reserve) else {
        panic!("the first start of a process holds its reservation");
    };
    let second = reserved(config(), reserve).err();
    assert_eq!(second, Some(StartError::Started), "beside a held start");
    drop(held);
    let runtime = dark_start(&scene, None);
    let release = runtime
        .stop()
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
}

/// Of two starts of one process that overlap, on the public start's own path with a real lock, exactly one gives the runtime and the other reads `Started`, in each of 64 rounds, each a fresh scripted process whose two starts leave a barrier together.
///
/// The case rejects a start that gives its reservation up between its probe and the bring-up's own: there the loser finds the winner's lock and reads a refused configuration, naming `mappings`, for a configuration that is whole, or both starts refuse and the process has no runtime.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn of_two_overlapping_starts_one_gives_the_runtime_and_the_other_reads_started() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("overlap");
    for round in 0..64 {
        let scene = Scripted::new();
        let together = Barrier::new(2);
        let overlapped = || {
            together.wait();
            scene.public(bound.config()).0
        };
        let (first, second) = thread::scope(|scope| {
            let other = scope.spawn(overlapped);
            let first = overlapped();
            (first, other.join().expect("the other start returns"))
        });
        let (runtime, refused) = match (first, second) {
            (Ok(runtime), Err(refused)) | (Err(refused), Ok(runtime)) => (runtime, refused),
            (first, second) => panic!(
                "round {round}: one runtime and one refusal: {:?} and {:?}",
                first.err(),
                second.err()
            ),
        };
        assert_eq!(refused, StartError::Started, "round {round}");
        let release = runtime
            .stop()
            .release
            .expect("the stop joined its polling thread")
            .expect("the release ran to its end");
        assert_eq!(release.stages, RELEASE, "round {round}");
        assert!(!bound.held(), "round {round}: the lock is given back");
    }
}

/// Record `b-start-needs-no-owner-and-runs-once`: a stage that refuses returns its typed error with the stage's name behind a release that ran to its end, for each stage of the bring-up and for the runtime's own driver stage, which stands behind the burst's. A linked start that ends so behind its environment's probe with no stop of a port proven has cleared its network function's bus mastering, once, where it returns.
///
/// The case rejects a clear that the client program's own steps make, which a linked start does not run.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_failed_stage_returns_its_error_with_every_release_run() {
    crate::exact_child::run(SWEEP, Duration::from_secs(120), || {
        for (at, stage) in bringup_tests::UP.into_iter().enumerate() {
            // The runtime's own caller stage leases no device and refuses nothing.
            if matches!(
                stage,
                bringup::Stage::CallerAttach | bringup::Stage::CallerCheck
            ) {
                continue;
            }
            // A start refused in its environment's stage holds no port of its function, so it returns only over a function that reads bus mastering off: this row scripts that register.
            let scene = Scripted {
                function: (stage == bringup::Stage::Environment).then_some(QUIET),
                ..Scripted::new()
            };
            let refused = scene.start(config(), Some(stage), None).err();
            let Some(StartError::Stage(refusal)) = refused else {
                panic!("{stage:?} refuses the start: {refused:?}");
            };
            let line = refusal.to_string();
            let StageRefusal {
                stage: named,
                cause,
                release,
                times,
            } = *refusal;
            assert_eq!(named, Stage::Dataplane(stage));
            let Failure::Dataplane(error) = cause else {
                panic!("{stage:?} refuses with the bring-up's own error: {cause:?}");
            };
            assert_eq!(error.stage(), Some(stage));
            // The refusal the start returned reads as its line: the stage, the bring-up's own error and a release that ran to its end, which binds the process to nothing.
            let whole = format!(
                "the stage Dataplane({stage:?}) refused: {error:?}; the release ran to its end"
            );
            assert_eq!(line, whole);
            let completed: Vec<_> = times.iter().map(|(stage, _)| *stage).collect();
            assert_eq!(completed, bringup_tests::UP[..at], "{stage:?}");
            let release = release.expect("the release ran to its end").stages;
            let unmapped = release.last() == Some(&ReleaseStage::ArenaRelease);
            assert_eq!(
                unmapped,
                at > 0,
                "{stage:?}: a mapped arena is released last"
            );
            // The network function where the start has returned. A start refused at its arena's stage probed nothing and asks nothing of its function. One refused at the registration or at the port's attach stopped no port, and its environment holds its port, so the start clears the function's bus mastering itself, once. One refused in the environment's stage holds no port: it writes nothing and returns over a register that reads bus mastering off, which the row scripts. Behind the attach the release's proven stop of the port cleared it, and the start asks for no second stop.
            let cleared = match stage {
                bringup::Stage::Arena => (0, Some(LIVE)),
                bringup::Stage::Environment
                | bringup::Stage::Registration
                | bringup::Stage::PortAttach => (1, Some(QUIET)),
                _ => (0, Some(QUIET)),
            };
            let steps = scene.steps();
            let function = (steps.clears(), steps.function());
            assert_eq!(function, cleared, "{stage:?}: the function");
            // The arena's stage refuses ahead of the point where the environment spends the process's one start.
            let again = scene.start(config(), None, None);
            match again {
                Ok(runtime) => {
                    assert_eq!(at, 0, "{stage:?}: a start behind a spent environment");
                    drop(runtime);
                }
                Err(error) => assert_eq!((at > 0, error), (true, StartError::Started), "{stage:?}"),
            }
        }
        // The driver's stage: an engine client's first check refuses an upload retry interval of zero, which no check of the configuration turns away, inside the request driver's build, on the polling thread, and the port goes back to the ordered release with its proof. Fetch boxes in the two ranges the load turns away reach no stage: the configuration's checks refuse them ahead of the reservation below one fetch window, and together above the receive pool's count less the reserve. Boxes that passed the load reach this stage, where the driver's build refuses them over a receive view that a retirement made smaller.
        let scene = Scripted::new();
        let mut unheld = config();
        unheld.clients[0].upload.retry_us = 0;
        let refused = scene.start(unheld, None, None).err();
        let Some(StartError::Stage(refusal)) = refused else {
            panic!("the driver's stage refuses the start: {refused:?}");
        };
        // The line of the refusal the start returned words the engine client's own refusal under the request driver's build and the driver's stage.
        assert_eq!(
            refusal.to_string(),
            "the stage Driver refused: the engine client refused its build: the upload retry interval, `clients.upload.retry_us`, is zero; the release ran to its end"
        );
        let StageRefusal {
            stage,
            cause,
            release,
            times,
        } = *refusal;
        let interval = ClientError::Config(ClientConfigField::UploadRetryUs);
        let interval = Failure::Driver(DriverError::Client(interval));
        assert_eq!((stage, cause), (Stage::Driver, interval));
        assert_eq!(
            times.len(),
            bringup_tests::UP.len(),
            "every stage of the bring-up ran"
        );
        assert_eq!(release.expect("the release ran to its end").stages, RELEASE);
        let steps = scene.steps();
        let function = (steps.clears(), steps.function());
        assert_eq!(function, (0, Some(QUIET)), "the port's own stop");
        // The driver's stage stands behind the point where the environment spends the process's one start, so the corrected value reads `Started` in the same process.
        let again = scene.start(config(), None, None).err();
        assert_eq!(
            again,
            Some(StartError::Started),
            "behind the driver's stage"
        );
    });
}

/// A start of `refusing`, whose claim of its recorded network function is to be refused, and then a start of the same process with nothing scripted. The first runs on a thread of its own, since a start that goes on to its stages can park. It is refused as its mappings', with no stage called and no attempt at a clear, and it leaves the process's one start unspent, so the second comes up. Returns the scripted function's command register as the first start's stages left it.
fn refused_at_its_claim(refusing: Scripted, what: &str) -> Option<u16> {
    let latch = refusing.latch;
    let scene = Arc::new(refusing);
    let (told, ended) = mpsc::channel();
    let (starter, parks) = (Arc::clone(&scene), told.clone());
    let start = thread::spawn(move || {
        // This runs on the polling thread, where a park writes its notice.
        let on_polling_thread = move || {
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                let _ = parks.send(Err(why.to_owned()));
            })));
        };
        // The port's attach refuses where a start gets to it, as it does for a function the environment holds no port of.
        let attach = Some(bringup::Stage::PortAttach);
        let started = starter.start_with(config(), attach, None, on_polling_thread);
        let _ = told.send(Ok(started.map(drop)));
    });
    let ended = ended.recv_timeout(PROMPT);
    let started = match ended.expect("the start returns or its polling thread parks") {
        Ok(started) => started,
        Err(notice) => panic!("{what}: the start went on to its stages and parked: {notice}"),
    };
    start.join().expect("a start that returned ends its thread");
    match started.err() {
        Some(StartError::Config(error)) => assert_eq!(error.field(), "mappings", "{what}"),
        other => panic!("{what}: refused as the configuration's: {other:?}"),
    }
    let steps = scene.steps();
    assert_eq!(steps.read(), (0, 0), "{what}: no stage is called");
    assert_eq!(steps.clears(), 0, "{what}: no attempt at a clear");
    let unspent = !latch.load(Ordering::Acquire);
    assert!(unspent, "{what}: the process's one start is unspent");
    let corrected = Scripted {
        latch,
        ..Scripted::new()
    };
    let runtime = corrected.start(config(), None, None);
    drop(runtime.unwrap_or_else(|error| panic!("{what}: the corrected start: {error:?}")));
    steps.function()
}

/// A start whose recorded network interface does not stand on `vfio-pci` is refused where it claims the function, ahead of its bring-up: the record is this boot's, and the function at its address stands on the kernel's driver, as a release leaves it that restored the driver and then failed to remove its record. The start is refused as its mappings', no stage is called, the function's command register is as it stood, and the process's one start is unspent, so a start over the function back on `vfio-pci` comes up in the same process.
///
/// The case rejects a start that goes by the recorded address alone: it probes, is refused at its port's attach, and then clears the bus mastering of a function that another driver serves.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_recorded_interface_stands_on_its_kernel_driver_is_refused_with_no_native_step() {
    crate::exact_child::run(UNBOUND, Duration::from_secs(120), || {
        let unbound = Scripted {
            driver: Some("ena"),
            ..Scripted::new()
        };
        let left = refused_at_its_claim(unbound, "an interface on its kernel driver");
        assert_eq!(left, Some(LIVE), "the function's register is as it stood");
    });
}

/// A start whose recorded function's `config` refuses its open is refused where it claims the function, ahead of its bring-up, as its mappings': no stage is called, nothing parks, and the process's one start is unspent, so a start over a function that opens comes up in the same process.
///
/// The case rejects a start that opens the function only where it ends: it probes first, and then parks for a refusal that stood before its environment's initialization.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_function_s_config_refuses_its_open_is_refused_with_no_native_step() {
    crate::exact_child::run(UNOPENED, Duration::from_secs(120), || {
        let unopened = Scripted {
            unopenable: true,
            ..Scripted::new()
        };
        refused_at_its_claim(unopened, "a function whose `config` refuses its open");
    });
}

/// After `PortAttach` refuses a linked start, a confirmed clear yields `StartError::Stage` and releases the lock; an unconfirmed clear yields `StartError::Contained` and retains the lock. If the header pool holds the release and the clear write fails, `stop` returns `Outcome::Contained` and retains the lock. In both contained cases, the polling thread parks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_linked_start_whose_function_s_clear_is_not_shown_returns_contained_and_keeps_its_lock() {
    run_in_scratch(IN_REACH, Duration::from_secs(120), || {
        let attach = Some(bringup::Stage::PortAttach);
        // The scripted stages a start refused at its port's attach calls: four acquisitions and, with no port to stop, the undo, the environment's finish and the arena's release.
        let released = (4, 3);
        let stopped = Bound::new("in-reach-stopped");
        let scene = Scripted {
            refuses: attach,
            ..Scripted::new()
        };
        let refused = scene.public(stopped.config()).0.err();
        let Some(StartError::Stage(refusal)) = refused else {
            panic!("the port's attach refuses the start: {refused:?}");
        };
        assert_eq!(refusal.stage, Stage::Dataplane(bringup::Stage::PortAttach));
        let steps = scene.steps();
        assert_eq!((steps.read(), steps.clears()), (released, 1));
        assert_eq!(steps.function(), Some(QUIET), "the clear read back");
        assert!(!stopped.held(), "a stopped function gives the lock back");
        let lifted = boot_mark::mark(&stopped);
        assert_eq!(lifted, None, "a stopped function's start lifts its mark");

        let in_reach = Ok(HELD_IN_REACH.to_owned());
        // Each start whose function is not shown stopped, which returns `Contained` while its polling thread parks: the stage that refuses it, the command register its function reads from the environment's stage on, the scripted stages it calls, and the count of stages it completed. One refused at its port's attach over a register of all zeroes makes its attempt inside its release, behind its four acquisitions and ahead of everything the release gives back, and is held there with no release step called. One refused at its environment's stage over the fixture's live register, which no port of its own holds, makes its attempt behind its two acquisitions and its arena's release: its release ran to its end.
        let rows = [
            ("in-reach-unshown", attach, Some(0), (4, 0), 4),
            (
                "in-reach-unprobed",
                Some(bringup::Stage::Environment),
                None,
                (2, 1),
                1,
            ),
        ];
        for (name, refuses, function, called, completed) in rows {
            let unshown = Bound::new(name);
            let scene = Scripted {
                refuses,
                function,
                ..Scripted::new()
            };
            let (told, parked) = mpsc::channel();
            // The maker runs on the polling thread, where the park's notice is written.
            let on_polling_thread = move || -> Box<dyn FnMut(u64)> {
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = told.send(why.to_owned());
                })));
                Box::new(|_| {})
            };
            let refused = scene.public_with(unshown.config(), on_polling_thread);
            let held = bringup_tests::UP[..completed].to_vec();
            assert_eq!(
                refused.0.err(),
                Some(StartError::Contained { held }),
                "{name}: the start names the stages it completed ahead of its refusal"
            );
            let notice = parked.recv_timeout(PROMPT);
            assert_eq!(notice, in_reach, "{name}: the thread parks");
            let steps = scene.steps();
            assert_eq!(
                (steps.read(), steps.clears()),
                (called, 1),
                "{name}: one attempt at the clear, and the stages called at the park"
            );
            assert!(unshown.held(), "{name}: the parked thread keeps the lock");
            let kept = boot_mark::mark(&unshown);
            assert_eq!(kept, boot_mark::laid(), "{name}: and the mark of the boot");
        }

        // A start that came up and is stopped: the port's own stop clears a live register and reads the clear back, the release then holds at the header pool, ahead of the undo, and the start's own clear fails at its write. The stop returns its contained report, which holds no release.
        let stopping = Bound::new("in-reach-stopping");
        let scene = Scripted {
            staged: Some(bringup_tests::Plant::Refuse(ReleaseStage::HeaderPool)),
            unwritable: true,
            ..Scripted::new()
        };
        let (told, parked) = mpsc::channel();
        let on_polling_thread = move || -> Box<dyn FnMut(u64)> {
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                let _ = told.send(why.to_owned());
            })));
            Box::new(|_| {})
        };
        let started = scene.public_with(stopping.config(), on_polling_thread).0;
        let runtime = started.expect("the start comes up");
        let contained = StopReport {
            outcome: Outcome::Contained,
            release: None,
        };
        assert_eq!(runtime.stop(), contained);
        let notice = parked.recv_timeout(PROMPT);
        assert_eq!(notice, in_reach, "the polling thread parks at the stop");
        let steps = scene.steps();
        assert_eq!(steps.clears(), 1, "one attempt at the clear");
        assert!(stopping.held(), "the parked thread keeps the lock");
    });
}

/// A park of the hosted client makes one attempt at its notice, however long it stands. The supervisor's park runs over a scripted stream that keeps every write and a wait that ends the case at its third call: the stream then holds the supervisor's line once, and each wait was given no period. A hosted park that goes through the storage side's entry writes the line three times and waits 60 seconds a call.
#[test]
fn a_hosted_client_s_park_makes_one_attempt_at_its_notice_however_long_it_stands() {
    const NOTICE: &str = "kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained\nkestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained\n";
    let (kept, waits) = crate::storage::device::scripted_park(false, None, || {
        crate::native::Supervisor::contain(&super::Parked);
    });
    assert_eq!(kept, NOTICE);
    assert_eq!(waits, [(None, NOTICE.len()); 3]);
}

/// A refusal the start makes ahead of any native step names its field, spawns no polling thread, so no stage is acquired, and the corrected value starts in the same process: every bound of the configuration's own cases, refused here by the start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_configuration_names_its_field_acquires_no_stage_and_its_corrected_value_starts() {
    let scene = Scripted::new();
    for row in config_tests::ROWS {
        let mut refused = config();
        (row.change)(&mut refused);
        // A row the checks let through fails here by its name, ahead of the table's build: the start's first half asks for its reservation only behind the checks, and the table of a row of the largest count of entries is no allocation a case survives.
        let unasked =
            || -> Option<Reservation<'static>> { panic!("{} passed the checks", row.bound) };
        let first_half = reserved(refused.clone(), unasked).err();
        let checked = matches!(first_half, Some(StartError::Config(_)));
        assert!(checked, "{}: {first_half:?}", row.bound);
        match scene.start(refused, None, None).err() {
            Some(StartError::Config(error)) => {
                assert_eq!(error.field(), row.field, "{}: {error:?}", row.bound);
            }
            other => panic!("{} is refused as a configuration: {other:?}", row.bound),
        }
        let reached = scene.reached.load(Ordering::SeqCst);
        assert_eq!(reached, 0, "{}: no stage ran", row.bound);
    }
    let runtime = (scene.start(config(), None, None)).expect("the corrected value starts");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A configuration that starts but for one value, which `change` sets, is refused by the start ahead of its reservation, naming `field`, and the corrected value starts and stops in the same process. On a scripted process of its own, the start's first half refuses the value as the configuration's, naming exactly `field`, with the reserve not called; the whole start refuses it the same way, with the reserve not called and no polling thread at a stage. With that member corrected, the start then comes up under the same latch, with one call of the reserve and one arrival at the stages, and its stop ends behind the whole release.
///
/// The case that calls this rejects a load that does not judge its member, a refusal made behind the reservation, which a latch that reads clear at the return does not show where a drop followed the take, and a refusal that names another field.
fn refused_ahead_of_the_reservation(field: &str, change: fn(&mut Config)) {
    let scene = Scripted::new();
    let mut refused = config();
    change(&mut refused);
    let first_half = reserved(refused.clone(), scene.reserve()).err();
    let (reserves, _) = scene.counts();
    assert_eq!(
        reserves, 0,
        "{field}: the first half took the reservation and returned {first_half:?}"
    );
    let whole = scene.start(refused, None, None).err();
    for refusal in [first_half, whole] {
        match refusal {
            Some(StartError::Config(error)) => assert_eq!(error.field(), field, "{error:?}"),
            other => panic!("{field} is refused as a configuration: {other:?}"),
        }
    }
    assert_eq!(
        scene.counts(),
        (0, 0),
        "{field}: no reservation was taken and no stage ran"
    );
    let runtime = scene.start(config(), None, None);
    let runtime = runtime.unwrap_or_else(|error| {
        panic!("{field} corrected, the start comes up under the same latch: {error:?}")
    });
    assert_eq!(scene.counts(), (1, 1), "{field} corrected");
    let StopReport { outcome, release } = runtime.stop();
    assert_eq!(outcome, Outcome::Stopped, "{field} corrected");
    let release = release.expect("the stop joined its polling thread");
    let release = release.expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE, "{field} corrected");
}

/// The client's fetch boxes one below its fetch window, through the start: refused ahead of the reservation naming `clients.fetch.boxes`, and the corrected value starts and stops under the same latch.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn fetch_boxes_below_the_fetch_window_are_refused_ahead_of_the_reservation_and_the_corrected_value_starts()
 {
    refused_ahead_of_the_reservation("clients.fetch.boxes", |config| {
        config.clients[0].fetch.boxes = config.clients[0].fetch.window - 1;
    });
}

/// The session policy's two values through the start, at their bounds. A backoff ceiling at the client's opening time starts, and one microsecond below it is refused naming `backoff_ceiling_us`. A silence floor at the larger retry interval of fetch and upload starts, with each of the two the larger in turn, and one microsecond below it is refused naming `silence_floor_us`. A bootstrap retry time of zero, and bootstrap values whose opening time passes the range of a count of microseconds, are each refused naming `clients.bootstrap_retry_us`, with the ceiling at its largest value. Each refusal is the configuration's, with no stage called and no start spent, so a corrected value starts in the same process; and each value the checks admit starts, so the driver's build, which runs the policy's bound again behind the stages, refuses none of them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_session_policy_s_values_start_at_their_bounds_and_are_refused_outside_them_ahead_of_any_stage()
 {
    let starts = |change: fn(&mut Config)| {
        let scene = Scripted::new();
        let mut admitted = config();
        change(&mut admitted);
        let runtime = scene.start(admitted, None, None);
        let runtime =
            runtime.expect("a value at its bound starts, and the driver's build takes it");
        assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    };
    let refused = |change: fn(&mut Config)| {
        let scene = Scripted::new();
        let mut outside = config();
        change(&mut outside);
        let error = match scene.start(outside, None, None).err() {
            Some(StartError::Config(error)) => error,
            other => panic!("the value is refused as a configuration: {other:?}"),
        };
        let reached = scene.reached.load(Ordering::SeqCst);
        assert_eq!(reached, 0, "no stage ran: {error:?}");
        let corrected = scene.start(config(), None, None);
        let runtime = corrected.expect("the corrected value starts in the same process");
        assert_eq!(runtime.stop().outcome, Outcome::Stopped);
        error
    };
    /// The opening time of a configuration's one client, by the cases' own count.
    fn open_us(config: &Config) -> u64 {
        config_tests::open_us(&config.clients[0])
    }
    starts(|config| config.backoff_ceiling_us = open_us(config));
    let low = refused(|config| config.backoff_ceiling_us = open_us(config) - 1);
    assert_eq!(low, ConfigError::BackoffCeiling);
    assert_eq!(low.field(), "backoff_ceiling_us");
    // The floor's bound is the larger of the two retry intervals: the fetch's first, then the upload's.
    starts(|config| {
        config.clients[0].fetch.retry_us += 1;
        config.silence_floor_us = config.clients[0].fetch.retry_us;
    });
    starts(|config| {
        config.clients[0].upload.retry_us += 1;
        config.silence_floor_us = config.clients[0].upload.retry_us;
    });
    let below_fetch = refused(|config| {
        config.clients[0].fetch.retry_us += 1;
        config.silence_floor_us = config.clients[0].fetch.retry_us - 1;
    });
    let below_upload = refused(|config| {
        config.clients[0].upload.retry_us += 1;
        config.silence_floor_us = config.clients[0].upload.retry_us - 1;
    });
    for low in [below_fetch, below_upload] {
        assert_eq!(low, ConfigError::SilenceFloor);
        assert_eq!(low.field(), "silence_floor_us");
    }
    // No ceiling covers an opening of no length or one past the range: the refusal names the client's bootstrap value.
    let zero = refused(|config| {
        config.clients[0].bootstrap_retry_us = 0;
        config.backoff_ceiling_us = u64::MAX;
    });
    let past = refused(|config| {
        config.clients[0].bootstrap_attempts = u32::MAX;
        config.clients[0].bootstrap_retry_us = u64::MAX;
        config.backoff_ceiling_us = u64::MAX;
    });
    for uncovered in [zero, past] {
        assert_eq!(uncovered, ConfigError::BootstrapRetry);
        assert_eq!(uncovered.field(), "clients.bootstrap_retry_us");
    }
}

/// One byte of room in either byte limit starts: a table whose entries hold one byte, in the body's limit alone or in the metadata's alone, passes the checks and the start over the scripted stages, and stops. Both limits at zero are refused ahead of any stage, among the configuration's rows.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn one_byte_of_room_in_either_byte_limit_starts() {
    for caps in [(0, 1), (1, 0)] {
        let scene = Scripted::new();
        let mut least = config();
        (least.metadata_cap, least.body_cap) = caps;
        let runtime = scene.start(least, None, None);
        let runtime = runtime.unwrap_or_else(|error| panic!("limits of {caps:?} start: {error:?}"));
        assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    }
}

/// A configuration whose one client has `batch`, with a reserve and a receive pool that hold every batch the row's cases try, so the endpoint's own check of the batch against the reserve passes and the row on the batch alone decides.
fn batched(batch: u32) -> Config {
    let mut config = config();
    let reserve = INVALIDATED_INBOX + 1;
    let receive = |pool: &&mut PoolSpec| pool.kind == PoolKind::PacketReceive;
    let pool = config.dataplane.pools.iter_mut().find(receive);
    pool.expect("a receive pool").count = reserve + 31;
    config.dataplane.reserve = reserve;
    config.clients[0].batch = batch;
    config
}

/// The row of the hosted configuration on a client's batch, through the start: a batch of zero and one above the request driver's own bound are each refused as the configuration's, naming the client's batch, with no stage called and no start spent; the bound itself then starts in the same process.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_client_s_batch_outside_one_through_the_driver_s_bound_is_refused_ahead_of_any_stage() {
    let scene = Scripted::new();
    for batch in [INVALIDATED_INBOX + 1, 0] {
        let refused = scene.start(batched(batch), None, None).err();
        let Some(StartError::Config(error)) = refused else {
            panic!("a batch of {batch} is refused as a configuration: {refused:?}");
        };
        assert_eq!(error, ConfigError::Batch, "a batch of {batch}");
        assert_eq!(error.field(), "clients.batch");
        let reached = scene.reached.load(Ordering::SeqCst);
        assert_eq!(reached, 0, "a batch of {batch}: no stage ran");
    }
    let bound = scene.start(batched(INVALIDATED_INBOX), None, None);
    let runtime = bound.expect("a batch at the driver's bound starts, in the same process");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A budget that holds the table's entries, their buffers and their fixed bytes, and no byte more is refused at load, ahead of the reservation: the whole of what the start charges is held against the stated limit, and the arena's backing, the arena's stage's first charge to the same budget, is the first part past it. The refusal is the configuration's and names `dataplane.engine_bytes`, with the entries' bytes as the bytes the limit holds; no stage runs, so the corrected budget starts in the same process.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_budget_that_holds_the_entries_and_not_the_backing_is_refused_at_load_naming_the_arena_backing()
{
    let scene = Scripted::new();
    let mut short = config();
    let entries = config_tests::entry_bytes(&short) + config_tests::fixed_bytes(&short);
    short.dataplane.engine_bytes = entries;
    let refused = scene.start(short, None, None).err();
    let Some(StartError::Config(ConfigError::EngineBytes { exceeded, part })) = refused else {
        panic!("a budget that holds the entries alone is refused at load: {refused:?}");
    };
    assert_eq!(part, "arena backing", "the first part past the limit");
    assert_eq!(
        (exceeded.limit, exceeded.used),
        (entries, entries),
        "the limit holds the entries and no part behind them"
    );
    assert_eq!(scene.reached.load(Ordering::SeqCst), 0, "no stage ran");
    let runtime = (scene.start(config(), None, None)).expect("the corrected budget starts");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The polling thread rejects zero `descriptors` or `batch` at `Stage::Thread` before the environment probe, leaving the process available for a corrected start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_dataplane_value_the_bring_up_refuses_ends_the_start_unspent_at_its_thread_stage() {
    // The 120-second deadline bounds the test if a hosted start stalls.
    crate::exact_child::run(UNVALUED, Duration::from_secs(120), || {
        let scene = Scripted::new();
        let refused_by = |value: bringup::ValueError, change: fn(&mut Config)| {
            let mut unvalued = config();
            change(&mut unvalued);
            let refused = scene.start(unvalued, None, None).err();
            let Some(StartError::Stage(refusal)) = refused else {
                panic!("{value:?} refuses the start at a stage: {refused:?}");
            };
            let cause = Failure::Dataplane(bringup::StartError::Value(value));
            assert_eq!((refusal.stage, refusal.cause), (Stage::Thread, cause));
            assert_eq!(refusal.release, Ok(ReleaseReport::default()));
            assert!(refusal.times.is_empty(), "{value:?}: no stage completed");
            let steps = scene.steps();
            assert_eq!((steps.read(), steps.clears()), ((0, 0), 0), "{value:?}");
        };
        refused_by(bringup::ValueError::Descriptors, |config| {
            config.dataplane.descriptors = 0;
        });
        refused_by(bringup::ValueError::Batch, |config| {
            config.dataplane.batch = 0;
        });
        let runtime = (scene.start(config(), None, None)).expect("the corrected value starts");
        assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    });
}

/// The budget's own refusal inside a stage's cause, where the cause is one a hosted start's body can give: the memory stage's, the source slots', the driver's build's, and the engine client's for its own state or for its fetch core. `None` for every other cause, a refused thread and an engine's own check among them.
fn budget_s_refusal(cause: &Failure) -> Option<EngineBudgetExceeded> {
    match cause {
        Failure::Budget(exceeded)
        | Failure::Sources(SourcesError::Budget(exceeded))
        | Failure::Driver(
            DriverError::Budget(exceeded)
            | DriverError::Client(
                ClientError::Budget(exceeded)
                | ClientError::Fetch(FetchCoreError::Budget(exceeded)),
            ),
        ) => Some(*exceeded),
        _ => None,
    }
}

/// The end record's word for a refused stage is the stage's written name, for each stage a start can name and under a cause that stage's refusal can hold: `Thread` for a thread the operating system refused, `Memory` for a budget its body's charge passes, `Driver` for an engine client's refusal of its build, and each of the bring-up's stages by its own name, with no stage of the runtime's around it, under the bring-up's own error of that stage. The thread's stage has a second word: a refusal of the bring-up that names none of its stages, an unreadable core or a value its own check refuses, reached no stage and reads `unstarted`. The words are written here, one beside each stage. The caller's two stages lease no device in a hosted start, whose caller's error is `Infallible`, so no cause of theirs exists: the case holds their written names under a registration's refusal, which no start gives them.
///
/// The case hands the program's own naming each refusal as a value and starts nothing. With the whole held at load no short budget of a start reaches the memory stage. The program's words can reach the driver's stage: a `--reserve` that holds the client's batch and lies below the started port's receive ring plus that batch passes the load, and the engine client refuses it there. The program's case `a_start_whose_reserve_lies_below_its_port_s_ring_and_batch_reads_driver_in_its_end_record` holds that word from a start, over a scripted port that reports a ring. Here the driver's stage gets an engine client's refusal of an upload retry interval of zero, for which the program has no word.
///
/// The case rejects a naming that writes another stage's word for a stage, as `Memory` for the driver's or for a refused thread; one that writes a stage of the bring-up under the runtime's name for it, as `Dataplane(View)`; one that reads a stage of the runtime's own as no stage, `unstarted`; and one that reads a refusal the bring-up made ahead of its first stage as the thread's stage.
#[test]
fn a_refused_stage_reads_its_written_name_as_the_end_record_s_word() {
    let exceeded = EngineBudgetExceeded {
        limit: 1,
        used: 1,
        requested: 1,
    };
    let word = |stage: Stage, cause: Failure| {
        let release = Ok(ReleaseReport::default());
        super::failed_at(&StartError::stage(stage, cause, release, vec![]))
    };
    let interval = ClientError::Config(ClientConfigField::UploadRetryUs);
    let interval = Failure::Driver(DriverError::Client(interval));
    assert_eq!(word(Stage::Driver, interval), "Driver");
    assert_eq!(word(Stage::Memory, Failure::Budget(exceeded)), "Memory");
    let unspawned = Failure::Spawn(std::io::ErrorKind::WouldBlock);
    assert_eq!(word(Stage::Thread, unspawned), "Thread");
    // The thread's second word: the bring-up's refusals that name none of its stages.
    let core = bringup::StartError::Core;
    let value = bringup::StartError::Value(bringup::ValueError::Descriptors);
    for stageless in [core, value] {
        assert_eq!(stageless.stage(), None, "premise: {stageless:?}");
        let named = word(Stage::Thread, Failure::Dataplane(stageless));
        assert_eq!(named, "unstarted");
    }
    let refused = |step| RegistrationError {
        step,
        code: None,
        page: None,
        retained: false,
    };
    // The bring-up's own error of a stage, the one its scripted stages give for it; none for the caller's two.
    let own = |stage: bringup::Stage| -> Option<bringup::StartError<Infallible>> {
        Some(match stage {
            bringup::Stage::Arena => bringup::StartError::Arena(ArenaFailure {
                error: InitError::PageSizeUnavailable(OsCode(libc::ENOMEM)),
                retained: None,
            }),
            bringup::Stage::Environment => {
                bringup::StartError::Environment(EnvError::Init(-libc::ENOMEM))
            }
            bringup::Stage::Registration => {
                bringup::StartError::Registration(refused(RegistrationStep::Mode))
            }
            bringup::Stage::PortAttach => bringup::StartError::PortAttach(DataplaneError::NoEni),
            bringup::Stage::Map => bringup::StartError::Map(refused(RegistrationStep::Map)),
            bringup::Stage::Verify => {
                bringup::StartError::Verify(refused(RegistrationStep::Verify))
            }
            bringup::Stage::View => bringup::StartError::View(PacketPoolError::Reserve),
            bringup::Stage::HeaderPool => {
                bringup::StartError::HeaderPool(MempoolError::Native(libc::ENOMEM))
            }
            bringup::Stage::PayloadPool => bringup::StartError::PayloadPool(MempoolError::Count),
            bringup::Stage::ReceivePool => bringup::StartError::ReceivePool(MempoolError::Kind),
            bringup::Stage::PortStart => {
                bringup::StartError::PortStart(DataplaneError::Port(PortError::NotReady))
            }
            bringup::Stage::Stations => {
                bringup::StartError::Stations(DataplaneError::Peer(Ipv4Addr::UNSPECIFIED))
            }
            bringup::Stage::Wire => bringup::StartError::Wire(WireError::Ports),
            bringup::Stage::Burst => bringup::StartError::Burst(BurstError::Batch),
            bringup::Stage::CallerAttach | bringup::Stage::CallerCheck => return None,
        })
    };
    let written = [
        "Arena",
        "Environment",
        "Registration",
        "CallerAttach",
        "PortAttach",
        "Map",
        "Verify",
        "CallerCheck",
        "View",
        "HeaderPool",
        "PayloadPool",
        "ReceivePool",
        "PortStart",
        "Stations",
        "Wire",
        "Burst",
    ];
    let mut caused = 0;
    for (stage, written) in bringup_tests::UP.into_iter().zip(written) {
        let cause = match own(stage) {
            Some(cause) => {
                assert_eq!(cause.stage(), Some(stage), "premise: {cause:?}");
                caused += 1;
                cause
            }
            None => bringup::StartError::Registration(refused(RegistrationStep::Mode)),
        };
        let named = word(Stage::Dataplane(stage), Failure::Dataplane(cause));
        assert_eq!(named, written, "{stage:?}");
    }
    assert_eq!(caused, 14, "each stage but the caller's two has a cause");
}

/// Starts `config` over the scripted stages with its limit at its own public sum, and holds the budget's use where the start returns to that sum. The budget's own count is the reference: each constructor of the start debits it, apart from the sum's composition. A start that a stage refuses because its charge passes the sum, by the budget's own refusal with the sum as its limit, panics with words of its own, which the negative controls expect; every other refusal, a refused thread among them, panics with other words, so a control passes only where the sum was short of what the start charges.
fn started_at_its_sum(mut config: Config) {
    let sum = whole(&config);
    config.dataplane.engine_bytes = sum;
    let scene = Scripted::new();
    let runtime = match scene.start(config, None, None) {
        Ok(runtime) => runtime,
        Err(refused) => {
            let exceeded = match &refused {
                StartError::Stage(refusal) => budget_s_refusal(&refusal.cause),
                _ => None,
            };
            let passed = |exceeded: EngineBudgetExceeded| {
                exceeded.limit == sum && exceeded.requested > sum - exceeded.used
            };
            assert!(
                exceeded.is_some_and(passed),
                "a start at the sum comes up: {refused:?}"
            );
            panic!("a stage's charge passed the sum: {refused:?}");
        }
    };
    let charged = runtime.charged();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    assert_eq!(charged, sum, "the start's budget reads the sum as used");
}

/// EQUALITY: a start whose `dataplane.engine_bytes` equals the public sum comes up over the scripted stages, and its budget reads that sum as used where the start returns, at the fixture's values and at a second shape that parts three of the fixture's pairs of equal sizing values: other entries and limits, one request slot under a batch of two, a session window of 65 fragments beside a fetch window of four, and twelve read-response buffers beside eight of each packet kind. A part sized by the wrong one of those pairs passes at the fixture and fails at the second shape.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_at_the_public_sum_comes_up_with_its_budget_s_use_at_the_sum() {
    started_at_its_sum(config());
    let mut other = config();
    (other.entries, other.metadata_cap, other.body_cap) = (7, 0, 1);
    (other.clients[0].caps.slots, other.clients[0].caps.window) = (1, 65);
    let sources = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
    let pool = other.dataplane.pools.iter_mut().find(sources);
    pool.expect("a read-response pool").count = 12;
    started_at_its_sum(other);
}

/// Starts the fixture at its public sum with `name` left out of that sum, a negative control's plant. The sum is read first with no plant, and the planted sum must be less by `bytes`, the left-out storage's own figure, so a plant that drops nothing, or something else, fails with words no control expects. The plant is taken away where the call returns or unwinds, so the thread's later sums are whole.
fn started_without(name: &'static str, bytes: usize) {
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            DROPPED.set(None);
        }
    }
    let unplanted = whole(&config());
    let _planted = Planted;
    DROPPED.set(Some(name));
    let planted = whole(&config());
    assert_eq!(planted, unplanted - bytes, "the sum without {name}");
    started_at_its_sum(config());
}

/// Negative control of the equality: a sum that leaves out the entries' fixed bytes, their records and their waiters, states less than the start charges by exactly those bytes, so the start at that sum is refused at the stage whose charge passes it, by the budget's own refusal under that sum.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a stage's charge passed the sum: Stage(")]
fn negative_control_a_sum_without_the_entries_fixed_bytes_fails_the_start_at_the_sum() {
    started_without(FIXED_BYTES, config_tests::fixed_bytes(&config()));
}

/// Negative control of the equality: a sum that leaves out one part of the driver's eight, the client's request table, states less than the start charges by that table's own charge, which the case forms from the engine's validator apart from the sum, so the start at that sum is refused at the stage whose charge passes it, by the budget's own refusal under that sum.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a stage's charge passed the sum: Stage(")]
fn negative_control_a_sum_without_the_driver_s_request_table_fails_the_start_at_the_sum() {
    started_without("request table", request_table_s_charge(&config()));
}

/// The charge of the client's request table under `config`, by the engine's own validator over the configuration's arena and the client's shape, formed apart from the sum.
fn request_table_s_charge(config: &Config) -> usize {
    let arena = config.dataplane.config().arena.validate();
    let client = &config.clients[0];
    let shape = EndpointConfig {
        peers: 1,
        request_slots: client.caps.slots,
        peer_requests: client.caps.slots,
        receive_reserve: config.dataplane.reserve,
        batch: client.batch,
    };
    let table = shape.validate::<ClientRequest>(&arena.expect("a valid arena"), 0);
    table.expect("a valid shape").charge()
}

/// The parts of what a start charges, in the order the start charges them, as a refusal names them: the case's own list, read from the start's body.
const PARTS: [&str; 21] = [
    "entries",
    "arena backing",
    "arena pool records",
    "header pool",
    "payload pool",
    "receive pool",
    "wire",
    "station table",
    "burst",
    "release board",
    "polling side",
    "source slots",
    "shard routes",
    "driver",
    "request table",
    "key ring",
    "sessions",
    "client scratch",
    "wire slots",
    "fetch core",
    "upload core",
];

/// Each part's own bytes under `config`, in the order of [`PARTS`]: the case's own arithmetic for the entries and the source slots, the bring-up cases' figures for the wire, the station table and the burst, and for every other part the size function its own constructor charges by, called here under the case's own name for the part. The figures bind a part's name to its bytes apart from the sum's composition; that each constructor charges its figure is the equality's to hold, as a total.
fn each_part_s_bytes(config: &Config) -> [usize; 21] {
    let sized = |size: Option<usize>| size.expect("the fixture's part has a size");
    let entries = config_tests::entry_bytes(config) + config_tests::fixed_bytes(config);
    let arena = config.dataplane.config().arena.validate();
    let arena = arena.expect("a valid arena");
    let [backing, pool_records] = arena.charges();
    let payload = sized(PacketMempool::payload_charge(config.dataplane.descriptors));
    let [_, wire, stations, burst] = bringup_tests::charges(config.dataplane.peers.len());
    let client = &config.clients[0];
    let slots = client.caps.slots;
    let buffers = arena.pool(PoolKind::ReadResponse).count;
    let sources = buffers.min(1 << 16) as usize * size_of::<SourceSlot<'_>>();
    let (scratch, wires, upload) = client.charges(slots, 1, slots);
    [
        entries,
        backing,
        pool_records,
        PacketMempool::ARENA_CHARGE,
        payload,
        PacketMempool::ARENA_CHARGE,
        wire,
        stations,
        burst,
        Releases::charge(slots),
        sized(Polling::bytes(config.entries)),
        sources,
        ShardRoutes::charge(route_places(config)),
        driver_charge(config),
        request_table_s_charge(config),
        KeyRing::charge(1),
        Sessions::charge(1, client.caps.window),
        scratch,
        sized(wires),
        sized(FetchCore::charge(&client.fetch, slots)),
        upload,
    ]
}

/// THE FIRST PART PAST THE LIMIT, as one table: a limit one byte under the sum of the parts through a part names that part, for each of the 21 parts in the start's order, with the limit and the bytes needed. The case walks the table from its end: each refusal gives the bytes of the parts ahead of the named part, which are the sum through the part before it, and the step between two refusals is the named part's own bytes. Each part's bytes are held to a figure formed apart from the sum's composition, by `each_part_s_bytes`: a sum that put one part's bytes under another part's name keeps its total and its names and misses a figure here, but for the header pool and the receive pool, which charge the same figure. Five sums of the walk are held as well to the case's own arithmetic through the entries and to the bring-up cases' four figures through the receive pool, the wire, the station table and the burst. That each constructor charges its part's figure, and in this order, is held by the equality as a total and by the stages' own cases.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_limit_one_byte_under_the_sum_through_a_part_names_that_part_in_the_start_s_order() {
    let config = config();
    let sum = whole(&config);
    let entries = config_tests::entry_bytes(&config) + config_tests::fixed_bytes(&config);
    let [arena, wire, stations, burst] = bringup_tests::charges(config.dataplane.peers.len());
    let figures = each_part_s_bytes(&config);
    let mut through = sum;
    for (part, figure) in PARTS.iter().zip(figures).rev() {
        // The bring-up cases' first figure is the arena with its three pools.
        let apart = match *part {
            "entries" => Some(entries),
            "receive pool" => Some(entries + arena),
            "wire" => Some(entries + arena + wire),
            "station table" => Some(entries + arena + wire + stations),
            "burst" => Some(entries + arena + wire + stations + burst),
            _ => None,
        };
        if let Some(apart) = apart {
            assert_eq!(through, apart, "the sum through {part}");
        }
        let mut short = config.clone();
        short.dataplane.engine_bytes = through - 1;
        let refused = short.validate();
        let refused = refused.expect_err("a limit under the sum is refused");
        let ConfigError::EngineBytes {
            exceeded,
            part: named,
        } = refused
        else {
            panic!("a limit of {}: {refused:?}", through - 1);
        };
        assert_eq!(named, *part, "a limit of {}", through - 1);
        assert_eq!(
            (exceeded.limit, exceeded.used + exceeded.requested),
            (through - 1, sum),
            "{part}: the limit and the bytes needed"
        );
        assert!(exceeded.used < through, "{part} holds a byte");
        assert_eq!(through - exceeded.used, figure, "{part}'s own bytes");
        through = exceeded.used;
    }
    assert_eq!(through, 0, "no part stands ahead of the first");
}

/// One byte short of the whole: a start whose `dataplane.engine_bytes` is one byte less than what the start charges is refused at load as the configuration's, naming `dataplane.engine_bytes` with the bytes needed, the limit and the first part past the limit, which is the start's last charge, the upload core's. The refusal stands ahead of the reservation, which is not asked for, and no polling thread reaches a stage, so nothing is mapped. The same process then starts with the whole as its limit, and the start's budget reads the whole as used.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_budget_one_byte_short_of_the_whole_is_refused_at_load_and_the_whole_then_starts() {
    let whole = whole(&config());
    let scene = Scripted::new();
    let mut short = config();
    short.dataplane.engine_bytes = whole - 1;
    let refused = scene.start(short.clone(), None, None).err();
    let Some(StartError::Config(error)) = refused else {
        panic!("one byte short of the whole is refused at load: {refused:?}");
    };
    assert_eq!(error.field(), "dataplane.engine_bytes");
    let ConfigError::EngineBytes { exceeded, part } = error else {
        panic!("the refusal is the budget's shortage: {error:?}");
    };
    assert_eq!(
        (exceeded.used + exceeded.requested, exceeded.limit),
        (whole, whole - 1),
        "the bytes needed and the limit"
    );
    assert_eq!(part, "upload core", "the first part past the limit");
    let reached = scene.reached.load(Ordering::SeqCst);
    assert_eq!(reached, 0, "no stage ran, so nothing was mapped");
    // NO RESERVATION: the start's first half refuses the same value with its reservation not asked for.
    let unasked = || -> Option<Reservation<'static>> { panic!("a refused start reserved") };
    let refused = reserved(short, unasked).err();
    assert!(
        matches!(refused, Some(StartError::Config(_))),
        "{refused:?}"
    );
    assert!(!scene.latch.load(Ordering::SeqCst), "no reservation stands");
    let mut exact = config();
    exact.dataplane.engine_bytes = whole;
    let runtime = scene.start(exact, None, None);
    let runtime = runtime.expect("the same process starts with the whole as its limit");
    assert_eq!(runtime.charged(), whole, "the budget's use at the start");
    assert_eq!(scene.reached.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// THE POLLING SIDE'S STORAGE IS CHARGED, at tables of one, six and 64 entries: the bytes the polling side debits are the bytes its four allocations hold, a budget of exactly those bytes passes with its use at its limit, and a budget one byte short is refused as the budget's own refusal with its use unchanged.
#[test]
fn the_polling_side_debits_the_bytes_its_records_its_list_and_its_two_vectors_hold() {
    for entries in [1, 6, 64] {
        let bytes = Polling::bytes(entries).expect("a count that forms");
        let mut exact = EngineBudget::new(bytes);
        let polling = Polling::new(entries, 0, &mut exact);
        let polling = polling.expect("a budget of exactly the bytes passes");
        assert_eq!(polling.allocated(), bytes, "{entries} entries");
        assert_eq!((exact.used(), exact.limit()), (bytes, bytes));
        let mut short = EngineBudget::new(bytes - 1);
        let refused = Polling::new(entries, 0, &mut short).map(drop);
        let exceeded = EngineBudgetExceeded {
            limit: bytes - 1,
            used: 0,
            requested: bytes,
        };
        assert_eq!(refused, Err(exceeded), "{entries} entries");
        assert_eq!(short.used(), 0, "a refused debit charges nothing");
    }
}

/// THE POLLING SIDE'S STORAGE IS CHARGED, by the allocator's own count: at tables of one, six and 64 entries the bytes a polling side asks the allocator for are the bytes it debits. A list of the driven entries that is allocated and left out of the debit asks for more than it charges.
#[test]
fn the_polling_side_asks_the_allocator_for_the_bytes_it_debits() {
    for entries in [1, 6, 64] {
        let mut budget = EngineBudget::new(usize::MAX);
        let build = |budget: &mut EngineBudget| Polling::new(entries, 0, budget).map(drop);
        let (built, charged, allocated) = crate::instrument::charged(&mut budget, build);
        assert_eq!(built, Ok(()), "{entries} entries");
        assert_eq!(charged, allocated, "{entries} entries");
    }
}

/// The runtime's body debits the polling side's storage first of its charges. Over a link, a budget one byte short of that storage refuses the body at its memory stage with the budget's own refusal, uncharged and with nothing lent; a budget of exactly those bytes passes that debit, and the body then refuses at its next charge, the source slots'.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_budget_short_of_the_polling_side_s_storage_refuses_the_body_at_its_memory_stage() {
    let valid = link_config().validate();
    let (table, charged) = valid.expect("the link's configuration").table();
    let shell = Shell::new(table, charged.config.clients.len());
    let pools = charged.config.dataplane.pools.clone();
    let sizes = (
        charged.config.dataplane.reserve,
        charged.config.clients[0].batch,
    );
    let bytes = Polling::bytes(charged.config.entries).expect("a count that forms");
    linked(SEED, &pools, sizes, charged.config.body_cap, |link| {
        let Linked {
            mut end,
            arena,
            view,
            releases,
            ..
        } = link;
        let fixed = |nonce: &mut [u8; 16]| {
            *nonce = [0xC0; 16];
            Ok(())
        };
        let parts = || Parts {
            view,
            releases: std::slice::from_ref(releases),
            arena,
        };
        let unlent = || panic!("a refused body lends nothing");
        let mut short = EngineBudget::new(bytes - 1);
        let refused = serve(
            &charged,
            &shell,
            OnLoan::new(&mut end),
            parts(),
            &mut short,
            fixed,
            unlent,
            |_| {},
        );
        let exceeded = EngineBudgetExceeded {
            limit: bytes - 1,
            used: 0,
            requested: bytes,
        };
        assert_eq!(refused, Err((Stage::Memory, Failure::Budget(exceeded))));
        assert_eq!(short.used(), 0, "a refused debit charges nothing");
        let mut exact = EngineBudget::new(bytes);
        let refused = serve(
            &charged,
            &shell,
            OnLoan::new(&mut end),
            parts(),
            &mut exact,
            fixed,
            unlent,
            |_| {},
        );
        assert!(
            matches!(
                refused,
                Err((Stage::Memory, Failure::Sources(SourcesError::Budget(_))))
            ),
            "the next charge refuses: {refused:?}"
        );
        assert_eq!(exact.used(), bytes, "the polling side's debit stands alone");
    });
}

/// The silent transport stands in the place of a port and reports that port's receive ring, so the engine's client holds the control reserve to the ring whichever transport the driver is lent: the ring and one batch are at most the reserve. The link's configuration reserves one batch. Beside a link whose ring is 16 the body over the silent transport is refused at the driver's stage, as the body over that link itself is; beside a link with no ring the same body is built and lends.
///
/// The case rejects a silent transport that reports a ring of zero whatever its port's, over which a start over the scripted stages comes up, and writes its ready record, with a reserve the public start refuses.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_silent_transport_holds_the_reserve_to_the_ring_of_the_port_it_stands_in_for() {
    let valid = link_config().validate();
    let (table, charged) = valid.expect("the link's configuration").table();
    let shell = Shell::new(table, charged.config.clients.len());
    let pools = charged.config.dataplane.pools.clone();
    let sizes = (
        charged.config.dataplane.reserve,
        charged.config.clients[0].batch,
    );
    linked(SEED, &pools, sizes, charged.config.body_cap, |link| {
        let Linked {
            mut end,
            arena,
            view,
            releases,
            ..
        } = link;
        let fixed = |nonce: &mut [u8; 16]| {
            *nonce = [0xC0; 16];
            Ok(())
        };
        let parts = || Parts {
            view,
            releases: std::slice::from_ref(releases),
            arena,
        };
        let unlent = || panic!("a refused body lends nothing");
        let mut budget = charged.budget;
        // The pool's refusal at the driver's stage, with what its bound of the reserve read: the ring as the transport reported it, 16, beside the reserve and the batch of the link's configuration. Its sentence names that bound alone, with those values, over the value the engine's own check formed.
        let short = |refused: &Result<(), (Stage, Failure)>| {
            let Err((Stage::Driver, Failure::Driver(DriverError::Client(read)))) = refused else {
                return false;
            };
            let (reserve, batch) = sizes;
            let sentence = format!(
                "the reserve of {reserve} buffers, `dataplane.reserve`, is below the transport's receive ring of 16 plus one batch, `clients.batch`, of {batch}"
            );
            matches!(read, ClientError::Pool { reserve, ring: 16, batch, .. } if (*reserve, *batch) == sizes)
                && Worded(read).to_string() == sentence
        };

        end.set_ring(16);
        let over_link = OnLoan::new(&mut end);
        let refused = serve(
            &charged,
            &shell,
            over_link,
            parts(),
            &mut budget,
            fixed,
            unlent,
            |_| {},
        );
        assert!(
            short(&refused),
            "the premise: the ring passes the reserve: {refused:?}"
        );
        let mut silent = Silent::beside(&end);
        let refused = serve(
            &charged,
            &shell,
            OnLoan::new(&mut silent),
            parts(),
            &mut budget,
            fixed,
            unlent,
            |_| {},
        );
        assert!(
            short(&refused),
            "beside a port whose ring passes the reserve: {refused:?}"
        );

        end.set_ring(0);
        let mut silent = Silent::beside(&end);
        let lent = || shell.lock.close();
        let served = serve(
            &charged,
            &shell,
            OnLoan::new(&mut silent),
            parts(),
            &mut budget,
            fixed,
            lent,
            |_| {},
        );
        assert_eq!(served, Ok(()), "beside a port with no ring");
    });
}

/// A stop with requests pending ends each `Stopped` behind the port's proven stop and the whole release; a completion read before the stop, one left unread and a loan held across it stay valid, and the loan's put is refused.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_with_requests_pending_ends_each_stopped_and_leaves_completions_readable() {
    let scene = Scripted::new();
    let mut roomy = config();
    roomy.entries = 6;
    let runtime = (scene.start(roomy, None, None)).expect("the start needs no owner");
    let handle = runtime.handle();
    // Two requests the dark owner ends: one stays unread, the other's completion is held across the stop.
    let (unread, read) = (get(&handle, KEY), get(&handle, KEY));
    let held = done(handle.wait(read));
    let _shut = scene.gate.stall();
    let pending = [get(&handle, KEY), get(&handle, KEY)];
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"body"));
    let stopper = thread::spawn(move || runtime.stop());
    // Admission closes ahead of everything else the stop does; a loan taken before that goes back.
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    assert!(
        matches!(handle.take(pending[0]), Taken::Pending),
        "the release is not through"
    );
    scene.gate.open();
    let report = stop_returned(&scene.gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(
        report
            .release
            .expect("the stop joined its polling thread")
            .expect("the release ran to its end")
            .stages,
        RELEASE
    );
    let none = LeftBehind {
        data_leases: 0,
        reserved: Some(0),
    };
    assert_eq!(
        handle.left_behind(),
        Some(none),
        "all counts are zero after body return before pool release"
    );
    for ticket in pending {
        let completion = done(handle.take(ticket));
        assert_eq!(completion.outcome(), Outcome::Stopped);
        assert_eq!(completion.decided_us(), completion.end_us());
        assert_eq!((completion.status(), completion.endpoint()), (None, None));
    }
    assert_eq!(
        done(handle.take(unread)).outcome(),
        Outcome::OwnerUnavailable
    );
    assert_eq!(held.outcome(), Outcome::OwnerUnavailable);
    let deadline_us = handle.now_us() + FAR_US;
    let refused = lent.put(KEY, 1, 0, 4, 1_000, 0, deadline_us).unwrap_err();
    assert_eq!(refused.cause, Refusal::Stopped);
    drop(held);
    assert_eq!(handle.counters().entries_in_use, 0);
}

/// The drop of a runtime is a stop: ordinary code that lets the one owner go closes admission, runs the whole release behind the port's proven stop and ends a pending request `Stopped`, as [`Runtime::stop`] does, with the report discarded. A process that ends with no such code runs none of it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_dropped_runtime_stops_as_the_stop_does_and_ends_its_pending_request_stopped() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let handle = runtime.handle();
    let _shut = scene.gate.stall();
    let pending = get(&handle, KEY);
    let dropper = thread::spawn(move || drop(runtime));
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the drop closes admission");
        thread::yield_now();
    }
    assert!(
        matches!(handle.take(pending), Taken::Pending),
        "the release is not through"
    );
    scene.gate.open();
    stop_returned(&scene.gate, dropper);
    let completion = done(handle.take(pending));
    assert_eq!(completion.outcome(), Outcome::Stopped);
    assert_eq!(completion.decided_us(), completion.end_us());
    drop(completion);
    assert_eq!(handle.counters().entries_in_use, 0);
    let second = scene.start(config(), None, None).err();
    assert_eq!(second, Some(StartError::Started), "behind the drop's stop");
}

/// What a service holds across a stop stays its own: a loan written ahead of the stop takes further bytes behind it, and its put is refused `Stopped` with the lend's time; a completion taken ahead of the stop still reads its object's bytes behind it, since the entry's buffer is process heap and no memory of the device's. Each returns its entry at its drop, and the gauge then reads zero.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_loan_and_a_taken_completion_held_across_the_stop_stay_usable_and_return_their_entries() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let published = put(&handle, KEY, 1, b"mheld-body", 1);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    let held = fetched(&handle, KEY);
    assert_eq!(held.outcome(), Outcome::Complete);
    // The turns behind the get retire it, so its entry waits for the held completion alone.
    gate.passed(8);
    let before_us = handle.now_us();
    let mut lent = handle.lend().expect("an entry is free");
    let after_us = handle.now_us();
    assert!(lent.write(b"ab"));
    assert_eq!(handle.counters().entries_in_use, 2);
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
    let stages = report
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end")
        .stages;
    assert!(stages.contains(&ReleaseStage::PortStop), "a proven stop");
    assert_eq!(
        (held.outcome(), held.bytes(), held.metadata_len()),
        (Outcome::Complete, &b"mheld-body"[..], 1),
        "the taken completion reads its object behind the stop"
    );
    assert!(lent.write(b"cd"), "the loan takes bytes behind the stop");
    assert_eq!(lent.written(), 4);
    assert_eq!(handle.counters().entries_in_use, 2);
    let deadline_us = handle.now_us() + FAR_US;
    let refused = lent.put(KEY, 2, 0, 4, 1_000, 0, deadline_us).unwrap_err();
    assert_eq!(refused.cause, Refusal::Stopped);
    assert!(
        (before_us..=after_us).contains(&refused.attempted_us),
        "the refusal carries the lend's time: {refused:?}"
    );
    assert_eq!(
        handle.counters().entries_in_use,
        1,
        "the refused put returned"
    );
    drop(held);
    assert_eq!(handle.counters().entries_in_use, 0);
}

/// When the release leaves the port's stop unproven, `stop` returns that release with `Outcome::Contained` and completes the pending request with `Outcome::Contained`. A subsequent `get` returns `Refusal::Contained`.
///
/// Eight gate turns let the driver publish the first get's admission. The second get is still queued when `stop` closes admission. With the port stop unproven, `stop` completes both gets with `Outcome::Contained`. The first get's entry remains occupied after the caller takes and drops both completions.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_with_no_proven_port_stop_contains_the_runtime_and_ends_its_request_contained() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Unproven);
    let handle = runtime.handle();
    // The session is up, and the owner takes no further turn.
    gate.passed(8);
    gate.silent.store(true, Ordering::SeqCst);
    let _shut = gate.stall();
    let held = get(&handle, [0x61; 32]);
    // Eight turns, and no more, offer the first get to the engine and publish its admission; the second get meets no turn.
    (0..8).for_each(|_| gate.step());
    let ticket = get(&handle, KEY);
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    let unproven = StopReport {
        outcome: Outcome::Contained,
        release: Some(Ok(ReleaseReport::default())),
    };
    assert_eq!(report, unproven, "no stop of the port was proven");
    let contained = done(handle.take(ticket));
    assert_eq!(contained.outcome(), Outcome::Contained);
    assert_eq!(contained.decided_us(), contained.end_us());
    drop(contained);
    let driven = done(handle.take(held));
    assert_eq!(driven.outcome(), Outcome::Contained);
    assert!(
        driven.admitted_us().is_some(),
        "the premise: a turn drove the get ahead of the stop: {driven:?}"
    );
    drop(driven);
    assert_eq!(
        handle.counters().entries_in_use,
        1,
        "a stop that proved nothing discharges nothing: the entry of the get the driver held stays occupied"
    );
    let refused = handle.get(KEY, 0, handle.now_us() + FAR_US).unwrap_err();
    assert_eq!(refused.cause, Refusal::Contained);
}

impl Scripted {
    /// A start from `config` over the process's scripted stages whose release meets the bring-up's planted fault `fault`.
    fn faulted(&self, config: Config, fault: bringup_tests::Plant) -> Result<Runtime, StartError> {
        let gate = Arc::clone(&self.gate);
        let dataplane = config.dataplane.config();
        let sized = (dataplane.receive, dataplane.reserve);
        hosted_start(config, self.latch, move |script| {
            script.sized.set(Some(sized));
            script.plant.set(Some(fault));
            Box::new(move |_| gate.pass())
        })
    }
}

/// `stopped_over` applies `fault` during release with one `get` pending and reads its outcome after `stop` returns.
fn stopped_over(fault: bringup_tests::Plant) -> (StopReport, Outcome) {
    let scene = Scripted::new();
    let runtime = scene.faulted(config(), fault);
    let runtime = runtime.expect("the start comes up: the fault stands in its release");
    let handle = runtime.handle();
    let _shut = scene.gate.stall();
    let ticket = get(&handle, KEY);
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    scene.gate.open();
    let report = stop_returned(&scene.gate, stopper);
    (report, done(handle.take(ticket)).outcome())
}

/// The stop's outcome over a held release, as the bring-up returns one. Where the port's stop stage gives a proof of another registration's device, the release records the port's stop and is held where a pool refuses that proof: the stop names `Contained` and the pending get reads it. Where the registration accepted the port's proof and was undone behind it, and the port's close then refuses, the stop names `Stopped` and the get reads it. The registration's undo is the witness of an accepted proof: it refuses while a leased device has not proved its stop.
///
/// The case rejects a stop that takes the port's stop stage among the stages a release ran for the proof itself, and so ends its requests `Stopped` over a proof nothing accepted.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_names_stopped_only_behind_a_proof_the_registration_accepted() {
    let (report, read) = stopped_over(bringup_tests::Plant::ForeignStop);
    let held = (report.release.as_ref())
        .and_then(|release| release.as_ref().err())
        .expect("a pool refuses another device's proof");
    let ran = |stage: ReleaseStage| held.ran.contains(&stage);
    assert!(
        ran(ReleaseStage::PortStop) && !ran(ReleaseStage::Undo),
        "the premise: the port's stop stage ran and the registration was not undone: {held:?}"
    );
    assert_eq!(
        report.outcome,
        Outcome::Contained,
        "no proof of the port's stop was accepted"
    );
    assert_eq!(
        read,
        Outcome::Contained,
        "the stop contained the runtime, which ended the get"
    );
    // The report the stop returned reads as its line: held at the stage that refused, with the memory that release kept the process's for its life and the call leaving it free to end.
    assert_eq!(
        report.to_string(),
        format!("the stop's release is held at {:?}{KEPT}", held.stage)
    );

    let (report, read) = stopped_over(bringup_tests::Plant::Refuse(ReleaseStage::PortClose));
    let held = (report.release.as_ref())
        .and_then(|release| release.as_ref().err())
        .expect("the port's close refuses");
    assert_eq!(held.stage, ReleaseStage::PortClose);
    assert!(
        held.ran.contains(&ReleaseStage::Undo),
        "the premise: the registration was undone behind the port's proof: {held:?}"
    );
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(read, Outcome::Stopped);
    // The report the stop returned stands behind the port's stop and the registration's undo, and its line ends as every held release's does.
    assert_eq!(
        report.to_string(),
        format!("the stop's release is held at PortClose{KEPT}")
    );
}

/// With the polling side stalled, a waiter returns at its deadline with `Expired`, stamped by its own clock read and never by the deadline.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn with_the_polling_side_stalled_waiters_return_at_their_deadlines() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let _shut = scene.gate.stall();
    let waiters: Vec<_> = (0..4)
        .map(|_| {
            let handle = runtime.handle();
            thread::spawn(move || {
                let deadline_us = handle.now_us() + 40_000;
                let submitted = handle.get(KEY, 0, deadline_us).expect("an entry is free");
                let completion = done(handle.wait(submitted.ticket));
                assert_eq!(completion.outcome(), Outcome::Expired);
                assert!(completion.decided_us() >= deadline_us);
                assert_eq!(completion.decided_us(), completion.end_us());
                assert_eq!(completion.admitted_us(), None);
                assert!(
                    handle.now_us() - deadline_us < 20_000_000,
                    "the wait is prompt"
                );
            })
        })
        .collect();
    for waiter in waiters {
        waiter.join().expect("the waiter returns at its deadline");
    }
    scene.gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The gate opens where its case unwinds. A case that fails while its polling thread waits at the shut gate drops its runtime as it unwinds, and that drop joins the thread: behind a gate left shut the join never returns and the failure is never reported. So a case on a thread of its own starts a runtime, shuts the gate and panics, and that thread ends within the bound, by its own panic.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_case_that_fails_at_a_shut_gate_opens_it_and_reports_its_failure() {
    let (ends, ended) = mpsc::channel::<()>();
    let case = thread::spawn(move || {
        // Declared first and so dropped last: the channel closes once the unwind is behind the runtime's drop.
        let _ends = ends;
        let scene = Scripted::new();
        let _runtime = dark_start(&scene, None);
        let _shut = scene.gate.stall();
        panic!("a case's failed assertion");
    });
    assert_eq!(
        ended.recv_timeout(PROMPT),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the failed case's unwind opened the gate, and its runtime's drop joined the polling thread"
    );
    let failure = case.join().expect_err("the case failed");
    assert_eq!(
        failure.downcast_ref::<&str>(),
        Some(&"a case's failed assertion")
    );
}

/// A put of `object`, its first `metadata_len` bytes the metadata, at cache `version`, through a loan written in one call; returns the completion, with its instants judged.
fn put(
    handle: &Handle,
    key: [u8; 32],
    version: u64,
    object: &[u8],
    metadata_len: u32,
) -> Completion {
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(object), "the object fits the caps");
    let deadline_us = handle.now_us() + FAR_US;
    let body_len = object.len() as u32 - metadata_len;
    let submitted = lent
        .put(key, version, metadata_len, body_len, 60_000, 0, deadline_us)
        .expect("the table takes the put");
    let completion = done(handle.wait(submitted.ticket));
    in_order(&completion, submitted.attempted_us, deadline_us);
    completion
}

/// A get of `key` waited for to its completion, with the instant its submit was entered at and its deadline. The submit is tried again while the table is full, within the case's time bound: a table that frees no entry fails the case there.
fn waited(handle: &Handle, key: [u8; 32]) -> (Completion, u64, u64) {
    let deadline_us = handle.now_us() + FAR_US;
    let began = Instant::now();
    let submitted = loop {
        match handle.get(key, 0, deadline_us) {
            Ok(submitted) => break submitted,
            Err(refused) => assert_eq!(refused.cause, Refusal::Busy),
        }
        assert!(began.elapsed() < PROMPT, "the table frees an entry");
        thread::yield_now();
    };
    let completion = done(handle.wait(submitted.ticket));
    (completion, submitted.attempted_us, deadline_us)
}

/// [`waited`] with the completion's instants in order.
fn fetched(handle: &Handle, key: [u8; 32]) -> Completion {
    let (completion, attempted_us, deadline_us) = waited(handle, key);
    in_order(&completion, attempted_us, deadline_us);
    completion
}

/// Waits until the link's session serves: the start awaited no session, so this waits, by gets of a key nothing holds that `read` waits for, until the owner answers one.
fn session_opens(handle: &Handle, read: impl Fn(&Handle, [u8; 32]) -> Completion) {
    let began = Instant::now();
    while read(handle, [0xEE; 32]).outcome() == Outcome::OwnerUnavailable {
        assert!(began.elapsed() < PROMPT, "the session opens");
        thread::sleep(Duration::from_micros(200));
    }
}

/// A runtime over the simulated link whose session serves: the start awaited no session, so the case waits here, by gets of a key nothing holds, until the owner answers one.
fn link_up(plant: Option<Plant>, gate: &Arc<Gate>, custody: Custody) -> Runtime {
    link_up_over(link_config(), plant, gate, custody)
}

/// [`link_up`] from `config`.
pub(crate) fn link_up_over(
    config: Config,
    plant: Option<Plant>,
    gate: &Arc<Gate>,
    custody: Custody,
) -> Runtime {
    let runtime = link_start(config, plant, gate, custody).expect("the link starts");
    session_opens(&runtime.handle(), fetched);
    runtime
}

/// The threaded example: over the loopback a put of 200,000 bytes is published, four threads each complete 25 gets of it through clones of one handle, a get the owner refused under pressure being submitted afresh, every thread is joined, and a miss and an invalidate each give one completion; every completion's instants stand in the contract's order.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn four_threads_complete_their_gets_and_a_put_a_miss_and_an_invalidate_each_give_one_completion() {
    let gate = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let [stored, _, absent, invalidate] = scenario(SEED);
    let Request::Put { version, .. } = stored.request else {
        panic!("the scenario's first step is its put");
    };
    let published = put(
        &handle,
        stored.key,
        version.0,
        &stored.object,
        stored.metadata_len,
    );
    assert_eq!(published.outcome(), Outcome::Published);
    assert_eq!((published.status(), published.endpoint()), (None, Some(0)));
    drop(published);
    let object = Arc::new(stored.object);
    let callers: Vec<_> = (0..4)
        .map(|_| {
            let (handle, object) = (handle.clone(), Arc::clone(&object));
            thread::spawn(move || {
                for _ in 0..25 {
                    // A get the owner refuses under pressure is a result, not a fault: the caller submits a fresh one, within the case's time bound.
                    let began = Instant::now();
                    let completion = loop {
                        let completion = fetched(&handle, stored.key);
                        if completion.outcome() != Outcome::Pressure {
                            break completion;
                        }
                        assert!(completion.status().is_some(), "the owner's status");
                        assert!(completion.bytes().is_empty());
                        drop(completion);
                        assert!(began.elapsed() < PROMPT, "the owner's pressure clears");
                        thread::yield_now();
                    };
                    assert_eq!(completion.outcome(), Outcome::Complete);
                    assert_eq!(completion.bytes(), &object[..]);
                    assert_eq!(completion.metadata_len(), stored.metadata_len);
                    assert_eq!(completion.endpoint(), Some(0));
                    assert!(completion.allocation().is_some());
                }
            })
        })
        .collect();
    for caller in callers {
        caller.join().expect("every caller completes its gets");
    }
    let missed = fetched(&handle, absent.key);
    assert_eq!(missed.outcome(), Outcome::Missing);
    assert_eq!((missed.status(), missed.allocation()), (None, None));
    assert!(missed.bytes().is_empty());
    drop(missed);
    let deadline_us = handle.now_us() + FAR_US;
    let submitted = handle
        .invalidate(invalidate.key, version.0, version.0, 0, deadline_us)
        .expect("the table takes the invalidate");
    let acknowledged = done(handle.wait(submitted.ticket));
    assert_eq!(acknowledged.outcome(), Outcome::Acknowledged);
    in_order(&acknowledged, submitted.attempted_us, deadline_us);
    drop(acknowledged);
    assert_eq!(fetched(&handle, stored.key).outcome(), Outcome::Missing);
    let counters = handle.counters();
    assert_eq!((counters.entries_in_use, counters.late_results), (0, 0));
    assert!(
        counters
            .fetch
            .is_some_and(|fetch| fetch.outcomes.total() >= 102)
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The transport stays with its owner: the same link end, which is not `Clone`, serves behind a build the driver refused early, behind one it refused once the boot nonce's draws were spent, and behind the loan that the runtime's body ran on. Each refused build returned its source slots.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_lent_transport_serves_behind_two_refused_builds_and_a_whole_run() {
    let gate = Arc::default();
    let runtime = link_up(None, &gate, Custody::RefusedTwice);
    let handle = runtime.handle();
    assert_eq!(fetched(&handle, KEY).outcome(), Outcome::Missing);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A runtime from `config` over the simulated link, once its client took its owner's READY: the start awaited no session, so the case waits here until the driver's transport handed in a READY frame of the owner, and two passes of the polling thread more, so the turn whose poll read that frame has ended, and then until the client took a READY of the shard the fixtures' owners announce, as [`taken`] reads it. Returns the runtime and the READY frames handed in by then.
fn link_heard(config: Config, gate: &Arc<Gate>) -> (Runtime, usize) {
    link_heard_under(config, None, gate)
}

/// [`link_heard`] with `plant` on the polling thread.
fn link_heard_under(config: Config, plant: Option<Plant>, gate: &Arc<Gate>) -> (Runtime, usize) {
    let runtime = link_start(config, plant, gate, Custody::Lent).expect("the link starts");
    let began = Instant::now();
    while gate.readies.load(Ordering::SeqCst) == 0 {
        assert!(began.elapsed() < PROMPT, "the owner's READY comes in");
        thread::sleep(Duration::from_micros(200));
    }
    gate.passed(2);
    taken(&runtime.handle(), announced());
    (runtime, gate.readies.load(Ordering::SeqCst))
}

/// The one row that a runtime of one endpoint holds once a turn has finished: the read returns 1 and writes the row into the first place of a slice of two, whose second place stays as the case stood it.
fn one_row(handle: &Handle) -> PeerRow {
    let stood = PeerRow {
        slot: u32::MAX,
        admitted: false,
        fault: None,
        session: SessionObserved {
            state: SessionState::Idle,
            activations: u64::MAX,
            active: None,
        },
        other_version: None,
    };
    let mut rows = [stood; 2];
    assert_eq!(
        handle.peers(&mut rows),
        1,
        "one row for the runtime's one endpoint"
    );
    assert_eq!(rows[1], stood, "the read wrote past its one row");
    rows[0]
}

/// The row of the one endpoint behind `readies` READY frames of an owner of the declared shard, with the snapshot's strangers beside it: slot 0, admitted with no fault, a session that reads active behind at least one activating READY, the declared shard as that session's, and no stranger, since the link hands in the owner's datagrams alone.
fn admitted_row(handle: &Handle, readies: usize) {
    let row = one_row(handle);
    assert_eq!((row.slot, row.admitted, row.fault), (0, true, None));
    assert_eq!(row.session.state, SessionState::Active);
    assert!(row.session.activations >= 1, "{row:?}");
    let shard = row.session.active.map(|active| active.shard.get());
    assert_eq!(
        shard,
        Some(announced()),
        "the row's active session behind {readies} READY frames of the declared shard"
    );
    assert_eq!(handle.counters().strangers, 0);
}

/// The shard every owner of the fixtures announces in its READY, as the request driver's own scenes declare it for their one slot.
fn announced() -> u32 {
    crate::storage::store_tests::shard().get()
}

/// The declared shard is the READY's: the configuration declares, for its one slot, the shard the link's owner announces. Behind the owner's READY the endpoint's row reads admitted with the declared shard as its active session's, a put is published and a get reads its bytes, each by endpoint 0, and the link took request datagrams of the driver's. A runtime that hands its driver another number than the configuration declares leaves the owner under its slot's fault, and the put ends `OwnerUnavailable`. A polling side that reports no row, rows it took ahead of the turn's polls, or a row formed from the configuration alone fails the row's read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_owner_whose_ready_names_the_declared_shard_serves_a_put_and_a_get_of_the_hosted_client() {
    let gate: Arc<Gate> = Arc::default();
    let config = link_config();
    let declared = Slot {
        shard: announced(),
        endpoints: vec![0],
    };
    assert_eq!(config.slots, [declared]);
    let (runtime, readies) = link_heard(config, &gate);
    let handle = runtime.handle();
    admitted_row(&handle, readies);
    let published = put(&handle, KEY, 1, b"declared", 0);
    assert_eq!(
        (published.outcome(), published.endpoint()),
        (Outcome::Published, Some(0)),
        "behind {readies} READY frames of an owner of the declared shard"
    );
    drop(published);
    let read = fetched(&handle, KEY);
    assert_eq!(
        (read.outcome(), read.bytes(), read.endpoint()),
        (Outcome::Complete, &b"declared"[..], Some(0))
    );
    drop(read);
    assert!(
        gate.requests.load(Ordering::SeqCst) >= 2,
        "the put's BEGIN and the get left for the owner"
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// READY is a check for the hosted client: the configuration declares, for its one slot, the number above the shard the link's owner announces. The owner's READY comes in, and the owner is offered no request: the endpoint's row reads not admitted with the READY's shard as its slot's fault, a get and a put each end `OwnerUnavailable` with no status and no endpoint, as the request driver ends a request of a slot whose one endpoint holds the slot's fault, and the link took no GET, no PUT BEGIN and no INVALIDATE of the driver's. A runtime that takes its slot's shard from the owner's READY serves both.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_owner_whose_ready_names_another_shard_is_offered_no_request_of_the_hosted_client() {
    let gate: Arc<Gate> = Arc::default();
    let mut config = link_config();
    config.slots[0].shard = announced() + 1;
    let (runtime, readies) = link_heard(config, &gate);
    let handle = runtime.handle();
    let row = one_row(&handle);
    assert_eq!(
        (row.slot, row.admitted, row.fault.map(Shard::get)),
        (0, false, Some(announced())),
        "the row behind {readies} READY frames of an owner of another shard than the slot declares"
    );
    let read = fetched(&handle, KEY);
    assert_eq!(
        (read.outcome(), read.status(), read.endpoint()),
        (Outcome::OwnerUnavailable, None, None),
        "a get behind {readies} READY frames of an owner of another shard than the slot declares"
    );
    drop(read);
    let unsent = put(&handle, KEY, 1, b"undeclared", 0);
    assert_eq!(
        (unsent.outcome(), unsent.status(), unsent.endpoint()),
        (Outcome::OwnerUnavailable, None, None),
        "a put behind {readies} READY frames of an owner of another shard than the slot declares"
    );
    drop(unsent);
    assert_eq!(
        gate.requests.load(Ordering::SeqCst),
        0,
        "the owner under its slot's fault was sent a request, behind {readies} READY frames"
    );
    assert!(readies >= 1, "the owner's READY came in ahead of the get");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The control of the endpoint's row: a polling side that reports each row with no active session fails the row's read behind the owner's READY, at its check of the active session's shard. The row's slot, its admission, its state and its count of activating READYs read as they do with no plant.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the row's active session behind")]
fn negative_control_a_report_that_drops_the_active_session_reads_no_session_behind_the_owner_s_ready()
 {
    let gate: Arc<Gate> = Arc::default();
    let (runtime, readies) = link_heard_under(link_config(), Some(Plant::RowsIdle), &gate);
    admitted_row(&runtime.handle(), readies);
}

/// Beside an owner that takes no turn, the runtime's one endpoint has its row once a turn has finished, and the row holds no session: slot 0, not admitted, no fault, no activating READY and no active session, with no stranger counted. The start awaited no session, so the row stands while the driver's opening goes unanswered.
///
/// The case rejects a read that waits for a session, a row that names an owner the driver never heard, and a count of rows that follows the sessions in place of the endpoints.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_runtime_whose_owner_is_silent_reads_its_one_row_with_no_session() {
    let gate: Arc<Gate> = Arc::default();
    gate.silent.store(true, Ordering::SeqCst);
    let runtime = link_start(link_config(), None, &gate, Custody::Lent).expect("the link starts");
    gate.passed(2);
    let handle = runtime.handle();
    let row = one_row(&handle);
    assert_eq!((row.slot, row.admitted, row.fault), (0, false, None));
    assert_eq!(
        (row.session.activations, row.session.active),
        (0, None),
        "no READY came in: {:?}",
        row.session.state
    );
    assert_eq!(gate.readies.load(Ordering::SeqCst), 0);
    assert_eq!(handle.counters().strangers, 0);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A row holds the turn that changed it. The owner takes no turn until the polling thread waits at the shut gate; then the thread is let through one turn at a time until the client took the owner's READY, as [`taken_between`] reads it, and the row is read directly behind that turn, with no turn between: it reads admitted, active and under the declared shard. The wait ends where the client took a READY and not where a READY's frame came in: a frame that answers an opening the session policy abandoned behind a late turn activates no session, and the client opens again by itself.
///
/// The case rejects a polling side that hands the report its rows where the driver's word reads false in place of true, which writes the READY's row in the idle turn behind it, and one that reads the rows ahead of the turn's polls. It does not reject a word asked ahead of the driver's turn: the turn ahead of the READY's took the CHALLENGE and so set the word. [`a_row_reads_each_change_of_a_silent_owner_s_endpoint_behind_a_turn_that_changed_none`] rejects that.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_row_reads_the_owner_s_ready_directly_behind_the_turn_that_took_it() {
    let gate: Arc<Gate> = Arc::default();
    gate.silent.store(true, Ordering::SeqCst);
    let runtime = link_start(link_config(), None, &gate, Custody::Lent).expect("the link starts");
    gate.passed(2);
    let _shut = gate.stall();
    gate.silent.store(false, Ordering::SeqCst);
    let handle = runtime.handle();
    // The session and not the frame: a READY that came in may answer an opening the session policy abandoned.
    taken_between(&handle, announced(), || gate.step());
    // The polling thread waits at the shut gate behind the turn whose poll took the READY.
    admitted_row(&handle, gate.readies.load(Ordering::SeqCst));
    gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A row holds the turn that changed it, also where the turn ahead of it changed none. Beside an owner that takes no turn the polling thread is held at the shut gate and let through one turn at a time, and behind each turn the row a read of the handle gives equals the driver's row of that turn, which the serving loop notes apart from the turn's report. The case goes on until the row has changed twice directly behind a turn that left it as it stood: beside a silent owner a turn changes the row where an opening ends and where the session policy opens again, and the turns between, which resend a HELLO or wait out the backoff, accept nothing, drop nothing and leave the session's state as they found it, so they set no word. A change behind a turn that changed the row itself is read too and not counted.
///
/// The case rejects a polling side that asks the driver's word ahead of the driver's turn: the turn that changes the row behind a turn that set no word then hands its report no rows, and the read gives the row of the turn before.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_row_reads_each_change_of_a_silent_owner_s_endpoint_behind_a_turn_that_changed_none() {
    let gate: Arc<Gate> = Arc::default();
    gate.silent.store(true, Ordering::SeqCst);
    let runtime = link_start(link_config(), None, &gate, Custody::Lent).expect("the link starts");
    gate.passed(2);
    let _shut = gate.stall();
    let handle = runtime.handle();
    let noted = || handle.peer().expect("a turn of the serving loop finished");
    let began = Instant::now();
    // The driver's row behind the last turn, whether that turn left the row as it found it, and the changes read directly behind such a turn.
    let (mut last, mut kept, mut changes) = (noted(), false, 0);
    while changes < 2 {
        assert!(
            began.elapsed() < PROMPT,
            "the row changes twice behind a turn that changed none: {changes} so far, at {last:?}"
        );
        gate.step();
        let row = noted();
        assert_eq!(
            one_row(&handle),
            row,
            "the row a read gives behind the turn against the driver's row of that turn"
        );
        changes += usize::from(kept && row != last);
        (kept, last) = (row == last, row);
    }
    assert_eq!(gate.readies.load(Ordering::SeqCst), 0);
    gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// Hands the link's owner side `order` and returns once the polling thread's hook carried it out and two passes more went by, so what the order left on the link has reached a turn of the driver.
pub(crate) fn ordered(gate: &Gate, order: Order) {
    *gate.order.lock().unwrap() = Some(order);
    let began = Instant::now();
    while gate.order.lock().unwrap().is_some() {
        let prompt = began.elapsed() < PROMPT;
        assert!(prompt, "the polling thread carries the order out");
        thread::sleep(Duration::from_micros(200));
    }
    gate.passed(2);
}

/// Returns once the driver's transport handed in a READY frame beyond the `heard` it had handed in, and two passes of the polling thread more, so the turn whose poll read that frame has ended. The frame is a READY that came in, which may have activated no session: [`taken`] waits for the session an activating READY left.
fn ready_beyond(gate: &Gate, heard: usize) {
    let began = Instant::now();
    while gate.readies.load(Ordering::SeqCst) <= heard {
        assert!(began.elapsed() < PROMPT, "the next READY comes in");
        thread::sleep(Duration::from_micros(200));
    }
    gate.passed(2);
}

/// The activating READYs the client took so far, as the driver's row of the runtime's one endpoint reads them behind the last finished turn.
fn takings(handle: &Handle) -> u64 {
    handle.peer().map_or(0, |row| row.session.activations)
}

/// [`taken_between`] for a case whose polling thread runs: the wait sleeps between two reads of the row.
fn taken(handle: &Handle, shard: u32) {
    taken_between(handle, shard, || thread::sleep(Duration::from_micros(200)));
}

/// Returns once the client took an activating READY that names `shard`: the driver's row of the runtime's one endpoint, as a finished turn of the serving loop left it, reads an active session under that shard. A session that already stands under `shard` ends the wait at once, so a case waits here for a first session or for another shard than the standing session's. A READY frame the transport handed in may have activated no session: the client drops the READY of an opening it abandoned, as the session policy abandons an opening that is still in flight behind the poll of a turn that comes twice the opening time or more behind the turn that opened, and it opens again by itself one backoff later. Between two reads of the row the wait does `between`: a case whose polling thread runs sleeps there, and a case that holds that thread at the shut gate lets it make one turn. The wait fails the case where [`PROMPT`] passes with no such row.
fn taken_between(handle: &Handle, shard: u32, mut between: impl FnMut()) {
    let began = Instant::now();
    loop {
        let row = handle.peer();
        let active = row.and_then(|row| row.session.active);
        if active.is_some_and(|active| active.shard.get() == shard) {
            return;
        }
        assert!(
            began.elapsed() < PROMPT,
            "the client takes a READY of shard {shard}: its row reads {row:?}"
        );
        between();
    }
}

/// Holds the polling thread, which waits at the shut gate, turn by turn until the driver's transport handed in a READY frame beyond `heard`: behind each turn that sent a HELLO the case keeps the gate shut until the runtime's clock, read behind that turn, is at least `late_us` further. The owner answers a HELLO in the hook behind its turn, so the turn that is held back reads the CHALLENGE, and answers it with a CONFIRM where the opening still stands. The lateness is the case's hold at the gate, apart from the idle wait that the polling thread's loop makes behind a turn where no work waits and its time to wake lies ahead: no hook and no call of the transport sleeps for it.
fn late_behind_each_hello(gate: &Gate, handle: &Handle, heard: usize, late_us: u64) {
    let began = Instant::now();
    while gate.readies.load(Ordering::SeqCst) == heard {
        assert!(
            began.elapsed() < PROMPT,
            "a late turn's CONFIRM draws a READY"
        );
        let sent = gate.hellos.load(Ordering::SeqCst);
        gate.step();
        if gate.hellos.load(Ordering::SeqCst) > sent {
            let until_us = handle.now_us() + late_us;
            while handle.now_us() < until_us {
                thread::sleep(Duration::from_micros(200));
            }
        }
    }
}

/// The declared shard behind two shards its slot does not declare, at the hosted client, whose route table holds two routes: a place for the declared shard, which the driver's build holds, and one spare place. The slot declares the number above the shard that the link's first owner announces, so that owner's READY names an undeclared shard, and the number two above it is declared by no slot either.
///
/// With `holder`, the first owner takes no turn at first, so no session is bound: the client takes a HOLDER of the second undeclared shard, sealed under the owner's key, and then the first owner's READY. Without it, the first owner's READY comes in, that owner ends, and an owner of the second undeclared shard starts, whose READY answers the session the client opens behind a get that passed the faulted owner over. In both the client has then been sent two undeclared shards. The case reads each READY's shard in the endpoint's row and, with `holder`, that no READY came in ahead of the HOLDER; it reads nothing of the route table. That the client hands the table neither shard and drops the HOLDER is held by the driver's cases in `net/driver_tests/owners.rs`. The owner ends and an owner of the declared shard starts; a get that passes the faulted owner over ends `OwnerUnavailable` with no endpoint, and the session behind it brings the READY of the declared shard. A put is then published and a get reads its bytes, each by endpoint 0. A client that turns down the READY of another shard itself, or keeps its shard from the observer, gives the endpoint's row no session of that shard, and the wait for the READY the client took does not end.
///
/// With `late`, the opening behind that last get meets a late turn. The link's client resends an unanswered bootstrap frame up to 4 times, 5,000 microseconds apart, so its opening time is (4 + 1) × 5,000 = 25,000 microseconds, and the session policy abandons an opening that is still in flight twice that, 50,000 microseconds, or more behind the turn that opened. The case holds the polling thread at the gate so that the turn behind the HELLO's comes at least 50,000 microseconds later: that turn reads the owner's CHALLENGE, answers it with a CONFIRM and abandons the opening, and the READY the owner of the declared shard sends for that CONFIRM comes in and activates no session. The client opens again by itself one backoff later, with no request between, and the case, which still holds the polling thread and lets it turn step by step, waits until the client took the READY of an opening of its own: the next one, where no further turn comes late.
///
/// Each wait for an owner's READY ends where the client took it, as [`taken`] reads it, and not where its frame came in.
fn the_declared_shard_behind_two_others_of_the_hosted_client(holder: bool, late: bool) {
    let gate: Arc<Gate> = Arc::default();
    let (declared, other) = (announced() + 1, announced() + 2);
    let mut config = link_config();
    config.slots[0].shard = declared;
    let open_us = config_tests::open_us(&config.clients[0]);
    let unavailable = |read: Completion, heard: usize| {
        assert_eq!(
            (read.outcome(), read.status(), read.endpoint()),
            (Outcome::OwnerUnavailable, None, None),
            "a get behind {heard} READY frames of owners of other shards than the slot declares"
        );
    };
    // A get that passes the faulted owner over: the client opens a session anew one opening time behind it, and the owner that stands then answers with its READY, which names `names`. The wait ends where the client took that READY.
    let passed_over = |handle: &Handle, names: u32| {
        let heard = gate.readies.load(Ordering::SeqCst);
        unavailable(fetched(handle, KEY), heard);
        ready_beyond(&gate, heard);
        taken(handle, names);
    };
    // The same get with the polling thread held at the gate from ahead of its submit until the client took the READY of `names`, and the opening behind the get under a late turn. The premise is read where it happens, with the gate still shut: behind the late turn one READY frame came in and the client took none. The wait runs with the gate shut too, so what it returned on is read ahead of any turn the case did not let through: the client took one READY more than at the stall.
    let passed_over_late = |handle: &Handle, names: u32| {
        assert_eq!(open_us, 25_000, "the opening time of the link's client");
        let shut = gate.stall();
        let (heard, took) = (gate.readies.load(Ordering::SeqCst), takings(handle));
        let ticket = get(handle, KEY);
        let began = Instant::now();
        let read = loop {
            gate.step();
            if let Taken::Done(read) = handle.take(ticket) {
                break read;
            }
            assert!(began.elapsed() < PROMPT, "a turn ends the get");
        };
        unavailable(read, heard);
        late_behind_each_hello(&gate, handle, heard, 2 * open_us);
        let frames = gate.readies.load(Ordering::SeqCst) - heard;
        assert_eq!(
            (frames, takings(handle) - took),
            (1, 0),
            "the premise: behind the late turn one READY frame came in and the client took none"
        );
        taken_between(handle, names, || gate.step());
        assert_eq!(
            takings(handle) - took,
            1,
            "the wait for the READY of shard {names} ended where the client took it"
        );
        drop(shut);
    };
    let runtime = if holder {
        gate.silent.store(true, Ordering::SeqCst);
        let runtime = link_start(config, None, &gate, Custody::Lent).expect("the link starts");
        ordered(&gate, Order::Holder(other));
        let bound = gate.readies.load(Ordering::SeqCst);
        assert_eq!(bound, 0, "a READY came in ahead of the HOLDER");
        gate.silent.store(false, Ordering::SeqCst);
        ready_beyond(&gate, 0);
        taken(&runtime.handle(), announced());
        runtime
    } else {
        let (runtime, _) = link_heard(config, &gate);
        ordered(&gate, Order::Relaunch(other, 1));
        passed_over(&runtime.handle(), other);
        runtime
    };
    let handle = runtime.handle();
    ordered(&gate, Order::Relaunch(declared, 1));
    if late {
        passed_over_late(&handle, declared);
    } else {
        passed_over(&handle, declared);
    }
    let published = put(&handle, KEY, 1, b"declared", 0);
    assert_eq!(
        (published.outcome(), published.endpoint()),
        (Outcome::Published, Some(0)),
        "the put behind the READY of the declared shard"
    );
    drop(published);
    let read = fetched(&handle, KEY);
    assert_eq!(
        (read.outcome(), read.bytes(), read.endpoint()),
        (Outcome::Complete, &b"declared"[..], Some(0))
    );
    drop(read);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_owner_that_announces_two_undeclared_shards_and_then_the_declared_one_serves_the_hosted_client()
 {
    the_declared_shard_behind_two_others_of_the_hosted_client(false, false);
}

#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_holder_of_one_undeclared_shard_and_a_ready_of_another_leave_the_hosted_client_its_declared_route()
 {
    the_declared_shard_behind_two_others_of_the_hosted_client(true, false);
}

/// A late turn inside a handshake, at a hosted client none of whose sessions serves, costs the READY of the opening it abandons and the backoff behind it. Behind a turn that comes at least twice the opening time behind the turn that opened and reads the owner's CHALLENGE, the client answers with a CONFIRM, abandons the opening in that turn and drops the READY that answers the CONFIRM; it opens again by itself one backoff later, with no request between, takes the READY of the declared shard in an opening of its own, the next one where no further turn comes late, and a put is then published by endpoint 0. The case is [`the_declared_shard_behind_two_others_of_the_hosted_client`] with the late turn in the opening that brings the declared shard, and it holds its premise with the polling thread still held at the gate: behind the late turn one READY frame came in and the client took none.
///
/// The case rejects a wait that takes a READY frame the driver's transport handed in for a READY the client took: such a wait ends with the client's count of READYs taken where it stood, which the case reads with the gate still shut. It rejects a client that opens no session again behind an opening it abandoned, whose wait for the READY of the declared shard ends at its bound.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_twice_the_opening_time_late_costs_the_hosted_client_one_ready_and_an_opening_of_its_own_then_serves()
 {
    the_declared_shard_behind_two_others_of_the_hosted_client(false, true);
}

/// A put of one byte over a link whose polling thread does `custody`: the put publishes, every `ReadResponse` buffer of the arena the receive view stands over is out of its pool as a source slot of the runtime's one uploading client, and a get reads the byte back.
fn one_byte_publication(custody: Custody) {
    one_byte_publication_from(SOURCES, custody);
}

/// A put of one byte and its read-back over a link whose arena holds `sources` `ReadResponse` buffers: every one of them is a source slot of the one client while the runtime serves.
fn one_byte_publication_from(sources: u32, custody: Custody) {
    let gate: Arc<Gate> = Arc::default();
    let mut config = link_config();
    let response = |pool: &&mut PoolSpec| pool.kind == PoolKind::ReadResponse;
    let pool = config.dataplane.pools.iter_mut().find(response);
    pool.expect("a read-response pool").count = sources;
    let runtime = link_up_over(config, None, &gate, custody);
    let handle = runtime.handle();
    let published = put(&handle, KEY, 1, b"b", 0);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    gate.passed(1);
    assert_eq!(
        gate.sources.load(Ordering::SeqCst),
        sources as usize,
        "every read-response buffer of the lent arena is a source slot of the one client"
    );
    let read = fetched(&handle, KEY);
    assert_eq!(
        (read.outcome(), read.bytes()),
        (Outcome::Complete, &b"b"[..])
    );
    drop(read);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A put of one byte publishes from a source slot of the arena the receive view stands over: the runtime's one uploading client holds every `ReadResponse` buffer of that arena as a source slot, and no other count names them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_of_one_byte_publishes_from_the_lent_arena_s_read_response_buffers() {
    one_byte_publication(Custody::Lent);
}

/// The control of the refusal of a start with no buffer a put can send from: with one `ReadResponse` buffer of one fragment, a put of one byte lent by the handle ends published and a get reads the byte back.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn one_read_response_buffer_carries_a_put_of_one_byte_and_its_read_back() {
    one_byte_publication_from(1, Custody::Lent);
}

/// The hosted configuration's row on the buffers a put sends from, through the start: an arena with no `ReadResponse` buffer and one whose buffers are shorter than one fragment are each refused as the configuration's, naming the pools, with no stage called and no start spent; buffers of one fragment then start in the same process.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_with_no_buffer_a_put_can_send_from_is_refused_ahead_of_any_stage() {
    let scene = Scripted::new();
    let mut none = config();
    (none.dataplane.pools).retain(|pool| pool.kind != PoolKind::ReadResponse);
    let mut short = config();
    config_tests::resize(&mut short, PoolKind::ReadResponse, FRAGMENT_LEN / 2);
    for (bound, refused) in [("no buffer", none), ("4,096 bytes a buffer", short)] {
        let refused = scene.start(refused, None, None).err();
        let Some(StartError::Config(error)) = refused else {
            panic!("{bound} is refused as a configuration: {refused:?}");
        };
        assert_eq!(error, ConfigError::Sources, "{bound}");
        assert_eq!(error.field(), "dataplane.pools", "{bound}");
        assert_eq!(
            scene.reached.load(Ordering::SeqCst),
            0,
            "{bound}: no stage ran"
        );
    }
    let mut least = config();
    config_tests::resize(&mut least, PoolKind::ReadResponse, FRAGMENT_LEN);
    let runtime = (scene.start(least, None, None)).expect("8,192 bytes a buffer starts");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The hosted configuration's row on a packet buffer's room, through the start, over strides of 8, 16, 32, 64 and 128 KiB. A receive stride of 8 KiB is refused by the endpoint's validator, whose frame it cannot hold, as the port's own predicate also would; one of 128 KiB by the native pool's predicate, whose room an mbuf cannot state; a header stride of 128 KiB by the same predicate. Each is refused as the configuration's, naming the pools, with no stage called and no start spent. The three strides between pass the predicate and the configuration's checks, and the bring-up cases' own stride of 16 KiB then starts in the same process.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_packet_buffer_outside_the_native_pool_s_room_is_refused_ahead_of_any_stage() {
    let scene = Scripted::new();
    let sized = |kind, kib: u32| {
        let mut config = config();
        config_tests::resize(&mut config, kind, kib << 10);
        config
    };
    let (receive, header) = (PoolKind::PacketReceive, PoolKind::PacketHeader);
    let refused = |config: Config| match scene.start(config, None, None).err() {
        Some(StartError::Config(error)) => {
            assert_eq!(error.field(), "dataplane.pools", "{error:?}");
            assert_eq!(scene.reached.load(Ordering::SeqCst), 0, "no stage ran");
            error
        }
        other => panic!("the stride is refused as a configuration: {other:?}"),
    };
    let room = |error| {
        matches!(
            error,
            ConfigError::Endpoint(EndpointConfigError::ReceiveRoom { .. })
        )
    };
    assert!(room(refused(sized(receive, 8))), "8 KiB holds no frame");
    let stated = mbuf_room(receive, 8 << 10).expect("8 KiB has a room an mbuf states");
    assert!(!holds_frame(stated), "the port's predicate refuses it too");
    assert_eq!(
        refused(sized(receive, 128)),
        ConfigError::PacketRoom(receive)
    );
    assert_eq!(refused(sized(header, 128)), ConfigError::PacketRoom(header));
    for kib in [16, 32, 64] {
        let stated = mbuf_room(receive, (kib as usize) << 10);
        assert!(stated.is_some_and(holds_frame), "{kib} KiB");
        let taken = sized(receive, kib).validate();
        assert!(taken.is_ok(), "{kib} KiB: {:?}", taken.err());
    }
    let runtime = (scene.start(sized(receive, 16), None, None)).expect("16 KiB starts");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The control of the source slots' arena: a body that takes its source slots from a foreign arena leaves the lent arena's `ReadResponse` pool whole, and fails the same check. The link copies a source's bytes and so carries them; the native burst refuses a source of another arena than its payload pool's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(
    expected = "every read-response buffer of the lent arena is a source slot of the one client"
)]
fn negative_control_source_slots_of_a_foreign_arena() {
    one_byte_publication(Custody::ForeignSources);
}

/// What `entries_in_use` counts behind a proven stop and the polling thread's join: each ticket not yet read, each completion not yet dropped and each loan, and no request the dropped driver took. Two gets and a put that the driver held undecided at the stop, each with its admission published, which shows that a turn drove it, had their buffers with the polling side, which published no terminal for them. Behind the stop each ticket gives its `Stopped` completion once and then reads `Gone`. The gauge reads four while the three completions stand unread beside a loan, and each entry leaves the count where its completion is taken and dropped, and not while it is held: one with the loan alone, and zero once that is dropped. The control beside it: a get that still waited in its entry at the stop, which no turn drove, reads one, and zero once its completion is taken and dropped.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_joined_handle_counts_occupied_entries_after_driven_requests_stop() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it, so every entry is free.
    gate.passed(8);
    assert_eq!(handle.counters().entries_in_use, 0);
    // The owner takes no further turn, so nothing decides what the driver is given from here on. The gate is shut ahead of the submits and lets eight turns through, so no further turn runs a get's retry ladder out ahead of the stop.
    gate.silent.store(true, Ordering::SeqCst);
    let _held = gate.stall();
    let deadline_us = handle.now_us() + FAR_US;
    let gets = [[0x61; 32], [0x62; 32]].map(|key| get(&handle, key));
    let mut written = handle.lend().expect("an entry is free");
    assert!(written.write(b"driven"));
    let submitted = written.put(KEY, 1, 0, 6, 60_000, 0, deadline_us);
    let put = submitted.expect("the table takes the put").ticket;
    let loan = handle.lend().expect("an entry is free");
    // Eight turns behind the submits, and no more, offer all three to the engine and publish their admissions.
    (0..8).for_each(|_| gate.step());
    let driven = [gets[0], gets[1], put];
    for ticket in driven {
        assert!(
            matches!(handle.take(ticket), Taken::Pending),
            "undecided at the close of admission"
        );
    }
    assert_eq!(handle.counters().entries_in_use, 4);
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped, "a proven stop");
    let mut held = 4;
    assert_eq!(
        handle.counters().entries_in_use,
        held,
        "three unread completions, and the loan"
    );
    for ticket in driven {
        let completion = done(handle.take(ticket));
        assert_eq!(completion.outcome(), Outcome::Stopped);
        assert!(
            completion.admitted_us().is_some(),
            "the premise: a turn drove the request ahead of the stop: {completion:?}"
        );
        assert_eq!(
            handle.counters().entries_in_use,
            held,
            "a taken completion holds its entry until it drops"
        );
        drop(completion);
        held -= 1;
        assert_eq!(
            handle.counters().entries_in_use,
            held,
            "an entry the dropped driver took leaves the count with its completion"
        );
        assert!(matches!(handle.take(ticket), Taken::Gone));
    }
    assert_eq!(handle.counters().entries_in_use, 1, "the loan alone");
    drop(loan);
    assert_eq!(
        handle.counters().entries_in_use,
        0,
        "the service holds nothing, and the gauge counts nothing"
    );
    // The control: a get that waits in its entry at the stop, which no turn drove.
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    gate.passed(8);
    let _shut = gate.stall();
    let queued = get(&handle, KEY);
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped, "a proven stop");
    assert_eq!(handle.counters().entries_in_use, 1);
    let completion = done(handle.take(queued));
    assert_eq!(completion.outcome(), Outcome::Stopped);
    assert_eq!(completion.admitted_us(), None, "no turn drove the get");
    drop(completion);
    assert!(matches!(handle.take(queued), Taken::Gone));
    assert_eq!(
        handle.counters().entries_in_use,
        0,
        "an entry no turn drove is free behind its taken completion"
    );
}

/// A stop while a put that was sent stands unsettled: under `plant`, returns the outcome the put's ticket reads behind the stop, whether its completion names an admission, and the reports the table refused. The gate is shut ahead of the submit and the owner is silent from there on, so the put stays unsettled. The polling thread is stepped until the link has taken a request datagram behind the submit: every earlier get was read to its terminal, so the put is the one request the driver still sends for, and that datagram carries the put's BEGIN. The ticket reads `Pending` while the thread waits at the gate, a second thread calls the stop, and the gate opens once the stop has closed admission. The thread's next turn is then the one that finds admission closed: the engine spends the BEGIN's resend budget in turns of the driver, so the put stays pending from that read to the stop however long the case's own thread takes between the two. Behind the stop the link has taken no PUT CANCEL and no CANCEL from the driver's sends over the runtime's life. The read counts those two kinds with no get pending, where the engine's close has no CANCEL to drain and makes no send: it rejects a stop that sends one of the two for the put it ends, and it is no witness of what the close leaves of an upload's due frame, which is the engine's close of every upload as it stands. Under `Custody::Unproven` the stop's release shows no proven stop, and the stop contains the runtime.
fn stopped_put(plant: Option<Plant>, custody: Custody) -> (Outcome, bool, u64) {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(plant, &gate, custody);
    let handle = runtime.handle();
    assert_eq!(fetched(&handle, KEY).outcome(), Outcome::Missing);
    let _shut = gate.stall();
    gate.silent.store(true, Ordering::SeqCst);
    let requests = || gate.requests.load(Ordering::SeqCst);
    let asked = requests();
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"unsettled"));
    let deadline_us = handle.now_us() + FAR_US;
    let submitted = lent.put(KEY, 1, 0, 9, 60_000, 0, deadline_us);
    let ticket = submitted.expect("the table takes the put").ticket;
    // Each step is one poll of the driver. The turn behind the submit offers the put to the engine, whose BEGIN leaves in that turn's poll or the next.
    let mut steps = 0;
    while requests() == asked {
        assert!(steps < 8, "the link takes the put's BEGIN");
        gate.step();
        steps += 1;
    }
    assert!(matches!(handle.take(ticket), Taken::Pending));
    let ended = match custody {
        Custody::Unproven => Outcome::Contained,
        _ => Outcome::Stopped,
    };
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, ended);
    let closing = [&gate.cancels, &gate.put_cancels].map(|count| count.load(Ordering::SeqCst));
    assert_eq!(
        closing,
        [0, 0],
        "the CANCEL and the PUT CANCEL frames the link took"
    );
    let completion = done(handle.take(ticket));
    let admitted = completion.admitted_us().is_some();
    (completion.outcome(), admitted, handle.refused_reports())
}

/// The stop's clause of `b-unsettled-put-stays-unknown`: a sent put the stop ends reads `Stopped`, which says it may be published, with its admission known.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_sent_put_ended_by_the_stop_reads_stopped_as_possibly_published() {
    let (outcome, admitted, refused) = stopped_put(None, Custody::Lent);
    assert_eq!(
        outcome,
        Outcome::Stopped,
        "a sent put ended {outcome:?} at the stop"
    );
    assert!(
        admitted,
        "the turn that admitted the put published its admission"
    );
    assert_eq!(refused, 0);
}

/// The control of the stop's clause: a stop that ends the puts it holds `NotStarted` fails the same check.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a sent put ended NotStarted at the stop")]
fn negative_control_a_stop_that_ends_a_sent_put_not_started() {
    let (outcome, _, _) = stopped_put(Some(Plant::StopNotStarted), Custody::Lent);
    assert_eq!(
        outcome,
        Outcome::Stopped,
        "a sent put ended {outcome:?} at the stop"
    );
}

/// Behind a containment the link stays lost through the stop, and the port takes no frame. Over the native transport on a mock port a reset stands pending from the start, so the service behind the first turn runs a recovery ahead of the client's first send: the opening frame falls due in the second turn. Under a watch whose deadline is zero the recovery's watchdog expires at its first check and asks its supervisor. That supervisor is the burst's cases' bare double and not the shell's: it returns and contains no table, so the turns go on behind it, where a start's own supervisor tells the containment first, behind which no turn of the driver runs, and then holds the thread or waits for its controller. The link reads lost behind the body's return, as it stood at the close, and the port took no frame, under a body stopped directly behind the recovery's turn and under one stopped three turns later, whose polls offer the opening frame to the lost link. The premise: with no reset pending, those four turns bring the port that frame. The control is a recovery whose stop of the port is not proven and whose watchdog asked nothing: its link is lost as well, and its port took no frame. Each run reads the last stage its recovery began beside the ask: none under the expired watch, which is found expired ahead of the first stage, and the stop under the control, so a watch that could not arm, which begins no stage and asks nothing, fails the control. The engine holds no get over a mock port, so the close itself offers the lost link no frame and the case is no witness of the close: a body that dropped its driver unclosed passes it. That a send on a link that is not up is closed before it reaches the port is the burst's own, which `a_watchdog_that_cannot_arm_refuses_recovery_before_any_device_call` holds.
///
/// The case rejects a recovery whose watchdog asked to contain and which leaves the link up for the turns behind it: its port takes the opening frame.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_behind_a_containment_finds_its_link_lost_and_the_port_takes_no_frame() {
    let stopped = |port: fn(&mut MockPort), watch: RecoveryWatch, turns: u32| {
        let step = |_: &Counted, _: &Handle, turn: u32| turn < turns;
        let (link, report) = over_watched_mock_port(SIX, port, watch, |_| {}, step);
        let asked = (report.episode.containment_requested, report.episode.reached);
        (link, asked, report.sent)
    };
    let (up, _, sent) = stopped(|_| {}, mock::watch(), 4);
    assert!(
        up == Link::Up && sent > 0,
        "the premise: four turns on a link that is up bring the port the opening frame"
    );
    let expired = || RecoveryWatch::new(Duration::ZERO, Arc::<Containment>::default());
    let pending = |port: &mut MockPort| port.reset = true;
    for turns in [1, 4] {
        assert_eq!(
            stopped(pending, expired(), turns),
            (Link::Lost, (true, None), 0),
            "a stop {turns} turns in, behind a recovery whose watchdog asked to contain"
        );
    }
    let unproven = |port: &mut MockPort| {
        port.reset = true;
        port.proven_stops = 0;
    };
    assert_eq!(
        stopped(unproven, mock::watch(), 4),
        (Link::Lost, (false, Some(RecoveryStage::Stop)), 0),
        "the control: a link lost with nothing asked of the watchdog"
    );
}

/// For a sent put, `Outcome::Contained` preserves the admission timestamp and leaves publication uncertain.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_sent_put_ended_by_a_containment_reads_contained_as_possibly_published() {
    let (outcome, admitted, refused) = stopped_put(None, Custody::Unproven);
    assert_eq!(
        outcome,
        Outcome::Contained,
        "a sent put ended {outcome:?} at the containment"
    );
    assert!(
        admitted,
        "the turn that admitted the put published its admission"
    );
    assert_eq!(refused, 0);
}

/// `Plant::StopNotStarted` makes the sent put report `NotStarted` even though `runtime.stop()` reports `Outcome::Contained`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a sent put ended NotStarted at the containment")]
fn negative_control_a_containment_that_ends_a_sent_put_not_started() {
    let (outcome, _, _) = stopped_put(Some(Plant::StopNotStarted), Custody::Unproven);
    assert_eq!(
        outcome,
        Outcome::Contained,
        "a sent put ended {outcome:?} at the containment"
    );
}

/// A put of twenty fragments that the engine admitted and the stop ended, with the owner silent from ahead of its BEGIN, or, where `granted`, only once the link took a PUT DATA frame of the put behind the owner's grant: the outcome and whether the completion names an admission, as the put's ticket reads them behind the stop, and the PUT DATA frames the link took from the driver. The link carried no other put, so each such frame is this put's.
fn stopped_upload(granted: bool) -> (Outcome, bool, u64) {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it.
    gate.passed(8);
    let _shut = gate.stall();
    gate.silent.store(!granted, Ordering::SeqCst);
    let object = vec![0xB7; 20 * FRAGMENT_LEN as usize];
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(&object), "the object fits the body's cap");
    let deadline_us = handle.now_us() + FAR_US;
    let submitted = lent.put(KEY, 1, 0, object.len() as u32, 60_000, 0, deadline_us);
    let ticket = submitted.expect("the table takes the put").ticket;
    let carried = || gate.put_data.load(Ordering::SeqCst);
    // Each step is one poll of the driver and, unless the owner is silent, one turn of the owner behind it. Behind a grant the steps end with the first turn whose send the link took a PUT DATA frame of.
    let mut steps = 0;
    while if granted { carried() == 0 } else { steps < 8 } {
        assert!(steps < 64, "the owner's grant brings the put's fragments");
        gate.step();
        steps += 1;
    }
    // From here on nothing of the owner's settles the put.
    gate.silent.store(true, Ordering::SeqCst);
    gate.step();
    assert!(matches!(handle.take(ticket), Taken::Pending));
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped, "a proven stop");
    let completion = done(handle.take(ticket));
    let admitted = completion.admitted_us().is_some();
    (completion.outcome(), admitted, carried())
}

/// A stopped put that names its admission does not witness that a byte of its payload left. Two puts of one object are each admitted by the engine and ended by the stop, and each reads `Stopped` with its admission. The first stands ahead of its BEGIN's answer, the owner silent throughout, and the link took no PUT DATA frame of it. The second stands behind the owner's grant, and the link took PUT DATA frames of it. So a PUT DATA frame the link took is the witness of a payload send, and the admission alone is none. A driver that copies a put's fragments into its source slots and sends none of them fails the second put's premise.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_admitted_stopped_put_does_not_witness_a_payload_send() {
    let (outcome, admitted, carried) = stopped_upload(false);
    assert_eq!((outcome, admitted), (Outcome::Stopped, true));
    assert_eq!(carried, 0, "no fragment left ahead of a grant");
    let (outcome, admitted, carried) = stopped_upload(true);
    assert_eq!((outcome, admitted), (Outcome::Stopped, true));
    assert!(
        carried > 0,
        "the premise: the link took a PUT DATA frame of the put"
    );
}

/// The fragments of the object a stopped get's history asks for, and the owner's replies to that get by kind and index.
const FRAGMENTS: u32 = 3;
const DATA: [(Kind, u32); FRAGMENTS as usize] = [(Kind::Data, 0), (Kind::Data, 1), (Kind::Data, 2)];

/// One history of a get the stop finds pending: the replies its cut withholds, the replies that must have crossed and been withheld for the cut to count as made, and the received fragments the engine then holds.
struct History {
    withholds: fn(Kind, u32) -> bool,
    crossed: &'static [(Kind, u32)],
    withheld: &'static [(Kind, u32)],
    held: u32,
}

/// The history of a get stopped in a middle gap: the second fragment is withheld, so the third waits out of order in the engine, which holds its one data lease.
const MIDDLE_GAP: History = History {
    withholds: |kind, index| kind == Kind::Data && index == 1,
    crossed: &[DATA[0], DATA[2]],
    withheld: &[DATA[1]],
    held: 1,
};

/// Runs one history under `plant`: a get of a stored object of three fragments over the link, cut as the history says, and a stop that finds it pending. The premise is asserted first: the link passed and withheld exactly the history's replies, and the get has no terminal ahead of the stop; a history that misses its cut fails there and is no witness. The stop's return is waited for within [`PROMPT`] of the gate's opening, and a stop still out at that bound fails the case with the count of the sends the driver's transport failed. Then the data leases of the receive view at the last finished turn are the history's count, the stop is proven, the ticket reads `Stopped` with no object, and behind the body's return the view counts no data lease, which is asserted first and under a message of its own, and the release board, read through a fetch core, counts no reserved box. Last, the stop's close: the body closed its driver once, behind its last turn and ahead of its return, which stands ahead of every release stage, so the link took one CANCEL frame from the driver's sends over the runtime's life. The scene holds one get, so that frame is read as the pending get's; the read is a count by kind, and the request, the key and the status a CANCEL carries are the engine's own and no part of it. Where `fails`, the driver's transport fails each call from the last finished turn on: the link took no CANCEL, and the transport failed one send, the close's, and no receive.
fn stopped_get(history: &History, plant: Option<Plant>, fails: bool) {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(plant, &gate, Custody::Lent);
    let handle = runtime.handle();
    let object = vec![0xD7; (FRAGMENTS * FRAGMENT_LEN) as usize];
    let published = put(&handle, KEY, 1, &object, 0);
    assert_eq!(published.outcome(), Outcome::Published);
    drop(published);
    gate.passed(8);
    let _shut = gate.stall();
    gate.cut(history.withholds);
    let ticket = get(&handle, KEY);
    let expected = (history.crossed.to_vec(), history.withheld.to_vec());
    let mut steps = 0;
    while gate.noted() != expected {
        assert!(
            steps < 64,
            "the premise: the link notes the history's replies, and noted {:?}",
            gate.noted()
        );
        gate.step();
        steps += 1;
    }
    gate.step();
    assert_eq!(
        gate.noted(),
        expected,
        "the premise: the link passed and withheld the history's replies and no other"
    );
    assert!(
        matches!(handle.take(ticket), Taken::Pending),
        "the premise: the get has no terminal ahead of the stop"
    );
    gate.failing.store(fails, Ordering::SeqCst);
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    assert_eq!(
        handle.leases_held(),
        history.held,
        "the data leases of the receive view at the last finished turn"
    );
    assert_eq!(report.outcome, Outcome::Stopped, "a proven stop");
    let completion = done(handle.take(ticket));
    assert_eq!(completion.outcome(), Outcome::Stopped);
    let object = (
        completion.bytes().len(),
        completion.metadata_len(),
        completion.body_len(),
        completion.allocation(),
    );
    assert_eq!(object, (0, 0, 0, None), "a stopped get carries no object");
    let left = (handle.left_behind()).expect("the body returned and noted what it left behind");
    // The data leases stand first and alone: a body that keeps its driver keeps the release board with it, which then reads as absent, so a check of the two counts together fails on the board whatever the view counts.
    assert_eq!(
        left.data_leases, 0,
        "the receive view counts no data lease after body return before pool release"
    );
    assert_eq!(
        left.reserved,
        Some(0),
        "the release board is read and counts no reserved box after body return before pool release"
    );
    let closing = (
        gate.cancels.load(Ordering::SeqCst),
        gate.failed_sends.load(Ordering::SeqCst),
        gate.failed_receives.load(Ordering::SeqCst),
    );
    let offered = if fails { (0, 1, 0) } else { (1, 0, 0) };
    assert_eq!(
        closing, offered,
        "the CANCELs the link took, and the sends and the receives the transport failed"
    );
}

/// A get stopped in a middle gap: the second fragment is withheld, so the third waits out of order in the engine, and the receive view holds one data lease at the last finished turn. The stop's close of the driver returns it: nothing is left behind the body's return.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stopped_get_in_a_middle_gap_holds_one_data_lease_and_leaves_none_behind_the_body_s_return() {
    stopped_get(&MIDDLE_GAP, None, false);
}

/// Withholding DATA[0] keeps DATA[1] and DATA[2] buffered in the engine. The receive view holds their two leases at the last completed turn; the stop's close of the driver returns both before the body returns.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stopped_get_behind_a_gap_at_its_first_fragment_holds_two_data_leases_and_leaves_none_behind_the_body_s_return()
 {
    let history = History {
        withholds: |kind, index| kind == Kind::Data && index == 0,
        crossed: &[DATA[1], DATA[2]],
        withheld: &[DATA[0]],
        held: 2,
    };
    stopped_get(&history, None, false);
}

/// With DATA[2] withheld, the receive view holds zero data leases at the last completed turn and when the body returns.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stopped_get_whose_last_fragment_is_withheld_holds_no_data_lease_and_leaves_none_behind_the_body_s_return()
 {
    let history = History {
        withholds: |kind, index| kind == Kind::Data && index == 2,
        crossed: &[DATA[0], DATA[1]],
        withheld: &[DATA[2]],
        held: 0,
    };
    stopped_get(&history, None, false);
}

/// A get stopped with nothing received: every reply is withheld, and the receive view holds no data lease at the last finished turn nor behind the body's return.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stopped_get_that_received_nothing_holds_no_data_lease_and_leaves_none_behind_the_body_s_return()
 {
    let history = History {
        withholds: |_, _| true,
        crossed: &[],
        withheld: &DATA,
        held: 0,
    };
    stopped_get(&history, None, false);
}

/// The control of the return check: the middle gap's history under a body that returns without running its driver's destructor. The fragment the engine held stays out, and the check of the data leases behind the body's return fails by itself, on its own message.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(
    expected = "the receive view counts no data lease after body return before pool release"
)]
fn negative_control_a_body_that_keeps_its_driver_leaves_a_data_lease_behind_its_return() {
    stopped_get(&MIDDLE_GAP, Some(Plant::DriverKept), false);
}

/// A transport that fails the close's send delays neither the stop's proof nor a release: the middle gap's history over a transport that fails each call from the last finished turn on. The close offers the get's CANCEL once, the transport fails that send, and the link takes no CANCEL. The stop is proven all the same, the ticket reads `Stopped`, and the lease the engine held is returned: behind the body's return the view counts no data lease and the release board no reserved box, as behind a stop with nothing pending.
///
/// The case rejects a close that offers a failed CANCEL again, one that makes a receive call, and one that keeps what the engine held for the get where its send fails.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_whose_transport_fails_the_close_s_send_is_proven_and_leaves_nothing_behind() {
    stopped_get(&MIDDLE_GAP, None, true);
}

/// The control of the stop's close: the middle gap's history under a body that drops its driver with no closing call. The link takes no CANCEL, and the check of the stop's close fails by itself, on its own message.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the CANCELs the link took")]
fn negative_control_a_body_that_drops_its_driver_unclosed_hands_the_link_no_cancel() {
    stopped_get(&MIDDLE_GAP, Some(Plant::Unclosed), false);
}

/// A miss over the link under `plant`. The gets that wait for the session are read by their outcome alone, so a planted defect that stands from the start decides nothing there; the get of `KEY` is then read as `Missing` with an admission, and only then are its completion's instants judged by [`in_order`].
fn timed_miss(plant: Option<Plant>) {
    let gate = Arc::default();
    let started = link_start(link_config(), plant, &gate, Custody::Lent);
    let runtime = started.expect("the link starts");
    let handle = runtime.handle();
    session_opens(&handle, |handle, key| waited(handle, key).0);
    let (missed, attempted_us, deadline_us) = waited(&handle, KEY);
    assert_eq!(missed.outcome(), Outcome::Missing);
    assert!(
        missed.admitted_us().is_some(),
        "the engine admitted the get"
    );
    in_order(&missed, attempted_us, deadline_us);
    drop(missed);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The shell's clause of `b-every-request-ends-once`: a completion the driver decided holds the contract's order of instants, each a reading of the clock and none the deadline copied. The get's deadline stands a minute out, so each instant stands before it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_completion_s_instants_hold_the_contract_s_order_and_none_is_the_deadline() {
    timed_miss(None);
}

/// The control of the shell's clause: a completion stamped with its deadline fails the same check.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "an instant of a completion is its deadline")]
fn negative_control_a_completion_stamped_with_its_deadline() {
    timed_miss(Some(Plant::DeadlineStamped));
}

/// What [`keyed_get_until`] read of its one get, behind the turns that follow the get's end and ahead of the runtime's stop.
struct Keyed {
    /// The get's ticket, whose entry and generation are its start's key.
    ticket: Ticket,
    outcome: Outcome,
    /// The count of refused reports, a start the table would not take back among them, and each report that stood in the polling thread's list behind a publication, noted whatever that count says, in the list's order, by its variant and the whole key it was made under ([`Runtime::refused_as`]). A right table leaves the reports it handed back there and no other, so the count of a publication's refusals is the length of what it left.
    refused: (u64, Vec<(&'static str, Started)>),
    /// The starts the table took back from the polling side.
    returned: u64,
    /// The entries the table counted in use, read with the two counts above.
    in_use: u64,
}

/// The tickets of gets of [`KEY`] submitted until the table answers `Busy`: one for each entry on the table's list of free ones. AN ENTRY OUT OF USE IS ONE THAT TAKES A REQUEST: the table counts its entries in use and lists its free ones apart, so a case that says an entry is free, or that one stays occupied, asks the list here. The polling thread stands at the shut gate, so the gets stay queued and end with the runtime's stop.
fn refilled(handle: &Handle) -> Vec<Ticket> {
    let deadline_us = handle.now_us() + FAR_US;
    let asked = 0..=link_config().entries;
    let taken = asked.map_while(|_| match handle.get(KEY, 0, deadline_us) {
        Ok(submitted) => Some(submitted.ticket),
        Err(refused) => {
            assert_eq!(refused.cause, Refusal::Busy);
            None
        }
    });
    taken.collect()
}

/// One get over the link under `plant`, read as [`keyed_get_until`] states: without a plant behind no refused report, and under one behind the two reports the table refuses.
fn keyed_get(plant: Option<Plant>) -> Keyed {
    keyed_get_until(plant, if plant.is_some() { 2 } else { 0 })
}

/// One get over the link under `plant`, read behind `refusals` refused reports. The runtime is stopped behind the read, whether the read failed or not ([`probed`]).
///
/// Two bounds stand over the get, and neither is the other's. The deadline's distance is [`FAR_US`], on the held clock: the gate is shut and the clock held first, the deadline is formed on that held reading, and the submit samples its attempt at the same reading, at its entry and ahead of the lock. The table judges a deadline against that sample, so no stall of the host has the get refused `Invalid`, and none brings its deadline nearer: the held clock moves by the case's turns and by its one move past the deadline alone. The progress bound is [`PROMPT`], on the host's clock: a wait on the polling thread that passes it, for a turn, for a refused report or for the stop, fails the case there, and so does the waiter's return below. ONE BOUND A GROUP: the wait for the refused reports, the wait for the free entry and each group of turns stand under one reading of the host's clock each, asked also where the wait has succeeded, so a group of turns that each stay inside the bound and together pass it fails.
///
/// With no report to refuse, the get is read through a waiter parked on its entry ([`Held::waited`]). A WAITER IS PARKED WHERE THE TERMINAL IS PUBLISHED: the polling thread's first turn behind the submission waits until that caller is parked, so the publication of the driver's terminal finds a parked caller and owes it a wake, and the waiter's return is held to [`PROMPT`] from outside its thread. A terminal whose publication woke no waiter leaves it parked to the get's deadline, [`FAR_US`] of the host's clock behind its park and so past that bound, whatever the host stalled ahead of the park. Behind the completion's drop the entry is free again inside the same bound, with the runtime still serving: the polling side reported the retirement and the table took it, which the stop's discharge would hide; the case then asks the table for that entry again ([`refilled`]). With one or more, the get can end at its deadline alone, and [`expired_behind`] reads it there, on the same held clock.
///
/// THE DROP, THEN FOUR TURNS, THEN THE COUNTS: the get's completion goes back to the table first, with the clock still held; the polling thread then makes four turns, behind the deadline where the get ended there, each at a later reading and the four under one bound ([`Held::turns`]); and the counts are read behind those. So a report the polling side makes behind the get's end, or behind the return of its completion, stands in them: the retirement that follows the driver's terminal, which a right table takes, and a report of a get whose ticket is taken, whose completion is returned or whose deadline has passed, which a right polling side does not make. A report of that kind that the table took is in no count of refusals: it shows in the entry, which a refused get's debt keeps occupied and off the list of free ones.
fn keyed_get_until(plant: Option<Plant>, refusals: u64) -> Keyed {
    keyed_get_read(plant, refusals, Wait::Parked)
}

/// How [`keyed_get_read`] waits for a get of which no report is refused.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Through a waiter parked ahead of the terminal's publication ([`Held::waited`]).
    Parked,
    /// On the case's own thread, in a wait entered with the terminal standing.
    Standing,
}

/// [`keyed_get_until`], with the wait of a get of which no report is refused named by `wait`. A TERMINAL THAT STANDS WHERE THE WAIT BEGINS is the road of [`Wait::Standing`], which a parked waiter never takes: the case turns the polling thread until the entry's mark names the request no more, which the publication of its terminal writes, and only then waits, on its own thread. That wait reads the terminal at its first look; one that parked first would come back at the get's deadline, [`FAR_US`] of the host's clock on, past the progress bound the case reads behind it.
fn keyed_get_read(plant: Option<Plant>, refusals: u64, wait: Wait) -> Keyed {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_start(link_config(), plant, &gate, Custody::Lent).expect("the link starts");
    let (keyed, report) = probed(runtime, &gate, |runtime| {
        let handle = runtime.handle();
        // THE STALL COMES FIRST: the gate is shut and the clock held ahead of the read that forms the deadline.
        let held = gate.held(&handle);
        let deadline_us = handle.now_us() + FAR_US;
        let submitted = handle.get(KEY, 0, deadline_us);
        let ticket = submitted.expect("the table takes the get").ticket;
        let (outcome, offered) = if refusals == 0 {
            let began = Instant::now();
            let outcome = match wait {
                Wait::Parked => held.waited(&handle, ticket).outcome(),
                Wait::Standing => {
                    while handle.marked(ticket) {
                        assert!(
                            began.elapsed() < PROMPT,
                            "the driver's terminal is published"
                        );
                        held.turn();
                    }
                    let outcome = done(handle.wait(ticket)).outcome();
                    assert!(
                        began.elapsed() < PROMPT,
                        "a wait for a terminal that stands returns with no park"
                    );
                    outcome
                }
            };
            while handle.counters().entries_in_use != 0 {
                assert!(
                    began.elapsed() < PROMPT,
                    "the retirement behind the terminal frees the get's entry"
                );
                held.turn();
            }
            assert!(
                began.elapsed() < PROMPT,
                "the entry was read free inside the progress bound"
            );
            (outcome, None)
        } else {
            let (expired, offered) = expired_behind(runtime, &held, ticket, deadline_us, refusals);
            let outcome = expired.outcome();
            // THE DROP, THEN THE TURNS: the completion goes back to the table with the clock still held, and the four turns follow that return.
            drop(expired);
            (outcome, Some(offered))
        };
        // The polling side reports what it still holds of the get within a few turns of the get's end.
        held.turns(4);
        // NO OFFER BEHIND THE REFUSED ONES: what the polling side has offered the table is what it had offered where the refused reports stood.
        if let Some(offered) = offered {
            assert_eq!(
                runtime.offered(),
                offered,
                "behind its refused reports the polling side offers the table nothing of the get"
            );
        }
        let keyed = Keyed {
            ticket,
            outcome,
            refused: (runtime.refused_reports(), runtime.refused_as()),
            returned: runtime.returned_starts(),
            in_use: handle.counters().entries_in_use,
        };
        // The list of free entries agrees with the count, and it holds the get's own entry where no report was refused and not where one was.
        let again = refilled(&handle);
        assert_eq!(
            again.len() as u64 + keyed.in_use,
            u64::from(link_config().entries),
            "each entry the table counts out of use takes a request: {again:?}"
        );
        let named = again.iter().find(|again| again.entry == ticket.entry);
        let freed = Ticket {
            entry: ticket.entry,
            generation: ticket.generation + 1,
        };
        let expected = (refusals == 0).then_some(&freed);
        assert_eq!(
            named, expected,
            "the get's entry takes a request again, at its next generation, only where the polling side owes it nothing"
        );
        keyed
    });
    assert_eq!(report.outcome, Outcome::Stopped);
    keyed
}

/// The completion of `ticket`'s get, read behind the `refusals` reports that the table refuses of it, on the clock `held`, which its caller holds from ahead of the read that formed the deadline `deadline_us`, [`FAR_US`] behind that held reading. [`PROMPT`] bounds each wait, as [`keyed_get_until`] states.
///
/// The polling side's reports come first: the case turns the polling thread on the held clock until the count of the refused ones stands. Behind four further turns the ticket still reads `Pending`, which a take answers from its entry's mark. Those turns stand at readings far below the deadline: a turn moves the clock no further than the polling thread asked to wait, which is its idle period at most. The case then moves the clock one microsecond past the deadline with the polling thread at the shut gate ([`Held::at`]), and one take reads the expiry there. So the clock reaches the deadline by the case's own move alone, whatever the host stalls. The call takes and does not wait, so a table that does not end the get there fails the case by name. The expiry's stamp is the held reading, so that take wrote it: a get that a refused report had ended under a mark left standing reads `Pending` above and carries an earlier stamp here.
///
/// The completion comes back in the caller's hand with the polling thread still at the gate: no turn stands between the take and the caller's drop of it. The clock stays the gate's through the stop.
///
/// NO REFUSED REPORT MOVED THE DEADLINE: ahead of the move a wait is entered below the deadline, on a thread of its own, and it parks. The take beside it answers `Pending` from the entry's mark and asks the table nothing; a wait asks the table, and one that found the deadline at or below the held reading would write the expiry there and return. The take past the deadline then removes the terminal it wrote and wakes that waiter, which reads `Gone`.
///
/// THE CASE'S TAKE IS THE ONE THAT CAN END THE GET: the waiter's thread reads a copy of the held reading, made where the thread is spawned, and the case's move does not reach that copy. The timer may hand a wait back with no signal, and the wait then asks the table again at its thread's reading. A waiter that read the moved clock there, between the move and the take, would write the expiry and take it, and the case's take would read `Gone` over a right table. At its copy it reads `Pending` again, whenever it comes back, and parks again. The polling thread stands at the shut gate and the stop has not begun, so from the park to the take no thread but the case's ends the get. Behind the take the waiter reads `Gone` at any reading.
///
/// The second value is what the polling side had offered the table where the refused reports stood ([`Runtime::offered`]): each report of a publication and each start handed back, taken or refused. A caller holds the polling side to that count behind its turns, so an offer made again, which the table takes or which is refused and counted nowhere, fails the case.
fn expired_behind(
    runtime: &Runtime,
    held: &Held<'_>,
    ticket: Ticket,
    deadline_us: u64,
    refusals: u64,
) -> (Completion, u64) {
    let handle = runtime.handle();
    let began = Instant::now();
    while runtime.refused_reports() < refusals {
        assert!(began.elapsed() < PROMPT, "the polling side reports");
        held.turn();
    }
    assert!(
        began.elapsed() < PROMPT,
        "the polling side reported inside the progress bound"
    );
    let offered = runtime.offered();
    held.turns(4);
    let ahead = handle.take(ticket);
    assert!(
        matches!(ahead, Taken::Pending),
        "no refused report ended the get: {ahead:?}"
    );
    let (waiting, clock) = (handle.clone(), Arc::new(AtomicU64::new(handle.now_us())));
    let waiter = thread::spawn(move || {
        super::lock::SHARED_US.set(Some(clock));
        waiting.wait(ticket)
    });
    let began = Instant::now();
    while handle.parked_on(ticket.entry) == 0 && !waiter.is_finished() {
        assert!(began.elapsed() < PROMPT, "the wait parks or returns");
        thread::sleep(Duration::from_micros(50));
    }
    assert!(
        !waiter.is_finished(),
        "a wait below the get's deadline parks: no refused report moved that deadline"
    );
    held.at(deadline_us + 1);
    let expired = done(handle.take(ticket));
    assert_eq!(
        expired.decided_us(),
        deadline_us + 1,
        "the take at the held reading wrote the expiry and stamped it with that reading: {expired:?}"
    );
    while !waiter.is_finished() {
        assert!(
            began.elapsed() < PROMPT,
            "the take that removed the terminal woke the parked waiter"
        );
        thread::sleep(Duration::from_micros(50));
    }
    let gone = waiter.join().expect("the waiter returns");
    assert!(
        matches!(gone, Taken::Gone),
        "the waiter reads that the terminal was taken: {gone:?}"
    );
    (expired, offered)
}

/// A start the driver does not take goes back to the table under its key and waits in its entry again: the next turn offers it, the driver takes it, and the get reads the driver's own terminal. The table took one start back and refused nothing.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_the_driver_does_not_take_goes_back_to_its_entry_and_is_taken_by_a_later_turn() {
    let taken = keyed_get_until(Some(Plant::Untaken), 0);
    assert_ne!(
        taken.outcome,
        Outcome::Expired,
        "the driver's terminal reached the ticket"
    );
    assert_eq!((taken.refused, taken.returned), ((0, Vec::new()), 1));
    // The unplanted get is the one get of these cases that waits with its terminal standing.
    let unplanted = keyed_get_read(None, 0, Wait::Standing).returned;
    assert_eq!(unplanted, 0, "a driver that takes each start returns none");
}

/// A start the driver does not take and the table refuses to take back, here for a key of no request, is counted with the refused reports and panics nothing: the get ends at its own deadline. The one count is that start's: the table handed no report back from a publication.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_returned_start_the_table_refuses_is_counted_and_ends_at_its_deadline() {
    let lost = keyed_get_until(Some(Plant::UntakenStale), 1);
    assert_eq!(lost.outcome, Outcome::Expired);
    assert_eq!((lost.refused, lost.returned), ((1, Vec::new()), 0));
    assert_eq!(
        lost.in_use, 1,
        "the entry of the start the table refused stays occupied"
    );
}

/// THE POLLING THREAD PASSES THE DEADLINE WITH THE TICKET PENDING, on the host's clock, which it reads to the case's end: a start the table refused to take back is offered no second time there. The cases that hold the clock take the expiry first and turn the polling thread behind it, so a polling side that made the refused return again only where its deadline comes with the request still pending passes them; here the deadline stands near, the polling thread comes to it by itself, four of its passes follow with the ticket untaken, and the lock has been offered the one start and nothing more. The take behind them writes the expiry at its own reading, past the deadline.
///
/// A HOST TOO SLOW FOR THE DISTANCE: where no turn reached the get ahead of its deadline, the table ended it unstarted and the plant, which stands until a start is refused, still stands; the case takes that expiry and asks again at twice the distance. A submit whose own sample stands at or past the deadline is refused `Invalid` and is asked again the same way.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_returned_start_the_table_refuses_is_offered_no_second_time_where_the_polling_thread_passes_its_deadline()
 {
    let gate: Arc<Gate> = Arc::default();
    let planted = Some(Plant::UntakenStale);
    let runtime = link_start(link_config(), planted, &gate, Custody::Lent);
    let runtime = runtime.expect("the link starts");
    let ((), report) = probed(runtime, &gate, |runtime| {
        let handle = runtime.handle();
        let mut near_us = 50_000;
        let (lost, deadline_us) = loop {
            assert!(
                near_us < FAR_US,
                "a turn reaches a get ahead of a deadline of the host's clock"
            );
            let deadline_us = handle.now_us() + near_us;
            near_us *= 2;
            let lost = match handle.get(KEY, 0, deadline_us) {
                Ok(submitted) => submitted.ticket,
                Err(refused) => {
                    assert_eq!(refused.cause, Refusal::Invalid);
                    continue;
                }
            };
            let began = Instant::now();
            while handle.now_us() <= deadline_us {
                assert!(began.elapsed() < PROMPT, "the host's clock runs");
                thread::sleep(Duration::from_micros(200));
            }
            // Four passes behind the deadline: each turn that began ahead of it has ended, and the polling thread has turned past it.
            gate.passed(4);
            if runtime.refused_reports() == 1 {
                break (lost, deadline_us);
            }
            let unstarted = done(handle.take(lost));
            assert_eq!(unstarted.outcome(), Outcome::Expired);
            assert_eq!(runtime.offered(), 0, "a get that never started");
        };
        assert_eq!(
            (runtime.offered(), runtime.returned_starts()),
            (1, 0),
            "the one start the table refused to take back, and no offer where its deadline came"
        );
        let expired = done(handle.take(lost));
        assert_eq!(expired.outcome(), Outcome::Expired);
        assert!(expired.decided_us() > deadline_us, "{expired:?}");
        assert_eq!(expired.decided_us(), expired.end_us());
        drop(expired);
        gate.passed(4);
        assert_eq!((runtime.refused_reports(), runtime.offered()), (1, 1));
        assert_eq!(
            handle.counters().entries_in_use,
            1,
            "the entry of the start the table refused stays occupied"
        );
    });
    assert_eq!(report.outcome, Outcome::Stopped);
}

/// A REFUSED REPORT ENDS WITH ITS TURN, by what it costs: a start the table would not take back is counted once and dropped, its get reads the table's own `Expired` at its deadline, stamped with the reading of the take that wrote it, and its entry stays occupied behind the taken and dropped completion. The runtime serves on, on the clock the case holds from ahead of the lost get's submission: each further get is waited for to its completion and holds the contract's order of instants ([`Held::fetched`]), a get on another entry reads the owner's answer, that entry is free again behind it, as every entry but the lost one is by the table's own list ([`refilled`]), and no further report is refused.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_report_costs_its_request_its_answer_and_its_entry_and_the_runtime_serves_on() {
    let gate: Arc<Gate> = Arc::default();
    let planted = Some(Plant::UntakenStale);
    let runtime = link_start(link_config(), planted, &gate, Custody::Lent);
    let runtime = runtime.expect("the link starts");
    let ((), report) = probed(runtime, &gate, |runtime| {
        let handle = runtime.handle();
        let held = gate.held(&handle);
        let deadline_us = handle.now_us() + FAR_US;
        let submitted = handle.get(KEY, 0, deadline_us);
        let lost = submitted.expect("the table takes the get").ticket;
        let expired = expired_behind(runtime, &held, lost, deadline_us, 1);
        let (expired, offered) = expired;
        assert_eq!(expired.outcome(), Outcome::Expired);
        assert_eq!(expired.decided_us(), expired.end_us());
        drop(expired);
        assert_eq!(runtime.refused_reports(), 1);
        assert_eq!(
            handle.counters().entries_in_use,
            1,
            "the entry of the start the table refused stays occupied"
        );
        // Four turns behind the deadline and the completion's return, with nothing of the case's queued: the polling side offers the table nothing in them.
        held.turns(4);
        assert_eq!(
            runtime.offered(),
            offered,
            "behind the refused return the polling side offers the table nothing of the get"
        );
        // Each further get is submitted at the held reading and waited for on the held clock.
        let began = Instant::now();
        while held.fetched(&handle, KEY).outcome() != Outcome::Missing {
            assert!(
                began.elapsed() < PROMPT,
                "the runtime serves its other entries"
            );
            // THE PAUSE BETWEEN TWO GETS: one turn with nothing of the case's queued, so a report the polling side put off to a turn that starts nothing is made ahead of the next get's start.
            held.turn();
        }
        assert!(
            began.elapsed() < PROMPT,
            "the owner's answer came inside the progress bound"
        );
        // The turns behind the last get retire it.
        held.turns(8);
        assert_eq!(
            handle.counters().entries_in_use,
            1,
            "no other entry is lost"
        );
        assert_eq!(runtime.refused_reports(), 1, "and no other report refused");
        // The list of free entries agrees with the count: each other entry takes a request again, and the lost one takes none.
        let again = refilled(&handle);
        assert_eq!(
            again.len() as u64 + 1,
            u64::from(link_config().entries),
            "each other entry takes a request again: {again:?}"
        );
        assert!(
            again.iter().all(|again| again.entry != lost.entry),
            "the entry of the start the table refused takes no request: {again:?}"
        );
    });
    assert_eq!(report.outcome, Outcome::Stopped);
}

/// A terminal over another buffer than its start's reaches no request: the table hands it back and then refuses the retirement behind it, since the entry still owes its terminal, the shell counts both, each by what it is and under the start's own key, and the get ends at its own deadline. THE KEY IS THE WHOLE START'S: the entry and the generation of the get's ticket, and the dispatch number 1, since the get's start is the first its table hands out and a table numbers its starts from 1.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_terminal_over_another_buffer_than_its_start_s_is_refused_by_the_table_and_counted() {
    let lost = keyed_get_until(Some(Plant::OtherBuffer), 2);
    assert_eq!(
        lost.outcome,
        Outcome::Expired,
        "the terminal the table handed back reached no ticket"
    );
    let started = Started {
        entry: lost.ticket.entry,
        generation: lost.ticket.generation,
        dispatch: 1,
    };
    let both = vec![("Ended", started), ("Retired", started)];
    assert_eq!(
        lost.refused,
        (2, both),
        "the terminal the table handed back and then the retirement it refused"
    );
    assert_eq!(
        lost.in_use, 1,
        "the table took no later report of the get: its entry stays occupied"
    );
}

/// A TURN'S COUNTERS STAND AHEAD OF ITS TERMINALS: a caller that holds a completion a turn published reads engine counters that hold that turn. Over the link, behind each of 64 misses read through `wait`, the missing gets the engine's counters then show are at least those of the settled runtime ahead of the run and the misses the caller has had in hand since.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_completion_in_hand_reads_counters_that_hold_its_turn() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let missing = || {
        let fetch = handle.counters().fetch;
        fetch
            .expect("a turn recorded its counters")
            .outcomes
            .missing
    };
    // The turns behind the session's first answer finish, so the count ahead of the run is settled.
    gate.passed(8);
    let before = missing();
    for held in 1..=64 {
        let completion = fetched(&handle, KEY);
        assert_eq!(completion.outcome(), Outcome::Missing);
        let counted = missing();
        assert!(
            counted >= before + held,
            "behind miss {held} the counters hold {counted} misses, {before} ahead of the run"
        );
        drop(completion);
    }
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The polling side answers each start once under the start's key, so the table refuses none of its reports and the get reads the driver's own terminal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_table_refuses_no_report_of_a_polling_side_that_answers_under_its_start_s_key() {
    let answered = keyed_get(None);
    assert_ne!(
        answered.outcome,
        Outcome::Expired,
        "the driver's terminal reached the ticket"
    );
    assert_eq!(answered.refused, (0, Vec::new()));
}

/// A terminal and a retirement reported under another key than their start's reach no request: the table hands the terminal back and refuses the retirement, the shell counts both, each by what it is and under the key the plant made it under, and the get ends at its own deadline. That key is the start's own but for its generation, which is one below the ticket's. The table gave that generation to no request: its entries begin at generation 1, and the get is its entry's first, as the case asks of its ticket. The dispatch number is the start's own, 1, the first of its table.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_terminal_and_a_retirement_under_another_key_are_refused_by_the_table_and_counted() {
    let lost = keyed_get(Some(Plant::StaleKey));
    assert_eq!(
        lost.outcome,
        Outcome::Expired,
        "the terminal the table handed back reached no ticket"
    );
    assert_eq!(
        lost.ticket.generation, 1,
        "the get is the first request of its entry"
    );
    let unissued = Started {
        entry: lost.ticket.entry,
        generation: 0,
        dispatch: 1,
    };
    let both = vec![("Ended", unissued), ("Retired", unissued)];
    assert_eq!(
        lost.refused,
        (2, both),
        "the terminal the table handed back and then the retirement it refused"
    );
    assert_eq!(
        lost.in_use, 1,
        "the table took no later report of the get: its entry stays occupied"
    );
}

/// The contract's period of a polling thread that holds a request, in microseconds, as the guide states it; the cases hold it apart from the runtime's own constant.
const HELD_PERIOD_US: u64 = 100;

/// A runtime over the link whose idle sleep is `idle_sleep_us`, with its session up and every entry free again: the turns behind the session's first answer retired it.
fn settled(idle_sleep_us: u64, gate: &Arc<Gate>) -> Runtime {
    let mut config = link_config();
    config.idle_sleep_us = idle_sleep_us;
    let runtime = link_up_over(config, None, gate, Custody::Lent);
    gate.passed(8);
    runtime
}

/// An idle runtime services its device at a period of its own: with the session up and no request, each turn returns a time for the thread to wait to that is at most the turn's own time plus `idle_sleep_us`. The case reads the runtime's clock in the hook behind each turn, so at or behind the turn's own reading: a returned time more than the period above that read is more than the period above the turn's time. The port's check runs on a turn's first service and on every 64th behind it, so of 129 idle services the first, the 65th and the last check the device, and two checks are asked for at most 64 idle periods apart: 320 milliseconds at a period of five, 1.28 seconds at a period of twenty. At a period of zero no turn asks for a wait. The bound is on what the thread asks of its timed wait: a wake ahead of that time is no fault, and no gap between two turns is held from below. A turn that returns its time plus twice its period fails the case at its first idle service.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_idle_polling_thread_spaces_its_device_s_checks_by_sixty_four_idle_periods() {
    for period_us in [0, 5_000, 20_000] {
        let gate: Arc<Gate> = Arc::default();
        let runtime = settled(period_us, &gate);
        let _shut = gate.stall();
        let mut cadence = Cadence::START;
        let mut checks = 0;
        for service in 0..=2 * CAUSE_TURNS {
            gate.step();
            let (now_us, until_us) = gate.asked();
            assert!(
                until_us <= now_us + period_us,
                "idle service {service} at a period of {period_us} microseconds asks at {now_us} to wait to {until_us}"
            );
            checks += u32::from(cadence.check_due());
        }
        assert_eq!(checks, 3, "the first, the 65th and the last service");
        gate.open();
        assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    }
}

/// A polling thread that holds a request turns again within a period of its own, whatever later time the driver names: each turn returns a time to wait to that is at most the turn's own time plus the smaller of 100 microseconds and `idle_sleep_us`. A get the silent owner never answers stays with the thread through sixteen turns, and the hook behind each reads the clock and the returned time as the idle case does. At an idle sleep of zero no turn asks for a wait, at 50 microseconds the idle sleep is the smaller, and at five milliseconds the 100 microseconds are. A turn that keeps its idle period while it holds a request fails the case at five milliseconds, where the driver's own time, the get's first retry, stands three milliseconds behind the send.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_polling_thread_that_holds_a_request_asks_to_wake_within_its_outstanding_period() {
    for idle_sleep_us in [0, 50, 5_000] {
        let gate: Arc<Gate> = Arc::default();
        let runtime = settled(idle_sleep_us, &gate);
        let handle = runtime.handle();
        let _shut = gate.stall();
        // The owner takes no further turn, so nothing decides the get the thread is given.
        gate.silent.store(true, Ordering::SeqCst);
        let held = get(&handle, KEY);
        let period_us = idle_sleep_us.min(HELD_PERIOD_US);
        for turn in 0..16 {
            gate.step();
            let (now_us, until_us) = gate.asked();
            assert!(
                until_us <= now_us + period_us,
                "turn {turn} with a request held, at an idle sleep of {idle_sleep_us} microseconds, asks at {now_us} to wait to {until_us}"
            );
        }
        assert!(
            matches!(handle.take(held), Taken::Pending),
            "the premise: the thread held the get through every turn"
        );
        gate.open();
        let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
        assert_eq!(report.outcome, Outcome::Stopped);
    }
}

/// An invalidate whose INVALIDATE no send takes leaves the polling thread its period between turns. The driver's transport fails each receive and each send, so the engine leaves a submitted INVALIDATE unsent in every turn, and the driver names the next turn one interval of its client on, three milliseconds, far behind the thread's own 100 microseconds. Each turn then asks the thread to wait a whole period: the case reads the runtime's clock ahead of each of 64 steps, while the thread waits at the gate, so the stepped turn's own time stands at or behind that reading, and the time the turn returns lies at least the period behind it. No delay of the host fails a driver that holds this, since the turn's own time only moves later. A driver that names its own time behind each unsent INVALIDATE returns the turn's time, which lies less than a period behind the reading in each turn the thread starts within 100 microseconds of its step; the thread then turns without sleeping until the INVALIDATE leaves or its deadline ends it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn behind_sends_that_fail_an_unsent_invalidate_leaves_the_polling_thread_its_period() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = settled(link_config().idle_sleep_us, &gate);
    let handle = runtime.handle();
    let _shut = gate.stall();
    gate.failing.store(true, Ordering::SeqCst);
    let sends = || gate.failed_sends.load(Ordering::SeqCst);
    let submitted = handle.invalidate(KEY, 0, 9, 0, handle.now_us() + FAR_US);
    let unsent = submitted.expect("the table takes the invalidate").ticket;
    for turn in 0..64 {
        let (floor_us, before) = (handle.now_us(), sends());
        gate.step();
        assert!(
            sends() > before,
            "the premise: turn {turn} offered the INVALIDATE to a send that failed"
        );
        let (_, until_us) = gate.asked();
        assert!(
            until_us >= floor_us + HELD_PERIOD_US,
            "turn {turn} behind an unsent INVALIDATE asks to wait to {until_us}, less than the thread's period behind {floor_us}"
        );
    }
    assert!(
        matches!(handle.take(unsent), Taken::Pending),
        "the premise: the invalidate waited through every turn"
    );
    gate.open();
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
}

/// The wait of a quiet miss's deadline, in microseconds: far above the time its polls take.
const MISS_WAIT_US: u64 = 500_000;

/// A quiet miss ends by its schedule of polls. The engine expires a get ahead of reading a poll's receive batch, so of two gets of one absent key, queued alone with the same wait and polled by the case's steps, the one whose polls follow each other at once ends `Missing` at the poll that reads the owner's reply, and the one polled as often strictly before its deadline and then not until it has passed ends `Expired`, by the engine's own wait, with the owner's reply standing in that poll's batch unread. `Expired` does not show that the peer failed to answer.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_quiet_miss_ends_missing_polled_at_its_reply_and_expired_polled_next_at_its_deadline() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let _shut = gate.stall();
    let decided = || {
        let fetch = handle.counters().fetch.expect("a turn left its report");
        let outcomes = fetch.outcomes;
        (outcomes.missing, outcomes.timed_out, outcomes.cancelled)
    };
    let (missing, timed_out, cancelled) = decided();
    // A wake at the reply's arrival: each poll follows the one before at once.
    let deadline_us = handle.now_us() + MISS_WAIT_US;
    let submitted = handle.get(KEY, 0, deadline_us);
    let ticket = submitted.expect("the table takes the get").ticket;
    let mut polls = 0;
    let missed = loop {
        gate.step();
        polls += 1;
        match handle.take(ticket) {
            Taken::Pending => assert!(polls < 64, "the owner answers the miss"),
            taken => break done(taken),
        }
    };
    assert_eq!(missed.outcome(), Outcome::Missing);
    assert!(
        missed.end_us() < deadline_us,
        "the reply's poll ran ahead of the deadline: {missed:?}"
    );
    drop(missed);
    assert_eq!(decided(), (missing + 1, timed_out, cancelled));
    // The same polls but the last strictly before the expiry, and the last behind it.
    let deadline_us = handle.now_us() + MISS_WAIT_US;
    let submitted = handle.get(KEY, 0, deadline_us);
    let ticket = submitted.expect("the table takes the get").ticket;
    for _ in 1..polls {
        gate.step();
    }
    let early_us = handle.now_us();
    assert!(
        early_us < deadline_us,
        "every poll but the last ran strictly before the expiry"
    );
    assert!(matches!(handle.take(ticket), Taken::Pending));
    while handle.now_us() <= deadline_us {
        thread::sleep(Duration::from_millis(1));
    }
    gate.step();
    let expired = done(handle.take(ticket));
    assert_eq!(expired.outcome(), Outcome::Expired);
    // Each instant is a reading of the clock: the deciding turn's time, read behind the wait above and so behind the deadline, and the read behind that turn, which can meet it within one microsecond. A deadline copied into the terminal would read the deadline itself.
    assert!(
        expired.decided_us() > deadline_us && expired.decided_us() <= expired.end_us(),
        "the poll behind the deadline decided: {expired:?}"
    );
    drop(expired);
    assert_eq!(
        decided(),
        (missing + 1, timed_out + 1, cancelled),
        "the engine's wait ended the get, and the reply in the same batch decided nothing"
    );
    gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// One cancel through the polling turn. Two gets of two keys stand with the driver, undecided under an owner that takes no turn, and the caller cancels one of them. The turn behind the cancel hands it to the driver for the request whose key it carries and for no other: the engine counts one cancelled get, the cancelled ticket reads `Gone`, and its entry is free once the driver's request retired, while the other get stays pending. Once the owner takes its turns again that get reads its own answer, `Missing`, and no result is counted late. A turn that drops the cancel leaves the cancelled get's entry occupied and the engine's count as it was. A turn that cancels another operation than the named one ends the kept get: the cancelled get is the one in the higher entry, so the first operation such a turn holds is the kept one.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_cancel_reaches_the_driver_for_its_own_request_and_for_no_other() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it, so every entry is free.
    gate.passed(8);
    let _shut = gate.stall();
    // The owner takes no turn, so nothing but the cancel ends a get from here on.
    gate.silent.store(true, Ordering::SeqCst);
    let cancelled = || {
        let fetch = handle.counters().fetch.expect("a turn left its report");
        fetch.outcomes.cancelled
    };
    let before = cancelled();
    let (first, second) = (get(&handle, [0x71; 32]), get(&handle, [0x72; 32]));
    let (kept, given_up) = if first.entry < second.entry {
        (first, second)
    } else {
        (second, first)
    };
    // The turn behind the submits starts both gets with the driver, and the next sends them.
    gate.step();
    gate.step();
    assert_eq!(handle.counters().entries_in_use, 2);
    assert!(handle.cancel(given_up), "this call cancelled the get");
    assert!(matches!(handle.take(given_up), Taken::Gone));
    let mut turns = 0;
    while handle.counters().entries_in_use > 1 {
        assert!(
            turns < 16,
            "the cancelled get ends with the driver and its entry is free once its request retired"
        );
        gate.step();
        turns += 1;
    }
    assert_eq!(cancelled(), before + 1, "the engine cancelled one get");
    assert!(
        matches!(handle.take(kept), Taken::Pending),
        "the get that was not cancelled stands"
    );
    gate.silent.store(false, Ordering::SeqCst);
    gate.open();
    let answered = done(handle.wait(kept));
    assert_eq!(
        (answered.outcome(), answered.endpoint()),
        (Outcome::Missing, Some(0)),
        "the kept get reads its owner's answer"
    );
    drop(answered);
    // The turns behind the answer retire the kept get and read what the owner still sends for the cancelled one.
    gate.passed(8);
    let counters = handle.counters();
    assert_eq!((counters.entries_in_use, counters.late_results), (0, 0));
    assert_eq!(cancelled(), before + 1, "and no other");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A TURN VISITS THE REQUESTS IT DRIVES, by the count of the records its passes read. Over a table of 1,024 entries one get stands with the thread behind an owner that takes no turn, in the table's highest entry, and the case steps the thread through 200 turns. A pass that reads the record of the request it drives reads one record a turn, 200 in all; the bound is 402, two a turn and two more. A pass that reads the record of every entry, or of every entry up to the highest it drives, reads 204,800. The get reads pending behind the last turn, so every turn drove it and read its record, and the 200 turns, the one that takes the get's start among them, allocate nothing on the polling thread. The engine's own wait ends a get no owner answers once its fetch has spent its retries, one at a turn at the most, and the case's client has one more of them than the case has turns, so nothing but the case's own turns could end the get and they are one too few: it stands through the 200 however far apart a host runs them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn two_hundred_turns_beside_one_get_read_at_most_402_records_of_a_table_of_1_024_entries() {
    let gate: Arc<Gate> = Arc::default();
    const TURNS: u32 = 200;
    let mut config = link_config();
    config.entries = 1_024;
    config.clients[0].fetch.attempts = TURNS + 1;
    // The get asks for a key nothing holds, so an entry needs no room for a body, and 1,024 entries stay inside the link's budget.
    (config.metadata_cap, config.body_cap) = (64, 0);
    let runtime = link_up_over(config, None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it, so the thread drives nothing.
    gate.passed(8);
    let _shut = gate.stall();
    // The owner takes no further turn, so nothing decides the get the thread is given.
    gate.silent.store(true, Ordering::SeqCst);
    // The get stands in the table's highest entry, so a pass that stops at a mark, or at the highest entry it drives, reads the table whole. The table lends its entries in the order they were freed, and a queued get's cancel frees its entry at once, so the draws reach every entry.
    let drawn = (0..1_024).find_map(|_| {
        let drawn = get(&handle, KEY);
        if drawn.entry == 1_023 {
            return Some(drawn);
        }
        assert!(handle.cancel(drawn), "a queued get is cancelled");
        None
    });
    let held = drawn.expect("the premise: one rotation of the table's entries lends its highest");
    let (read, allocated) = (
        runtime.visited_records(),
        gate.allocations.load(Ordering::SeqCst),
    );
    for _ in 0..TURNS {
        gate.step();
    }
    let read = runtime.visited_records() - read;
    assert!(
        matches!(handle.take(held), Taken::Pending),
        "the premise: the thread held the get through every turn"
    );
    assert!(
        (200..=402).contains(&read),
        "200 turns beside one get read {read} records"
    );
    assert_eq!(
        gate.allocations.load(Ordering::SeqCst),
        allocated,
        "no turn allocated"
    );
    gate.open();
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
}

/// ONE ANSWER A START, UNDER THE START'S KEY, where one turn starts, ends and retires several requests. With every owner dark the case holds the thread at its gate, fills the table with four gets, each with an intended instant of its own, and lets one turn pass. That turn takes the four starts, the driver ends each `OwnerUnavailable` with nothing sent, and the pass reports each one's terminal and, behind it, its retirement: it reads four records, one for each request, and the next turn reads none, since each entry left the list with its retirement. Each ticket reads its own terminal once, by the instant its get carried, and every entry is free behind its dropped completion. The table refused no report, so no retirement stood ahead of its terminal and none named a request that owed none. The two turns allocate nothing on the polling thread, with every entry of the table in the list at once.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn four_requests_that_start_end_and_retire_in_one_turn_each_read_their_own_answer_once() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let handle = runtime.handle();
    let _shut = scene.gate.stall();
    let deadline_us = handle.now_us() + FAR_US;
    let tickets = [100, 101, 102, 103].map(|intended_us| {
        let submitted = handle.get([intended_us as u8; 32], intended_us, deadline_us);
        (submitted.expect("an entry is free").ticket, intended_us)
    });
    assert_eq!(handle.lend().unwrap_err().cause, Refusal::Busy);
    let (read, allocated) = (
        runtime.visited_records(),
        scene.gate.allocations.load(Ordering::SeqCst),
    );
    scene.gate.step();
    assert_eq!(
        runtime.visited_records() - read,
        4,
        "the turn read the record of each request it started"
    );
    scene.gate.step();
    assert_eq!(
        runtime.visited_records() - read,
        4,
        "each entry left the list with its retirement"
    );
    assert_eq!(
        scene.gate.allocations.load(Ordering::SeqCst),
        allocated,
        "no turn allocated"
    );
    for (ticket, intended_us) in tickets {
        let completion = done(handle.take(ticket));
        assert_eq!(
            (completion.outcome(), completion.intended_us()),
            (Outcome::OwnerUnavailable, intended_us),
            "each get reads its own terminal"
        );
        drop(completion);
        assert!(matches!(handle.take(ticket), Taken::Gone));
    }
    assert_eq!(
        (runtime.refused_reports(), handle.counters().entries_in_use),
        (0, 0),
        "the table took every report, and each entry is free"
    );
    scene.gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// Eight queued gets, one in each entry of a link's table, drawn while the polling thread waits at its gate.
fn every_entry(handle: &Handle) -> [Ticket; 8] {
    [(); 8].map(|()| get(handle, KEY))
}

/// Frees the eight entries of a link's table in the order of `entries`, which is then the order the table lends them in: a queued get is drawn into each entry while the polling thread waits at its gate, and a queued get's cancel frees its entry at once.
fn lend_in(handle: &Handle, entries: [u32; 8]) {
    let drawn = every_entry(handle);
    for entry in entries {
        let queued = drawn.iter().find(|ticket| ticket.entry == entry);
        let queued = *queued.expect("a get stands in each entry");
        assert!(handle.cancel(queued), "a queued get is cancelled");
    }
}

/// Steps the polling thread until the table holds `to` requests, and requires that it held `from` behind every turn before that one: the retirements that take the table from the one count to the other stand in one turn.
fn retired_in_one_turn(gate: &Gate, handle: &Handle, from: u64, to: u64) {
    for turn in 0..16 {
        gate.step();
        let held = handle.counters().entries_in_use;
        if held == to {
            return;
        }
        assert_eq!(
            held, from,
            "the premise: one turn takes the table from {from} requests to {to}; turn {turn}"
        );
    }
    panic!("the cancelled gets retire: the table still holds {from} requests");
}

/// A turn's reports stand in entry order, whatever the order of the starts. The case frees the table's entries so that it lends entry 7, then 5, then 6, and three gets take them in that order: the driver holds them behind an owner that takes no turn, started 7, 5, 6. The caller cancels the get of entry 5 alone, and a cancel discards its get's terminal, so the turn that reports the retirement frees the entry: that turn's pass takes the lowest entry off its list and moves the two above it down. The caller then cancels the other two, and one turn reports both retirements. The table frees entries in the order of a turn's reports and lends them in the order they were freed: behind the five entries that stood free, the next requests take 5, 6 and 7. A list in the order of the starts frees them 5, 7, 6, and a pass that cuts its list without moving the entries above a retired one never reports entry 7 again, so that entry stays occupied. Each cancel also finds its own start by its entry, since each get ends at its own cancel and no other request stands.
///
/// Eight gets then start in one turn in the order 4, 5, 6, 7, 2, 3, 1, 0. The first four move no place of the list and the fifth moves four. The sixth would move four more, which reaches the table's eight entries, so it and the two behind it write their records alone, and the turn lists what it drives anew from its records and allocates nothing: it reads 16 records, every record once to list them and each listed one once in its pass, and the turn behind it reads eight. Cancelled, the four gets the engine never held, in entries 0 to 3, retire a turn ahead of the four it held, so that turn's pass moves four entries down, and the table lends its entries from 0 up. A turn that leaves a start at or past the bound unlisted never reports it, so its entry stays occupied, and a list in the order of the starts frees the first four 2, 3, 1, 0.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_s_retirements_free_their_entries_in_entry_order_whatever_the_order_of_the_starts() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it, so every entry is free.
    gate.passed(8);
    let _shut = gate.stall();
    // The owner takes no turn, so nothing but a cancel ends a get from here on.
    gate.silent.store(true, Ordering::SeqCst);
    lend_in(&handle, [7, 5, 6, 4, 3, 2, 1, 0]);
    let started = [[0x71; 32], [0x72; 32], [0x73; 32]].map(|key| get(&handle, key));
    assert_eq!(
        started.map(|ticket| ticket.entry),
        [7, 5, 6],
        "the premise: the starts stand in neither order of their entries"
    );
    // The turn behind the submits starts the three gets with the driver, and the next sends them.
    gate.step();
    gate.step();
    assert_eq!(handle.counters().entries_in_use, 3);
    let [highest, lowest, middle] = started;
    assert!(handle.cancel(lowest), "this call cancelled the get");
    retired_in_one_turn(&gate, &handle, 3, 2);
    for driven in [highest, middle] {
        assert!(handle.cancel(driven), "this call cancelled the get");
    }
    retired_in_one_turn(&gate, &handle, 2, 0);
    let lent = every_entry(&handle);
    assert_eq!(
        lent.map(|ticket| ticket.entry),
        [4, 3, 2, 1, 0, 5, 6, 7],
        "the turn's retirements stand in entry order"
    );
    for queued in lent {
        assert!(handle.cancel(queued), "a queued get is cancelled");
    }
    let burst = [4, 5, 6, 7, 2, 3, 1, 0];
    lend_in(&handle, burst);
    let started = every_entry(&handle);
    assert_eq!(
        started.map(|ticket| ticket.entry),
        burst,
        "the premise: the starts stand in the burst's order"
    );
    let (read, allocated) = (
        runtime.visited_records(),
        gate.allocations.load(Ordering::SeqCst),
    );
    gate.step();
    assert_eq!(
        runtime.visited_records() - read,
        16,
        "the turn of the burst read every record once to list its requests anew and each listed record once in its pass"
    );
    gate.step();
    assert_eq!(
        runtime.visited_records() - read,
        24,
        "the turn behind it read its eight listed records"
    );
    assert_eq!(handle.counters().entries_in_use, 8);
    assert_eq!(
        gate.allocations.load(Ordering::SeqCst),
        allocated,
        "the turn that listed its requests anew allocated nothing"
    );
    for driven in started {
        assert!(handle.cancel(driven), "this call cancelled the get");
    }
    retired_in_one_turn(&gate, &handle, 8, 4);
    retired_in_one_turn(&gate, &handle, 4, 0);
    let lent = every_entry(&handle);
    assert_eq!(
        lent.map(|ticket| ticket.entry),
        [0, 1, 2, 3, 4, 5, 6, 7],
        "each turn's retirements stand in entry order"
    );
    for queued in lent {
        assert!(handle.cancel(queued), "a queued get is cancelled");
    }
    gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The guide's example of versions behind an invalidate, and the two histories a service's own grouping rests on, as records of the present behaviour: an acknowledged invalidate of 5 to 5 fences version 0 and version 5 of its key, so a put at 0 and a put of the old read at 5 each end `Failed` with status 30, `Covered`, a put at 6 ends `Published`, and a get behind it reads the object at 6; and two gets of one key ahead of any fill each get a ticket and each end `Missing`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_acknowledged_invalidate_fences_version_zero_and_its_interval_and_two_early_gets_each_miss() {
    let gate = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let (first, second) = (get(&handle, KEY), get(&handle, KEY));
    assert_ne!(first, second, "each get has a ticket of its own");
    for ticket in [first, second] {
        assert_eq!(done(handle.wait(ticket)).outcome(), Outcome::Missing);
    }
    let deadline_us = handle.now_us() + FAR_US;
    let submitted = handle.invalidate(KEY, 5, 5, 0, deadline_us);
    let ticket = submitted.expect("the table takes the invalidate").ticket;
    assert_eq!(done(handle.wait(ticket)).outcome(), Outcome::Acknowledged);
    for fenced in [0, 5] {
        let refused = put(&handle, KEY, fenced, b"old", 0);
        assert_eq!(refused.outcome(), Outcome::Failed, "version {fenced}");
        assert_eq!(
            refused.status(),
            Some(Status::Covered as u16),
            "version {fenced}"
        );
        assert_eq!(
            refused.endpoint(),
            Some(0),
            "the owner's reply decided version {fenced}"
        );
    }
    assert_eq!(
        put(&handle, KEY, 6, b"new", 0).outcome(),
        Outcome::Published
    );
    let read = fetched(&handle, KEY);
    assert_eq!(
        (read.outcome(), read.bytes()),
        (Outcome::Complete, &b"new"[..])
    );
    drop(read);
    assert_eq!(handle.counters().late_results, 0);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// An invalidate whose one INVALIDATE met an uncertain post is not offered again. The driver's transport hands the frame to the link, counts it in the prefix it returns and sets the frame aside, as the port's burst does with a post its device may have taken. The owner gets that one frame and answers it, so the ticket reads `Acknowledged` with one INVALIDATE on the link and no late result: one ticket, one purge at the owner.
///
/// The case rejects a loan that hands the engine a count without the frame its transport set aside: the engine reads the frame as not sent and offers the invalidate again under a new request number, and the owner then gets two INVALIDATE frames for one ticket.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_invalidate_whose_post_the_device_may_have_taken_reaches_the_owner_once() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // A session stands once a get of the link's owner has its answer.
    assert_eq!(fetched(&handle, KEY).outcome(), Outcome::Missing);
    gate.uncertain.store(true, Ordering::SeqCst);
    let submitted = handle.invalidate(KEY, 5, 5, 0, handle.now_us() + FAR_US);
    let ticket = submitted.expect("the table takes the invalidate").ticket;
    assert_eq!(done(handle.wait(ticket)).outcome(), Outcome::Acknowledged);
    assert!(
        !gate.uncertain.load(Ordering::SeqCst),
        "the premise: the INVALIDATE met the uncertain post"
    );
    assert_eq!(
        gate.invalidates.load(Ordering::SeqCst),
        1,
        "one ticket puts one INVALIDATE on the link"
    );
    assert_eq!(handle.counters().late_results, 0);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY, for a put: the put's caller is parked in its wait before the polling thread turns again, the client takes the put's PUT RESULT in a turn whose reclaim then holds the polling thread, and that hold ends only once the caller has reported that it read `Published` and the runtime's clock has crossed the put's deadline of one second. The publication of that turn woke the parked caller. A get with the same deadline that the turn did not decide, every reply of its owner withheld, gets no outcome while the recovery lasts: read behind it, it is `Expired`, decided behind the recovery's end. That get's retry ladder is set past its wait, so nothing but its deadline ends it. No result is counted late.
///
/// The case rejects a turn whose poll runs the port's recovery ahead of the turn's publication: the parked caller then reads the table's `Expired` at its deadline, and the `Published` that the turn publishes behind the recovery is dropped and counted late. It rejects a publication that wakes no parked caller, which the wake probe's record of that publication shows on every schedule, and a reclaim that holds the table's lock, under which the woken caller cannot read its result while the recovery holds the thread.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_answered_in_the_turn_that_recovers_the_port_reads_published_through_its_wait() {
    let gate: Arc<Gate> = Arc::default();
    // The get's own ladder outlasts its wait, so nothing but the deadline ends it: 64 retries stand about a second and a half.
    let mut config = link_config();
    config.clients[0].fetch.attempts = 64;
    let runtime = link_up_over(config, None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The owner's answers to a get of the key reach no turn, so nothing decides that get.
    gate.cut(|_, _| true);
    // The polling thread waits at the gate while the two requests are submitted, and turns again once the put's caller is parked.
    let shut = gate.stall();
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"answered"), "the object fits the caps");
    let deadline_us = handle.now_us() + WAIT_US;
    let undecided = handle.get(KEY, 0, deadline_us);
    let undecided = undecided.expect("the table takes the get").ticket;
    let submitted = lent
        .put([0x51; 32], 1, 0, 8, 60_000, 0, deadline_us)
        .expect("the table takes the put");
    let (waiter, read) = parked_waiter(&gate, &handle, submitted.ticket);
    let told = gate.recovers(Kind::PutResult, &handle, deadline_us, read);
    drop(shut);
    let recovered = (told.recv_timeout(3 * PROMPT))
        .expect("the reclaim of the turn that took the armed frame held the polling thread");
    let published = waiter.join().expect("the caller's thread ends");
    assert_eq!(published.outcome(), Outcome::Published, "{published:?}");
    in_order(&published, submitted.attempted_us, deadline_us);
    recovered.behind(&published, submitted.ticket.entry, deadline_us);
    drop(published);
    let expired = done(handle.wait(undecided));
    assert_eq!(expired.outcome(), Outcome::Expired, "{expired:?}");
    assert!(
        expired.decided_us() >= recovered.ended_us,
        "the get the turn did not decide ended behind the recovery, which ended at {}: {expired:?}",
        recovered.ended_us
    );
    drop(expired);
    // The turns behind the recovery end the get with the driver and read what the owner still sends for it.
    gate.passed(8);
    assert_eq!(handle.counters().late_results, 0);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A get of a stored object whose caller is parked in its wait before the polling thread turns again, answered in a turn whose reclaim holds the polling thread until that caller has reported its read and the runtime's clock has crossed the get's deadline of one second. With `offers`, the case steps the turns one at a time and submits an invalidate of another key ahead of each, so the turn that takes the get's DATA also sends an INVALIDATE behind its poll's ask.
fn get_answered_in_a_recovering_turn(offers: bool) {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let stored = put(&handle, KEY, 1, b"answered", 0);
    assert_eq!(stored.outcome(), Outcome::Published);
    drop(stored);
    // The turns behind the put retire it, so its entry is free again.
    gate.passed(8);
    let shut = gate.stall();
    let deadline_us = handle.now_us() + WAIT_US;
    let submitted = handle.get(KEY, 0, deadline_us);
    let submitted = submitted.expect("the table takes the get");
    let (waiter, read) = parked_waiter(&gate, &handle, submitted.ticket);
    let told = gate.recovers(Kind::Data, &handle, deadline_us, read);
    let recovered = if offers {
        // Each step is one turn. An invalidate submitted ahead of a step starts in that step's turn, whose offers send its INVALIDATE behind the poll's ask.
        let mut step = 0u8;
        loop {
            assert!(step < 6, "the owner's DATA comes in within six turns");
            step += 1;
            let purge = handle.invalidate([step; 32], 5, 5, 0, handle.now_us() + FAR_US);
            // The invalidate's own ending is not this case's: the turns behind the recovery or the stop end it.
            let _ = purge.expect("the table takes the invalidate");
            *gate.trail.lock().unwrap() = Some(Vec::new());
            gate.step();
            let did = gate.trail.lock().unwrap().take();
            if let Ok(recovered) = told.try_recv() {
                assert_eq!(
                    did.as_deref(),
                    Some(&[Did::Cleanup, Did::Purge][..]),
                    "the premise: the turn that took the DATA sent an INVALIDATE behind its poll's ask"
                );
                break recovered;
            }
        }
    } else {
        drop(shut);
        (told.recv_timeout(3 * PROMPT))
            .expect("the reclaim of the turn that took the armed frame held the polling thread")
    };
    let read = waiter.join().expect("the caller's thread ends");
    assert_eq!(
        (read.outcome(), read.bytes()),
        (Outcome::Complete, &b"answered"[..]),
        "{read:?}"
    );
    in_order(&read, submitted.attempted_us, deadline_us);
    recovered.behind(&read, submitted.ticket.entry, deadline_us);
    drop(read);
    gate.open();
    gate.passed(8);
    assert_eq!(handle.counters().late_results, 0);
    // With `offers`, each invalidate whose ticket the case let go still holds its entry of the table, so that stop runs on a thread and its return is bounded. Without, nothing is in use and the stop keeps its plain call.
    let report = if offers {
        stop_returned(&gate, thread::spawn(move || runtime.stop()))
    } else {
        runtime.stop()
    };
    assert_eq!(report.outcome, Outcome::Stopped);
}

/// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY, for a get: the get's caller is parked in its wait, the client takes the get's DATA in a turn whose reclaim then holds the polling thread, and that hold ends only once the caller has reported that it read `Complete` with the object's bytes and the runtime's clock has crossed the get's deadline. The publication of that turn woke the parked caller. No result is counted late.
///
/// The case rejects a turn whose poll runs the port's recovery ahead of the turn's publication: the parked caller then reads the table's `Expired` at its deadline, and the hit that the turn publishes behind the recovery is dropped and counted late. It rejects a publication that wakes no parked caller and a reclaim that holds the table's lock, as the put's case does.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_answered_in_the_turn_that_recovers_the_port_reads_its_hit_through_its_wait() {
    get_answered_in_a_recovering_turn(false);
}

/// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY, where the recovering turn sends behind its poll's ask: the turn that takes the get's DATA also starts an invalidate, whose INVALIDATE its offers send behind the poll's ask, and the parked caller still reads its hit while the recovery holds the polling thread.
///
/// The case rejects a loan that makes the reclaim a poll asked for from a later send of the same turn: the recovery then runs inside that turn's offers, ahead of its publication, and the parked caller reads `Expired` at its deadline.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_answered_in_a_recovering_turn_that_sends_behind_its_poll_s_ask_reads_its_hit_through_its_wait()
 {
    get_answered_in_a_recovering_turn(true);
}

/// ONE RECLAIM A TURN, BEHIND THE TURN'S PUBLICATION: over a transport that counts its reclaims, the body's loop makes one behind each of sixteen turns the case steps, with a get outstanding, in the turn that decides it and with none. The count is read while the polling thread waits in its hook, so each turn's reclaim stands ahead of the thread's wait. Inside the reclaim behind the turn whose receive hands in the owner's answer to that get, a miss, another thread takes the get's completion from the table: the turn had published it, and the reclaim holds no lock of the table's. The table refused no report. Behind the stop the transport counts as many reclaims as the runtime's turns that returned a time: the turn that found admission closed made none more. The transport's reclaim comes in two halves, as the port's burst's, and the case counts each: one recovery half a turn, behind the publication, and one cleanup half a turn, which the poll's ask makes.
///
/// The case rejects a turn that reclaims inside its poll and again behind its publication, which counts two; one that reclaims ahead of its publication, whose reclaim finds the get pending; one that reclaims under the table's lock, where the take does not return inside its bound; and one that reclaims behind the thread's wait or at the next turn's first call, whose count stands one short at each step; and one whose reclaim behind the turn makes the whole reclaim again, which counts two cleanup halves a turn; and one that reclaims once a turn and receives twice, whose receives stand ahead of its turns.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_turn_makes_one_reclaim_behind_its_publication_and_outside_the_table_s_lock() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it, so every entry is free.
    gate.passed(8);
    let _shut = gate.stall();
    let ticket = get(&handle, KEY);
    let (tell, told) = mpsc::channel();
    let taker = handle.clone();
    gate.arm(Kind::Error, move |_| {
        // The take runs on a thread of its own, and the reclaim waits for it inside a bound: a reclaim that held the table's lock fails the case and does not hang it. The thread's handle goes to the case, which joins it.
        let (took, taken) = mpsc::channel();
        let taking = thread::spawn(move || {
            let read = match taker.take(ticket) {
                Taken::Done(completion) => Some(completion.outcome()),
                Taken::Pending | Taken::Gone => None,
            };
            let _ = took.send(read);
        });
        let _ = tell.send((taken.recv_timeout(PROMPT / 2), taking));
    });
    let turns = gate.passes.load(Ordering::SeqCst);
    let received = gate.receives.load(Ordering::SeqCst);
    for turn in 1..=16 {
        gate.step();
        // All three are read while the polling thread waits in its hook, behind the turn's reclaim and ahead of its wait.
        let made = gate.reclaims.load(Ordering::SeqCst);
        let returned = gate.returns.load(Ordering::SeqCst);
        let passed = gate.passes.load(Ordering::SeqCst);
        assert_eq!(
            (made, returned, passed),
            (turns + turn, turns + turn, turns + turn),
            "the recovery halves, the cleanup halves and the turns behind step {turn}"
        );
        assert_eq!(
            gate.receives.load(Ordering::SeqCst) - received,
            turn,
            "the receives behind step {turn}, one a turn beside the one reclaim"
        );
    }
    let (read, taking) =
        (told.try_recv()).expect("the owner's answer came in within sixteen turns");
    taking.join().expect("the take's thread ends");
    assert_eq!(
        read,
        Ok(Some(Outcome::Missing)),
        "the take inside the deciding turn's reclaim, of the completion that turn published"
    );
    assert_eq!(runtime.refused_reports(), 0);
    gate.open();
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
    // The runtime's whole life: as many recovery halves as turns that returned a time, so none more behind the turn that found admission closed, and as many cleanup halves, one by each turn's poll and none by the call behind it.
    let passes = gate.passes.load(Ordering::SeqCst);
    assert_eq!(
        (
            gate.reclaims.load(Ordering::SeqCst),
            gate.returns.load(Ordering::SeqCst)
        ),
        (passes, passes),
        "the recovery halves and the cleanup halves beside the turns that returned a time"
    );
}

/// Two invalidates of two keys that one turn starts, over a link whose session stands, each with a key and an interval of its own: the transport answers the first INVALIDATE it is offered with an uncertain post and takes nothing of the second at its offer, which it answers as a poisoned burst does, while that frame stands set aside. Returns the key and the interval of each, once both tickets read `Acknowledged`, behind the premise that the transport refused an INVALIDATE.
fn two_invalidates_meet_a_frame_set_aside(
    gate: &Gate,
    handle: &Handle,
) -> [([u8; 32], u64, u64); 2] {
    // Both invalidates wait in their entries while the gate is shut, so one turn starts both. Each names a key and an interval of its own.
    let shut = gate.stall();
    gate.uncertain.store(true, Ordering::SeqCst);
    let deadline_us = handle.now_us() + FAR_US;
    let asked = [(KEY, 5, 5), ([0x52; 32], 7, 9)];
    let tickets = asked.map(|(key, low, high)| {
        let submitted = handle.invalidate(key, low, high, 0, deadline_us);
        submitted.expect("the table takes the invalidate").ticket
    });
    drop(shut);
    for ticket in tickets {
        assert_eq!(done(handle.wait(ticket)).outcome(), Outcome::Acknowledged);
    }
    assert_ne!(
        gate.refused.load(Ordering::SeqCst),
        0,
        "the premise: an INVALIDATE was refused behind the frame set aside"
    );
    asked
}

/// A SEND REPORTS WHAT THE DEVICE MAY HOLD, for the send behind a frame set aside: two invalidates of two keys start in one turn, and the transport answers the first INVALIDATE it is offered with an uncertain post and refuses the second while that frame stands set aside. The loan hands the driver the first as taken and the second as refused: the turn's reclaim settles the frame, a later turn offers the second again, and each ticket reads `Acknowledged` behind one INVALIDATE on the link. The two invalidates name different keys and intervals, and the frame that the later turn sends carries the key and the interval of the frame that was refused.
///
/// The case rejects a loan that hands the driver a refused send as a taken one: the second INVALIDATE then reaches no link, and its ticket ends at its deadline. It rejects a retry that sends another key or another interval for the refused ticket.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_invalidate_refused_behind_a_frame_set_aside_is_offered_again_and_reaches_the_owner_once() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // A session stands once a get of the link's owner has its answer.
    assert_eq!(fetched(&handle, KEY).outcome(), Outcome::Missing);
    let asked = two_invalidates_meet_a_frame_set_aside(&gate, &handle);
    assert_eq!(
        gate.invalidates.load(Ordering::SeqCst),
        2,
        "each ticket puts one INVALIDATE on the link"
    );
    // The frame a later turn sent for the refused ticket carries the key and the interval of the frame that was refused.
    let purges = gate.purges.lock().unwrap().clone();
    let frames = |taken: bool| -> Vec<_> {
        let of = |purge: &&Purge| purge.0 == taken;
        let frame = |purge: &Purge| (purge.1, purge.2, purge.3);
        purges.iter().filter(of).map(frame).collect()
    };
    let (sent, refused) = (frames(true), frames(false));
    let mut left = sent.clone();
    left.sort_unstable();
    assert_eq!(
        left, asked,
        "the key and the interval of each INVALIDATE the link took"
    );
    assert!(
        !refused.is_empty() && refused.iter().all(|frame| *frame == sent[1]),
        "the frames refused behind the frame set aside, {refused:?}, beside the two the link took, {sent:?}"
    );
    assert_eq!(handle.counters().late_results, 0);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A SEND REPORTS WHAT THE DEVICE MAY HOLD, over the port's burst: the loan hands the driver the burst's count as it is. The mock port takes neither of two frames and reports the first as one it may hold; the burst sets that frame aside, counts it as the one frame it took from its caller, and releases the frame behind it. The loan's count is one.
///
/// The case rejects a loan that adds the frame set aside to a count that already holds it: its count is then two, and the engine reads the frame the burst released as sent.
#[cfg_attr(
    miri,
    ignore = "the mock fixtures leak their arena, pools and translation, which the interpreter's leak check refuses"
)]
#[test]
fn the_loan_hands_the_driver_the_burst_s_count_behind_a_frame_set_aside() {
    use crate::native::burst_tests::{LOCAL, PEERS};
    use crate::native::mock::{self, Forged, MockPort, iova};
    use crate::native::{Burst, Role};
    use crate::net::{Payload, PeerId};

    let arena = mock::arena();
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload = mock::payload_pool(arena, mock::COUNT);
    let receive = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let port = MockPort {
        accept: 0,
        uncertain: true,
        ..MockPort::open()
    };
    let wire = crate::native::Wire::new(LOCAL, &PEERS, &mut EngineBudget::unlimited());
    let translation = &*Box::leak(Box::new(Forged(iova, || true)));
    let mut burst = Burst::new(
        port,
        wire.expect("the wire"),
        [header.state, payload.state, receive.state],
        translation,
        mock::watch(),
        8,
        &mut EngineBudget::unlimited(),
    )
    .expect("the burst stands over the mock port");
    let bytes = [0x5D; 192];
    let frame = Outgoing {
        peer: PeerId(0),
        header: &bytes,
        payload: [Payload::Inline(b"f"), Payload::EMPTY],
    };
    let loan = OnLoan::port(&mut burst);
    let mut lent = &loan;
    let sent = lent.send(&[frame; 2]);
    let report = burst.report();
    assert_eq!(
        (report.sent, report.quarantined, report.ring_full),
        (0, 1, 1),
        "the premise: the burst set the first frame aside and released the second"
    );
    assert_eq!(
        sent,
        Ok(1),
        "the loan's count holds the frame set aside alone"
    );
}

/// NO RECOVERY BEHIND A CLOSED ADMISSION: the transport answers an INVALIDATE with an uncertain post and holds that send, inside its turn, until a stop has closed admission. The turn then publishes, and the recovery half behind it finds a frame set aside and admission closed, so it settles nothing: the transport goes back with its frame set aside, as the port's burst goes back to the one stop of its hand-back. The stop returns its report, and the invalidate, whose one frame the link took, ends `Stopped`. A get is in flight through it all, the owner silent from ahead of its GET: the body's close of the driver hands the transport that get's CANCEL, which meets the frame set aside and is refused as a poisoned burst refuses it, so the link takes no CANCEL and the get ends `Stopped`.
///
/// The case rejects a loop whose call behind such a turn recovers the port: the test transport's recovery half then settles the frame, where the port's burst would run a restart that the stop waits out, and the close behind it finds the frame settled, so the link takes the get's CANCEL.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_that_closes_admission_inside_a_turn_whose_post_is_uncertain_begins_no_recovery() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // A session stands once a get of the link's owner has its answer.
    assert_eq!(fetched(&handle, KEY).outcome(), Outcome::Missing);
    // A get in flight at the stop, whose CANCEL the body's close hands the transport: the gate is shut from ahead of its submit until the INVALIDATE is submitted, so one turn starts the INVALIDATE behind it.
    let shut = gate.stall();
    let held = contained::get_in_flight(&handle, &gate);
    let (tell, told) = mpsc::channel();
    let probe = handle.clone();
    *gate.posted.lock().unwrap() = Some(Box::new(move || {
        let _ = tell.send(());
        // The send holds its turn until the stop has closed admission, from where a lend is refused `Stopped`.
        let began = Instant::now();
        while !matches!(probe.lend(), Err(refused) if refused.cause == Refusal::Stopped) {
            assert!(began.elapsed() < PROMPT, "the stop closes admission");
            thread::sleep(Duration::from_micros(200));
        }
    }));
    gate.uncertain.store(true, Ordering::SeqCst);
    let submitted = handle.invalidate(KEY, 5, 5, 0, handle.now_us() + FAR_US);
    let ticket = submitted.expect("the table takes the invalidate").ticket;
    drop(shut);
    (told.recv_timeout(PROMPT)).expect("the INVALIDATE met the uncertain post");
    // The polling thread stands inside the turn that made the post, so this stop closes admission inside that turn. The get in flight and the invalidate each hold an entry of the table, so the stop runs on a thread and its return is bounded.
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(
        gate.cancels.load(Ordering::SeqCst),
        0,
        "the CANCELs the link took from the close of the driver behind the frame set aside"
    );
    assert_eq!(done(handle.take(held)).outcome(), Outcome::Stopped);
    assert_eq!(
        gate.invalidates.load(Ordering::SeqCst),
        1,
        "the link took the one INVALIDATE"
    );
    assert_eq!(
        gate.settled.load(Ordering::SeqCst),
        0,
        "the frames set aside that a recovery half settled behind a turn whose admission the stop had closed"
    );
    assert_eq!(done(handle.take(ticket)).outcome(), Outcome::Stopped);
}

/// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY, for the cleanup that a poll's ask makes: the transport has one header buffer, and a put of twenty-six fragments has a PUT DATA frame ready at each poll, which takes the buffer. An invalidate of another key is offered behind that poll in the same turn. The cleanup that the poll's ask makes returns the buffer between the poll's sends and that offer, so the INVALIDATE leaves inside eight turns of its submit, while the put still has frames to send, and both requests end with the owner's answer. The one step that sends the INVALIDATE is read by its trail: the link took the put's frame, the cleanup ran, and the link took the INVALIDATE, in that order and inside that one turn.
///
/// The case rejects a loan whose poll leaves the cleanup to the reclaim behind the turn: each poll then takes the buffer that reclaim returned, each offer of the INVALIDATE finds it out, and no INVALIDATE leaves while the put sends. It rejects a purge that leaves in a later turn whose poll used no header, whose trail holds no frame of the put ahead of the cleanup.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_invalidate_offered_behind_a_poll_that_took_the_one_header_leaves_while_the_put_still_sends() {
    const FRAGMENTS: u64 = 26;
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    // The turns behind the session's first answer retire it.
    gate.passed(8);
    let shut = gate.stall();
    gate.one_header.store(true, Ordering::SeqCst);
    let object = vec![0xB7; (FRAGMENTS * u64::from(FRAGMENT_LEN)) as usize];
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(&object), "the object fits the body's cap");
    let deadline_us = handle.now_us() + FAR_US;
    let put = lent.put(
        [0x51; 32],
        1,
        0,
        object.len() as u32,
        60_000,
        0,
        deadline_us,
    );
    let put = put.expect("the table takes the put").ticket;
    let carried = || gate.put_data.load(Ordering::SeqCst);
    let purges = || gate.invalidates.load(Ordering::SeqCst);
    // Each step is one turn: one poll of the driver, the offers behind it, and one turn of the owner. The put's first PUT DATA frame is on the link once the owner granted it.
    let mut steps = 0;
    while carried() == 0 {
        assert!(steps < 64, "the owner's grant brings the put's fragments");
        gate.step();
        steps += 1;
    }
    let purge = handle.invalidate(KEY, 5, 5, 0, deadline_us);
    let purge = purge.expect("the table takes the invalidate").ticket;
    // The trail of each step alone: what the transport did in that one turn, in order.
    let mut turns = 0;
    let sending = loop {
        assert!(
            turns < 8,
            "no INVALIDATE left in eight turns behind its submit, with {} of {FRAGMENTS} PUT DATA frames on the link",
            carried()
        );
        *gate.trail.lock().unwrap() = Some(Vec::new());
        gate.step();
        turns += 1;
        let did = gate.trail.lock().unwrap().take();
        if purges() != 0 {
            break did;
        }
    };
    assert_eq!(
        sending.as_deref(),
        Some(&[Did::Data, Did::Cleanup, Did::Purge][..]),
        "what the transport did inside the one step that sent the INVALIDATE: the put's frame took the header, the cleanup returned it, and the INVALIDATE took it"
    );
    assert!(
        carried() < FRAGMENTS,
        "the INVALIDATE left while the put still had frames to send: {} of {FRAGMENTS} were on the link",
        carried()
    );
    drop(shut);
    assert_eq!(done(handle.wait(purge)).outcome(), Outcome::Acknowledged);
    assert_eq!(done(handle.wait(put)).outcome(), Outcome::Published);
    assert_eq!(purges(), 1, "one ticket puts one INVALIDATE on the link");
    assert_eq!(carried(), FRAGMENTS, "each fragment left once");
    assert_eq!(handle.counters().late_results, 0);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A transport that counts its reclaims and carries no datagram.
struct Counting<'c>(&'c std::cell::Cell<u32>);

impl<'a> Datagrams<'a> for Counting<'_> {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'a>,
        _: &mut [Option<PacketLease<'p>>],
        _: &mut [Received],
    ) -> Result<usize, DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {
        self.0.set(self.0.get() + 1);
    }

    fn send(&mut self, _: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        Ok(0)
    }
}

/// ONE RECLAIM A TURN, WHATEVER THE COUNT OF POLLS: three polls ask the loan for a reclaim, as three clients' polls ask through the driver's hub in one turn, and the transport makes none. The body's call behind the turn makes one, a second call makes none, and so does a call behind a turn in which no poll asked.
///
/// The case rejects a loan that passes each poll's reclaim on, which counts three ahead of the body's call, and one that counts the asks and makes as many behind the turn.
#[test]
fn a_loan_makes_one_reclaim_behind_a_turn_whatever_the_count_of_polls_that_asked() {
    let reclaims = std::cell::Cell::new(0);
    let mut counting = Counting(&reclaims);
    let loan = OnLoan::new(&mut counting);
    // A loan whose reclaim comes whole asks nothing of admission.
    let unasked = || -> bool { unreachable!("the loan asked whether admission is closed") };
    loan.reclaim_owed(unasked);
    assert_eq!(reclaims.get(), 0, "no poll asked");
    let mut polled = &loan;
    for _ in 0..3 {
        Datagrams::reclaim(&mut polled);
    }
    assert_eq!(reclaims.get(), 0, "the polls of a turn make none");
    loan.reclaim_owed(unasked);
    assert_eq!(reclaims.get(), 1, "the body's call behind the turn");
    loan.reclaim_owed(unasked);
    assert_eq!(reclaims.get(), 1, "a second call with none owed");
}

/// One client's private directory for a start on the public start's own path: the directory a binding leaves, with the scripted process's inventory as its `mappings` file.
struct Bound {
    root: PathBuf,
}

impl Bound {
    fn new(name: &str) -> Self {
        let root = private_scratch(name);
        let written = mappings(false).write(&root.join("mappings"));
        written.expect("the case writes its own inventory");
        Self { root }
    }

    /// The scripted stages' configuration, with this directory's `mappings` file as its mappings.
    fn config(&self) -> Config {
        let mut config = config();
        config.mappings = self.root.join("mappings");
        config
    }

    /// Whether another holder has the directory's lock.
    fn held(&self) -> bool {
        let taken = OwnerLock::acquire(&self.root).map(drop);
        taken.is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock)
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Scripted {
    /// A start from `config` on the public start's own path over the process's scripted stages, with the transport the public start's rig names where that rig was built.
    fn public(&self, config: Config) -> (Result<Runtime, StartError>, Option<Wire>) {
        let gate = Arc::clone(&self.gate);
        self.public_with(config, move || Box::new(move |_| gate.pass()))
    }

    /// [`public`](Self::public) with `between` as the maker of what the polling thread runs between two turns.
    fn public_with(
        &self,
        config: Config,
        between: impl FnOnce() -> Box<dyn FnMut(u64)> + Send + 'static,
    ) -> (Result<Runtime, StartError>, Option<Wire>) {
        let reached = Arc::clone(&self.reached);
        let recorded = Arc::clone(&self.recorded);
        let (function, refuses) = (self.function, self.refuses);
        let (staged, unwritable) = (self.staged, self.unwritable);
        let dataplane = config.dataplane.config();
        let sized = (dataplane.receive, dataplane.reserve);
        let named = Arc::new(Mutex::new(None));
        let noted = Arc::clone(&named);
        let supervisor = self.supervisor.clone();
        let started = hosted_public_start(config, self.latch, move |script, wire| {
            reached.fetch_add(1, Ordering::SeqCst);
            let counted = Some(Arc::clone(&script.counted));
            *recorded.lock().unwrap_or_else(PoisonError::into_inner) = counted;
            script.fail.set(refuses);
            script.plant.set(staged);
            script.unwritable.set(unwritable);
            script.function.set(function);
            script.sized.set(Some(sized));
            script.supervisor.replace(supervisor);
            *noted.lock().unwrap() = Some(wire);
            between()
        });
        let named = *named.lock().unwrap();
        (started, named)
    }
}

/// Asserts that `started` was refused ahead of any native step as the configuration's own, naming `mappings`.
fn refused_as_mappings(started: Result<Runtime, StartError>, what: &str) {
    match started.err() {
        Some(StartError::Config(error)) => assert_eq!(error.field(), "mappings", "{what}"),
        other => panic!("{what}: refused as the configuration's: {other:?}"),
    }
}

/// The public start's own path, over the scripted stages: the rig it builds takes the lock of the mappings' directory, reads the inventory under that lock and names the port's own transport for its driver; the lock stays held while the dataplane is up and is given back behind a release that ran to its end. A lock another holder has, and a directory with no `mappings` file, each refuse the start as `Config` naming `mappings`, with no stage reached and the process's one start unspent, so the corrected start comes up in the same process.
///
/// The case rejects a public start that lends the silent transport, one that takes no lock or gives it up while its dataplane is up, one that keeps the lock behind a whole release, and one that answers a refused lock or an unreadable inventory as a stage or as a spent start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_public_start_holds_its_mappings_lock_while_it_serves_and_lends_the_port_s_own_transport() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("public");
    let scene = Scripted::new();
    let refused = refused_as_mappings;
    let holder = OwnerLock::acquire(&bound.root).expect("the case's own directory");
    refused(scene.public(bound.config()).0, "a lock another holder has");
    drop(holder);
    let mut absent = bound.config();
    absent.mappings = bound.root.join("empty/mappings");
    std::fs::create_dir(bound.root.join("empty")).expect("the case's own directory");
    refused(scene.public(absent).0, "a directory with no mappings file");
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );

    let (runtime, wire) = scene.public(bound.config());
    let runtime = runtime.expect("the corrected start comes up in the same process");
    assert_eq!(wire, Some(Wire::Port), "the public start lends the port");
    let stages: Vec<_> = runtime.stages().iter().map(|(stage, _)| *stage).collect();
    assert_eq!(stages, bringup_tests::UP);
    assert!(bound.held(), "the start holds its mappings' lock");
    let second = scene.public(bound.config()).0.err();
    assert_eq!(
        second,
        Some(StartError::Started),
        "beside a running runtime"
    );
    let report = runtime.stop();
    assert_eq!(report.outcome, Outcome::Stopped);
    let release = report
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
    assert!(!bound.held(), "a whole release gives the lock back");
}

/// The polling thread of a start blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on itself as the first act of its body and keeps them blocked while it serves. The start runs on the public start's own path over the scripted stages, from a thread of the case's own that first opens the three on itself: the polling thread is given a mask that holds none of them, so what it reads is its own call's and no inherited mask. That thread reads its mask twice: in the hook that runs where its rig is built, ahead of every stage, and in the hook between two turns, directly behind the reclaim in which a recovery of the port writes the driver's log. The starter reads its own mask behind the start and the stop: the three are as open on it as they were.
///
/// The case rejects a polling thread that keeps the mask it was started with, one whose call leaves `SIGTTOU` out, and one that blocks the three only behind its first stage, each at its first read; and one that lifts its block once its stages have run, at its second. It rejects a start that blocks the three on its starter for the polling thread to inherit: a host's own thread would then keep them blocked behind the start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_s_polling_thread_blocks_the_three_write_signals_ahead_of_its_stages_and_while_it_serves()
{
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("write-signals");
    let config = bound.config();
    let (ends, ended) = mpsc::channel();
    let starter = thread::spawn(move || {
        for signal in WRITE_SIGNALS {
            let open = crate::net::serving::only(signal);
            // SAFETY: `open` is an initialized set, a null old mask is valid, and `pthread_sigmask` changes the mask of this thread alone.
            let opened =
                unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &open, std::ptr::null_mut()) };
            assert_eq!(opened, 0, "signal {signal} is open on the starter");
        }
        let given = write_signals_masked();
        let (at_the_rig, built) = mpsc::channel();
        let (between_turns, turned) = mpsc::channel();
        let between = move || -> Box<dyn FnMut(u64)> {
            let _ = at_the_rig.send(write_signals_masked());
            let mut first = Some(between_turns);
            Box::new(move |_| {
                if let Some(first) = first.take() {
                    let _ = first.send(write_signals_masked());
                }
            })
        };
        let runtime = Scripted::new().public_with(config, between).0;
        let runtime = runtime.expect("the start comes up over the scripted stages");
        let serving = turned.recv_timeout(PROMPT);
        let release = runtime.stop().release;
        let behind = write_signals_masked();
        let _ = ends.send((given, built.try_recv(), serving, release, behind));
    });
    // The starter waits one prompt time for its first turn at the most, and its stop is its last call ahead of the send.
    let ended = ended.recv_timeout(2 * PROMPT);
    let (given, at_the_rig, between_turns, release, behind) =
        ended.expect("the starter's stop returns, and the starter tells what it read");
    starter.join().expect("the starter's thread returned");
    assert_eq!(
        given, [false; 3],
        "the premise: the starter's mask holds none of the three"
    );
    assert_eq!(
        at_the_rig,
        Ok([true; 3]),
        "SIGXFSZ, SIGPIPE and SIGTTOU in the polling thread's mask ahead of its stages"
    );
    assert_eq!(
        between_turns,
        Ok([true; 3]),
        "the three in the polling thread's mask between two turns"
    );
    let release = release.expect("the stop joined its polling thread");
    let release = release.expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
    assert_eq!(
        behind, [false; 3],
        "the starter's mask behind the start and the stop"
    );
}

/// A start whose polling thread cannot block the three write signals is refused at the thread's stage, with the cause of a refused thread, a release that ran no stage and no stage's time. The thread builds no rig and calls no stage, and the process's one start is unspent: the start behind it, whose thread blocks the three, comes up in the same scripted process and builds its rig. The seam `UNBLOCKED` refuses the block for the first start's thread alone, so the second start is the control.
///
/// The case rejects a polling thread that goes on with the mask it was started with: it builds its rig and runs its stages, and a log it then writes with its port held is answered with a signal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_polling_thread_cannot_block_the_write_signals_is_refused_at_its_thread_s_stage() {
    let scene = Scripted::new();
    UNBLOCKED.set(true);
    let refusal = match scene.start(config(), None, None) {
        Err(StartError::Stage(refusal)) => refusal,
        other => panic!(
            "a thread that cannot block the three refuses its start at a stage: {:?}",
            other.map(drop)
        ),
    };
    let at_its_thread = StageRefusal {
        stage: Stage::Thread,
        cause: Failure::Spawn(std::io::ErrorKind::Other),
        release: Ok(ReleaseReport::default()),
        times: Vec::new(),
    };
    assert_eq!(*refusal, at_its_thread);
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "the refused thread builds no rig"
    );
    let unspent = !scene.latch.load(Ordering::Acquire);
    assert!(unspent, "the process's one start is unspent");
    let runtime = scene.start(config(), None, None);
    let runtime = runtime.expect("the control: a thread that blocks the three comes up");
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        1,
        "the control's thread builds its rig"
    );
    let release = runtime.stop().release;
    let release = release.expect("the stop joined its polling thread");
    let release = release.expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
}

/// The sentence that says which program writes a mappings file, behind each line of a file the linked start could read no inventory from.
const BIND_WRITES: &str =
    "`kestrike-bind` writes this file when it binds this host's network device";

/// The printed line of a start refused as the configuration's own under the kind of its mappings: what a service's log holds of the refusal.
fn mappings_line(started: Result<Runtime, StartError>) -> String {
    match started.err() {
        Some(refused @ StartError::Config(ConfigError::Mappings(_))) => refused.to_string(),
        other => panic!("refused as the mappings': {other:?}"),
    }
}

/// A mappings path the linked start refuses reads as a sentence that names the path, in four rows: a directory that does not stand, a directory with no `mappings` file, a file that holds no line of a format this build reads, empty or of other text, and a file whose one `format=` line names a format this build does not read, the record of an earlier build. Each is refused as `Config` naming `mappings`, and its text is what a service's log holds of it. The first three files' lines end with the sentence that `kestrike-bind` writes the file; the line of a record of a format this build does not read names that format and the formats the build reads and writes, says that no release and no bind of this host follows on this boot, and has no word of the binder behind it.
///
/// The case rejects a start that prints the mappings' own error by its `Debug` form behind the path, one whose line of a directory that does not stand says anything but that it names no entry, one that names the path of none of the rows, and one that tells the reader of a record of another format that `kestrike-bind` writes the file.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_mappings_path_reads_as_a_sentence_that_names_the_path() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("refused-path");
    let scene = Scripted::new();
    let said = |mappings: &Path| {
        let mut config = bound.config();
        config.mappings = mappings.to_owned();
        mappings_line(scene.public(config).0)
    };
    let absent = bound.root.join("absent");
    let empty = bound.root.join("empty");
    // The rule of owner judges the directory's mode and the file's ahead of the file's text, so the case sets each behind its creation, where the process's umask no longer applies.
    std::fs::create_dir(&empty).expect("the case's own directory");
    let private = std::fs::set_permissions(&empty, Permissions::from_mode(0o700));
    private.expect("the case's own directory");
    let file = empty.join("mappings");
    // The system's own words for a file that is not there, read by the case's own open of it.
    let no_file = std::fs::File::open(&file).expect_err("the directory holds no file");
    let mut read = vec![said(&absent.join("mappings")), said(&file)];
    for text in [
        "",
        "no inventory\n",
        "format=3\nan earlier build's record\n",
    ] {
        std::fs::write(&file, text).expect("the case's own file");
        let closed = std::fs::set_permissions(&file, Permissions::from_mode(0o600));
        closed.expect("the case's own file");
        read.push(said(&file));
    }
    let other_format = format!(
        "mappings: {file:?}: the file holds no line of a format this build reads; {BIND_WRITES}"
    );
    let rows = [
        format!("mappings: the mappings' directory: {absent:?} names no entry"),
        format!("mappings: {file:?}: the file cannot be read: {no_file}; {BIND_WRITES}"),
        other_format.clone(),
        other_format,
        format!(
            "mappings: {file:?}: the file holds mappings format 3 in its format= line, and this build reads formats 4 to 5 and writes format 5; this start counts as a hosted client's start on this boot, so no release and no bind of this host follows on this boot: run no reset, take no other state directory, withhold the host and escalate with this output to the owner of the host's bindings; step 9 of RB-wave states the crossing, in which the build that wrote the record releases it"
        ),
    ];
    assert_eq!(
        read, rows,
        "a directory that does not stand, a directory with no file, an empty file, a file of other text, a record of another format"
    );
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
}

/// A refusal of an inventory by the check of the running host reads as a sentence behind the file's path, in each of its three states: a file written on another instance, a file whose record names another boot identity than the host reads now, and a running host whose own boot ID cannot be read. The first names the program that writes the file; the second says that the line clears no release and no bind and names no program; the third stands alone. The claim of the recorded function adds a state over a record of mappings format 5, which states the mark of the function it bound: a function at the recorded address that does not show that mark reads as a sentence of its own, with the way on and no word that a bind writes the file. Each is refused as `Config` naming `mappings`, behind the lock and the read of the file and ahead of every stage.
///
/// The case rejects a start that prints the check's error by its `Debug` form, for a function of another mark as for the three states, one that reads an unreadable host as a file of another boot, one that tells the reader of a file of another boot that `kestrike-bind` writes the file, and one that names the file in none of the three.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_inventory_of_another_host_or_boot_and_an_unread_host_each_read_as_a_sentence_behind_the_path()
{
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("stale");
    let scene = Scripted::new();
    let file = bound.root.join("mappings");
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    let mut earlier = mappings(false);
    earlier.boot = "earlier".into();
    // A record that states a mark the scratch host's function does not show: the scripted claim is the production one over that host.
    let mut exchanged = mappings(false);
    exchanged.marks.eni = Some(crate::bind::InstanceMark::of(u64::MAX));
    let stale = [
        (
            other,
            format!("the file was written on another instance; {BIND_WRITES}"),
        ),
        (
            earlier,
            "the boot identity the record names differs from the one this host reads now; this line clears no release and no bind: the Entry conditions of docs/runbooks/failover/RB-bind-volume.md say when this host takes them".to_owned(),
        ),
        (
            exchanged,
            "the record states the inode number of the bound function's directory under /sys/bus/pci/devices, and the function at the recorded address does not show it: it shows another, as where the interface was exchanged at that address inside the boot, or none that can be read; the way on is a reboot and a bind behind it, since this start bars every release and bind on this boot".to_owned(),
        ),
    ];
    for (inventory, sentence) in stale {
        let written = inventory.write(&file);
        written.expect("the case writes its own inventory");
        assert_eq!(
            mappings_line(scene.public(bound.config()).0),
            format!("mappings: {file:?}: {sentence}")
        );
    }
    let written = mappings(false).write(&file);
    written.expect("the case writes its own inventory");
    let unread = hosted_public_start(bound.config(), scene.latch, |script, _| {
        script.plant.set(Some(bringup_tests::Plant::Unidentified));
        Box::new(|_| {})
    });
    assert_eq!(
        mappings_line(unread),
        format!(
            "mappings: {file:?}: the running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so the file cannot be held to this host and this boot"
        ),
        "a state of the host, which a new bind does not correct, names no bind"
    );
}

/// The times of a start whose bring-up completed every stage.
fn came_up() -> Vec<(bringup::Stage, u64)> {
    bringup_tests::UP.iter().map(|stage| (*stage, 1)).collect()
}

/// A release held at `stage` behind the release stages `ran`. The cause is formed here, `Expired` at every stage, and is not the cause that stage returns: the arena's release, the registration's undo and an environment's finish over a live registration each return a cause of their own. The lines these rows hold read no cause.
fn held_at(stage: ReleaseStage, ran: &[ReleaseStage]) -> bringup::Release<Infallible> {
    Err(bringup::Held {
        stage,
        cause: bringup::Cause::Expired,
        ran: ran.to_vec(),
    })
}

/// The ending of a held release's line, behind the stage it is held at: a refused stage or a report that holds a release leaves the network function stopped or never probed, so the hold keeps its memory and the call leaves the process free to end.
const KEPT: &str = ": the process keeps the memory that release kept for its life, and this call leaves it free to end";

/// A refused stage's line names its stage and its cause and ends by how its release ended: a release that ran to its end; or a release held at a stage, where the process keeps the memory that release kept for its life and the call leaves it free to end, since a refusal that returns leaves the network function stopped or never probed. The rows are refusals formed here: a hold behind the port's stop stage and short of the registration's undo, the same with the stages' times taken, a hold at the undo, a hold behind the undo, a hold at the undo behind a refused attach, a hold behind the undo of a refused attach that took no lease, and two holds behind a start refused ahead of the attach each end in the one held line, by the stage the release is held at alone.
///
/// The case rejects a line that leaves out the stage's cause, a line whose ending turns on the stages that ran ahead of the hold or on the stages' times, which a caller may take, a line that tells a process to stay alive behind a refusal that returned, and a start that names the stage's refusal as its source, which a printer of the chain would print twice.
#[test]
fn a_refused_stage_s_line_names_its_stage_and_cause_and_ends_by_how_its_release_ended() {
    let pool = Failure::Driver(DriverError::Client(ClientError::Pool {
        data_cap: 24,
        boxes: 16,
        reserve: 9,
        ring: 12,
        batch: 8,
        data_room: 16_048,
    }));
    let short = "the stage Driver refused: the engine client refused its build: the reserve of 9 buffers, `dataplane.reserve`, is below the transport's receive ring of 12 plus one batch, `clients.batch`, of 8";
    let attach = bringup::Stage::PortAttach;
    let no_interface = bringup::StartError::PortAttach(DataplaneError::NoEni);
    let initialization = bringup::StartError::Environment(EnvError::Init(-1));
    let kept = RegistrationError {
        step: RegistrationStep::SpdkRegister,
        code: Some(-12),
        page: None,
        retained: true,
    };
    let behind_the_driver = |release| StageRefusal {
        stage: Stage::Driver,
        cause: pool.clone(),
        release,
        times: came_up(),
    };
    let behind_the_bring_up = |cause| StageRefusal {
        stage: Stage::Memory,
        cause,
        release: Ok(ReleaseReport {
            stages: RELEASE.to_vec(),
        }),
        times: came_up(),
    };
    let no_thread = std::io::ErrorKind::WouldBlock;
    let rows = [
        (
            behind_the_driver(Ok(ReleaseReport {
                stages: RELEASE.to_vec(),
            })),
            format!("{short}; the release ran to its end"),
        ),
        (
            behind_the_driver(held_at(ReleaseStage::ReceivePool, &RELEASE[..2])),
            format!("{short}; the release is held at ReceivePool{KEPT}"),
        ),
        (
            behind_the_driver(held_at(ReleaseStage::Undo, &RELEASE[..5])),
            format!("{short}; the release is held at Undo{KEPT}"),
        ),
        (
            StageRefusal {
                times: Vec::new(),
                ..behind_the_driver(held_at(ReleaseStage::ReceivePool, &RELEASE[..2]))
            },
            format!("{short}; the release is held at ReceivePool{KEPT}"),
        ),
        (
            behind_the_driver(held_at(ReleaseStage::PortClose, &RELEASE[..6])),
            format!("{short}; the release is held at PortClose{KEPT}"),
        ),
        (
            StageRefusal {
                stage: Stage::Dataplane(attach),
                cause: Failure::Dataplane(no_interface),
                release: held_at(
                    ReleaseStage::Undo,
                    &[ReleaseStage::CallerStop, ReleaseStage::PortStop],
                ),
                times: came_up()[..4].to_vec(),
            },
            format!(
                "the stage Dataplane(PortAttach) refused: PortAttach(NoEni); the release is held at Undo{KEPT}"
            ),
        ),
        (
            StageRefusal {
                stage: Stage::Dataplane(attach),
                cause: Failure::Dataplane(bringup::StartError::PortAttach(DataplaneError::NoEni)),
                release: held_at(
                    ReleaseStage::EnvironmentFinish,
                    &[
                        ReleaseStage::CallerStop,
                        ReleaseStage::PortStop,
                        ReleaseStage::Undo,
                        ReleaseStage::CallerDetach,
                    ],
                ),
                times: came_up()[..4].to_vec(),
            },
            format!(
                "the stage Dataplane(PortAttach) refused: PortAttach(NoEni); the release is held at EnvironmentFinish{KEPT}"
            ),
        ),
        (
            StageRefusal {
                stage: Stage::Dataplane(bringup::Stage::Registration),
                cause: Failure::Dataplane(bringup::StartError::Registration(kept)),
                release: held_at(ReleaseStage::EnvironmentFinish, &[ReleaseStage::PortStop]),
                times: came_up()[..2].to_vec(),
            },
            format!(
                "the stage Dataplane(Registration) refused: Registration({kept:?}); the release is held at EnvironmentFinish{KEPT}"
            ),
        ),
        (
            StageRefusal {
                stage: Stage::Dataplane(bringup::Stage::Environment),
                cause: Failure::Dataplane(initialization),
                release: held_at(ReleaseStage::ArenaRelease, &[]),
                times: came_up()[..1].to_vec(),
            },
            format!(
                "the stage Dataplane(Environment) refused: Environment(Init(-1)); the release is held at ArenaRelease{KEPT}"
            ),
        ),
        (
            behind_the_bring_up(Failure::Budget(EngineBudgetExceeded {
                limit: 100,
                used: 60,
                requested: 50,
            })),
            "the stage Memory refused: the budget, `dataplane.engine_bytes`, does not hold the clients' memory: 110 bytes are needed, 60 charged and 50 more, and the limit is 100; the release ran to its end".to_owned(),
        ),
        (
            behind_the_bring_up(Failure::Sources(SourcesError::Capacity)),
            format!(
                "the stage Memory refused: a `ReadResponse` buffer is shorter than one fragment, {FRAGMENT_LEN} bytes; the release ran to its end"
            ),
        ),
        (
            StageRefusal {
                stage: Stage::Thread,
                cause: Failure::Spawn(no_thread),
                release: Ok(ReleaseReport::default()),
                times: Vec::new(),
            },
            format!(
                "the stage Thread refused: the operating system refused the polling thread: {no_thread}; the release ran to its end"
            ),
        ),
    ];
    let (read, held): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .map(|(refusal, line)| {
            let read = refusal.to_string();
            let handed: Box<dyn std::error::Error> = Box::new(refusal.clone());
            assert_eq!(handed.to_string(), read, "the refusal is an error");
            let start: Box<dyn std::error::Error> = Box::new(StartError::Stage(Box::new(refusal)));
            assert!(
                start.source().is_none(),
                "a start prints the stage's line as its own and names no source"
            );
            assert_eq!(
                start.to_string(),
                read,
                "a start's line of a stage is the stage's"
            );
            (read, line)
        })
        .unzip();
    assert_eq!(read, held);
}

/// A start whose polling thread cannot block its three write signals prints the line of a refused polling thread: the thread's stage, the cause in the words that hold for a creation the operating system refused and for a block it refused alike, with the kind the start gives it, and a release that ran to its end. The refusal is the start's own, through the seam `UNBLOCKED`.
///
/// The case rejects a line that says the operating system gave no polling thread, which is false of a thread that ran and was refused its block, and a line that leaves out the kind.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_refused_block_of_the_write_signals_reads_as_a_refused_polling_thread() {
    let scene = Scripted::new();
    UNBLOCKED.set(true);
    let refused = match scene.start(config(), None, None) {
        Err(refused) => refused,
        other => panic!(
            "a thread that cannot block the three refuses its start: {:?}",
            other.map(drop)
        ),
    };
    let kind = std::io::ErrorKind::Other;
    assert_eq!(
        refused.to_string(),
        format!(
            "the stage Thread refused: the operating system refused the polling thread: {kind}; the release ran to its end"
        )
    );
}

/// A stop's report that holds a release prints how that release ended, in the words a refused stage's line ends with: a release that ran to its end, one held at the port's own stop, one held at a pool behind the port's stop stage and short of the registration's undo, one held behind the undo, and a release that ran to its end under a report whose outcome is `Contained`. A report that holds no release, the one a stop gives that returned on a containment's notice, prints the one line of a stop that tells a process to stay alive: the row's report is the containment's cases' own fixture of such a stop.
///
/// The case rejects a line that turns on the report's outcome, one that words a held release by the stages that ran ahead of the hold, one that tells a process to stay alive behind a report that holds a release, and one that prints a contained stop's report as a release that ran to its end.
#[test]
fn a_stop_s_report_reads_its_release_as_a_refused_stage_s_line_ends() {
    let report = |outcome, release| StopReport {
        outcome,
        release: Some(release),
    };
    let whole = Ok(ReleaseReport {
        stages: RELEASE.to_vec(),
    });
    let unproven = Outcome::Contained;
    let rows = [
        (
            report(Outcome::Stopped, whole),
            "the stop's release ran to its end".to_owned(),
        ),
        (
            report(unproven, held_at(ReleaseStage::PortStop, &RELEASE[..1])),
            format!("the stop's release is held at PortStop{KEPT}"),
        ),
        (
            report(unproven, held_at(ReleaseStage::ReceivePool, &RELEASE[..2])),
            format!("the stop's release is held at ReceivePool{KEPT}"),
        ),
        (
            report(
                Outcome::Stopped,
                held_at(ReleaseStage::ArenaRelease, &RELEASE[..10]),
            ),
            format!("the stop's release is held at ArenaRelease{KEPT}"),
        ),
        (
            report(unproven, Ok(ReleaseReport::default())),
            "the stop's release ran to its end".to_owned(),
        ),
        (
            contained::on_the_notice(),
            "the stop returned on a containment's notice and joined no thread: every stage the start completed counts as held, and the process and that memory are to stay alive until the host or the device is confirmed contained from outside".to_owned(),
        ),
    ];
    for (report, line) in rows {
        assert_eq!(report.to_string(), line);
    }
}

/// The already-started line says which earlier starts leave a process so, a contained start among them, a refused configuration's line under a start is the configuration's own, which opens with its field, and a contained start's line names the stages the start had completed and tells the process to stay alive, in the words of the kind's own text.
///
/// The case rejects an already-started line that names a runtime that ran alone, one that leaves out a contained start, behind which a later start reads this line while the process is to stay alive, a start's line that puts words ahead of a refused configuration's field, a start that names the configuration's refusal as its source, which a printer of the chain would print twice, and a contained start that prints by its `Debug` form, which names the stages and says nothing of what the process is to do.
#[test]
fn the_already_started_line_names_the_starts_that_read_it_and_a_refused_configuration_keeps_its_own_line()
 {
    assert_eq!(
        StartError::Started.to_string(),
        "an earlier start in this process spent or still holds the process's one native environment: a runtime that ran, a start that failed in or behind the environment's initialization, kept a mapping or unwound, a start that was contained, or a start under way; this call took no native step"
    );
    let refused = StartError::Config(ConfigError::Recovery);
    assert_eq!(
        refused.to_string(),
        "dataplane.recovery: the deadline of an in-place recovery of the port is zero, and a watched deadline is above zero"
    );
    assert!(
        std::error::Error::source(&refused).is_none(),
        "a start prints the configuration's line as its own and names no source"
    );
    // The value is the one the containment's cases hold a contained start to: the stages ahead of the refusing one.
    let contained = StartError::Contained {
        held: bringup_tests::UP[..2].to_vec(),
    };
    assert_eq!(
        contained.to_string(),
        "the start was contained with the bring-up's stages [Arena, Environment] completed: the call joined nothing, the polling thread may be held for the life of the process, and the process is to stay alive until the host or the device is confirmed contained from outside"
    );
}

/// What the hook of [`Unwinds`] panics with.
const UNWINDS: &str = "the case's body unwinds between two turns";

/// The hook of a body that unwinds between two turns behind its start's return, which [`unwinding`] and the rows of the serving thread's case share. Until it is armed a call of the hook does nothing; behind the arming a call notes itself and panics with [`UNWINDS`]. A starter arms it where its start has returned: a containment that the unwind tells ahead of the starter's read of its word takes that word's place, and the start then returns contained.
#[derive(Default)]
struct Unwinds {
    armed: Arc<AtomicBool>,
    noted: Arc<AtomicBool>,
}

impl Unwinds {
    /// What the polling thread runs between two turns.
    fn hook(&self) -> impl FnMut(u64) + Send + 'static {
        let (armed, noted) = (Arc::clone(&self.armed), Arc::clone(&self.noted));
        move |_| {
            if armed.load(Ordering::SeqCst) {
                noted.store(true, Ordering::SeqCst);
                panic!("{UNWINDS}");
            }
        }
    }

    /// Arms the hook: its next call notes itself and panics.
    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    /// Whether an armed call of the hook noted itself.
    fn noted(&self) -> bool {
        self.noted.load(Ordering::SeqCst)
    }

    /// Returns once the polling thread has reached the armed hook, which notes that ahead of its panic, so the thread's unwind can still be under way.
    ///
    /// # Panics
    ///
    /// Where the hook is not reached inside [`PROMPT`] of this call.
    fn reached(&self) {
        let began = Instant::now();
        while !self.noted() {
            assert!(
                began.elapsed() < PROMPT,
                "the polling thread turns behind the start's return"
            );
            thread::yield_now();
        }
    }
}

/// A runtime on the public start's own path whose polling thread unwinds between two turns: the hook of [`Unwinds`] panics once the start has returned, and this returns once the polling thread has reached the armed hook.
///
/// Nothing here bounds the start. A wait for the hook that fails drops the runtime on this thread, and that drop waits with no bound for a containment's notice or the polling thread's end. So a caller runs its body in a child under [`run_in_scratch`], whose deadline ends a case that stalls at either.
fn unwinding(scene: &Scripted, bound: &Bound) -> Runtime {
    let unwinds = Unwinds::default();
    let hook = unwinds.hook();
    let between = move || -> Box<dyn FnMut(u64)> { Box::new(hook) };
    let runtime = scene.public_with(bound.config(), between).0;
    // The arm stands behind the start's return: a containment that the unwind tells ahead of the starter's read of its word takes that word's place, and the start then returns contained.
    unwinds.arm();
    let runtime = runtime.expect("the start comes up ahead of its first turn");
    unwinds.reached();
    runtime
}

/// The hook that [`unwinding`] and the rows of the serving thread's case share holds its panic until it is armed: a call ahead of the arming returns and notes nothing, and a call behind it notes itself and panics with [`UNWINDS`].
///
/// The case rejects a hook that panics at its first call, whether its start has returned or not. Under such a hook a containment that the unwind tells ahead of the starter's read of its word takes that word's place. No caller of [`unwinding`] plants such a containment, so none of them fails on that hook.
#[test]
fn the_hook_of_an_unwinding_body_neither_notes_nor_panics_until_it_is_armed() {
    let unwinds = Unwinds::default();
    let mut hook = unwinds.hook();
    let early = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(0)));
    assert_eq!(
        (early.is_ok(), unwinds.noted()),
        (true, false),
        "a call ahead of the arming: whether it returned, whether it noted itself"
    );
    unwinds.arm();
    let late = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(0)));
    let panic = late.expect_err("the armed hook panics");
    assert_eq!(
        (
            panic.downcast_ref::<String>().map(String::as_str),
            unwinds.noted()
        ),
        (Some(UNWINDS), true),
        "a call behind the arming: its panic, whether it noted itself"
    );
}

/// Stops `runtime`, whose polling thread unwound: the stop resumes that panic on its caller behind the thread's join.
fn resumed(runtime: Runtime) {
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime.stop()));
    assert!(
        stopped.is_err(),
        "the stop resumes the polling thread's panic"
    );
}

/// A polling thread that unwinds closes admission: no turn runs behind it, so a request submitted then could only wait out its deadline. Each later `lend` and `get` is refused `Stopped`, as behind a stop, once the thread's frames are gone; the case waits for the first such refusal within its bound and then submits.
///
/// The case rejects a runtime that closes admission in its stop alone, and so admits a get that nothing will ever turn.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_polling_thread_that_unwinds_closes_admission() {
    const ID: &str =
        "native::hosted::runtime_tests::a_polling_thread_that_unwinds_closes_admission";
    run_in_scratch(ID, Duration::from_secs(120), || {
        let bound = Bound::new("closed");
        let runtime = unwinding(&Scripted::new(), &bound);
        let handle = runtime.handle();
        let began = Instant::now();
        while handle.lend().is_ok() {
            assert!(
                began.elapsed() < PROMPT,
                "admission closes once the polling thread has unwound"
            );
            thread::yield_now();
        }
        assert_eq!(handle.lend().unwrap_err().cause, Refusal::Stopped);
        let refused = handle.get(KEY, 0, handle.now_us() + FAR_US);
        assert_eq!(refused.unwrap_err().cause, Refusal::Stopped);
        resumed(runtime);
    });
}

/// The limits of the one-entry table under the cases that spawn a polling thread whose body turns no driver, which submit no request.
const WORD_ONLY: Limits = Limits {
    metadata_cap: 1,
    body_cap: 0,
};

/// How long the telling thread of a case of a start's wait holds its word, so that the waiting thread blocks: a wait that finds its word waiting does not park, and so makes nothing for its thread. A waiting thread that comes to both of a case's waits later than the hold finds its word waiting at each, and the case then passes on a channel's receive too.
const HELD: Duration = Duration::from_millis(20);

/// A first start on a thread leaves on it what a second leaves: on a fresh thread, a first start and its stop move the thread's live bytes by what a second start and its stop move them.
///
/// A thread's live bytes rise where a block is allocated and fall where it is freed, and a start hands blocks to its polling thread, which frees them, its spawn's closure among them, so the calling thread's count is never back at its first reading behind one start and its stop: each pair moves it by the same bytes, and what a wait makes once for its thread and keeps moves the first pair's count alone. The polling thread holds its word until its starter has had time to block, and turns until the stop closes admission, so the starter has returned from its wait when the thread's frames free what the two share.
///
/// The case rejects a starter that waits in a channel's receive: the first receive that blocks on a thread makes the channel's context of that thread, 48 bytes that the thread keeps until it ends. It passes a wait that makes the same bytes at every call, which [`a_wait_for_a_start_s_word_allocates_nothing_on_its_thread`] rejects. Both cases count the global allocator on a thread that the Rust runtime started: the runtime's handle of a thread it did not start comes from the system allocator, and no case holds it.
#[test]
fn a_start_s_wait_leaves_nothing_on_its_calling_thread() {
    const ID: &str =
        "native::hosted::runtime_tests::a_start_s_wait_leaves_nothing_on_its_calling_thread";
    crate::exact_child::run(ID, PROMPT, || {
        let pair = || {
            let before = crate::instrument::live_bytes();
            let started = spawn(Shell::new(Table::new(1, WORD_ONLY), 1), |shell, tell| {
                thread::sleep(HELD);
                tell.send(Ok(Vec::new()));
                let mut work = Vec::new();
                loop {
                    let (now_us, closed) = shell.lock.drain(&mut work);
                    if closed {
                        return Ok(ReleaseReport::default());
                    }
                    shell.lock.idle(now_us + 1_000);
                }
            });
            let runtime = started.expect("a polling thread that tells times starts");
            drop(runtime.stop());
            (crate::instrument::live_bytes().wrapping_sub(before)).cast_signed()
        };
        let (first, second) = (thread::spawn(move || (pair(), pair())).join())
            .expect("two starts and their stops returned");
        assert_eq!(
            first, second,
            "a first start and its stop moved their thread's live bytes by other bytes than a second pair"
        );
    });
}

/// A start's wait makes nothing and keeps nothing on its thread: across a first and a second wait of a fresh thread, each for a word that another thread tells [`HELD`] later, the waiting thread's allocation count and its live bytes stand where they stood.
///
/// The word and its ending are made, and the telling thread spawned, ahead of each wait's first reading, the word that is told owns no block, and the telling thread is joined behind the second reading, so the two readings hold the wait alone.
///
/// The case rejects a wait in a channel's receive, at its first wait, and a wait that makes a block at every call, at each.
#[test]
fn a_wait_for_a_start_s_word_allocates_nothing_on_its_thread() {
    const ID: &str =
        "native::hosted::runtime_tests::a_wait_for_a_start_s_word_allocates_nothing_on_its_thread";
    crate::exact_child::run(ID, PROMPT, || {
        let counts = || {
            (
                crate::instrument::allocations(),
                crate::instrument::live_bytes(),
            )
        };
        let wait = move || {
            let tell = Arc::new(Tell::new());
            let ending = tell.ending();
            let telling = thread::spawn(move || {
                thread::sleep(HELD);
                ending.send(7_u64);
            });
            let before = counts();
            let told = tell.told();
            let after = counts();
            telling.join().expect("the telling thread ended");
            assert_eq!(told, Some(7));
            (before, after)
        };
        let waits = (thread::spawn(move || [wait(), wait()]).join()).expect("two waits returned");
        for (nth, (before, after)) in waits.into_iter().enumerate() {
            assert_eq!(
                before, after,
                "wait {nth} moved its thread's allocation count or its live bytes"
            );
        }
    });
}

/// A polling thread that unwinds ahead of its word ends its starter's wait, and the starter resumes the thread's panic behind the thread's join.
///
/// The case rejects a starter's wait that a word alone ends, under which the start does not return and the case's bound passes, and one that reads the thread's end as a word.
#[test]
fn a_polling_thread_that_unwinds_ahead_of_its_word_resumes_its_panic_on_its_starter() {
    const ID: &str = "native::hosted::runtime_tests::a_polling_thread_that_unwinds_ahead_of_its_word_resumes_its_panic_on_its_starter";
    crate::exact_child::run(ID, PROMPT, || {
        let shell = Shell::new(Table::new(1, WORD_ONLY), 1);
        let start = || {
            spawn(shell, |_, _| {
                panic!("the case's thread unwinds ahead of its word")
            })
        };
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start));
        let panic = (started.map(drop)).expect_err("the start resumes the thread's panic");
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"the case's thread unwinds ahead of its word")
        );
    });
}

/// A start that was told a refusal returns that refusal where its polling thread then unwound: the join behind the told refusal forgets the payload of that panic, so a payload whose destructor panics costs the start nothing and its record stays empty.
///
/// The case rejects a join that drops the payload, under which the start unwinds with the destructor's panic and `bomb` stands in the record.
#[test]
fn a_start_told_a_refusal_forgets_the_payload_of_a_panic_that_ended_its_polling_thread() {
    let (cause, release) = (
        Failure::Spawn(std::io::ErrorKind::Other),
        Ok(ReleaseReport::default()),
    );
    let refusal = StartError::stage(Stage::Thread, cause, release, Vec::new());
    let dropped = Dropped::default();
    let (tells, bomb) = (refusal.clone(), Bomb(Arc::clone(&dropped)));
    let start = move || {
        spawn(Shell::new(Table::new(1, WORD_ONLY), 1), move |_, tell| {
            tell.send(Err(tells));
            std::panic::panic_any(bomb)
        })
    };
    let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start)).ok();
    let returned = started.map(|started| started.err());
    assert_eq!(
        (returned, dropped.lock().unwrap().clone()),
        (Some(Some(refusal)), Vec::new()),
        "the start returns the refusal it was told and runs no destructor of the payload"
    );
}

/// A dropped runtime forgets the payload of a panic that ended its polling thread: over a polling thread that tells its start and then unwinds with a payload whose destructor panics, the drop returns in a body that returns, and in a body that unwinds the body's own panic reaches its catch with its own payload. Neither drop runs the payload's destructor, so each record stays empty. The drop's steps wait for the polling thread's end themselves.
///
/// The case runs in a child, since a drop that drops the payload on a thread that unwinds aborts the process: that drop fails the case at the child's end. The first row rejects a drop that forgets the payload only on a thread that unwinds, and both rows reject a drop that drops it inside a catch, which leaves `bomb` in the record.
#[test]
fn a_dropped_runtime_forgets_the_payload_of_a_panic_that_ended_its_polling_thread() {
    const ID: &str = "native::hosted::runtime_tests::a_dropped_runtime_forgets_the_payload_of_a_panic_that_ended_its_polling_thread";
    const WORDS: &str = "the case's body unwinds with its runtime";
    crate::exact_child::run(ID, Duration::from_secs(60), || {
        let row = |unwinds: bool| {
            let ends = if unwinds { "panics" } else { "returns" };
            eprintln!("row: the runtime's drop in a body that {ends}");
            let dropped = Dropped::default();
            let bomb = Bomb(Arc::clone(&dropped));
            let started = spawn(Shell::new(Table::new(1, WORD_ONLY), 1), move |_, tell| {
                tell.send(Ok(Vec::new()));
                std::panic::panic_any(bomb)
            });
            let runtime = started.expect("a polling thread that tells times starts");
            let body = move || {
                let _owned = runtime;
                if unwinds {
                    std::panic::panic_any(WORDS);
                }
            };
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).err();
            let ended =
                ended.map(|panic| *panic.downcast_ref::<&str>().unwrap_or(&"another payload"));
            (ended, dropped.lock().unwrap().clone())
        };
        assert_eq!(
            [row(false), row(true)],
            [(None, Vec::new()), (Some(WORDS), Vec::new())],
            "each row: the panic its body ended with, the destructors that ran"
        );
    });
}

/// A polling thread that unwinds keeps the lock of its mappings' directory with the process: the bring-up runs no release stage behind an unwind and leaves the port, the pools and the arena as a held release leaves them, so no other process is to bind that directory or start on it. The lock is a real one, and behind the thread's join a second acquisition of it is refused as held. The panic the stop resumes stands behind the asking a refused start takes: the thread's stages were asked once to show the network function stopped, its bus mastering off and no request of its own pending, and the function's command register reads bus mastering off.
///
/// The case rejects a polling thread that keeps the lock only behind a release that returned held, and gives it up with its own frames where a stage, a hook or the body unwinds. It rejects as well a thread whose unwind passes that asking by, so that its stop resumes a panic with the asking not made.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_polling_thread_that_unwinds_keeps_its_mappings_lock_with_the_process() {
    const ID: &str = "native::hosted::runtime_tests::a_polling_thread_that_unwinds_keeps_its_mappings_lock_with_the_process";
    run_in_scratch(ID, Duration::from_secs(120), || {
        let bound = Bound::new("unwound");
        let scene = Scripted::new();
        resumed(unwinding(&scene, &bound));
        assert!(
            bound.held(),
            "the lock stays with the process behind the thread's unwind"
        );
        let steps = scene.steps();
        assert_eq!(
            (steps.clears(), steps.function()),
            (1, Some(QUIET)),
            "the function behind the resumed panic: asked once, and bus mastering reads off"
        );
    });
}

/// A bring-up that unwinds reaches its starter only with its network function shown stopped: the polling thread takes, behind the unwind, the asking it takes behind a refusal, and resumes the panic on its starter only where that asking shows the function stopped, its bus mastering off and no request of its own pending, or the start probed nothing. Each row plants one unwind in a scripted stage, on the public start's own path, over a real lock.
///
/// The arena's stage unwinds ahead of the environment's, whose probe turns bus mastering on: the stages are asked nothing, the register stands as it stood, and the starter gets the stage's panic. The registration's stage and the port's attach unwind behind the probe, with no port to stop and the environment holding the function: the stages are asked once, the clear reads back, and the starter gets the panic. The map's stage unwinds with a port attached, which the scripted stages give a receive pool from its attach on, so that its drop stops it: the stages are asked once all the same. Where the registration's stage unwinds and the clear then fails at its write, and where the environment's own stage unwinds over a register that reads bus mastering on, which no port of the start holds, the stages are asked once. Where a start refused at its environment's stage, behind its native initialization's call, has its function's stop unwind, they are asked once, by the thread, which catches that unwind behind a bring-up that returned. Where a start refused at its port's attach has its function's stop unwind, they are asked twice: by the release, whose asking's unwind leaves the bring-up's call, and then by the thread, which catches the second. In each of the four the polling thread tells the containment and parks for good with the notice of a function in reach, and the starter gets `Contained`, naming the stages the start completed, and no panic. In every row the lock of the mappings' directory stays held.
///
/// The body runs in a child of its own under a bound of 120 seconds. Its last four rows and the start behind them each leave a polling thread parked for good, which ends with that child alone. A form of the rule that parks with no containment told leaves its start waiting, and the bound then ends the child.
///
/// The last start unwinds behind the environment's finish: its port's attach refuses, the release shows the function stopped at its port's stop stage and finishes the environment, and the caller's place ahead of the arena's release then unwinds, as a count that panics there does. The scripted function reads bus mastering on again behind that finish, as under another holder. The thread asks, by a read alone, since the finished environment holds no port: the register stands as it stood, and the start is held in reach.
///
/// The case rejects a start that resumes a panic of its bring-up with the function's register unread; an asking that is skipped where the stage of the port's attach was entered, or where a port stands; an asking of its own for an unwind, which asks, or parks, for a start that probed nothing; a lock given back with the unwound frames or ahead of the proof; a hold that is skipped where the clear does not read back; an unwind inside the environment's stage read as a start that probed nothing, as by a reading that counts that stage only once it completed; and a panic of the function's stop that reaches the starter, whether the thread asked behind a bring-up that returned or behind one that unwound. Its last start rejects stages that count the start as in control of its function behind the environment's finish: the thread's asking then writes the clear to a function its environment holds no longer, and resumes the panic over a register it changed.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_bring_up_that_unwinds_reaches_its_starter_only_with_its_function_shown_stopped() {
    run_in_scratch(UNWOUND, Duration::from_secs(120), || {
        use bringup::Stage as Up;
        use bringup_tests::Plant::{ClearUnwinds, Unwinds};
        // The stage that unwinds, how often the stages are then asked to show the function stopped, its bus mastering off and no request of its own pending, the function's command register where the stages dropped, and the scripted acquisitions the start entered; an unwind runs no release stage.
        let resumed = [
            (Up::Arena, 0, LIVE, 1),
            (Up::Registration, 1, QUIET, 3),
            (Up::PortAttach, 1, QUIET, 4),
            (Up::Map, 1, QUIET, 5),
        ];
        for (stage, asked, register, entered) in resumed {
            let bound = Bound::new(&format!("unwound-{stage:?}"));
            let scene = Scripted {
                staged: Some(Unwinds(stage)),
                ..Scripted::new()
            };
            let start = || scene.public(bound.config()).0;
            let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start));
            let panic = (started.map(drop)).expect_err("the start resumes the stage's panic");
            assert_eq!(
                panic.downcast_ref::<String>(),
                Some(&format!("the scripted {stage:?} stage unwinds")),
                "{stage:?}: the stage's own panic"
            );
            let steps = scene.steps();
            assert_eq!(steps.read(), (entered, 0), "{stage:?}: the steps");
            let function = (steps.clears(), steps.function());
            assert_eq!(function, (asked, Some(register)), "{stage:?}: the function");
            assert!(bound.held(), "{stage:?}: the lock outlives the unwind");
        }
        // The starts whose function is not shown stopped: each returns `Contained`, naming the stages it completed, while its polling thread parks behind the askings counted here.
        let registration = Some(Unwinds(Up::Registration));
        let unshown = [
            (
                "an unwind behind the probe whose clear fails at its write",
                Scripted {
                    staged: registration,
                    unwritable: true,
                    ..Scripted::new()
                },
                1,
                2,
            ),
            (
                "an unwind inside the environment's stage over a register that reads bus mastering on",
                Scripted {
                    staged: Some(Unwinds(Up::Environment)),
                    ..Scripted::new()
                },
                1,
                1,
            ),
            (
                "a start refused at its environment's stage whose function's stop unwinds",
                Scripted {
                    refuses: Some(Up::Environment),
                    staged: Some(ClearUnwinds),
                    ..Scripted::new()
                },
                1,
                1,
            ),
            (
                "a start refused at its port's attach whose function's stop unwinds",
                Scripted {
                    refuses: Some(Up::PortAttach),
                    staged: Some(ClearUnwinds),
                    ..Scripted::new()
                },
                2,
                4,
            ),
        ];
        for (at, (what, scene, asked, completed)) in unshown.into_iter().enumerate() {
            let bound = Bound::new(&format!("unwound-unshown-{at}"));
            let (told, parked) = mpsc::channel();
            // The maker runs on the polling thread, where the park's notice is written.
            let on_polling_thread = move || -> Box<dyn FnMut(u64)> {
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = told.send(why.to_owned());
                })));
                Box::new(|_| {})
            };
            let started = scene.public_with(bound.config(), on_polling_thread).0;
            let held = bringup_tests::UP[..completed].to_vec();
            assert_eq!(
                started.err(),
                Some(StartError::Contained { held }),
                "{what}: the start returns contained, with the stages it completed"
            );
            let notice = parked.recv_timeout(PROMPT);
            let in_reach = Ok(HELD_IN_REACH.to_owned());
            assert_eq!(notice, in_reach, "{what}: the polling thread parks");
            assert_eq!(scene.steps().clears(), asked, "{what}: the askings");
            assert!(bound.held(), "{what}: the parked thread keeps the lock");
        }
        // An unwind behind the environment's finish. The observer stands in the caller's place ahead of the arena's release, where a count that panics unwinds.
        const PLACE: &str = "the place ahead of the arena's release unwinds";
        struct Panics;
        impl Observer for Panics {
            fn ahead_of_arena_release(&mut self, _view: bool) {
                panic!("{PLACE}");
            }
        }
        let (bound, scene) = (Bound::new("unwound-behind-finish"), Scripted::new());
        let (told, parked) = mpsc::channel();
        let on_polling_thread = move || {
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                let _ = told.send(why.to_owned());
            })));
        };
        let config = bound.config();
        let scripted = scene.scripted(&config, Some(Up::PortAttach), None, on_polling_thread);
        let prepare = move |script: &Script| {
            script.reprobed.set(true);
            scripted(script)
        };
        let start = || {
            let observer = || -> Box<dyn Observer> { Box::new(Panics) };
            bringup_tests::hosted_start_observed(config, scene.latch, prepare, observer).err()
        };
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(start));
        let started = started.map_err(|panic| panic.downcast_ref::<String>().cloned());
        let steps = scene.steps();
        let held = bringup_tests::UP[..4].to_vec();
        assert_eq!(
            (started, steps.clears(), steps.behind_asking()),
            (Ok(Some(StartError::Contained { held })), 2, Some(LIVE)),
            "an unwind behind the environment's finish: the start is held in reach behind the \
             release's asking and the thread's, and the thread's asking wrote nothing"
        );
        let notice = parked.recv_timeout(PROMPT);
        let in_reach = Ok(HELD_IN_REACH.to_owned());
        assert_eq!(
            notice, in_reach,
            "behind the finish: the polling thread parks"
        );
    });
}

/// A polling thread that unwinds while it serves is held by the public start's supervisor where its port's clear is not shown. The start runs on the public start's own path under that supervisor, which parks the thread that asks it to contain, and the body's hook panics between two turns, behind the port's start, so the unwind drops a port that may reach memory and the drop stops it. Over a register that reads all zeroes that stop's clear proves nothing: the port asks the supervisor, the containment is told, the thread parks inside the unwind with the supervisor's own notice, and a stop of the runtime returns its contained report, with no release and no panic. The stages are asked nothing, since the thread never leaves the unwind, and the lock stays held.
///
/// The control runs the same unwind over the live register: the port's clear reads back, nothing parks, the stop resumes the hook's panic, and the register reads bus mastering off.
///
/// The third row runs it over a register the start's claim cannot write. The port's drop clears through the port's own access and reads the clear back, so nothing asks the supervisor; the thread's asking then makes a second clear, which fails at its write. The thread tells the containment and parks behind the catch with the notice of a function in reach, behind one asking and with the lock held; a get behind that park is refused `Contained`, and a stop returns its contained report in the panic's place.
///
/// The case rejects a port that asks no supervisor from its drop, or none while its thread panics; a `Parked` whose `contain` returns; and a catch that takes the thread to the asking ahead of the port's drop, and so lets it pass the supervisor's hold and go on to its starter. The control rejects a fixture that parks whatever the register reads. The third row rejects a thread that parks behind its caught unwind with nothing told, whose handles then admit requests that no turn will run and whose stop waits on it for good, and one that resumes its panic with the function in reach.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serving_thread_that_unwinds_is_held_by_its_supervisor_where_its_port_s_clear_is_not_shown() {
    run_in_scratch(UNWOUND_SERVING, Duration::from_secs(120), || {
        // A runtime of `scene` whose polling thread has reached the armed hook between two turns, with what a park of that thread tells: the hook notes itself ahead of its panic, so the thread's unwind can still be under way. The hook is the one [`unwinding`] uses, armed where the start has returned to this thread.
        let unwound = |scene: &Scripted, bound: &Bound| {
            let (told, tells) = mpsc::channel();
            let unwinds = Unwinds::default();
            let hook = unwinds.hook();
            // The maker runs on the polling thread, where a park writes its notice.
            let between = move || -> Box<dyn FnMut(u64)> {
                crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                    let _ = told.send(why.to_owned());
                })));
                Box::new(hook)
            };
            let runtime = scene.public_with(bound.config(), between).0;
            unwinds.arm();
            let runtime = runtime.expect("the start comes up ahead of its first turn");
            unwinds.reached();
            (runtime, tells)
        };
        let parking = || Scripted {
            supervisor: Some(Arc::new(super::Parked)),
            ..Scripted::new()
        };
        // What a stop returns on a containment's notice: no release, and no panic of the thread it did not join.
        let contained = StopReport {
            outcome: Outcome::Contained,
            release: None,
        };

        let control = Bound::new("unwound-serving-control");
        let scene = parking();
        let (runtime, tells) = unwound(&scene, &control);
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime.stop()));
        let panic = (stopped.map(drop)).expect_err("the stop resumes the hook's panic");
        assert_eq!(
            panic.downcast_ref::<String>().map(String::as_str),
            Some(UNWINDS)
        );
        assert_eq!(tells.try_recv().ok(), None, "nothing parks");
        let register = scene.steps().function();
        assert_eq!(register, Some(QUIET), "the port's clear read back");
        assert!(control.held(), "the lock outlives the unwind");

        let held = Bound::new("unwound-serving-held");
        let scene = Scripted {
            function: Some(0),
            ..parking()
        };
        let (runtime, tells) = unwound(&scene, &held);
        let notice = tells.recv_timeout(PROMPT);
        let supervised = "a stop of the client's dataplane stayed unproven or passed its deadline";
        assert_eq!(notice, Ok(supervised.to_owned()), "the supervisor's park");
        assert_eq!(runtime.stop(), contained, "the stop behind the supervisor");
        let asked = scene.steps().clears();
        assert_eq!(asked, 0, "the thread is held inside the unwind");
        assert!(held.held(), "the parked thread keeps the lock");

        // The thread's own park, behind the port's own clear: the claim's access takes no write, so the asking's clear, the second, fails.
        let parked = Bound::new("unwound-serving-parked");
        let scene = Scripted {
            unwritable: true,
            ..parking()
        };
        let (runtime, tells) = unwound(&scene, &parked);
        let notice = tells.recv_timeout(PROMPT);
        assert_eq!(
            notice,
            Ok(HELD_IN_REACH.to_owned()),
            "the thread's own park"
        );
        assert_eq!(scene.steps().clears(), 1, "one asking");
        let handle = runtime.handle();
        let refused = handle.get(KEY, 0, handle.now_us() + FAR_US);
        let cause = refused.map(drop).map_err(|refused| refused.cause);
        assert_eq!(cause, Err(Refusal::Contained), "a get behind the park");
        assert_eq!(runtime.stop(), contained, "the stop behind the park");
        assert!(parked.held(), "the parked thread keeps the lock");
    });
}

/// The rig the public start itself builds, over the process's native stages, keeps the environment's native log for its caller and writes none of it to standard error: the environment's stage replays that log on the polling thread, under the start's lock and with its arena mapped, while the starter waits on that thread with no bound, so a starter that holds the stream's lock, or a reader that has stopped reading, would hold the start. The rig names the port's own transport and holds its mappings' lock, as the same steps over the scripted stages do.
///
/// The case rejects a public start over the plain native stages, whose environment stage waits on standard error, and one whose native rig lends the silent transport.
#[test]
fn the_public_start_s_native_stages_keep_the_environment_s_log_off_standard_error() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("native-log");
    let rig = native(&bound.config()).expect("the case's own directory and inventory");
    assert!(
        rig.stages.keeps_log(),
        "the public start's native stages keep the environment's native log"
    );
    assert!(
        !bringup::Native::default().keeps_log(),
        "the premise: the plain form keeps no log"
    );
    assert_eq!(rig.wire, Wire::Port, "the public start lends the port");
    assert!(bound.held(), "the rig holds its mappings' lock");
    drop(rig);
    assert!(!bound.held(), "a rig that started nothing gives it back");
}

/// The public start holds its inventory to the client program's rule of owner. A current, well-formed mappings file that its group can write, and such a file in a private directory under one that its group can write, are each refused as `Config` naming `mappings`, with no stage reached and the process's one start unspent; with the modes closed the same start comes up in the same process.
///
/// The case rejects a public start that takes its devices and its peers' next hops from an inventory another user can change or replace: one that locks and decodes the file whatever its mode, and one that holds the file to the rule and no directory above it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_public_start_refuses_an_inventory_another_user_can_write_or_replace() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("owner");
    let scene = Scripted::new();
    let mode = |path: &Path, mode: u32| {
        let set = std::fs::set_permissions(path, Permissions::from_mode(mode));
        set.expect("the case's own entry");
    };
    let file = bound.root.join("mappings");
    mode(&file, 0o664);
    let started = scene.public(bound.config()).0;
    refused_as_mappings(started, "a mappings file its group can write");
    mode(&file, 0o644);

    let (open, inner) = (bound.root.join("open"), bound.root.join("open/bind"));
    let mut private = std::fs::DirBuilder::new();
    private.recursive(true).mode(0o700);
    private.create(&inner).expect("the case's own directory");
    let written = mappings(false).write(&inner.join("mappings"));
    written.expect("the case writes its own inventory");
    mode(&open, 0o770);
    let mut under = bound.config();
    under.mappings = inner.join("mappings");
    let started = scene.public(under).0;
    refused_as_mappings(
        started,
        "a directory above the file that its group can write",
    );
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );

    let runtime = scene.public(bound.config()).0;
    let runtime = runtime.expect("the file with its mode closed starts in the same process");
    let stages: Vec<_> = runtime.stages().iter().map(|(stage, _)| *stage).collect();
    assert_eq!(stages, bringup_tests::UP);
    let release = runtime
        .stop()
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
}

/// A client's inventory records its network interface and no storage controller, and the public start holds the inventory it decoded to that rule ahead of every stage. An owner's inventory, a controller beside the interface, is refused as `Config` naming `mappings` by the controller's line, and a controller's alone by that line and the interface's. A file that records neither device is no mappings to the reader, whose own line refuses it ahead of the rule; the rule's own answer for such a value is the interface's line alone. So is a client's inventory that is whole but for one well-formed value the mappings read refuses, the ENI's address outside its subnet, the ENI's address that none of the record's saved addresses holds, or a group MAC as the ENI's or as a next hop's: the reader's line names the field. No refused start reaches a stage, each gives the directory's lock back and leaves the process's one start unspent, so the client's own inventory, written at the same entry, starts in the same process.
///
/// The case rejects a rule that stands in the client program alone, one placed behind the bring-up's stages, which the count of the starts that reached them shows, one that reads the controller alone, one that refuses every inventory, and a start whose read takes those values by structure alone.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_public_start_refuses_an_inventory_that_is_not_a_client_s_ahead_of_every_stage() {
    // A child another case forks while a lock's file is open here would hold the lock until it executes.
    let _live = Live::enter();
    let bound = Bound::new("role");
    let scene = Scripted::new();
    let entry = bound.root.join("mappings");
    let controller = "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone";
    let interface = "the inventory records no network interface";
    let alone = Mappings {
        eni: None,
        ..mappings(true)
    };
    let neither = Mappings {
        nvme: None,
        ..alone.clone()
    };
    assert_eq!(client_inventory(&neither), Err(interface.to_owned()));
    let refused = |what: &str, line: &str| match scene.public(bound.config()).0.err() {
        Some(StartError::Config(ConfigError::Mappings(cause))) => {
            assert_eq!(cause, format!("{entry:?}: {line}"), "{what}");
        }
        other => panic!("{what}: refused as the configuration's: {other:?}"),
    };
    let written = mappings(true).write(&entry);
    written.expect("the case writes an owner's inventory");
    refused("a controller beside the interface", controller);
    let written = alone.write(&entry);
    written.expect("the case writes a controller's inventory");
    refused("a controller alone", &format!("{controller}; {interface}"));
    let client = mappings(false);
    client.write(&entry).expect("the case's own inventory");
    let text = std::fs::read_to_string(&entry).expect("the case's own inventory");
    let kept = text.lines().filter(|line| !line.starts_with("eni."));
    let bytes: String = kept.map(|line| format!("{line}\n")).collect();
    std::fs::write(&entry, bytes).expect("the case's own entry");
    // A file refused for a field reads as the mappings' own sentence of that field, with the sentence on the program that writes the file: a file that records no device, and each well-formed value the read refuses.
    let field = |field: &str| {
        format!(
            "the file's `{field}` is missing, repeated, unknown or malformed, or holds a value this read refuses; {BIND_WRITES}"
        )
    };
    refused("neither device", &field("device"));
    for (from, to, named) in REFUSED_VALUES {
        written_with(&entry, from, to);
        refused(named, &field(named));
    }
    assert_eq!(
        scene.reached.load(Ordering::SeqCst),
        0,
        "a refused start reaches no stage"
    );
    assert!(!bound.held(), "a refused start gives its lock back");

    client.write(&entry).expect("the case's own inventory");
    let runtime = scene.public(bound.config()).0;
    let runtime = runtime.expect("the client's inventory starts in the same process");
    let stages: Vec<_> = runtime.stages().iter().map(|(stage, _)| *stage).collect();
    assert_eq!(stages, bringup_tests::UP);
    let release = runtime
        .stop()
        .release
        .expect("the stop joined its polling thread")
        .expect("the release ran to its end");
    assert_eq!(release.stages, RELEASE);
}

#[test]
fn the_public_start_refuses_the_record_of_an_owner_s_interface_ahead_of_every_stage() {
    let _live = Live::enter();
    let bound = Bound::new("owners-root");
    let scene = Scripted::new();
    let drive = Mappings {
        eni: None,
        ..mappings(true)
    };
    drive.write(&bound.root.join("mappings")).unwrap();
    let owner = bound.root.join("owner.1");
    std::fs::create_dir(&owner).unwrap();
    std::fs::set_permissions(&owner, Permissions::from_mode(0o700)).unwrap();
    let entry = owner.join("mappings");
    mappings(false).write(&entry).unwrap();
    let mut config = bound.config();
    config.mappings = entry.clone();
    match scene.public(config).0.err() {
        Some(StartError::Config(ConfigError::Mappings(cause))) => {
            let line = format!("{entry:?}: the record stands in an owner's directory of the drive");
            assert!(cause.starts_with(&line), "{cause}");
        }
        other => panic!("refused as the configuration's: {other:?}"),
    }
    assert_eq!(scene.reached.load(Ordering::SeqCst), 0);
}

/// The polling thread's core is one the native environment can name. A thread that is allowed a CPU at or above the environment's limit is bound to one CPU below it, the lowest it is allowed where it runs on none below; a thread whose allowed CPUs all lie below the limit keeps them; and a thread with no allowed CPU below the limit is refused at the thread's stage, with an unreadable core's cause and nothing to release. The limit is the case's own: the higher of two CPUs the kernel allows its thread, so the case needs no host of more CPUs than the environment's limit, and the kernel's own reading of the thread's affinity and CPU is what it holds each outcome to.
///
/// The case rejects a start that hands the environment whatever CPU the scheduler put its new thread on, which the environment refuses at or above its limit, and one that answers a thread with no usable CPU as a stage of the bring-up or as a configuration.
#[test]
fn a_thread_allowed_a_cpu_at_or_above_the_limit_is_bound_to_one_below_it() {
    // The bindings are a thread's own and end with it.
    let ran = thread::spawn(|| {
        let allowed = CpuSet::current().expect("this thread's affinity reads");
        let (Some(low), Some(high)) = (allowed.cpus().next(), allowed.cpus().last()) else {
            panic!("a thread is allowed a CPU");
        };
        if low == high {
            return crate::bind::fixture::not_run("the case needs two CPUs its thread is allowed");
        }
        let bind = |cpus: &[usize]| {
            let set = CpuSet::from_cpus(cpus).expect("CPUs the kernel named");
            set.apply_current().expect("the thread's own allowed CPUs");
        };
        let now = || -> Vec<usize> {
            let allowed = CpuSet::current().expect("this thread's affinity reads");
            allowed.cpus().collect()
        };
        let limit = u32::try_from(high).expect("a CPU number");

        bind(&[low, high]);
        placed(limit).expect("the thread is allowed a CPU below the limit");
        assert_eq!(now(), [low], "bound to its one allowed CPU below the limit");
        let running = crate::soak::current_cpu().map(|cpu| cpu as usize);
        assert_eq!(
            running,
            Some(low),
            "the thread runs on the CPU it is bound to"
        );

        bind(&[low, high]);
        placed(limit + 1).expect("every allowed CPU lies below the limit");
        assert_eq!(
            now(),
            [low, high],
            "a thread below the limit keeps its CPUs"
        );

        bind(&[high]);
        let Err(StartError::Stage(refusal)) = placed(limit) else {
            panic!("a thread with no allowed CPU below the limit is refused at a stage");
        };
        let core = Failure::Dataplane(bringup::StartError::Core);
        assert_eq!((refusal.stage, refusal.cause), (Stage::Thread, core));
        assert_eq!(refusal.release, Ok(ReleaseReport::default()));
        assert_eq!(now(), [high], "a refused thread keeps its CPUs");
    });
    if let Err(panic) = ran.join() {
        std::panic::resume_unwind(panic);
    }
}

/// The polling thread's CPU. A hosted start's environment stage names one core to the native environment, as its core list and as its main core: the CPU the polling thread was on when the bring-up read it. The environment's initialization binds its calling thread to that one core, so behind it the thread's allowed CPUs are that core alone, whatever they were ahead of it, and the polling thread turns on the core the start read for the runtime's life. The case holds its thread to a CPU below the environment's limit as a start does, names that CPU the same two ways and initializes the environment with no PCI device, no hugepage and 64 MiB, so it needs no device and no root; it runs in a child of the test executable, since a process initializes the environment once. It reads the thread's allowed CPUs ahead of the initialization, holds the core it names to them, and fails where it cannot read them.
#[cfg_attr(miri, ignore = "the case initializes the native environment")]
#[test]
fn the_environment_s_initialization_binds_its_thread_to_the_one_core_a_start_names() {
    const ID: &str = "native::hosted::runtime_tests::the_environment_s_initialization_binds_its_thread_to_the_one_core_a_start_names";
    crate::exact_child::run(ID, Duration::from_secs(120), || {
        placed(sys::RTE_MAX_LCORE).expect("a CPU the environment can name");
        let core = crate::soak::current_cpu().expect("this thread's CPU reads");
        let before = CpuSet::current().expect("this thread's allowed CPUs read");
        assert!(
            before.contains(core as usize),
            "the thread is allowed the core it names: {core} of {before:?}"
        );
        let list = std::ffi::CString::new(format!("[{core}]")).expect("a list with no NUL");
        let mut opts = sys::spdk_env_opts {
            opts_size: size_of::<sys::spdk_env_opts>(),
            // SAFETY: the options are plain data that `spdk_env_opts_init` fills.
            ..unsafe { std::mem::zeroed() }
        };
        // SAFETY: `opts` is a valid, sized options structure, the name is a static C string, and `list` lives to the end of this closure, behind the initialization that reads it.
        let rc = unsafe {
            sys::spdk_env_opts_init(&mut opts);
            opts.name = c"hosted-polling-core".as_ptr();
            opts.core_mask = list.as_ptr();
            opts.main_core = i32::try_from(core).expect("a CPU number an i32 holds");
            opts.no_pci = true;
            opts.no_huge = true;
            opts.mem_size = 64;
            opts.shm_id = -1;
            sys::spdk_env_init(&opts)
        };
        assert_eq!(rc, 0, "the environment initializes with no device");
        let after = CpuSet::current().expect("this thread's allowed CPUs read");
        assert_eq!(
            after.cpus().collect::<Vec<_>>(),
            [core as usize],
            "the initialization binds its thread to core {core}; ahead of it the thread was allowed {before:?}"
        );
    });
}

/// THE FUNCTION IS STOPPED WHERE A START ENDS, for a start that its
/// environment's stage refused, by what the release shows. A refusal ahead
/// of the native initialization probed nothing, and the function is not
/// asked. A refusal behind it whose release stopped nothing owes the ask,
/// and the start is in reach exactly where that ask fails. An environment
/// that a refused page hold left live and not ready is released as a start
/// that attached no port: its release asked the claim's stop at the port's
/// stop stage, so the function is not asked a second time, and a release
/// held at that stage is in reach with no ask.
///
/// The case rejects a reading that asks the function again behind a
/// release that asked it, and one that takes a pin refused ahead of the
/// initialization as probed.
#[test]
fn an_environment_s_refusal_asks_the_function_s_stop_once_and_only_behind_its_probe() {
    use super::super::env::EnvError;
    use super::super::pin::{PinError, PinStep};
    use super::runtime::in_reach;

    type Refused = bringup::StartError<String>;
    let at = |step, code| Refused::Environment(EnvError::Pin(PinError { step, code }));
    let whole = |stages: &[ReleaseStage]| {
        Ok(ReleaseReport {
            stages: stages.to_vec(),
        })
    };
    let (arena, finish) = (ReleaseStage::ArenaRelease, ReleaseStage::EnvironmentFinish);
    let stopped = whole(&[ReleaseStage::PortStop, finish, arena]);
    let held = Err(bringup::Held {
        stage: ReleaseStage::PortStop,
        cause: bringup::Cause::Unproven,
        ran: Vec::new(),
    });
    let page = || at(PinStep::Page, libc::ENOMEM);
    // Each row: the refusal, its release, the answer of a stop that fails, and whether the stop was asked.
    let rows = [
        (at(PinStep::Posture, 0), whole(&[arena]), false, false),
        (
            at(PinStep::Library, libc::ENOSYS),
            whole(&[arena]),
            false,
            false,
        ),
        (
            Refused::Environment(EnvError::Init(-1)),
            whole(&[arena]),
            true,
            true,
        ),
        (page(), whole(&[arena]), true, true),
        (page(), stopped, false, false),
        (page(), held, true, false),
    ];
    for (refused, release, reach, asks) in rows {
        let asked = std::cell::Cell::new(false);
        let failing = || {
            asked.set(true);
            Err(std::io::Error::other("the function's stop is not shown"))
        };
        assert_eq!(
            (
                in_reach(Some(&refused), Some(&release), failing),
                asked.get()
            ),
            (reach, asks),
            "{refused:?} behind {release:?}"
        );
    }
}

#[test]
fn the_loan_hands_the_transport_the_count_of_a_datagram_s_earlier_sends() {
    let mut counts = Counts::default();
    let datagram = Outgoing {
        peer: PeerId(0),
        header: &[0; 64],
        payload: [Payload::EMPTY, Payload::EMPTY],
    };
    let sent = (&OnLoan::new(&mut counts)).send_counted(&[datagram; 2], &[0, 3]);
    assert_eq!(sent, Ok(2));
    assert_eq!(counts.0, [(PeerId(0), 0), (PeerId(0), 3)]);
}
