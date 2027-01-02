//! The ENA poll-mode driver's one port and queue pair behind the burst
//! logic's [`Port`] boundary.
//!
//! Invariants owned by this module:
//!
//! - The port runs only as qualified: the `net_ena` driver at the recorded
//!   MAC, receive IPv4 and UDP checksum offloads, transmit IPv4 and UDP
//!   checksum offloads with multi-segment packets, a segment limit holding a
//!   header buffer and two payload descriptors, MTU 9001, power-of-two rings,
//!   and the low-latency queue placement the driver's probe reported. RSS,
//!   receive scatter and fast mbuf free stay off.
//! - No descriptor names arena memory before the shared registration
//!   verified: receive buffers post only at [`EnaPort::start`], which
//!   requires a ready registration and runs on a thread with a valid lcore,
//!   so the driver's watchdog timer runs there, on the service turns that
//!   read the counters, and at the restart's [`Port::start`]. Each restart
//!   step, the reset that returns bus mastering included, refuses `NotReady`
//!   while the lease reads its registration as not ready, so a failed verify
//!   or recheck keeps a stopped port stopped until a later verify passes.
//! - Every reset cause reaches [`Port::service`]: the reset event the
//!   watchdog delivers on the polling thread sets a flag whose context lives
//!   for the process, and the driver's per-queue error counters record the
//!   datapath causes after which the watchdog stays silent. A post the driver
//!   refused after recording its packet shows as a rise of the transmit
//!   preparation error counter, which marks the packet uncertain.
//! - Service runs the driver's timers and reads the counters on every
//!   [`CAUSE_TURNS`]th turn, the first included: all six counters when a
//!   transmit burst or cleanup ran since the last read and the four receive
//!   counters otherwise, which relies on the driver raising its transmit
//!   counters only inside those calls. A datapath cause therefore reaches the
//!   burst logic within [`CAUSE_TURNS`] turns. The watchdog announces a
//!   reset only from inside that timer run, on this thread, so the flag is
//!   set and read on the same turn, and each of the watchdog's one-second
//!   checks runs at most [`CAUSE_TURNS`] turns after it falls due.
//! - A receive burst whose driver call wrote more packets than it returned
//!   makes the next service run that check. The driver returns early that
//!   way only on a receive fault, which raises a receive counter and leaves
//!   its ring index short of the packets written; a later receive on that
//!   ring can repost a buffer the device still holds. Receive bursts
//!   return nothing until that check runs, whatever order the caller
//!   receives and services in, so recovery runs before the next receive.
//! - A stop clears the function's bus-master enable, confirms it on
//!   read-back and waits until the function shows no request of its own
//!   pending before the driver stops and frees its queues. An ENA function
//!   writes on behind a clear that read back, so the proof is the function's own
//!   reset behind the driver's stop (`own_reset_behind`).
//!   A stop that cannot show one of these,
//!   or whose driver stop fails, asks the supervisor to contain the host and
//!   keeps the device lease, so the arena stays registered and held.
//!   The stop holds the polling thread while the function's Transactions
//!   Pending reads set, for the wait's bound of reads at most, about a
//!   second; that pause is the quiesced recovery's, outside every
//!   steady-state turn bound.
//! - NOTHING OF THE PORT'S OWN IS ALLOCATED AHEAD OF THE REQUEST: a port
//!   whose stop is not shown asks for containment before this crate can end
//!   the process or unwind past the request for want of memory. From the
//!   entry of the port's stop to the first statement of its supervisor's
//!   `contain`, no step of this crate on that thread asks the allocator in
//!   a way whose being turned down ends the process, and no step panics on
//!   an answer of the kernel. That holds on each road to the loss: a clear
//!   of bus mastering that fails, a wait that the host turns down, a
//!   driver's stop that fails, and a reset that neither the device nor the
//!   kernel shows, both of which are tried. The port's own steps ask the
//!   allocator for nothing. The reasons travel as values of fixed size and
//!   are written out into the line's storage alone, which the port took
//!   where it was lent its writer, with the two answers of its supervisor
//!   by which the line states its act; a port that was lent no writer
//!   writes no line and no reason. The environment's record of its first
//!   lost address names the storage of the port's claim. Each wait is
//!   `idle` of the bind module, which hands back the answer of its `poll`
//!   and of its read of the monotonic clock: a read that is refused is no
//!   time that passed and no stop that is shown. One step on the road
//!   does ask:
//!   the queue's copy of a line that a native library logs there, by a
//!   call that hands its answer back. Turned down, it loses that one line,
//!   which is counted, and changes nothing else (`log`). A stop that
//!   panics inside the port's drop ends in the loss and the call as well,
//!   however the drop was entered. The call is the port's attempt to ask:
//!   whether a request goes out, and what `contain` asks of the allocator,
//!   is its supervisor's rule. Outside the rule stand as well the native
//!   driver's own heap and an end of the process by another cause, as a
//!   signal or another thread's refused allocation.
//! - A restart after a proven stop resets the function, which clears the
//!   device's queues, before bus mastering returns, then re-initializes,
//!   reconfigures and starts the driver; it requires function-level reset
//!   and the port's lease. Every stop resets the function before it reports
//!   proof, so a failed restart is followed by a fresh proof.
//! - Where the log of a re-initialization goes is the choice of the
//!   bring-up that attached the port. Where it lent the port a writer, each
//!   line is offered to that writer, which takes a line whole or refuses it
//!   without a wait, so the polling thread writes no descriptor. Where it
//!   lent none, as a hosted client's bring-up does, the log is echoed to the
//!   stream the native libraries log to, whose write hands each line to a
//!   bounded queue, so the thread waits on no reader there either.
//! - At most one live port holds each PCI address: [`EnaPort::attach`] takes
//!   the address's [`PortClaim`] before its port lookup and refuses an
//!   address with a live claim. The claim lasts at least for the port's
//!   lifetime, so the port that holds the claim alone starts, stops and
//!   reconfigures the driver's queues at that address. A port retains its
//!   [`PortClaim`] when it cannot confirm a stop.
//! - [`EnaPort::close`] drops the port after the driver's close, whatever
//!   the status, so each port gets at most one driver close. The close
//!   admits a stopped port whose registration was undone, and a nonzero
//!   status returns [`Unclosed::Failed`].

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::{CStr, CString, c_int, c_void};
use std::fmt;
use std::io::{self, Write};
use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use spdk_sys as sys;

use super::arrivals::Arrivals;
use super::burst::{Health, Port, PortCounts, Prepared, TxBurst, Unproven};
use super::egress::EgressRead;
use super::ena_reset::{DeviceRegisters, PortRegisters, kernel_reset_behind, own_reset_behind};
use super::env::{Environment, Registrations, capture, echo};
use super::handoff::Handoff;
use super::mempool::PacketMempool;
use super::pci::{BUS_MASTER, Function, Unallocated, Why};
use super::registration::{
    ArenaRegistration, DeviceLease, DeviceStopped, RegistrationId, Unregistered,
};
use super::watchdog::Supervisor;
use crate::bind::Host;

/// The MTU of every port.
pub const MTU: u16 = 9001;
/// Transmit descriptors requested.
const TX_RING: u16 = 1024;
/// Segments of the longest chain the burst logic builds.
const CHAIN_SEGMENTS: u16 = 3;
const ETHERNET_HEADER: u32 = 14;

/// Whether a receive buffer whose mbuf states `room` bytes of room holds one frame of the port's MTU behind the native headroom. The port's start refuses a receive pool by this predicate, and the hosted configuration reads it ahead of any native step, so the two never differ.
pub(crate) fn holds_frame(room: u16) -> bool {
    let headroom = sys::RTE_PKTMBUF_HEADROOM as u16;
    u32::from(room.saturating_sub(headroom)) >= u32::from(MTU) + ETHERNET_HEADER
}
const RX_OFFLOADS: u64 =
    (sys::RTE_ETH_RX_OFFLOAD_IPV4_CKSUM | sys::RTE_ETH_RX_OFFLOAD_UDP_CKSUM) as u64;
const TX_OFFLOADS: u64 = (sys::RTE_ETH_TX_OFFLOAD_IPV4_CKSUM
    | sys::RTE_ETH_TX_OFFLOAD_UDP_CKSUM
    | sys::RTE_ETH_TX_OFFLOAD_MULTI_SEGS) as u64;
const DRIVER: &CStr = c"net_ena";
/// Descriptor bytes ahead of the pushed header in each low-latency queue entry: two 16-byte descriptors.
const LLQ_DESCRIPTORS: u16 = 32;
/// The driver's counters of datapath reset causes, the ones its watchdog
/// can leave unannounced; [`PREPARE_ERROR`] indexes the transmit preparation error.
/// The two transmit causes lead, so a receive-only read takes the last four.
pub(crate) const RESET_CAUSES: [&CStr; 6] = [
    c"tx_q0_prepare_ctx_err",
    c"tx_q0_bad_req_id",
    c"rx_q0_bad_desc_num",
    c"rx_q0_bad_req_id",
    c"rx_q0_bad_desc",
    c"rx_q0_unknown_error",
];
const PREPARE_ERROR: usize = 0;
/// The ENI's allowance-exceeded counters, read for reports through the admin queue.
pub const ALLOWANCES: [&CStr; 5] = [
    c"bw_in_allowance_exceeded",
    c"bw_out_allowance_exceeded",
    c"pps_allowance_exceeded",
    c"conntrack_allowance_exceeded",
    c"linklocal_allowance_exceeded",
];

/// What the port is configured for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnaConfig {
    /// The dataplane ENI's MAC, as the bind inventory records it.
    pub mac: [u8; 6],
    /// Buffers of the receive pool, half of which the receive ring may post.
    pub rx_buffers: u32,
}

/// The low-latency queue placement: the entry size, and the packet prefix
/// the driver pushes through the device's memory BAR. A prefix longer than
/// the first segment is copied from the segments after it; the bytes past
/// the prefix stay referenced where they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Llq {
    pub entry: u16,
    pub push: u16,
}

/// The port's effective configuration, for the startup report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortReport {
    pub port: u16,
    pub mac: [u8; 6],
    pub mtu: u16,
    pub max_mtu: u16,
    pub rx_offloads: u64,
    pub tx_offloads: u64,
    pub rx_ring: u16,
    /// The receive ring wanted from the pool ([`rx_ring_for`]), before the device's maximum bounds it.
    pub rx_wanted: u16,
    pub tx_ring: u16,
    /// Segments one transmit packet may have.
    pub segments: u16,
    /// The receive buffers' data room and headroom, once started.
    pub data_room: u16,
    pub headroom: u16,
    pub llq: Llq,
    /// Whether the function supports the function-level reset a restart needs.
    pub flr: bool,
}

/// Why the port was refused, or why its set-up, its restart or its close failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortError {
    /// No port has the address, or its driver or MAC is not the recorded ENA's.
    Identity,
    /// A required offload, the MTU, the segment limit or a power-of-two ring is unavailable.
    Capability(&'static str),
    /// The driver's probe did not report the expected low-latency placement.
    Llq,
    /// A reset-cause counter is missing or unreadable.
    Counters,
    /// The registration is not verified, the thread has no lcore, or a receive buffer cannot hold a frame.
    NotReady,
    /// The function's configuration space refused.
    Pci(io::ErrorKind),
    /// A native step failed with this error number.
    Native(&'static str, i32),
    /// The call does not fit the port's state.
    State,
    /// An unproven stop at this PCI address blocks subsequent port starts throughout the environment.
    LostPort(&'static str),
}

/// How [`EnaPort::close`] fails: a refusal hands the port back, and a failed driver close has consumed it.
#[derive(Debug)]
pub enum Unclosed<'e> {
    Refused(Box<EnaPort<'e>>),
    Failed(PortError),
}

impl Unclosed<'_> {
    pub fn error(&self) -> PortError {
        match self {
            Self::Refused(_) => PortError::State,
            Self::Failed(error) => *error,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Attached and configured, and never started since: the one state the attach-time start admits.
    Configured,
    /// A restart step began and did not complete. The device may reach memory, so stop and drop treat the port as live, and only a stop leaves this state.
    Restarting,
    /// The function reset with bus mastering back on, ready for the driver's re-initialization.
    Reset,
    /// The driver re-initialized and the port configured, ready to start.
    Reinitialized,
    Started,
    /// Stopped with bus mastering off.
    Stopped,
    /// A stop was not proven.
    Lost,
}

/// Turns from one service turn that runs the driver's timers and reads the
/// reset-cause counters to the next. The timer run reads the cycle counter
/// and the counter read runs the driver's extended-statistics lookup, so
/// spacing them keeps both off most turns while a datapath cause is still
/// found, and the one-second watchdog still runs, within this many turns.
pub(crate) const CAUSE_TURNS: u32 = 64;

/// When the next service turn runs the timers and reads the reset-cause
/// counters, and whether a receive fault holds receives until it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cadence {
    /// Service turns before the next check.
    wait: u32,
    /// A receive burst ended early since the last check, so receives return nothing until it runs.
    faulted: bool,
}

impl Cadence {
    pub(crate) const START: Self = Self {
        wait: 0,
        faulted: false,
    };

    pub(crate) fn check_due(&mut self) -> bool {
        if self.wait == 0 {
            self.wait = CAUSE_TURNS - 1;
            self.faulted = false;
            return true;
        }
        self.wait -= 1;
        false
    }

    pub(crate) fn fault(&mut self) {
        self.wait = 0;
        self.faulted = true;
    }

    pub(crate) fn receives(&self) -> bool {
        !self.faulted
    }
}

/// The PCI addresses under a live [`PortClaim`].
static CLAIMED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A live `PortClaim` grants exclusive use of its PCI address among callers
/// of [`take`](Self::take). It owns the one copy of the address that its port reads, which a lost port keeps for the life of the process ([`kept`](Self::kept)).
pub(crate) struct PortClaim(Box<str>);

impl PortClaim {
    /// Claims `address`; `None` while another claim of it lives.
    pub(crate) fn take(address: &str) -> Option<Self> {
        let mut claimed = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner);
        if claimed.contains(address) {
            return None;
        }
        claimed.insert(address.to_owned());
        Some(Self(address.into()))
    }

    fn address(&self) -> &str {
        &self.0
    }

    /// Keeps the address claimed for the life of the process and gives the claim's own storage of it to the caller, for that life: the claim ends with no release, so no later [`take`](Self::take) of the address succeeds. It asks the allocator for nothing, so a port that loses its function keeps its address claimed and names it while the process can get no memory.
    fn kept(mut self) -> &'static str {
        let address = std::mem::take(&mut self.0);
        std::mem::forget(self);
        Box::leak(address)
    }
}

impl Drop for PortClaim {
    fn drop(&mut self) {
        CLAIMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&*self.0);
    }
}

/// The driver's queue stop, which [`Port::stop`] calls after bus mastering
/// is off and read back clear, its re-initialization, which a restart
/// runs over the reset function, and its close, which
/// [`EnaPort::close`] runs over the stopped port.
enum Driver {
    /// `rte_eth_dev_stop`, `rte_eth_dev_reset` and `rte_eth_dev_close` on
    /// the port, the close behind the unregistration of the reset callback.
    Native,
    /// A test's scripts.
    #[cfg(test)]
    Scripted {
        /// Sees the port's PCI function at the moment of the stop and
        /// returns the driver's result.
        stop: Box<dyn FnMut(&Function) -> c_int>,
        /// Returns the re-initialization's result and the log its probe
        /// wrote.
        reset: Box<dyn FnMut() -> (c_int, String)>,
        /// Returns the close's result.
        close: Box<dyn Fn() -> c_int>,
        registers: std::rc::Rc<dyn DeviceRegisters>,
        wire: Option<Rc<std::cell::RefCell<super::mock::MockPort>>>,
    },
}

/// One ENA port and its single queue pair, owned by the polling thread.
pub struct EnaPort<'e> {
    id: u16,
    /// Claim on the PCI address used for attachment.
    address: Option<PortClaim>,
    pci: Function,
    /// Set by the reset event; leaked so it outlives every callback.
    reset: &'static AtomicBool,
    causes: [u64; RESET_CAUSES.len()],
    seen: [u64; RESET_CAUSES.len()],
    /// What the port keeps of the lookup of each of [`ALLOWANCES`], for one initialization of the driver: a name is looked up at a read of the allowances until one lookup concludes, and a re-initialization of the driver empties every slot, since its IDs are the earlier initialization's.
    allowance_ids: Cell<[Lookup; ALLOWANCES.len()]>,
    /// Whether a transmit burst or cleanup ran since the last counter read.
    transmitted: bool,
    cadence: Cadence,
    arrivals: Arrivals,
    receive: Option<NonNull<sys::rte_mempool>>,
    report: PortReport,
    state: State,
    /// Why the last restart failed.
    restart_error: Option<PortError>,
    /// The registration that leased the port; its pools, restart and undo proof name it.
    registration: RegistrationId,
    lease: Option<DeviceLease>,
    supervisor: Arc<dyn Supervisor>,
    /// What the supervisor answered where the port was lent the writer of its line
    /// ([`replay_to`](Self::replay_to)): whether it leaves its process ([`Supervisor::leaves`]) and whether it
    /// shares it ([`Supervisor::shares`]). The line of a stop that is not shown states its act by the two, and
    /// reads them here, so the loss calls nothing of the supervisor ahead of `contain`. A port that was lent
    /// no writer writes no line: it asks neither answer, and nothing reads the two.
    leaves: bool,
    shares: bool,
    driver: Driver,
    /// The writer lent to the port for the driver's reset log by the bring-up that attached it
    /// ([`replay_to`](Self::replay_to)); `None` where that bring-up lent none.
    lines: Option<&'e Handoff>,
    /// The storage of the line of a stop that is not shown, made where the port is lent its writer
    /// ([`replay_to`](Self::replay_to)), so that line asks the allocator for nothing where it is wanted
    /// ([`lost`](Self::lost)). Empty where no writer was lent, and behind the one such line a port offers.
    unshown: Vec<u8>,
    /// The address of a lost port: the storage of its claim, which the loss takes over for the life of the
    /// process ([`PortClaim::kept`]). The address stays claimed by it, the port goes on reading it
    /// ([`bdf`](Self::bdf)), and the environment's record of a lost port names it ([`Registrations::lose`]),
    /// so the loss copies no address and the attach makes none beside the claim's. `None` until the port is
    /// lost, and for a port that held no claim.
    kept: Option<&'static str>,
    /// Whether the port's loss came to its request: set just ahead of the supervisor's `contain`, and where
    /// a port without its lease asks nobody ([`ask`](Self::ask)). A lost port that reads false here ended
    /// its loss in a panic ahead of the request, and its drop asks.
    asked: bool,
    contained: bool,
    shared: Option<&'e Registrations>,
    left: Option<Rc<Cell<Option<DeviceStopped>>>>,
    _thread: PhantomData<*mut ()>,
}

impl fmt::Debug for EnaPort<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnaPort")
            .field("report", &self.report)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

fn native(step: &'static str, rc: c_int) -> Result<(), PortError> {
    if rc == 0 {
        Ok(())
    } else {
        Err(PortError::Native(step, rc))
    }
}

/// `llq` returns `Some` only when all placement policies are `Low latency` and the count of parsed,
/// identical entry sizes matches the nonzero policy count.
pub(crate) fn llq(log: &str) -> Option<Llq> {
    let placements: Vec<&str> = log
        .lines()
        .filter_map(|line| {
            line.split_once("Placement policy: ")
                .map(|(_, policy)| policy.trim())
        })
        .collect();
    let low = placements.iter().all(|policy| *policy == "Low latency");
    if placements.is_empty() || !low || log.contains("performing fallback") {
        return None;
    }
    let entries: Vec<u16> = log
        .lines()
        .filter_map(|line| {
            let (_, size) = line.split_once("LLQ entry size ")?;
            size.trim().strip_suffix('B')?.parse::<u16>().ok()
        })
        .collect();
    let entry = *entries.first()?;
    if entries.len() != placements.len() || entries.iter().any(|other| *other != entry) {
        return None;
    }
    Some(Llq {
        entry,
        push: entry.checked_sub(LLQ_DESCRIPTORS)?,
    })
}

/// Whether a port's driver and MAC are the ENA driver's name and the MAC `expected`: the port's identity, which stands ahead of every capability.
pub(crate) fn identified(driver: &CStr, mac: [u8; 6], expected: [u8; 6]) -> bool {
    driver == DRIVER && mac == expected
}

/// What one reading of the port at an address shows of the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortReading {
    /// A port stands there: its driver's name and its MAC, as the driver reports them.
    Port(CString, [u8; 6]),
    /// The environment names no port there: none was probed, or the port has left the environment.
    Absent,
    /// The reading failed, or none was made: it shows nothing either way.
    Failed,
}

impl PortReading {
    /// What `read`, the answer of [`port_at`], shows.
    ///
    /// LEFT OR UNREAD: the lookup by name refuses exactly where no port of the environment bears the name, and the info's and the MAC's reads answer `ENODEV` exactly where the id the lookup gave names no port any more. Behind an earlier reading of a port, each is the port having left the environment, so each reads [`Absent`](Self::Absent). An address that is no C string reads [`Absent`](Self::Absent) as well, since no port can bear it. Every other error of the info's or the MAC's read leaves a port standing there whose driver or MAC was not read, and reads [`Failed`](Self::Failed).
    fn of(read: &Result<(u16, sys::rte_eth_dev_info, [u8; 6]), PortError>) -> Self {
        match read {
            Ok((_, info, mac)) => Self::Port(driver(info).to_owned(), *mac),
            Err(PortError::Identity) => Self::Absent,
            Err(PortError::Native(_, code)) if *code == -libc::ENODEV => Self::Absent,
            Err(_) => Self::Failed,
        }
    }
}

/// Checks a port's identity and capabilities, in this order: the driver and
/// MAC, the offloads, the MTU, then the segment limit.
pub(crate) fn qualify(
    info: &sys::rte_eth_dev_info,
    driver: &CStr,
    mac: [u8; 6],
    expected: [u8; 6],
) -> Result<(), PortError> {
    if !identified(driver, mac, expected) {
        return Err(PortError::Identity);
    }
    if info.rx_offload_capa & RX_OFFLOADS != RX_OFFLOADS
        || info.tx_offload_capa & TX_OFFLOADS != TX_OFFLOADS
    {
        return Err(PortError::Capability("offloads"));
    }
    if info.max_mtu < MTU {
        return Err(PortError::Capability("mtu"));
    }
    // The driver's prepare refuses a packet with as many segments as its scatter list holds unless its first segment fits the low-latency push; one spare entry satisfies both placements.
    if info.tx_desc_lim.nb_seg_max.saturating_sub(1) < CHAIN_SEGMENTS {
        return Err(PortError::Capability("segments"));
    }
    Ok(())
}

/// Whether a reset is due: one was announced, a reset-cause counter rose
/// since `seen`, or the counters could not be read.
pub(crate) fn reset_due<const N: usize>(
    announced: bool,
    now: Option<&[u64; N]>,
    seen: &[u64; N],
) -> bool {
    announced || now.is_none_or(|now| now.iter().zip(seen).any(|(now, seen)| now > seen))
}

/// Whether a short transmit burst's first refused packet may be held by
/// the driver: the preparation error counter, which `read` reads only for a
/// short burst, rose since `seen`, or the counters could not be read.
pub(crate) fn uncertain<const N: usize>(
    short: bool,
    read: impl FnOnce() -> Option<[u64; N]>,
    seen: &[u64; N],
) -> bool {
    short && read().is_none_or(|now| now[PREPARE_ERROR] > seen[PREPARE_ERROR])
}

/// The IDs of the port's extended statistics `names`.
fn xstat_ids<const N: usize>(id: u16, names: [&CStr; N]) -> Option<[u64; N]> {
    let mut ids = [0; N];
    for (slot, name) in ids.iter_mut().zip(names) {
        // SAFETY: `name` is a C string and `slot` a valid output.
        if unsafe { sys::rte_eth_xstats_get_id_by_name(id, name.as_ptr(), slot) } != 0 {
            return None;
        }
    }
    Some(ids)
}

/// What a port keeps of one statistic name's lookup: `None` while no lookup has concluded, `Some(None)` for a name the port does not list, and `Some(Some(id))` for the ID found.
pub(crate) type Lookup = Option<Option<u64>>;

/// One lookup of the port's extended statistic `name`. The library answers zero with the ID, and `-EINVAL` where it compared `name` against its table of the port's names and found none equal: both conclude. Every other return says that the lookup failed, of the port's ID, of an allocation or of the table's read, and concludes nothing of the name.
fn xstat_lookup(id: u16, name: &CStr) -> Lookup {
    let mut found = 0;
    // SAFETY: `name` is a C string and `found` a valid output.
    match unsafe { sys::rte_eth_xstats_get_id_by_name(id, name.as_ptr(), &mut found) } {
        0 => Some(Some(found)),
        rc if rc == -libc::EINVAL => Some(None),
        _ => None,
    }
}

/// The IDs found for the slots of `cache`, with one lookup made for each slot that holds no concluded one: `lookup` is given the slot's place and answers as [`xstat_lookup`] does. A hit and a name not listed are kept and asked no more; a lookup that failed leaves its slot as it stood, so the next call asks it again, and that slot's ID reads absent meanwhile.
pub(crate) fn resolved<const N: usize>(
    cache: &Cell<[Lookup; N]>,
    mut lookup: impl FnMut(usize) -> Lookup,
) -> [Option<u64>; N] {
    let mut slots = cache.get();
    for (at, slot) in slots.iter_mut().enumerate() {
        if slot.is_none() {
            *slot = lookup(at);
        }
    }
    cache.set(slots);
    slots.map(Option::flatten)
}

/// The values of the port's extended statistics `ids`; driver statistics
/// read by ID allocate nothing. Each of `ids` is a statistic of the
/// driver's own: with a basic statistic among them the library allocates
/// a table of every statistic and, where a driver's statistic stands
/// beside it, fills the table through the driver's read of every
/// statistic, which in a driver without the statistics mark of the native
/// install's patch set counts the allowance counters as read behind a
/// failed fetch.
fn xstats<const N: usize>(id: u16, ids: &[u64; N]) -> Option<[u64; N]> {
    counted(|values| {
        // SAFETY: both arrays hold `N` entries.
        unsafe { sys::rte_eth_xstats_get_by_id(id, ids.as_ptr(), values.as_mut_ptr(), N as u32) }
    })
}

/// Returns the values a read by ID wrote where `read` returns `N`, the driver's count once it has read every statistic asked for, and `None` for every other return. A lower count leaves a value unwritten without naming it, a higher one says the table was too small and holds no valid entry, and a negative one is the read's error. Behind a statistics command that failed, the ENA driver of a native install built from the patches of `crates/spdk-sys/native/patches/` returns the command's error and writes no allowance counter, and the driver of an install without the eighth of them, which the build links as well, leaves each allowance counter unwritten and out of its count: a read of them gives `None` over both.
pub(crate) fn counted<const N: usize>(
    read: impl FnOnce(&mut [u64; N]) -> c_int,
) -> Option<[u64; N]> {
    let mut values = [0; N];
    let n = read(&mut values);
    (usize::try_from(n) == Ok(N)).then_some(values)
}

/// The line a start writes, once it has attached a port, over a linked ENA driver that lacks the statistics mark `mark`, and `None` over one that defines it (`marked`). The line is a notice that the install lacks the patch and changes no read: the port reads its allowance counters over every driver the build links. The attach itself writes nothing: the start's stage puts the line where it puts the environment's native log.
pub(crate) fn unmarked(marked: bool, mark: &str) -> Option<String> {
    lacking(marked, mark, "its statistics reads")
}

/// The line a start writes beside that of [`unmarked`] over a linked ENA driver that lacks the probe's mark `mark`, and `None` over one that defines it (`marked`). The driver's probe of the port's device has run by then, inside the environment's initialization, so the line says what the driver is and stops nothing.
pub(crate) fn unreset(marked: bool, mark: &str) -> Option<String> {
    lacking(
        marked,
        mark,
        "its probe, which on a failure may free memory the device still holds",
    )
}

pub(crate) fn unkept(marked: bool, mark: &str) -> Option<String> {
    lacking(
        marked,
        mark,
        "its start and its stop, which may free queue memory the device still holds",
    )
}

pub fn rings_kept() -> Result<(), String> {
    unkept(sys::ENA_START_MARKED, sys::ENA_START_MARK).map_or(Ok(()), Err)
}

fn lacking(marked: bool, mark: &str, repair: &str) -> Option<String> {
    (!marked).then(|| {
        format!(
            "the linked ENA driver lacks {mark}: it predates the repair of {repair}; build the native install again with crates/spdk-sys/native/install.sh build and link it\n"
        )
    })
}

/// The values of the statistics `ids`, each by itself: absent where its ID was not found, and every one absent where `read` fails. `read` is given one whole array, in which an ID not found stands as the first ID found, so one call reads every ID found; it is not called where none was found.
pub(crate) fn each_found<const N: usize>(
    ids: &[Option<u64>; N],
    read: impl FnOnce(&[u64; N]) -> Option<[u64; N]>,
) -> [Option<u64>; N] {
    let Some(first) = ids.iter().flatten().next() else {
        return [None; N];
    };
    let values = read(&ids.map(|id| id.unwrap_or(*first)));
    std::array::from_fn(|at| ids[at].and(values.map(|values| values[at])))
}

/// The values of the statistics `ids`, all or none: none, with `read` not called, where an ID was not found, since no read can then give them all, and else what `read` gives for the whole set in one call.
pub(crate) fn all_found<const N: usize>(
    ids: &[Option<u64>; N],
    read: impl FnOnce(&[u64; N]) -> Option<[u64; N]>,
) -> Option<[u64; N]> {
    let mut found = [0; N];
    for (slot, id) in found.iter_mut().zip(ids) {
        *slot = (*id)?;
    }
    read(&found)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) count: usize,
    pub(crate) uncommitted: bool,
}

/// Clearing `out` ensures each non-null slot after `burst` contains a pointer
/// written by that call.
pub(crate) fn received(
    out: &mut [*mut sys::rte_mbuf],
    burst: impl FnOnce(&mut [*mut sys::rte_mbuf]) -> usize,
) -> Written {
    out.fill(std::ptr::null_mut());
    let reported = burst(out).min(out.len());
    let unreported = out[reported..].iter().take_while(|p| !p.is_null()).count();
    Written {
        count: reported + unreported,
        uncommitted: unreported > 0,
    }
}

/// The error number a failed restart reports for `error`.
pub(crate) fn errno_of(error: PortError) -> i32 {
    match error {
        PortError::Native(_, rc) => rc.checked_neg().unwrap_or(libc::EIO),
        PortError::Pci(_) => libc::EIO,
        PortError::Llq => libc::ENOTSUP,
        PortError::Counters => libc::ENODATA,
        _ => libc::EINVAL,
    }
}

/// The receive ring wanted from `buffers` receive buffers: the largest power of two at most half of them, within the device's maximum.
pub(crate) fn rx_ring_for(buffers: u32, max: u16) -> u16 {
    let half = buffers / 2;
    let ring = if half == 0 { 0 } else { 1 << half.ilog2() };
    u16::try_from(ring.min(u32::from(max))).unwrap_or(u16::MAX)
}

/// Raises the reset flag the callback argument names; its body cannot unwind.
pub(crate) unsafe extern "C" fn on_reset(
    _port: u16,
    _event: sys::rte_eth_event_type,
    flag: *mut c_void,
    _ret: *mut c_void,
) -> c_int {
    // SAFETY: the argument is the port's leaked flag, which lives for the process.
    unsafe { &*flag.cast::<AtomicBool>() }.store(true, Ordering::Release);
    0
}

impl<'e> EnaPort<'e> {
    /// What the environment `env` shows of the port at `bdf`, by the reading [`attach`](Self::attach) makes first, ahead of every capability and of its open of the function: the port's driver's name and its MAC, that the environment names no port there, or that the reading failed. A port there that [`identified`] takes for the recorded one is the environment's own hold of the function at that address, which it keeps until the port is closed or the process ends, so a caller that owes that function a clear of its bus mastering is shown to control it while such a port stands.
    pub(crate) fn read(_env: &'e Environment, bdf: &str) -> PortReading {
        PortReading::of(&port_at(bdf))
    }

    /// Qualifies and configures the ENA port at `bdf`, opening its PCI
    /// function at the same address as `Function::open` judges it under
    /// `host`, and leases it from `registration`. Descriptors name arena
    /// memory only once the port starts.
    ///
    /// The attach writes no line of its own to the process's error stream.
    /// What a start says of the linked driver once the port is attached is
    /// its stage's to put where the start puts its native log: [`unmarked`].
    ///
    /// The judged open describes the host at one moment, and the port's
    /// stop proof rests on it. It takes the calling thread's mount table
    /// for the kernel's own text, assumes that no mount is made between
    /// that table's read and the two opens, and takes the regular file of
    /// sysfs at each path for this function's attribute.
    ///
    /// # Errors
    ///
    /// [`PortError`] naming the first failed check. A refused open of the
    /// function is [`PortError::Pci`] with the refusal's kind. `Other` where
    /// the bind module's rule does not show the function's `config` or
    /// `reset` as the kernel's own under the calling thread's mount table,
    /// as where a mount covers either or the table lists no whole sysfs at
    /// the host's `sys`, and where that table cannot be read or does not
    /// pass that module's check of it. `InvalidInput` where `bdf` is no
    /// canonical PCI address, and where a descriptor that opened is no
    /// regular file on sysfs. Otherwise the kind of the I/O error of
    /// opening or reading `config` or opening `reset`.
    ///
    /// If a live port holds the claim for `bdf`, `attach` returns
    /// [`PortError::State`] before any native call. Once
    /// [`Registrations::lost_port`] names a port, `attach` returns
    /// [`PortError::LostPort`] with that port's address.
    ///
    /// `read` takes what the attach's own reading of the port at `bdf`
    /// shows, where the attach made it, whatever the attach then answers;
    /// an attach that refused ahead of its reading leaves `read` as it
    /// stood.
    pub fn attach(
        env: &'e Environment,
        registration: &mut ArenaRegistration<'_>,
        host: &Host,
        bdf: &str,
        config: EnaConfig,
        supervisor: Arc<dyn Supervisor>,
        read: &mut PortReading,
    ) -> Result<Self, PortError> {
        let (shared, probe) = (env.registrations(), env.probe_log());
        Self::attach_in(
            shared,
            probe,
            registration,
            host,
            bdf,
            config,
            supervisor,
            read,
        )
    }

    /// [`attach`](Self::attach) on a thread that holds the environment's [`Registrations`] and `probe`, the
    /// environment's probe log.
    ///
    /// # Errors
    ///
    /// As for [`attach`](Self::attach).
    #[expect(
        clippy::too_many_arguments,
        reason = "the attach's arguments and the two parts of the environment that a second thread borrows"
    )]
    pub fn attach_in(
        shared: &'e Registrations,
        probe: &str,
        registration: &mut ArenaRegistration<'_>,
        host: &Host,
        bdf: &str,
        config: EnaConfig,
        supervisor: Arc<dyn Supervisor>,
        read: &mut PortReading,
    ) -> Result<Self, PortError> {
        if let Some(lost) = shared.lost_port() {
            return Err(PortError::LostPort(lost));
        }
        let address = PortClaim::take(bdf).ok_or(PortError::State)?;
        let at = port_at(bdf);
        *read = PortReading::of(&at);
        let (id, info, mac) = at?;
        qualify(&info, driver(&info), mac, config.mac)?;
        let llq = llq(probe).ok_or(PortError::Llq)?;
        let pci = Function::open(host, bdf).map_err(|e| PortError::Pci(e.kind()))?;
        let flr = pci.flr();
        let port = Self {
            id,
            address: Some(address),
            pci,
            reset: Box::leak(Box::new(AtomicBool::new(false))),
            causes: [0; RESET_CAUSES.len()],
            seen: [0; RESET_CAUSES.len()],
            allowance_ids: Cell::new([None; ALLOWANCES.len()]),
            transmitted: false,
            cadence: Cadence::START,
            arrivals: Arrivals::UNKNOWN,
            receive: None,
            report: PortReport {
                port: id,
                mac: config.mac,
                mtu: MTU,
                max_mtu: info.max_mtu,
                rx_offloads: RX_OFFLOADS,
                tx_offloads: TX_OFFLOADS,
                rx_ring: rx_ring_for(config.rx_buffers, info.rx_desc_lim.nb_max),
                rx_wanted: rx_ring_for(config.rx_buffers, u16::MAX),
                tx_ring: TX_RING,
                segments: CHAIN_SEGMENTS,
                data_room: 0,
                headroom: 0,
                llq,
                flr,
            },
            state: State::Configured,
            restart_error: None,
            registration: registration.id(),
            lease: None,
            supervisor,
            leaves: false,
            shares: false,
            driver: Driver::Native,
            lines: None,
            unshown: Vec::new(),
            kept: None,
            asked: false,
            contained: false,
            shared: Some(shared),
            left: None,
            _thread: PhantomData,
        };
        port.leased_behind(registration, Self::prepare, |port| {
            let _table = shared.table();
            // SAFETY: the callback only stores to the leaked flag, which outlives every delivery.
            native("callback", unsafe {
                sys::rte_eth_dev_callback_register(
                    id,
                    sys::rte_eth_event_type_RTE_ETH_EVENT_INTR_RESET,
                    Some(on_reset),
                    std::ptr::from_ref(port.reset).cast_mut().cast(),
                )
            })
        })
    }

    /// CONFIGURE, THEN LEASE: the last steps of a port's attach, in their order. `configure` runs on the constructed port, then `callback`, and only behind both is the device leased from `registration`. A refusal of either drops the port with no lease taken, so the release of a start refused there runs its undo with no leased device that has not proved its stop.
    ///
    /// # Errors
    ///
    /// The refusal of `configure` or of `callback`.
    pub(super) fn leased_behind(
        mut self,
        registration: &mut ArenaRegistration<'_>,
        configure: impl FnOnce(&mut Self) -> Result<(), PortError>,
        callback: impl FnOnce(&Self) -> Result<(), PortError>,
    ) -> Result<Self, PortError> {
        configure(&mut self)?;
        callback(&self)?;
        self.lease = Some(registration.device_attached());
        Ok(self)
    }

    pub(super) fn prepare(&mut self) -> Result<(), PortError> {
        let command = self.pci.register().command();
        let command = command.map_err(|e| PortError::Pci(e.kind()))?;
        if command & BUS_MASTER != 0 {
            return self.configure();
        }
        let revived = self.revive_function().and_then(|()| self.revive_driver());
        if revived.is_err() {
            let _ = self.pci.set_bus_master(false);
        }
        revived
    }

    /// Configures one queue pair with the qualified offloads, the MTU and the effective rings.
    fn configure(&mut self) -> Result<(), PortError> {
        // SAFETY: the configuration is plain data; all zeroes is the driver default.
        let mut conf: sys::rte_eth_conf = unsafe { std::mem::zeroed() };
        conf.rxmode.mq_mode = sys::rte_eth_rx_mq_mode_RTE_ETH_MQ_RX_NONE;
        conf.rxmode.offloads = RX_OFFLOADS;
        conf.txmode.mq_mode = sys::rte_eth_tx_mq_mode_RTE_ETH_MQ_TX_NONE;
        conf.txmode.offloads = TX_OFFLOADS;
        let id = self.id;
        let (mut rx, mut tx, mut mtu) = (self.report.rx_ring, TX_RING, 0);
        let table = self.shared.map(Registrations::table);
        // SAFETY: the port is stopped, and every argument is valid for its call.
        unsafe {
            native("configure", sys::rte_eth_dev_configure(id, 1, 1, &conf))?;
            native("mtu", sys::rte_eth_dev_set_mtu(id, MTU))?;
            native("mtu", sys::rte_eth_dev_get_mtu(id, &mut mtu))?;
            native(
                "rings",
                sys::rte_eth_dev_adjust_nb_rx_tx_desc(id, &mut rx, &mut tx),
            )?;
        }
        drop(table);
        if mtu != MTU {
            return Err(PortError::Capability("mtu"));
        }
        if !rx.is_power_of_two() || !tx.is_power_of_two() {
            return Err(PortError::Capability("rings"));
        }
        self.report.rx_ring = rx;
        self.report.tx_ring = tx;
        // The per-queue counters exist once the queues are configured.
        self.causes = xstat_ids(id, RESET_CAUSES).ok_or(PortError::Counters)?;
        Ok(())
    }

    fn none_lost(&self) -> Result<(), PortError> {
        match self.shared.and_then(Registrations::lost_port) {
            Some(lost) => Err(PortError::LostPort(lost)),
            None => Ok(()),
        }
    }

    /// Sets up both queues, the receive queue over `receive`, then starts the
    /// port on the calling thread, where the driver's watchdog timer runs.
    ///
    /// # Errors
    ///
    /// `NotReady` before the registration verified, off an lcore, or when a
    /// receive buffer cannot hold an MTU frame; `State` unless configured; a
    /// failed native step.
    pub(crate) fn start(
        &mut self,
        receive: &PacketMempool<'_>,
        registration: &ArenaRegistration<'_>,
    ) -> Result<(), PortError> {
        self.none_lost()?;
        // The pool and the registration must be the leased device's own: another lease's registration may undo while this port's queues still name its arena.
        let Some(lease) = &self.lease else {
            return Err(PortError::State);
        };
        if self.state != State::Configured
            || registration.id() != self.registration
            || receive.device() != lease.device()
        {
            return Err(PortError::State);
        }
        // SAFETY: reads the calling thread's lcore identity.
        let lcore = unsafe { sys::spdk_sys_rte_lcore_id() };
        let mp = receive.as_ptr();
        // SAFETY: a packet pool's private area is its packet-pool header.
        let room = unsafe {
            (*sys::spdk_sys_rte_mempool_get_priv(mp).cast::<sys::rte_pktmbuf_pool_private>())
                .mbuf_data_room_size
        };
        let headroom = sys::RTE_PKTMBUF_HEADROOM as u16;
        if !registration.is_ready() || lcore >= sys::RTE_MAX_LCORE || !holds_frame(room) {
            return Err(PortError::NotReady);
        }
        self.receive = NonNull::new(mp);
        self.report.data_room = room;
        self.report.headroom = headroom;
        self.run()
    }

    /// Sets up the queues and starts the configured port.
    fn run(&mut self) -> Result<(), PortError> {
        let id = self.id;
        let receive = self.receive.ok_or(PortError::State)?;
        let info = info(id)?;
        let mut tx = info.default_txconf;
        tx.offloads = TX_OFFLOADS;
        let mut rx = info.default_rxconf;
        rx.offloads = RX_OFFLOADS;
        // SAFETY: reads the calling thread's socket.
        let socket = unsafe { sys::rte_socket_id() };
        let (rx_ring, tx_ring) = (self.report.rx_ring, self.report.tx_ring);
        let table = self.shared.map(Registrations::table);
        // SAFETY: the port is configured and stopped and holds its lease; the receive pool is the one `start` was given, which teardown releases only after this port's stop proof.
        unsafe {
            native(
                "tx queue",
                sys::rte_eth_tx_queue_setup(id, 0, tx_ring, socket, &tx),
            )?;
            native(
                "rx queue",
                sys::rte_eth_rx_queue_setup(id, 0, rx_ring, socket, &rx, receive.as_ptr()),
            )?;
            native("start", sys::rte_eth_dev_start(id))?;
        }
        drop(table);
        self.state = State::Started;
        self.seen = self.read_causes().ok_or(PortError::Counters)?;
        // The first service after a start reads the reset-cause counters against this baseline; receives may reach the new ring at once.
        self.cadence = Cadence::START;
        self.transmitted = false;
        self.arrivals = Arrivals::of(id, rx_ring);
        Ok(())
    }

    fn read_causes(&self) -> Option<[u64; RESET_CAUSES.len()]> {
        xstats(self.id, &self.causes)
    }

    pub fn report(&self) -> PortReport {
        self.report
    }

    /// The PCI address the port attached at.
    pub fn bdf(&self) -> &str {
        match &self.address {
            Some(claim) => claim.address(),
            None => self.kept.unwrap_or(""),
        }
    }

    /// Makes `lines` the writer of the driver's reset log: from here each re-initialization's log goes to it
    /// and none of it to the environment's stream ([`replay`](Self::replay)). `lines` takes a line whole or
    /// refuses it without a wait, so a recovery that the polling thread runs waits on no reader of the log.
    /// The bring-up calls this behind the attach and ahead of the port's start, where its caller lent it a
    /// writer. The port takes here what its line of a stop that is not shown needs, ahead of the moment that
    /// line is wanted: from `lines` the line's storage ([`Handoff::room`]), and from its supervisor the two
    /// answers by which the line states its act, each asked once ([`Supervisor::leaves`],
    /// [`Supervisor::shares`]).
    pub(crate) fn replay_to(&mut self, lines: &'e Handoff) {
        self.lines = Some(lines);
        self.unshown = lines.room();
        self.leaves = self.supervisor.leaves();
        self.shares = self.supervisor.shares();
    }

    pub(crate) fn contained(&mut self, contained: bool) {
        self.contained = contained;
    }

    pub(crate) fn leave_proof_in(&mut self, left: Rc<Cell<Option<DeviceStopped>>>) {
        self.left = Some(left);
    }

    /// Raises the reset flag as the driver's reset event does, for the host-pair recovery test; service reads it on its next counter-read turn.
    #[cfg(test)]
    pub(crate) fn request_reset(&self) {
        self.reset.store(true, Ordering::Release);
    }

    /// The function's command register as it reads now, for a stop certificate.
    ///
    /// # Errors
    ///
    /// As for [`Function::command`].
    #[cfg(test)]
    pub(crate) fn command(&self) -> io::Result<u16> {
        self.pci.command()
    }

    /// Whether the function's Transactions Pending reads set now, as [`Function::request_pending`] reads it, for the line a case prints ahead of this port's stop: `None` where the bit cannot be read.
    #[cfg(test)]
    pub(crate) fn request_pending(&self) -> Option<bool> {
        self.pci.request_pending()
    }

    /// The ENI's allowance-exceeded counters, in [`ALLOWANCES`]' order,
    /// where the driver exposes them. A read that holds all five IDs
    /// fetches them by one command on the device's admin queue, and a
    /// read whose admin command failed gives `None` where the linked
    /// native install was built from the patches of
    /// `crates/spdk-sys/native/patches/`. Where a name's ID is not found
    /// the read gives `None` and fetches nothing, since no fetch can
    /// then give all five; a name whose lookup has not concluded is
    /// looked up again at that read, which is no fetch.
    pub fn allowances(&self) -> Option<[u64; ALLOWANCES.len()]> {
        if self.is_stopped() {
            return None;
        }
        all_found(&self.allowance_ids(), |ids| xstats(self.id, ids))
    }

    /// The IDs of [`ALLOWANCES`] in this initialization of the driver, as [`resolved`] keeps them: each name is looked up at a read until one lookup concludes, with its ID or with the library's word that the port lists no such name, and is read by that ID from then on. A lookup that fails concludes nothing and is made again at the next read.
    fn allowance_ids(&self) -> [Option<u64>; ALLOWANCES.len()] {
        resolved(&self.allowance_ids, |at| {
            xstat_lookup(self.id, ALLOWANCES[at])
        })
    }

    /// The allowance-exceeded counters, in [`ALLOWANCES`]' order, each by itself, as [`each_found`] reads them over [`allowance_ids`](Self::allowance_ids); one call reads every ID found, which costs the device one admin-queue command whatever their number, and no call is made where no ID was found, as where every name is kept as not listed. A name not yet resolved costs a lookup at the read, which is no fetch. Where the device fails that command, the read by ID gives none ([`counted`]) and the IDs found read absent together.
    fn allowance_counts(&self) -> [Option<u64>; ALLOWANCES.len()] {
        if self.is_stopped() {
            return [None; ALLOWANCES.len()];
        }
        each_found(&self.allowance_ids(), |ids| xstats(self.id, ids))
    }

    /// Why the last restart failed.
    pub fn restart_error(&self) -> Option<PortError> {
        self.restart_error
    }

    /// The stop proof for the registration, once a stop was proven.
    pub fn stop_proof(&mut self) -> Option<DeviceStopped> {
        (self.state == State::Stopped)
            .then(|| self.lease.take().map(DeviceLease::stopped))
            .flatten()
    }

    /// Whether a stop of the port was proven and nothing started it since:
    /// bus mastering is off. The port stays so behind
    /// [`Self::stop_proof`], which takes its lease and gives the proof once.
    pub(crate) fn is_stopped(&self) -> bool {
        self.state == State::Stopped
    }

    /// [`Port::stop`] for a port that may already be stopped. A stopped
    /// port returns `Ok` with no access to its function: a repeated stop
    /// writes the command register again, and a failed write or read-back
    /// would lose the proven stop. The proof stays with the port.
    ///
    /// # Errors
    ///
    /// As for [`Port::stop`].
    pub(crate) fn stop_once(&mut self) -> Result<(), Unproven> {
        if self.state == State::Stopped {
            return Ok(());
        }
        Port::stop(self)
    }

    /// Unregisters the reset callback and closes the port after its registration was undone.
    ///
    /// # Errors
    ///
    /// If either check fails (proof of stop or matching registration), `close` returns [`Unclosed::Refused`] with ownership of the port.
    /// A nonzero native close status yields [`Unclosed::Failed`] with a `Native` error recording the `close` step and status. Native release is uncertain, so a later device may take the port ID. Both native outcomes consume the port handle.
    /// A failed driver close drops the port inside `close`: that drop makes no native call and gives up the port's claim of its PCI address while the native state is unknown.
    pub fn close(self, undone: &Unregistered<'_>) -> Result<(), Unclosed<'e>> {
        if self.state != State::Stopped || !undone.undid(self.registration) {
            return Err(Unclosed::Refused(Box::new(self)));
        }
        let table = self.shared.map(Registrations::table);
        let status = match &self.driver {
            // The unregistration's status is dropped. The pinned ethdev
            // library fails it for an ID that names no port, which the close
            // then reports as its own failure, and for a callback that is
            // executing at that moment, which it leaves in the ID's list.
            // The reset callback of a stopped port is not executing: the
            // driver raises the reset event from its watchdog timer alone,
            // which its start arms and its stop ends, waiting out a run in
            // progress. A callback left in the list would hold no freed
            // context either, since the flag is leaked. A close that returns
            // zero has ended the device's events: the driver closed, and the
            // library released the port. A non-zero status does not tell
            // what was released.
            // SAFETY: `State::Stopped` proves that the function was reset behind the driver's stop, with its admin and event queue addresses read 0, when the driver frees those queues. Each native close consumes its port, so this call is the first native close through this handle. The leaked reset flag remains allocated for every unregister status.
            Driver::Native => unsafe {
                sys::rte_eth_dev_callback_unregister(
                    self.id,
                    sys::rte_eth_event_type_RTE_ETH_EVENT_INTR_RESET,
                    Some(on_reset),
                    std::ptr::from_ref(self.reset).cast_mut().cast(),
                );
                sys::rte_eth_dev_close(self.id)
            },
            #[cfg(test)]
            Driver::Scripted { close, .. } => close(),
        };
        drop(table);
        native("close", status).map_err(Unclosed::Failed)
    }
}

/// The port of this process's environment at `bdf`: its id, its info and its MAC, as the driver reports them. The attach reads its port so, and so does [`EnaPort::read`].
///
/// # Errors
///
/// `Identity` where `bdf` is no C string or the environment names no port by it, and the native error of the info's or the MAC's read.
fn port_at(bdf: &str) -> Result<(u16, sys::rte_eth_dev_info, [u8; 6]), PortError> {
    let name = CString::new(bdf).map_err(|_| PortError::Identity)?;
    let mut id = 0;
    // SAFETY: `name` is a C string and `id` a valid output.
    if unsafe { sys::rte_eth_dev_get_port_by_name(name.as_ptr(), &mut id) } != 0 {
        return Err(PortError::Identity);
    }
    let info = info(id)?;
    let mut mac = sys::rte_ether_addr::default();
    // SAFETY: `id` names a port and `mac` is writable.
    native("mac", unsafe { sys::rte_eth_macaddr_get(id, &mut mac) })?;
    Ok((id, info, mac.addr_bytes))
}

pub(crate) fn registers_at(bdf: &str) -> io::Result<PortRegisters> {
    match port_at(bdf) {
        Ok((id, ..)) => Ok(PortRegisters(id)),
        Err(error) => Err(io::Error::other(format!("{error:?}"))),
    }
}

pub const LEFT: &str = "this process ends and removes nothing more: this owner's next start proves the devices quiet or asks for a reboot of the host where it finds the mark of this boot, and goes on where it finds none";

/// What the line of a stop that is not shown asks of its reader: by whether the supervisor shares its process
/// (`shares`) or leaves it (`leaves`), and otherwise by whether the host's IOMMU contains the function.
fn act(leaves: bool, shares: bool, contained: bool) -> &'static str {
    match (leaves, contained) {
        _ if shares => {
            "one owner of several in this process keeps the memory that the function can write, and that owner's own line behind this one states the act"
        }
        (true, _) => LEFT,
        (false, true) => {
            "this process keeps the memory that the function can write: the host's IOMMU contains the function, so end the process"
        }
        (false, false) => {
            "this process keeps the memory that the function can write: send it no signal, and ask for a reboot of the host by a platform reset"
        }
    }
}

pub(crate) fn unstopped(
    mut lines: &Handoff,
    why: &str,
    supervisor: &dyn Supervisor,
    contained: bool,
) {
    let act = act(supervisor.leaves(), supervisor.shares(), contained);
    let _ = lines.write(format!("no stop is shown of {why}; {act}\n").as_bytes());
}

/// A formatter's sink over the room `line` was made with: it appends what fits and never grows the storage,
/// so it asks the allocator for nothing. A line that overruns its room is cut there, at a length that the
/// writer the room came from refuses ([`Handoff::room`]).
struct Within<'a>(&'a mut Vec<u8>);

impl fmt::Write for Within<'_> {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        let fits = part.len().min(self.0.capacity() - self.0.len());
        self.0.extend_from_slice(&part.as_bytes()[..fits]);
        if fits == part.len() {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}

pub(crate) fn unported(mut lines: &Handoff, why: &str) {
    let _ = lines.write(format!("no stop is shown of {why}; {LEFT}\n").as_bytes());
}

/// The name of the driver that serves the port `info` was read from.
fn driver(info: &sys::rte_eth_dev_info) -> &CStr {
    // SAFETY: a successful info call points the driver name at a static string.
    unsafe { CStr::from_ptr(info.driver_name) }
}

fn info(id: u16) -> Result<sys::rte_eth_dev_info, PortError> {
    // SAFETY: the info structure is plain data the call fills; all zeroes is a valid start.
    let mut info: sys::rte_eth_dev_info = unsafe { std::mem::zeroed() };
    // SAFETY: `id` names a port and `info` is writable.
    native("info", unsafe { sys::rte_eth_dev_info_get(id, &mut info) })?;
    Ok(info)
}

// SAFETY: receive heads come from the receive pool the queue was set up
// over and return through the driver's free, segment by segment, through
// each pool's ops; bursts leave the slices as they were and report counts
// within them; the driver's prepare refuses permanently; `uncertain` is set
// only when the preparation error counter rose or cannot be read, which
// covers the driver recording the packet before its post failed; a proven
// stop cleared bus mastering before the driver stopped and freed its queues,
// returning every held packet. A start that fails inside a driver that
// defines `spdk_sys::ENA_START_MARK` returns the receive buffers it posted
// and frees a queue's rings only where the device answered both deletes of
// that queue with success; every other queue stays allocated. The driver
// marks the port as started so the port's stop can clear bus mastering
// before the driver frees the retained queues. A driver without that mark
// frees them inside the failed start, with bus mastering on, whatever the
// deletes returned. The port's lease comes from `attach`,
// which leases this port's own function, and leaves only through
// `stop_proof`. The port holds the claim of its PCI address for its
// lifetime, so only its own methods start, stop or reconfigure the driver's
// queues there, and its `Started` state names queues the driver set up.
unsafe impl Port for EnaPort<'_> {
    /// The port holds its device lease until `stop_proof` consumes it.
    fn device_lease(&self) -> Option<&DeviceLease> {
        self.lease.as_ref()
    }

    fn rx_burst(&mut self, out: &mut [*mut sys::rte_mbuf]) -> usize {
        #[cfg(test)]
        if let Some(wire) = self.wire() {
            return wire.borrow_mut().rx_burst(out);
        }
        if self.state != State::Started || !self.cadence.receives() {
            return 0;
        }
        let id = self.id;
        let written = received(out, |slots| {
            let n = slots.len().min(usize::from(u16::MAX)) as u16;
            // SAFETY: the port is started and `slots` holds `n` slots.
            usize::from(unsafe { sys::spdk_sys_rte_eth_rx_burst(id, 0, slots.as_mut_ptr(), n) })
        });
        if written.uncommitted {
            self.cadence.fault();
        }
        self.arrivals.took(written.count);
        written.count
    }

    unsafe fn tx_prepare(&mut self, packets: &mut [*mut sys::rte_mbuf]) -> Prepared {
        #[cfg(test)]
        if let Some(wire) = self.wire() {
            // SAFETY: the caller's contract, which the scripted port has too.
            return unsafe { wire.borrow_mut().tx_prepare(packets) };
        }
        let n = packets.len().min(usize::from(u16::MAX)) as u16;
        // SAFETY: the caller's contract; the error number is this thread's.
        let count = unsafe {
            sys::spdk_sys_rte_errno_clear();
            sys::spdk_sys_rte_eth_tx_prepare(self.id, 0, packets.as_mut_ptr(), n)
        };
        // SAFETY: reads this thread's error number.
        let error = (count < n).then(|| unsafe { sys::spdk_sys_rte_errno() });
        Prepared {
            count: usize::from(count),
            error,
        }
    }

    unsafe fn tx_burst(&mut self, packets: &mut [*mut sys::rte_mbuf]) -> TxBurst {
        #[cfg(test)]
        if let Some(wire) = self.wire() {
            // SAFETY: the caller's contract, which the scripted port has too.
            return unsafe { wire.borrow_mut().tx_burst(packets) };
        }
        if self.state != State::Started {
            return TxBurst {
                accepted: 0,
                uncertain: false,
            };
        }
        let n = packets.len().min(usize::from(u16::MAX)) as u16;
        self.transmitted = true;
        // SAFETY: the caller's contract.
        let accepted =
            unsafe { sys::spdk_sys_rte_eth_tx_burst(self.id, 0, packets.as_mut_ptr(), n) };
        let uncertain = uncertain(accepted < n, || self.read_causes(), &self.seen);
        TxBurst {
            accepted: usize::from(accepted),
            uncertain,
        }
    }

    fn tx_cleanup(&mut self, budget: NonZeroU32) -> i32 {
        #[cfg(test)]
        if let Some(wire) = self.wire() {
            return wire.borrow_mut().tx_cleanup(budget);
        }
        if self.state != State::Started {
            return 0;
        }
        self.transmitted = true;
        // SAFETY: a started port's transmit queue 0 is set up; the driver frees only packets it finished.
        unsafe { sys::rte_eth_tx_done_cleanup(self.id, 0, budget.get()) }
    }

    fn max_segments(&self) -> u16 {
        self.report.segments
    }

    fn rx_ring(&self) -> u32 {
        u32::from(self.report.rx_ring)
    }

    fn egress_read(&self) -> Option<EgressRead> {
        #[cfg(test)]
        if let Some(wire) = self.wire() {
            return wire.borrow().egress_read();
        }
        let id = self.id;
        Some(EgressRead::new(move || {
            xstats(id, &xstat_ids(id, [ALLOWANCES[1]])?).map(|[count]| count)
        }))
    }

    fn counts(&self) -> PortCounts {
        PortCounts {
            allowances: self.allowance_counts(),
            // This port reads no count of missed frames: it makes no call of the device's basic statistics, and nothing stands in for that count.
            rx_missed: None,
        }
    }

    #[inline(always)]
    fn service(&mut self) -> Health {
        self.arrivals.hint();
        if self.cadence.check_due() {
            self.check()
        } else {
            Health::Running
        }
    }

    fn stop(&mut self) -> Result<(), Unproven> {
        if self.state == State::Lost {
            return Err(Unproven);
        }
        if let Err(error) = self.pci.set_bus_master(false) {
            let error = Unallocated(&error);
            self.lost(format_args!("the clear of its bus mastering: {error}"));
            return Err(Unproven);
        }
        // After a failed start, the port can be `Configured` or `Reinitialized` while the driver still counts it as started and retains queues until stop. A failed restart step leaves the port `Restarting`. The driver's stop returns zero for an unstarted port.
        // SAFETY: `set_bus_master(false)` succeeded, so bus mastering is off and read back clear, and the function showed no request pending behind that.
        if self.state != State::Stopped && unsafe { self.stop_driver() } != 0 {
            // The driver kept its queues and the packets on them; bus mastering stays off.
            self.lost(format_args!("the driver's stop failed"));
            return Err(Unproven);
        }
        if self.state != State::Stopped
            && let Err(error) = self.reset_device()
        {
            let (own, kernel) = (Unallocated(&error.0), Unallocated(&error.1));
            self.lost(format_args!("{own}; the kernel's reset: {kernel}"));
            return Err(Unproven);
        }
        self.state = State::Stopped;
        Ok(())
    }

    fn reset(&mut self) -> Result<(), i32> {
        self.staged(Self::reset_function)
    }

    fn reinitialize(&mut self) -> Result<(), i32> {
        self.staged(Self::reinitialize_driver)
    }

    fn start(&mut self) -> Result<(), i32> {
        self.staged(Self::start_reinitialized)
    }
}

impl EnaPort<'_> {
    #[inline(never)]
    fn check(&mut self) -> Health {
        #[cfg(test)]
        if let Some(wire) = self.wire() {
            return wire.borrow_mut().service();
        }
        // SAFETY: the timer subsystem is initialized and this is the lcore the port started on.
        unsafe { sys::rte_timer_manage() };
        let announced =
            self.reset.load(Ordering::Acquire) && self.reset.swap(false, Ordering::AcqRel);
        let due = if std::mem::take(&mut self.transmitted) {
            let now = self.read_causes();
            let due = reset_due(announced, now.as_ref(), &self.seen);
            if let Some(now) = now {
                self.seen = now;
            }
            due
        } else {
            let [_, _, receive @ ..] = &self.causes;
            let now = xstats(self.id, receive);
            let [_, _, seen @ ..] = &mut self.seen;
            let due = reset_due(announced, now.as_ref(), seen);
            if let Some(now) = now {
                *seen = now;
            }
            due
        };
        if due { Health::Reset } else { Health::Running }
    }

    /// Runs one restart step and records its outcome as the restart's error: the step's error, or none.
    fn staged(&mut self, step: impl FnOnce(&mut Self) -> Result<(), PortError>) -> Result<(), i32> {
        let outcome = step(self);
        self.restart_error = outcome.err();
        outcome.map_err(errno_of)
    }

    /// Resets the stopped function and returns bus mastering.
    fn reset_function(&mut self) -> Result<(), PortError> {
        // A handed-off stop proof may have let the registration undo, so only a leased port restarts.
        if self.state != State::Stopped || self.receive.is_none() {
            return Err(PortError::State);
        }
        self.leased_ready()?;
        // From here the device may reach memory again, so only a later stop proves it stopped.
        self.state = State::Restarting;
        self.revive_function()?;
        self.state = State::Reset;
        Ok(())
    }

    fn revive_function(&self) -> Result<(), PortError> {
        let pci = |e: io::Error| PortError::Pci(e.kind());
        self.pci.reset().map_err(pci)?;
        self.pci.set_bus_master(true).map_err(pci)
    }

    /// Re-initializes the driver over the reset function with the attach-time low-latency placement, then configures the port.
    fn reinitialize_driver(&mut self) -> Result<(), PortError> {
        if self.state != State::Reset {
            return Err(PortError::State);
        }
        self.leased_ready()?;
        self.state = State::Restarting;
        self.revive_driver()?;
        self.state = State::Reinitialized;
        Ok(())
    }

    fn revive_driver(&mut self) -> Result<(), PortError> {
        // The allowance IDs are one initialization's: they are let go ahead of the reset, so a reset that fails leaves none of them either.
        self.allowance_ids.set([None; ALLOWANCES.len()]);
        let table = self.shared.map(Registrations::table);
        let (rc, log) = match &mut self.driver {
            // SAFETY: the port is stopped and its function was reset, so no stale queue survives re-initialization.
            Driver::Native => capture(|| unsafe { sys::rte_eth_dev_reset(self.id) }),
            #[cfg(test)]
            Driver::Scripted { reset, .. } => reset(),
        };
        drop(table);
        self.replay(&log);
        native("reset", rc)?;
        if llq(&log) != Some(self.report.llq) {
            return Err(PortError::Llq);
        }
        self.configure()
    }

    /// Starts the port re-initialized by [`reinitialize_driver`](Self::reinitialize_driver).
    fn start_reinitialized(&mut self) -> Result<(), PortError> {
        if self.state != State::Reinitialized {
            return Err(PortError::State);
        }
        self.leased_ready()?;
        self.run()
    }

    /// Replays `log`, the log the driver's re-initialization wrote, whatever the reset returned. Where the
    /// bring-up that attached the port lent it a writer ([`replay_to`](Self::replay_to)), each line is
    /// offered to that writer in the log's order, one `write` a line, and a last line that ends without a
    /// line feed goes with one added, so the writer's next line is not joined to it. The writer takes a line
    /// whole or refuses it without a wait and counts a refusal, so this thread writes to no descriptor and
    /// waits on no reader; each answer is dropped here, as the step acts on the reset's own result. Where
    /// the bring-up lent none, the log goes through [`echo`] to the stream the native libraries log to,
    /// whose write hands each line to a bounded queue and waits on no reader.
    fn replay(&self, log: &str) {
        let Some(mut lines) = self.lines else {
            return echo(log);
        };
        for line in log.split_inclusive('\n') {
            let _ = match line.ends_with('\n') {
                true => lines.write(line.as_bytes()),
                false => lines.write(format!("{line}\n").as_bytes()),
            };
        }
    }

    /// `State` without the lease, `NotReady` while the leasing registration
    /// is not ready: a restart step may let the device reach memory, which
    /// the registration vouches for only while it is ready.
    fn leased_ready(&self) -> Result<(), PortError> {
        self.none_lost()?;
        match &self.lease {
            None => Err(PortError::State),
            Some(lease) if !lease.ready() => Err(PortError::NotReady),
            Some(_) => Ok(()),
        }
    }
}

impl EnaPort<'_> {
    /// Runs the driver's queue stop and returns its result.
    ///
    /// # Safety
    ///
    /// The caller must have cleared bus mastering, read the clear back and then read the function with no request pending, as a `set_bus_master(false)` that returned `Ok` has.
    unsafe fn stop_driver(&mut self) -> c_int {
        let _table = self.shared.map(Registrations::table);
        match &mut self.driver {
            // SAFETY: bus mastering is off and the function has no request pending, as the caller guarantees.
            Driver::Native => unsafe { sys::rte_eth_dev_stop(self.id) },
            #[cfg(test)]
            Driver::Scripted { stop, .. } => stop(&self.pci),
        }
    }

    /// Resets the device behind the driver's stop and reads the reset back: by the device's own reset, and
    /// where that is not shown by the kernel's reset of the function. Both are tried, and neither asks the
    /// allocator for anything, so the kernel's reset can show the stop where the process can get no memory.
    ///
    /// # Errors
    ///
    /// Why the device's own reset is not shown and why the kernel's is not, as values.
    fn reset_device(&self) -> Result<(), (Why, Why)> {
        let command = self.pci.register();
        let registers: &dyn DeviceRegisters = match &self.driver {
            Driver::Native => &PortRegisters(self.id),
            #[cfg(test)]
            Driver::Scripted { registers, .. } => &**registers,
        };
        own_reset_behind(command, registers).or_else(|own| {
            kernel_reset_behind(&self.pci, registers).map_err(|kernel| (own, kernel))
        })
    }

    /// Marks the stop as unproven, records the port with [`Registrations::lose`], offers the line of the unshown stop where the port was lent a writer, and asks the supervisor to contain where the port's queues may reference arena memory ([`ask`](Self::ask)).
    ///
    /// NOTHING OF THE PORT'S OWN IS ALLOCATED AHEAD OF THE REQUEST: from the entry of this call to the first statement of the supervisor's `contain` the port asks the allocator for nothing and calls nothing of its supervisor, and its caller hands it `why` unformatted. A refused allocation ends the process, and between a stop that is not shown and the call that asks for its containment that would end the one process whose answer the device's containment waits on. So `why` is formatted where it is written, with an error of the system by its kind and its number ([`Unallocated`]); the line goes into storage the port took where it was lent its writer, which the writer's queue takes as it stands ([`Handoff::offer_made`]); the environment's record names the storage of the port's claim, which the port keeps from here on for the life of the process ([`PortClaim::kept`]); and the line states its act by what the supervisor answered where the port was lent its writer. A port that was lent no writer writes no line and formats no reason.
    ///
    /// The record stands ahead of the line and the request because a supervisor may hold this thread for good, and a record behind such a call would never refuse a later attach in the environment. The line is offered ahead of the request for the same reason. The native driver's stop has a heap of its own. Another thread's refused allocation, a signal and every other end of the process can come ahead of the request. What `contain` asks of the allocator is its supervisor's rule.
    fn lost(&mut self, why: fmt::Arguments<'_>) {
        self.state = State::Lost;
        if let Some(claim) = self.address.take() {
            self.kept = Some(claim.kept());
        }
        if let Some(shared) = self.shared {
            shared.lose(self.kept.unwrap_or(""));
        }
        if let Some(lines) = self.lines {
            let mut line = std::mem::take(&mut self.unshown);
            let act = act(self.leaves, self.shares, self.contained);
            let at = self.bdf();
            let _ = fmt::write(
                &mut Within(&mut line),
                format_args!("no stop is shown of the function at {at}: {why}; {act}\n"),
            );
            let _ = lines.offer_made(line);
        }
        self.ask();
    }

    /// The request of a lost port: asks the supervisor to contain where the port holds its lease, so its queues may reference arena memory. The port reads as asked from just ahead of the call, so a `contain` that panics is asked no second time, and a loss that panicked ahead of this call is asked for by the port's drop.
    fn ask(&mut self) {
        self.asked = true;
        if self.lease.is_some() {
            self.supervisor.contain();
        }
    }
}

#[cfg(test)]
impl EnaPort<'_> {
    /// A port of `registration` over `pci` with no DPDK port behind it, configured or stopped, with `receive` as `start` would leave it.
    pub(crate) fn detached(
        pci: Function,
        receive: Option<NonNull<sys::rte_mempool>>,
        registration: RegistrationId,
        stopped: bool,
        supervisor: Arc<dyn Supervisor>,
    ) -> Self {
        let flr = pci.flr();
        Self {
            id: u16::MAX,
            address: None,
            pci,
            reset: Box::leak(Box::new(AtomicBool::new(false))),
            causes: [0; RESET_CAUSES.len()],
            seen: [0; RESET_CAUSES.len()],
            allowance_ids: Cell::new([None; ALLOWANCES.len()]),
            transmitted: false,
            cadence: Cadence::START,
            arrivals: Arrivals::UNKNOWN,
            receive,
            report: PortReport {
                port: u16::MAX,
                mac: [0; 6],
                mtu: MTU,
                max_mtu: MTU,
                rx_offloads: RX_OFFLOADS,
                tx_offloads: TX_OFFLOADS,
                rx_ring: 0,
                rx_wanted: 0,
                tx_ring: TX_RING,
                segments: CHAIN_SEGMENTS,
                data_room: 0,
                headroom: 0,
                llq: Llq { entry: 0, push: 0 },
                flr,
            },
            state: if stopped {
                State::Stopped
            } else {
                State::Configured
            },
            restart_error: None,
            registration,
            lease: None,
            supervisor,
            leaves: false,
            shares: false,
            driver: Driver::Scripted {
                stop: Box::new(|_| 0),
                reset: Box::new(|| (-libc::ENODEV, String::new())),
                close: Box::new(|| 0),
                registers: std::rc::Rc::new(super::ena_reset::tests::Card::default()),
                wire: None,
            },
            lines: None,
            unshown: Vec::new(),
            kept: None,
            asked: false,
            contained: false,
            shared: None,
            left: None,
            _thread: PhantomData,
        }
    }

    pub(crate) fn leased(mut self, lease: DeviceLease) -> Self {
        self.lease = Some(lease);
        self
    }

    /// Gives the port `ring` as its effective receive ring, which a started port reports from its configuration. A detached port's ring is otherwise zero.
    pub(crate) fn ringed(mut self, ring: u16) -> Self {
        self.report.rx_ring = ring;
        self
    }

    /// What the port keeps of its allowance names' lookups, for a case to seed and to read.
    pub(crate) fn allowance_lookups(&self) -> &Cell<[Lookup; ALLOWANCES.len()]> {
        &self.allowance_ids
    }

    /// Makes the port's driver stop run `stop`, which sees the port's PCI
    /// function when called and returns the driver's result. A detached
    /// port's driver stop otherwise returns zero.
    pub(crate) fn driver_stop(mut self, stop: impl FnMut(&Function) -> c_int + 'static) -> Self {
        let Driver::Scripted { stop: scripted, .. } = &mut self.driver else {
            unreachable!("a detached port's driver is scripted");
        };
        *scripted = Box::new(stop);
        self
    }

    pub(crate) fn device(mut self, card: std::rc::Rc<super::ena_reset::tests::Card>) -> Self {
        let Driver::Scripted { registers, .. } = &mut self.driver else {
            unreachable!("a detached port's driver is scripted");
        };
        *registers = card;
        self
    }

    /// Makes the port's driver close run `close` and return its result. A
    /// detached port's driver close otherwise returns zero.
    pub(crate) fn driver_close(mut self, close: impl Fn() -> c_int + 'static) -> Self {
        let Driver::Scripted {
            close: scripted, ..
        } = &mut self.driver
        else {
            unreachable!("a detached port's driver is scripted");
        };
        *scripted = Box::new(close);
        self
    }

    /// Gives the port the native driver in the scripted one's place, behind
    /// every builder of the scripted driver. The port's ID names no port of
    /// the native layer, which checks the ID at the head of each call the
    /// driver makes and refuses it there, so those calls reach no device.
    pub(crate) fn native_driver(mut self) -> Self {
        assert_eq!(self.id, u16::MAX, "a detached port's ID names no port");
        self.driver = Driver::Native;
        self
    }

    /// Makes the port's driver re-initialization return `rc` and `log` as
    /// the log its probe wrote, and gives the port `attached` as its
    /// attach-time placement. A detached port's re-initialization otherwise
    /// finds no device.
    pub(crate) fn driver_reset(mut self, attached: Llq, rc: c_int, log: &str) -> Self {
        let Driver::Scripted { reset, .. } = &mut self.driver else {
            unreachable!("a detached port's driver is scripted");
        };
        let log = log.to_owned();
        *reset = Box::new(move || (rc, log.clone()));
        self.report.llq = attached;
        self
    }

    /// Makes the next stop run `stall` after it clears bus mastering and before it reads the clear back.
    pub(crate) fn stall_before_proof(&self, stall: impl FnOnce() + Send + 'static) {
        self.pci.stall_before_readback(stall);
    }
}

#[cfg(test)]
impl<'e> EnaPort<'e> {
    pub(crate) fn wired(mut self, over: Rc<std::cell::RefCell<super::mock::MockPort>>) -> Self {
        let Driver::Scripted { wire, .. } = &mut self.driver else {
            unreachable!("a detached port's driver is scripted");
        };
        *wire = Some(over);
        self
    }

    fn wire(&self) -> Option<Rc<std::cell::RefCell<super::mock::MockPort>>> {
        match &self.driver {
            Driver::Scripted { wire, .. } => wire.clone(),
            Driver::Native => None,
        }
    }

    pub(crate) fn sharing(mut self, shared: &'e Registrations) -> Self {
        self.shared = Some(shared);
        self
    }

    pub(crate) fn claiming(mut self, address: &str) -> Self {
        self.address = PortClaim::take(address);
        self
    }

    pub(crate) fn reinitializing(
        mut self,
        attached: Llq,
        reinitialize: impl FnMut() -> (c_int, String) + 'static,
    ) -> Self {
        let Driver::Scripted { reset, .. } = &mut self.driver else {
            unreachable!("a detached port's driver is scripted");
        };
        *reset = Box::new(reinitialize);
        self.report.llq = attached;
        self
    }
}

impl Drop for EnaPort<'_> {
    /// Stops a port dropped while it may reach memory; the lease, never returned, keeps the registration held. A port `start` never gave a receive pool posted no receive buffer, and its drop stops nothing: the function keeps the bus mastering the environment's probe turned on and the queues that probe programmed, and, where the driver's configure ran and its enable took effect, the event groups that configure enabled. A port dropped so inside a refused attach holds no lease for the registration's undo to wait on.
    ///
    /// The stop runs caught, however the drop was entered, so a panic of the stop never leaves the drop ahead of the port's request (NOTHING OF THE PORT'S OWN IS ALLOCATED AHEAD OF THE REQUEST names the road; this is its end in a panic). The drop makes this one attempt at the stop. Where the caught panic left the port not lost, the stop came to no loss of its own, and the drop runs what an unproven stop runs, once and caught as well: it marks the port lost, records it with its environment, offers the line of an unshown stop where the port was lent a writer, and asks the supervisor to contain where the port holds its lease. A port that reads lost and not asked ended its loss in a panic ahead of its request, in this drop's stop or in an earlier one, and the drop makes the request in the loss's place ([`ask`](Self::ask)). Where the port reads asked the stop has asked, and the drop asks no second time: a supervisor whose `contain` panicked is asked once.
    ///
    /// Behind a caught panic the stop stays unproven: the port keeps its address claimed and its environment names it, and the lease stays unreturned and keeps the registration held. Then the panic goes where the drop's entry says. On a thread that does not unwind, the stop's panic goes on from the drop with its own payload, so the port's caller sees it, a panic of the supervisor's `contain` among them; a second panic, of the loss or of the request that the drop made in the stop's place, ended in the drop, and the first one goes on. On a thread that already unwinds, the stop's panic ends in the drop, since one that left a destructor there would abort the process ahead of the caller the first unwind is bound for, and the first unwind goes on with its own payload; the stop's payload is dropped there, caught, and the payload of a panic of that drop is forgotten, so neither leaves this drop.
    fn drop(&mut self) {
        let unwinds = std::thread::panicking();
        let mut panicked = None;
        if matches!(
            self.state,
            State::Started
                | State::Configured
                | State::Restarting
                | State::Reset
                | State::Reinitialized
        ) && self.receive.is_some()
        {
            let stop = std::panic::AssertUnwindSafe(|| Port::stop(self));
            if let Err(payload) = std::panic::catch_unwind(stop) {
                if self.state != State::Lost {
                    let _ =
                        crate::storage::contain(|| self.lost(format_args!("its stop panicked")));
                }
                panicked = Some(payload);
            }
        }
        if self.state == State::Lost && !self.asked {
            if unwinds || panicked.is_some() {
                let _ = crate::storage::contain(|| self.ask());
            } else {
                self.ask();
            }
        }
        if let Some(left) = self.left.take()
            && let Some(proof) = self.stop_proof()
        {
            left.set(Some(proof));
        }
        match panicked {
            Some(payload) if unwinds => {
                let dropped = std::panic::AssertUnwindSafe(|| drop(payload));
                kept_threads::forget_payload(std::panic::catch_unwind(dropped));
            }
            Some(payload) => std::panic::resume_unwind(payload),
            None => {}
        }
    }
}
