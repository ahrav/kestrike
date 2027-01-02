//! The hosted client's configuration: one owned value, and the checks a start runs on it ahead of any native step.
//!
//! Invariants owned by this module:
//!
//! - OWNED: [`Config`] borrows nothing, so a start moves it to the polling thread whole; [`Dataplane::config`] lends the bring-up its own borrowed form.
//! - CALLED, NOT COPIED: the arena's part is judged by [`BufferConfig::validate`], the endpoint's shape by [`EndpointConfig::validate`], the client's session caps by [`Caps::in_range`](crate::net::Caps::in_range) and the fetch ladder's two values by [`FetchConfig::check_ladder`](crate::net::FetchConfig::check_ladder) and the fetch boxes' low end by [`FetchConfig::check_boxes`](crate::net::FetchConfig::check_boxes), the checks the bring-up and the engine themselves state, and the session policy's two values by the request driver's own bound, the check its build runs again on the policy this runtime passes it, and the slot list by the request driver's own rule, [`slots_stand`], over the clients, which its build runs again on the list this runtime passes it, and the clients' fetch boxes together by the request driver's own predicate, [`boxes_fit`], asked with the receive pool's count less the reserve, which its build asks again with the data capacity of the receive view itself; a declared number of zero is no shard number by the shard's own constructor, and this module writes no comparison of the rule. Where that bound refuses the ceiling, the same bound asked with the largest ceiling says whether any ceiling covers the client's opening time, so this module forms no opening time and writes no bound of the policy. The engine's client holds its caps to the same range in its own construction; this module's call refuses them first, and writes no bound of the range. The engine's fetch core takes any ladder, and its client any but a retry time of zero, so this start is the caller that holds the retry time and the resend count to the engine's low ends. This module adds only the bounds no validator holds: one slot, with a client under the runtime's principal and a peer for each endpoint it lists, a client's batch of 1 through the request driver's own bound, [`INVALIDATED_INBOX`], read from the driver and never copied, a bootstrap limit above the engine's CONFIRM repeats, a `ReadResponse` pool a put of each client can send from, by the engine's own fragment length, packet buffers whose room the native code takes, by the native pool's and the port's own predicates, [`mbuf_room`] and [`holds_frame`], source ports within the port numbers, peers that the wire's own charge and its own predicate, [`overlapping`], take, a hugepage directory in an encoding the environment takes and a retained state the burst can form from the batch, the peers and the `ReadResponse` buffers its payload descriptors reference, by the wire's, the environment's and the burst's own predicates, [`ports_in_range`], [`hugedir`] and [`Burst::charge`], each the expression by which its stage refuses the same value behind the reservation, an absolute hugepage directory, entries whose buffers hold a byte, a table of at least each client's request slots, and a mappings path that names a `mappings` file.
//! - ONE SLOT, A CLIENT AND A PEER FOR EACH ENDPOINT IT LISTS: the runtime takes one slot, which lists the endpoints that may serve its shard, the owner and its standbys, and the request driver offers a request to an endpoint that slot lists and to no other. [`Config::validate`] refuses, ahead of any native step, each list that the request driver's own rule refuses over the clients and each peer list that the wire refuses, and beside them a second slot and a count of peers other than the clients' alone. The driver's rule is asked over the clients and, where it refuses, over the peers, so the refusal names the list at fault: `clients` where the slot list stands over the peers, `slots` where it stands over neither, and `dataplane.peers` where it stands over the clients and the peers are another count than the clients or are peers the wire refuses.
//! - EACH CLIENT'S CHECKS, FOR EACH CLIENT: every check of a client's own value that this module makes runs for each client, in index order, so the load refuses a standby's value where it refuses the owner's same value. The first client's refusal stands as its own kind, and a later client's stands under [`ConfigError::Client`] with its index. What the load turns away for no client stays the start's driver stage's for each client: a reserve that holds its batch and lies below the transport's ring plus that batch, and an upload retry interval of zero, as the paragraph below states. The clients' fetch boxes against the receive pool are judged together, behind the clients' own checks, and that refusal stands under no client's index.
//! - ONE BUDGET, ONE RECEIVE A TURN, ONE ROUTE A PEER: three sizes of the start hold against several peers by the rule that holds them for one peer, with no figure of their own. The budget is one limit, `dataplane.engine_bytes`: each client's release board, its source slots' records, its request table, its own tables and its place in the driver debit that one limit in endpoint order behind the entries, and nothing is divided among the clients, so a start short for its clients is refused where a start short for one client is: at load, by the check that holds the whole, which counts for each client what the start builds for it. The burst's retained state holds one route for each peer, and the load asks the burst's own charge with the configured count of peers. The receive reserve is the transport's ring and one batch: the request driver makes one receive a turn for its clients together, at the least batch among them, so the clients post no second ring and no second batch against the reserve, and each client's batch is held to the one reserve by itself. What grows with the clients is the data side of the receive pool, which the load holds to the sum of the clients' fetch boxes, and the request driver's build again at the start's driver stage, and the `ReadResponse` pool, of which each client puts from an equal share.
//! - THE LOAD REFUSES ONLY WHAT THE DRIVER'S BUILD REFUSES WHEREVER A START REACHES IT: the clients' fetch boxes together are held at load to the receive pool's count less the reserve, the nominal figure, by the request driver's own predicate, [`boxes_fit`], asked with that difference. The driver's build asks the same predicate behind the stages with the data capacity of the live receive view: the view keeps the reserve from data use, and its capacity is that difference less the buffers retired since, and no less than zero. A retirement only lowers the capacity, so boxes the load refuses would be refused by the driver's build wherever a start reached it, and the refusal at load spends no start; boxes the load admits can still be refused there. The refusal names `clients.fetch.boxes`, the field the boxes' low end names, and is no client's own.
//! - THE WHOLE IS HELD AT LOAD: the last check of [`Config::validate`] compares the stated limit, `dataplane.engine_bytes`, with the checked sum of what the start charges, the sum [`Config::engine_bytes_needed`] gives a service before it sets that limit. The sum is the build's own charge functions composed, each the function its part's constructor charges by, with none of their arithmetic copied, and it counts each part and each shared storage once, and for each client of the slot what the start builds for that client, its release board, its source slots, its request table and its own tables, each under the part's one name. The parts are added in the order the start charges them, each part that the start builds for each client in the place where it charges the first client's, in the form of the activation envelope's check: a limit short of the sum is refused naming `dataplane.engine_bytes`, with the limit, the bytes of the parts ahead of the first part past it and the bytes needed from that part on, which together are the sum, and that part's name; a running sum past `usize` is refused the same way, naming the part whose addition passed it, or the first part past the limit where one stands ahead of that addition, with a count of the bytes needed that reads `usize::MAX`. The check is a comparison and no debit, it stands ahead of the reservation, of the arena's map and of every stage, for the public start, the client program's and the C interface's alike, and what it asks of the native library is an object's size alone, a computation that reserves, maps and initializes nothing. Every stage keeps its own charge behind it, so a budget the sum admits is one the start's charges fit, and nothing is refused at a stage for the budget's shortage that the sum counted. No value of the limit means unlimited.
//! - THE TABLE'S ENTRIES ARE THE START'S FIRST CHARGE, IN ONE DEBIT: behind that check [`Config::validate`] builds the start's one budget from the stated limit, `dataplane.engine_bytes`, and debits it once with the bytes of the completion table's entries, ahead of any allocation of the table or of its lock and of any native step. The debit is formed by checked arithmetic in this order: the buffers' product, `entries × (metadata_cap + body_cap)` bytes; then the entries' fixed bytes, for each entry its record in the table and its waiter in the table's lock, at the sizes this build gives the two ([`RECORD_BYTES`] and [`WAITER_BYTES`]); then their sum. A debit that cannot be formed is refused as the configuration's, naming `entries`; one that passes the limit is refused naming `dataplane.engine_bytes`, with `entries` as the first part past it, whether the buffers or the fixed bytes pass it. The budget's use is unchanged and nothing is allocated either way. A start builds the table only behind the debit, through [`Valid::table`], and the lock only over that table. The bring-up's stages, the client's memory and the driver charge the same budget behind it, and nothing charges an entry's bytes a second time: the request driver's own records are the driver's charge. The one block a runtime and its handles share for each start belongs to no entry and stays outside the debit. The budget limits what the runtime charges, not the memory of the process.
//! - A [`Valid`] value exists only behind every check, and each refusal names its field through [`ConfigError::field`].
//! - A REFUSAL'S LINE OPENS WITH ITS FIELD AND STATES ITS BOUND: a [`ConfigError`] prints as one line that opens with the path [`ConfigError::field`] gives and a colon, so the field stands in a log that holds the line alone, and then states what the check holds that field to. A bound between two fields names both by their paths: `field` names one, and the edit that corrects the refusal may be the other's. Where a constant of the engine, the request driver or the dataplane states the bound's number the line reads that constant, and it prints the value an error carries: the line copies no number, as the checks copy no comparison. A kind that carries no value states its bound alone, since the service's own configuration holds the value. One kind carries a value its line does not print: [`ConfigError::EntryBytes`] carries the mark of a count of bytes that cannot be formed, a request of `usize::MAX`, so its line states the overflow and no number.
//! - A REFUSED MAPPINGS PATH HOLDS ITS KIND: [`ConfigError::Mappings`] holds a [`MappingsRefusal`], the kind of the state that refused the path beside the sentence that states it. Each place that builds one names one kind where it builds it: this module's check of the path's form, and the start's steps in the runtime's module. The kind changes no printed form: the refusal's line and its `Debug` form read the sentence alone.
//! - A WATCHED DEADLINE IS POSITIVE: the dataplane's recovery and teardown deadlines are refused at zero, which the bring-up's watchdogs read as a deadline already passed. The check holds the zero value alone: a positive deadline is no promise that a recovery or a release ends within it. [`watchable`] states the rule once.
//! - THE CREDENTIAL IS NO OBJECT KEY: [`PrincipalKey`] is a type of its own over the credential's 32 bytes, so no call that takes an object's key takes it. Its one public constructor changes no byte and refuses no value; the bytes are read back in this crate alone, for the engine's key entry; and it compares with nothing and prints no byte, so [`Config`] compares with nothing either and its printed form holds no key.
//!
//! Some refusals are not this module's. Two are made on the polling thread, at the start's driver stage behind the bring-up's stages, with the process's one start spent; a value that passes this module's check of the caps is not promised the first. The first is the engine client's alone, made inside its own construction, and needs the transport, which a start acquires: a control reserve that holds the client's batch and lies below the transport's effective receive ring plus that batch. The second is the engine client's as well, the first check of its own construction: an upload retry interval of zero, which the client's rule on its two retry intervals, [`ClientConfig::check_retry_intervals`], names by its field. This module's one read of the upload interval is the session policy's bound, which holds the silence floor at or above it and so passes an upload interval of zero; a fetch interval of zero is refused here, by the ladder's check, ahead of that rule. The fetch boxes are refused here at both ends: `fetch.boxes` below the fetch window as the fetch core clamps it, by the fetch configuration's own check, which the fetch core's construction runs again behind the stages, and the clients' `fetch.boxes` together above the receive pool's count less the reserve, by the request driver's own predicate, which its build asks again over the receive view, where it refuses what a retirement took from boxes that passed here. The hugepage directory is judged here by its form alone: whether the directory exists and is a hugepage mount is the environment's initialization's to find, behind the reservation. The bring-up's own check of its values, [`DataplaneConfig::check_values`], refuses a zero descriptor count and a batch of zero on the polling thread, ahead of its first stage and with the process's one start unspent, and a reserve the receive pool's count does not exceed, which this module's call of the endpoint's validator refuses first; its payload pool, its burst and its view stage keep their own checks of the three. So a configuration meets `ring + batch <= reserve < receive count`: the right half is refused here, ahead of any native step, and so is a reserve below the client's batch, naming `clients.batch`; a reserve that holds the batch and lies below the ring plus the batch is refused at the start's driver stage, behind the ordered release of what the start acquired.

use std::fs::File;
use std::io::BufReader;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::super::bringup::DataplaneConfig;
use super::super::burst::Burst;
use super::super::containment::{self, ControllerSupervisor, EndpointError};
use super::super::dataplane::SOURCE_PORTS;
use super::super::dma::DmaPolicy;
use super::super::ena::{EnaPort, MTU, holds_frame};
use super::super::env::hugedir;
use super::super::mempool::{PacketMempool, mbuf_room};
use super::super::watchdog::Supervisor;
use super::super::wire::{Wire, overlapping, ports_in_range, stations_charge};
use super::lock::WAITER_BYTES;
use super::runtime::{Polling, driver_charge, route_places, source_slots};
use super::worded::Worded;
use crate::net::driver::table::{RECORD_BYTES, Table};
use crate::net::driver::{
    self, DriverError, INVALIDATED_INBOX, Limits, SessionPolicy, boxes_fit, slots_stand,
};
use crate::net::ownership::Shard;
use crate::net::{
    CONFIRM_REPEATS, ClientConfig, ClientRequest, EndpointConfig, EndpointConfigError,
    FRAGMENT_LEN, FetchBoxesError, FetchConfig, FetchCore, FetchLadderError, KeyRing, MAX_SLOT_CAP,
    MAX_WINDOW, PacketPoolError, Releases, Sessions, ShardRoutes, ValidEndpointConfig,
    sources_charge,
};
use crate::storage::{
    BufferConfig, BufferConfigError, EngineBudget, EngineBudgetExceeded, HugepageSize, NodeMask,
    PoolKind, PoolSpec, ValidatedBufferConfig,
};

/// The dataplane's bring-up value, owned: the fields of [`DataplaneConfig`], whose receive ring's bound is the count of the packet receive pool, and the limit of the budget the bring-up's stages charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dataplane {
    /// The arena's pools: the packet kinds, and the `ReadResponse` buffers the puts' fragments leave from.
    pub pools: Vec<PoolSpec>,
    pub page: HugepageSize,
    pub nodes: NodeMask,
    /// Receive buffers the view keeps from data use. Ahead of any native step, validation refuses a reserve below a client's batch, naming `clients.batch`, and a reserve at or above the receive pool's count, naming `dataplane.reserve`. At the driver stage, each engine client returns `ClientError::Pool` for a reserve below the transport's `rx_ring()` plus its own batch.
    pub reserve: u32,
    /// Payload pool descriptor count. [`DataplaneConfig::check_values`] refuses a count of zero on the polling thread: the hosted start gives its reservation back unspent and reports its `Thread` stage, ahead of the first native stage.
    pub descriptors: u32,
    /// Datagrams one transport call carries at most.
    ///
    /// At load, validation returns [`ConfigError::DataplaneBatch`] where `Burst::charge` returns `None` for the `ReadResponse` pool count, the peer count and the batch. On the polling thread, [`DataplaneConfig::check_values`] refuses a batch of zero ahead of the first native stage; the hosted start then releases its reservation unspent and reports its `Thread` stage.
    pub batch: usize,
    /// This host's base UDP port.
    pub port: u16,
    pub hugepage_dir: PathBuf,
    /// Whether this host may run with no IOMMU. No check of this module reads it: the bring-up holds it to the host's posture ahead of its arena, where a posture it does not admit ends the start at its `Thread` stage with the bring-up's error as the cause, and the bring-up's registration holds the environment's address mode to it.
    pub dma: DmaPolicy,
    /// The deadline of each in-place recovery of the port; zero is refused.
    pub recovery: Duration,
    /// The deadline of the release's watched steps together; zero is refused.
    pub teardown: Duration,
    /// Each peer's address and base UDP port.
    pub peers: Vec<(Ipv4Addr, u16)>,
    /// The bytes the start may charge, the limit of its one budget: the completion table's entries, their buffers, records and waiters, first, then the bring-up's stages, the client's memory and the driver. It limits what the runtime charges, not the memory of the process. The limit reserves nothing and sizes nothing: each charge is compared with it and no part reads it for its own size, so a start charges the same bytes under every limit that holds them. A start is admitted only where the limit holds the whole, the sum [`Config::engine_bytes_needed`] gives; a service sizes by that call.
    pub engine_bytes: usize,
}

impl Dataplane {
    /// The bring-up's borrowed form of this value.
    pub fn config(&self) -> DataplaneConfig<'_> {
        let receive = |pool: &&PoolSpec| pool.kind == PoolKind::PacketReceive;
        DataplaneConfig {
            arena: self.arena(),
            receive: self.pools.iter().find(receive).map_or(0, |pool| pool.count),
            reserve: self.reserve,
            descriptors: self.descriptors,
            batch: self.batch,
            port: self.port,
            hugepage_dir: &self.hugepage_dir,
            dma: self.dma,
            recovery: self.recovery,
            teardown: self.teardown,
            peers: &self.peers,
        }
    }

    fn arena(&self) -> BufferConfig<'_> {
        BufferConfig {
            hugepage: self.page,
            nodes: self.nodes,
            pools: &self.pools,
        }
    }
}

/// The principal's credential: the 32 bytes the runtime authenticates with, as a type of its own.
///
/// [`from_bytes`](Self::from_bytes) is the one public constructor; it changes no byte and refuses no value. The bytes are read back in this crate alone, where the start hands them to the engine's key entry: the type has no public conversion to an array. It implements no comparison, no hash and no order, so no code compares or indexes by a secret through it, and its printed form shows no byte.
///
/// The credential is no object key. [`Handle::get`](super::Handle::get), [`Handle::invalidate`](super::Handle::invalidate) and [`Lent::put`](super::Lent::put) take an object's key as `[u8; 32]`, whose bytes travel in a frame's header; a credential passed where one of them takes a key is a type error:
///
/// ```compile_fail,E0308
/// # use kestrike::native::hosted::{Handle, PrincipalKey};
/// fn get(handle: &Handle, credential: PrincipalKey) {
///     let _ = handle.get(credential, 0, 1);
/// }
/// ```
///
/// ```compile_fail,E0308
/// # use kestrike::native::hosted::{Handle, PrincipalKey};
/// fn invalidate(handle: &Handle, credential: PrincipalKey) {
///     let _ = handle.invalidate(credential, 1, 1, 0, 1);
/// }
/// ```
///
/// ```compile_fail,E0308
/// # use kestrike::native::hosted::{Lent, PrincipalKey};
/// fn put(lent: Lent, credential: PrincipalKey) {
///     let _ = lent.put(credential, 1, 0, 0, 1, 0, 1);
/// }
/// ```
///
/// The same three calls compile with an object's key in the credential's place:
///
/// ```
/// # use kestrike::native::hosted::{Handle, Lent};
/// fn calls(handle: &Handle, lent: Lent, key: [u8; 32]) {
///     let _ = handle.get(key, 0, 1);
///     let _ = handle.invalidate(key, 1, 1, 0, 1);
///     let _ = lent.put(key, 1, 0, 0, 1, 0, 1);
/// }
/// ```
#[derive(Clone)]
#[repr(transparent)]
pub struct PrincipalKey([u8; 32]);

impl PrincipalKey {
    /// The credential of these 32 bytes, each as given: no value is refused.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The credential's bytes, for the engine's key entry.
    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// The credential prints as its type's name alone, whatever its bytes.
impl std::fmt::Debug for PrincipalKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrincipalKey").finish_non_exhaustive()
    }
}

/// One slot of a hosted client: a shard and the endpoints that may serve it, owned, as [`Config`] owns every value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// The shard number the configuration declares for the slot, from 1; zero is no shard number and is refused at load. It serves the READY check alone: an endpoint of the slot whose activating READY names another shard is offered no request. It never places a key.
    pub shard: u32,
    /// The endpoints that may serve the shard, each by its index among `clients`.
    pub endpoints: Vec<u32>,
}

/// The function that maps a key to a slot of a hosted client, named from a closed set. The function reads the key and the slot count alone, for get, put and invalidate alike; the declared shard numbers place no key. A service gives every client of one shard set the same member beside the same slot order and count, and nothing on the wire checks any of the three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFunction {
    /// The cluster profiles' key number modulo the slot count, [`key_number`](driver::key_number): byte 0 of the 32-byte key less 100, wrapping within a byte, modulo the slot count. Bytes 1 through 31 are not read.
    KeyNumber,
}

impl KeyFunction {
    /// The function the request driver is built with for this member. The match names every member and no catch-all arm, so a later member stops the build here until it names its function.
    pub(crate) fn function(self) -> driver::KeyFunction {
        match self {
            Self::KeyNumber => driver::key_number,
        }
    }
}

/// What one hosted client starts from.
///
/// The completion table's memory is process heap, allocated once at the start: `entries` buffers of `metadata_cap + body_cap` bytes each, every entry at both caps whether or not a request uses it, and for each entry the fixed bytes of its record in the table and of its waiter in the table's lock, at the sizes the build gives them. The start charges the total to its budget of `dataplane.engine_bytes` in one debit, first, ahead of the allocation and of any native step: the buffers' `entries × (metadata_cap + body_cap)` bytes, then the entries' fixed bytes. It refuses a total that cannot be formed as a configuration error that names `entries`. A budget that is short of the entries' total, or of any part the start charges behind it, is refused at load as a configuration error that names `dataplane.engine_bytes`, with the limit, the bytes needed and the first part past the limit, `entries` where the entries are it: the whole of what the start charges is held against the budget ahead of the reservation, by the sum [`Config::engine_bytes_needed`] gives. The budget limits what the runtime charges, not the memory of the process.
#[derive(Clone)]
pub struct Config {
    pub dataplane: Dataplane,
    /// The `mappings` file of the state directory `kestrike-bind` wrote for this host's network device, as an absolute path. The start holds that directory's lock while the dataplane is up.
    pub mappings: PathBuf,
    /// The principal the runtime authenticates as.
    pub principal: u32,
    /// The principal's credential, built by [`PrincipalKey::from_bytes`]. It is no object key: its type is its own, so no call takes it for one. No check of the configuration reads it, and the value compares with nothing, so a `Config` implements no equality.
    pub key: PrincipalKey,
    /// The epoch of the credential.
    pub key_epoch: u32,
    /// The engine's client configuration, one for every peer in the dataplane's order: client `i` serves peer `i`, and the slot lists it as endpoint `i`. One client and one peer stand for each endpoint the runtime's one slot lists.
    pub clients: Vec<ClientConfig>,
    /// The slots in configuration order: the shard each declares and the endpoints that may serve it. This runtime takes one slot, which lists every endpoint that may serve its shard, the owner and its standbys, each once. The deployment writes the list before the start, and an endpoint outside it is reached only by a start from another configuration. An endpoint is offered a request only while its activating READY named the declared shard.
    pub slots: Vec<Slot>,
    /// The function that maps a key to a slot by the slot order and count, from the closed set. The request driver is built with it once, at the start's driver stage. Over this runtime's one slot every member places every key in that slot.
    pub key_function: KeyFunction,
    /// Requests the handle holds at once: the entries of the completion table, and of the driver's.
    pub entries: u32,
    /// The caps every get asks with and every put's lengths stay within; each entry owns one buffer of both. One of the two may be zero; both zero are refused, naming `body_cap`, since an entry's buffer then holds no byte.
    pub metadata_cap: u32,
    pub body_cap: u32,
    /// The longest the polling thread sleeps between two turns while it holds no request, in microseconds: the period at which an idle runtime services its device. The service writes it, since the configuration has no default value, and zero is the product's value: the polling thread then holds one core and never sleeps, the form in which the product's latency is measured.
    ///
    /// A value above zero costs three things. A request that finds the runtime idle waits for one wake of the sleeping thread ahead of its first turn, whatever the value, since a submit signals the thread. While the thread holds a request it asks its timed wait for no more than the smaller of 100 microseconds, [`OUTSTANDING_PERIOD_US`](super::OUTSTANDING_PERIOD_US), and this value, so that sleep adds up to that much to the time a reply waits to be read, beside the kernel's timer slack. The value limits the sleep and bounds no reply's latency: a turn's own work, the batches received ahead of the reply, a recovery of the port and the system's scheduling add to it. And the value itself is the longest sleep an idle runtime asks for between two services of its device.
    pub idle_sleep_us: u64,
    /// The session policy's backoff ceiling, in microseconds: the most an opening of a session waits behind a failed one. Refused below the client's opening time, its bootstrap resends and one more each `bootstrap_retry_us` apart; raising that interval raises the opening time, which the ceiling must cover.
    pub backoff_ceiling_us: u64,
    /// The session policy's silence floor, in microseconds: the least time from the admission of a request that ended in silence to the opening that silence starts. Refused below the larger retry interval of the client's fetch and upload, and by no other bound.
    ///
    /// A floor below the client's fetch ladder is taken. With it, one request's silence can open a session again sooner than a get in flight would itself have given up, so a put admitted into a short pause of the owner can cost the gets beside it. A service that wants its gets to ride out such a pause sets the floor at or above its fetch ladder; one that wants the session opened again sooner shortens the ladder with the floor. The floor counts from the admission of the oldest request that ended in silence and from no other get's. So a floor at the ladder's length covers the first ladder of a get whose first GET was handed to the transport no later than that request's admission, where that get drew no answer and made no progress since and each of its retries was polled at its time, and no more. A get handed over later, and a get whose count of retries an answer or progress set back, as a parked get that its owner answered, can still lose its session ahead of the end of its own wait. The ladder's length follows from the client's `fetch.retry_us` and `fetch.attempts` as the engine's fetch configuration states it: the wait before each resend, doubled up to the engine's cap of doublings, with one more wait behind the last resend. At the engine's two defaults it lasts 693 milliseconds.
    pub silence_floor_us: u64,
    /// The supervisor the runtime asks to contain where a stop of the port stays unproven or a watched step passes its deadline: the parking one, or the controller one with its channel. The runtime ends every request and wakes every caller ahead of asking it.
    pub supervisor: Supervision,
}

/// The supervisor a start asks to contain, from a closed set of two. A containment is asked where a stop of the port stays unproven, where a watched step of the release passes the teardown deadline, and where a recovery of the port in place passes its own. The runtime first ends every request that has no terminal `Contained` and wakes every caller, and then asks this supervisor on the thread that found the fault. Neither member releases memory or ends the process: no acknowledgement means hold.
#[derive(Debug, Clone, Default)]
pub enum Supervision {
    /// The parking supervisor: it holds the asking thread for the life of the process, with the memory the start acquired. It is the default, the value of a service that names no controller.
    #[default]
    Parking,
    /// The controller supervisor over its channel: the first containment writes one request to the external controller, and each asking thread is held until the controller's acknowledgement is read, and for good where none comes or the channel is lost.
    Controller(Controller),
}

/// The channel to the external controller that fences and contains this endpoint, in the containment channel's line framing: frames of at most [`FRAME`](super::super::FRAME) bytes, each ended by one line feed.
#[derive(Debug, Clone)]
pub struct Controller {
    /// The endpoint's id, which the request `contain <endpoint>` and the acknowledgement `contained <endpoint>` name: a nonempty single line short enough for both frames.
    pub endpoint: String,
    /// Where the one request is written and flushed.
    pub requests: Arc<File>,
    /// Where frames are read until the acknowledgement.
    pub acknowledgements: Arc<File>,
}

impl Supervision {
    /// The supervisor this value names, built on the polling thread: the parking one, or the controller one over clones of the channel's two handles.
    ///
    /// # Errors
    ///
    /// The controller supervisor's own refusal of the endpoint's id, which the configuration's checks refuse ahead of it.
    pub(crate) fn supervisor(&self) -> Result<Arc<dyn Supervisor>, EndpointError> {
        match self {
            Self::Parking => Ok(Arc::new(super::Parked)),
            Self::Controller(controller) => {
                let acknowledgements = BufReader::new(Arc::clone(&controller.acknowledgements));
                let requests = Arc::clone(&controller.requests);
                let endpoint = controller.endpoint.clone();
                let supervisor = ControllerSupervisor::new(endpoint, requests, acknowledgements)?;
                Ok(Arc::new(supervisor))
            }
        }
    }
}

/// The key stays out of every printed form.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("dataplane", &self.dataplane)
            .field("mappings", &self.mappings)
            .field("principal", &self.principal)
            .field("key_epoch", &self.key_epoch)
            .field("clients", &self.clients)
            .field("slots", &self.slots)
            .field("key_function", &self.key_function)
            .field("entries", &self.entries)
            .field("metadata_cap", &self.metadata_cap)
            .field("body_cap", &self.body_cap)
            .field("idle_sleep_us", &self.idle_sleep_us)
            .field("backoff_ceiling_us", &self.backoff_ceiling_us)
            .field("silence_floor_us", &self.silence_floor_us)
            .field("supervisor", &self.supervisor)
            .finish_non_exhaustive()
    }
}

/// The state a start refused its mappings path in, as a value a caller matches: one kind for each state that asks an operator for another act. The sentence beside it, [`MappingsRefusal::sentence`], states which cause of the kind the start met. The kinds may grow: a later build may name a state of its own or tell two causes of one kind apart, so a match outside this crate keeps a wildcard arm.
///
/// A service matches the kind and prints the sentence. The configuration below is the one of [`start`](super::start)'s first program but for its mappings path, which is relative: the configuration's own check refuses it, and the sizing call runs that check.
///
/// ```
/// # use std::net::Ipv4Addr;
/// # use std::time::Duration;
/// use std::path::PathBuf;
///
/// # use kestrike::native::DmaPolicy;
/// # use kestrike::native::hosted::{Config, Dataplane, KeyFunction, PrincipalKey, Slot, Supervision};
/// use kestrike::native::hosted::{ConfigError, MappingsKind};
/// # use kestrike::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
/// # use kestrike::storage::{HugepageSize, NodeMask, PoolKind, PoolSpec};
/// #
/// # let fetch = FetchConfig {
/// #     retry_us: FetchConfig::DEFAULT_RETRY_US,
/// #     attempts: FetchConfig::DEFAULT_ATTEMPTS,
/// #     window: 64,
/// #     boxes: 64,
/// # };
/// # let client = ClientConfig {
/// #     endpoint: 1,
/// #     principal: 7,
/// #     caps: Caps { slots: 64, window: 64 },
/// #     fetch,
/// #     upload: UploadConfig { retry_us: 10_000, attempts: 5 },
/// #     bootstrap_retry_us: 10_000,
/// #     bootstrap_attempts: 5,
/// #     batch: 16,
/// # };
/// # let dataplane = Dataplane {
/// #     pools: vec![
/// #         PoolSpec { kind: PoolKind::ReadResponse, count: 1, buffer_len: 16_384 },
/// #         PoolSpec { kind: PoolKind::PacketReceive, count: 1_024, buffer_len: 16_384 },
/// #         PoolSpec { kind: PoolKind::PacketHeader, count: 508, buffer_len: 4_096 },
/// #     ],
/// #     page: HugepageSize::TwoMiB,
/// #     nodes: NodeMask::from_nodes(&[0]).expect("node 0 is a node"),
/// #     reserve: 600,
/// #     descriptors: 256,
/// #     batch: 8,
/// #     port: 9_000,
/// #     hugepage_dir: PathBuf::from("/dev/hugepages"),
/// #     dma: DmaPolicy { allow_no_iommu: false },
/// #     recovery: Duration::from_secs(30),
/// #     teardown: Duration::from_secs(60),
/// #     peers: vec![(Ipv4Addr::new(10, 0, 2, 7), 9_000)],
/// #     engine_bytes: 64 << 20,
/// # };
/// let config = Config {
/// #     dataplane,
///     // A path that is no absolute path of a `mappings` file.
///     mappings: PathBuf::from("kestrike/mappings"),
/// #     principal: 7,
/// #     key: PrincipalKey::from_bytes([0x5a; 32]),
/// #     key_epoch: 1,
/// #     clients: vec![client],
/// #     slots: vec![Slot { shard: 1, endpoints: vec![0] }],
/// #     key_function: KeyFunction::KeyNumber,
/// #     entries: 64,
/// #     metadata_cap: 1_024,
/// #     body_cap: 65_536,
/// #     idle_sleep_us: 0,
/// #     backoff_ceiling_us: 1_000_000,
/// #     silence_floor_us: 1_000_000,
/// #     supervisor: Supervision::Parking,
///     // ... and every other field as the first program states it.
/// };
///
/// match config.engine_bytes_needed() {
///     Err(ConfigError::Mappings(refusal)) => match refusal.kind() {
///         MappingsKind::Path => assert_eq!(
///             refusal.sentence(),
///             "\"kestrike/mappings\" is no absolute path of a `mappings` file"
///         ),
///         // The kinds may grow, so a match outside the crate keeps this arm.
///         other => panic!("{other:?}: {refusal}"),
///     },
///     other => panic!("{other:?}"),
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MappingsKind {
    /// The path is relative or names no `mappings` file. The configuration's own check refuses it, ahead of the start: the configuration's value is corrected.
    Path,
    /// The mappings' directory or a directory above it fails the rule the start holds it to: it does not stand, cannot be opened, judged or resolved, stands on a file system of a type outside the local list, is owned by another user than root and the starting thread's user or by the kernel's overflow user, can be written by another user, or came to lead to another directory between the start's walk of it and its lock. The directory is corrected, in its place, its owner or its mode.
    Directory,
    /// The directory's path, or the file's entry as pinned under the lock, is an entry of a proc file system, which reads as another entry to another process. The file is named by a path outside proc.
    Proc,
    /// The lock of the mappings' directory is held by another holder or cannot be taken. The start is tried again once that holder has given the lock back.
    Lock,
    /// The file fails the rule the start holds it to: it is no regular file that root or the starting thread's user owns and no other user can write, or its entry as pinned under the lock stands on a file system of a type outside the local list or on one whose type cannot be read. The file is corrected, in its owner, its mode or its place.
    File,
    /// The file cannot be read, as where its directory holds none. `kestrike-bind` writes the file when it binds this host's network device.
    Unread,
    /// The file reads and is no inventory of a format this build reads: it holds no line of such a format, or a field of it is missing, repeated, unknown, malformed or refused by this read, a file that records no device among them. `kestrike-bind` writes a current one.
    Format,
    /// The inventory is no client's: it records a storage controller or no network interface, it stands in an owner's directory of a shared drive, or the record above its directory did not read, so the start cannot tell an owner's interface from a client's. A client binds a network interface of its own.
    Role,
    /// The inventory is not this host's from this boot: it was written on another instance, or the boot identity it names differs from the one the host reads now. A bind writes a current one; for a record of another boot the sentence names the runbook whose entry conditions say when this host takes one.
    NotCurrent,
    /// A read of the host that the rule of owner needs failed: of the starting thread's user or of the kernel's overflow user ID. The host is corrected so that the starting thread reads both.
    RuleUnread,
    /// The running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so no inventory can be held to this host and this boot. It is a state of the host, which a new bind does not correct.
    HostUnread,
    /// The file is a record of a format that another build wrote. No release and no bind of this host follows on this boot: the host is withheld and the refusal escalated, and the build that wrote the record releases it.
    OtherFormat,
    /// The function at the recorded address does not show the mark that the record states of the function it bound: it shows another, as where the interface was exchanged at that address inside the boot, or none that can be read. The way on is a reboot and a bind behind it.
    OtherFunction,
    /// The claim of the recorded network function is refused: the function does not stand on `vfio-pci`, shows another device than an ENA by its PCI id, or refuses the open of its `config`, as the function of a record that no completed bind left. The bind is completed.
    Claim,
    /// A mark of the boot stands in the mappings' directory and refuses the start: it holds the running boot's ID or no boot's ID, or it stands and the host's boot ID is malformed or cannot be read. The host is rebooted before the next start.
    Marked,
    /// The mark of the boot could not be read, listed for, removed or laid, as at the process's file size limit. The cause the sentence names is corrected, and the start may be tried again in this process.
    MarkStep,
    /// The lock of the mappings' directory could not be taken for another cause than a holder: a step of its acquisition failed, as where the lock's name links an entry that is no regular file. The sentence names the cause and the kind does not: the acquisition's own read of the kernel's overflow user ID and its second comparison of the directory with the path are `LockStep` as well, and not `RuleUnread` or `Directory`.
    LockStep,
}

/// A refused mappings path: the kind of the state the start met, and the sentence that states it. It prints as the sentence alone, which [`ConfigError`]'s line writes behind the field. Its `Debug` form is the sentence's own, as the variant's `String` printed it, so a line that holds the error's `Debug` form, as the client program's line of a refused start does, reads as it read; [`kind`](Self::kind) alone gives the kind.
#[derive(Clone, PartialEq, Eq)]
pub struct MappingsRefusal {
    kind: MappingsKind,
    sentence: String,
}

impl MappingsRefusal {
    /// A refusal of `kind` that reads as `sentence`. A start builds each of its refusals where it meets the state, with that state's kind; a caller builds one where it exercises its own handling of a kind.
    pub fn new(kind: MappingsKind, sentence: String) -> Self {
        Self { kind, sentence }
    }

    /// The state the path was refused in.
    pub fn kind(&self) -> MappingsKind {
        self.kind
    }

    /// The sentence that states the refusal, with the path or the file it names.
    pub fn sentence(&self) -> &str {
        &self.sentence
    }
}

impl std::fmt::Display for MappingsRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The sentence is written through the formatter, so a caller's width and precision pad and cut the refusal as they pad and cut a string.
        std::fmt::Display::fmt(self.sentence.as_str(), f)
    }
}

impl std::fmt::Debug for MappingsRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.sentence, f)
    }
}

/// Why a configuration was refused; [`field`](Self::field) names the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The arena's own validator refused the dataplane's pools, page size or nodes.
    Arena(BufferConfigError),
    /// The deadline of an in-place recovery of the port is zero. The recovery's watchdog reads a zero deadline as one already passed, so an episode would begin with its time spent.
    Recovery,
    /// The deadline of the release's watched steps is zero. The teardown watchdog reads a zero deadline as passed at its first check, so a release that runs as it should would be held there and containment asked for.
    Teardown,
    /// This host's base UDP port leaves no room for its source ports: the last of the [`SOURCE_PORTS`] consecutive ports that start there is no port number. The wire's own construction refuses the same range at its stage, behind the reservation; this refusal comes ahead of any native step, from the wire's own predicate.
    Port,
    /// A peer's base UDP port leaves no room for its source ports, by the same predicate.
    PeerPort,
    /// The hugepage directory is a relative path, or one the environment's initialization cannot hand the native library: its bytes are no UTF-8, or hold a NUL byte. The encoding is judged by the function the initialization itself calls. Whether the directory exists and is a hugepage mount stays the initialization's to find.
    HugepageDir,
    /// The burst cannot form its retained state for the dataplane's batch, the peers and the arena's `ReadResponse` buffers: the burst's own charge, `Burst::charge`, which its construction calls, gives no size for them. No width of the batch is judged here, and a batch of zero passes this check: the bring-up's check of its values refuses it on the polling thread.
    DataplaneBatch,
    /// The mappings path is relative or names no `mappings` file; or, at the start, its directory, a directory above it or the file is one that another user than root and the starting thread's user owns or can write, its path reads an entry of a proc file system, its directory or a directory above it stands on a file system of a type outside the local list (the types that `LOCAL` of `crates/kestrike/src/bind/local_fs.rs` names) or on one whose kind cannot be read, the lock of its directory could not be taken, the directory's path led to another directory once the lock was held, the file's entry as pinned under the lock stands on a proc file system, on a file system of a type outside that list or on one whose kind cannot be read, the file could not be read (as where its `eni.next_hops` names a next hop under an all-zero or a group MAC or two MACs for one hop address, its `eni.ipv4` names no one station, lies outside the subnet its `eni.cidr` records or is none of the addresses its `eni.addresses` saves, or its `eni.mac` is all zeros or a group address), it is no client's inventory, recording a storage controller or no network interface, the host's instance or boot ID could not be read or stands under a mount, the mount table that would show it could not be read or fails its check, it records another host's or another boot's devices, or the network interface it records does not stand on `vfio-pci`, shows another device than an ENA by its PCI id or refuses the open of its `config`, or the mark of the boot in its directory refuses the start or could not be laid, as the text says. A directory of the path that does not stand is refused with the directories another user owns or can write, each by the sentence of the check it failed; and a read of the host that the rule needs and that fails, of the starting thread's user or of the kernel's overflow user ID, refuses the start by what could not be read. The refusal holds the kind of the state it names, [`MappingsRefusal::kind`], beside its sentence.
    Mappings(MappingsRefusal),
    /// The controller's endpoint id is no id of the containment channel: empty, of more than one line, or too long for the channel's frames, by the controller supervisor's own rule, which its construction runs again.
    Supervisor(EndpointError),
    /// The client list is not the one the slot's endpoints name. The slot list stands, by the request driver's own rule, over the dataplane's peers and not over the clients: an endpoint the slot lists has no client, the list of no client among them, or a client stands that the slot does not list. One client stands for each endpoint of the runtime's one slot.
    Clients,
    /// The dataplane's peer list is not one the clients and the wire take. It holds another count of peers than there are clients, where client `i` serves peer `i`, so an endpoint the slot lists has no peer or a peer has no client; or more peers than a peer index names, by the wire's own charge; or two peers at one address whose source ports overlap, so that a frame could name either, by the wire's own predicate, `overlapping`. The wire's construction refuses the last two at its stage, behind the reservation; this refusal comes ahead of any native step.
    Peers,
    /// The slot list is not one slot that the request driver's own rule, [`slots_stand`], takes over the clients, or the slot declares zero, which is no shard number. The runtime takes one slot, which lists each endpoint that may serve its shard once: a list of no slot declares no shard and is refused, and so is a second slot, which is this runtime's own bound and no refusal of the driver's rule, a slot of no endpoint, a slot that lists an endpoint twice, a slot that lists an endpoint that neither a client nor a peer stands for, and a slot that leaves out an endpoint that a client and a peer stand for. The driver's build refuses the same list behind the bring-up's stages, but for the second slot; this refusal comes ahead of any native step.
    Slots,
    /// A check of a client's own value refused a client behind the first: `index` is that client's place among `clients`, from 1, and `refusal` is the refusal as the first client's same value gives it. A refusal of a client's value that stands unwrapped is the first client's, the client at index 0, so a configuration of one client reads each refusal as its own kind. Each check of a client's value runs for each client in index order, and [`field`](Self::field) names the field of `refusal`.
    Client { index: u32, refusal: Box<Self> },
    /// The client authenticates as another principal than the runtime's.
    Principal,
    /// The client's batch is zero, or above the INVALIDATED frames the engine keeps between two turns, the most the request driver's build takes for a batch. The driver's own build refuses the upper bound too, behind the bring-up's stages; this refusal comes ahead of any native step, from the driver's own constant.
    Batch,
    /// The engine's endpoint validator refused the shape the client and the dataplane give: the client's slot cap as the request slots, the client's batch, and the dataplane's pools and reserve.
    Endpoint(EndpointConfigError),
    /// A session cap of the client lies outside the range the engine negotiates, by the engine's own check of both caps, [`Caps::in_range`](crate::net::Caps::in_range). A value the endpoint's validator refuses keeps that refusal. Passing this check does not promise the bound that is still judged at the start's driver stage: the reserve against the transport's receive ring, which the engine's client judges alone. The engine's client judges its two retry intervals at that stage as well.
    Caps,
    /// The engine's check of the client's fetch ladder refused the retry time or the resend count as under its low end. The engine's client takes any ladder but a retry time of zero, so the refusal is made here, ahead of any native step.
    FetchLadder(FetchLadderError),
    /// The client's fetch boxes lie below its fetch window as the fetch core clamps it, by the fetch configuration's own check, [`FetchConfig::check_boxes`](crate::net::FetchConfig::check_boxes), so a get granted its full window could never start. The fetch core's construction runs the same check behind the stages; this refusal comes ahead of any native step. The boxes' upper end, the receive pool's count less the reserve, is [`Boxes`](Self::Boxes)'s to refuse, for the clients together.
    FetchBoxes(FetchBoxesError),
    /// The client's bootstrap resends do not exceed the engine's CONFIRM repeats, so a handshake that an owner's restart interrupted could never start afresh.
    BootstrapAttempts,
    /// The client's bootstrap timing gives an opening time, its bootstrap resends and one more each `bootstrap_retry_us` apart, that no backoff ceiling covers: zero, as a retry time of zero gives it, or past the range of a count of microseconds. An opening of no length would be abandoned in the turn that starts it. The session policy's own bound decides it, asked with the largest ceiling. It is corrected at the client's bootstrap values, since no value of `backoff_ceiling_us` admits it.
    BootstrapRetry,
    /// `backoff_ceiling_us` lies below the client's opening time, by the session policy's own bound. The request driver's build refuses the same value behind the bring-up's stages; this refusal comes ahead of any native step.
    BackoffCeiling,
    /// `silence_floor_us` lies below the larger retry interval of the client's fetch and upload, by the session policy's own bound, which the request driver's build runs again behind the stages.
    SilenceFloor,
    /// The clients' fetch boxes together pass the data capacity of the receive pool, the count of the `PacketReceive` pool less `dataplane.reserve`, by the request driver's own predicate, [`boxes_fit`], asked with that difference. It is no client's own refusal and stands under no client's index: the boxes of each client can lie within the capacity and the boxes of all of them above it. The driver's build asks the same predicate behind the stages with the capacity of the live receive view, which is this difference less the buffers retired since, and no less than zero, so this refusal is made only of a value that the driver's build refuses wherever a start reaches it; this one comes ahead of any native step.
    Boxes,
    /// The arena holds no `ReadResponse` buffer a put of each client can send from: no buffer of that kind, fewer buffers than clients, or buffers shorter than one fragment. A hosted client puts, and each client's uploads leave from source slots of its own, an equal share of that pool: one slot for each of the share's buffers, up to the 65,536 a frame's slot index names. The engine itself admits a client with no source slot, which can only read.
    Sources,
    /// A packet pool's buffers have a room the native code refuses behind the reservation: their stride has no packet layout, the data room of that layout with the native headroom passes the room an mbuf holds, or, for the receive kind, the room holds no frame of the port's MTU. The native pool and the port's start refuse the same strides at their own stages; this refusal comes ahead of any native step, from their own predicates.
    PacketRoom(PoolKind),
    /// Both byte limits, `metadata_cap` and `body_cap`, are zero, so an entry's buffer would hold no byte. One of the two may be zero. The completion table tells an entry's buffer from another's by its address and length, and buffers of no byte share one place, so a table of such entries could not refuse a terminal reported over another request's buffer. The refusal names `body_cap` for both limits: one byte or more in either limit corrects it, and each entry then owns a buffer of that room, which the start charges.
    EntryRoom,
    /// Fewer entries than a client's request slots.
    Entries,
    /// The entries' bytes cannot be counted: the buffers' `entries × (metadata_cap + body_cap)` bytes, the entries' fixed bytes or the sum of the two overflow, where `requested` reads `usize::MAX`. The one refusal of a budget's charge that names `entries`.
    EntryBytes(EngineBudgetExceeded),
    /// The start's budget is short: `dataplane.engine_bytes` does not hold the whole of what the start charges, the sum [`Config::engine_bytes_needed`] gives. `exceeded` holds the limit the sum was held against, the stated one for a start and `usize::MAX` for the sizing call, which holds the sum against no limit, as `used` the bytes of the parts ahead of `part`, which the limit holds, and as `requested` the bytes the start needs from `part` on, so `used` and `requested` together are the bytes needed, the sum. `part` names the first part of the start's charges past the limit, in the order the start charges them: `entries` where the completion table's entries, their buffers, records and waiters, are it. A part that the start builds for each client of the slot is one name, summed over the clients in the place where the start charges the first client's, so for a slot of several clients `part` is the first name whose summed bytes pass the limit, which can stand behind the charge the start would have reached first; it names no client. Where the running sum of the parts passes `usize`, `requested` reads `usize::MAX`: the bytes needed cannot be counted, and `used` and `requested` are not to be added. `part` then names the first part past the limit where one stands ahead of the addition that passed `usize`, and that addition's part where none does, as in the sizing call. In every refusal `used` is the bytes ahead of the named part, which the limit holds. The entries' own debit, called on a budget of its own, gives the same variant with that budget's own refusal.
    EngineBytes {
        exceeded: EngineBudgetExceeded,
        part: &'static str,
    },
}

impl ConfigError {
    /// The field of [`Config`] the refusal names, a nested one by its path.
    pub fn field(&self) -> &'static str {
        match self {
            Self::Arena(BufferConfigError::EmptyNodeMask) => "dataplane.nodes",
            Self::Arena(_) => "dataplane.pools",
            Self::Recovery => "dataplane.recovery",
            Self::Teardown => "dataplane.teardown",
            Self::Port => "dataplane.port",
            Self::PeerPort => "dataplane.peers",
            Self::HugepageDir => "dataplane.hugepage_dir",
            Self::DataplaneBatch => "dataplane.batch",
            Self::Mappings(_) => "mappings",
            Self::Supervisor(_) => "supervisor",
            Self::Clients => "clients",
            Self::Peers => "dataplane.peers",
            Self::Slots => "slots",
            Self::Client { refusal, .. } => refusal.field(),
            Self::Principal => "principal",
            Self::Batch | Self::Endpoint(EndpointConfigError::Batch) => "clients.batch",
            Self::Endpoint(
                EndpointConfigError::Receive(PacketPoolError::Reserve)
                | EndpointConfigError::Ring { .. },
            ) => "dataplane.reserve",
            Self::Endpoint(
                EndpointConfigError::MissingKind(_)
                | EndpointConfigError::ReceiveRoom { .. }
                | EndpointConfigError::Receive(_),
            ) => "dataplane.pools",
            Self::Endpoint(_) | Self::Caps => "clients.caps",
            Self::FetchLadder(FetchLadderError::RetryUs { .. }) => "clients.fetch.retry_us",
            Self::FetchLadder(FetchLadderError::Attempts { .. }) => "clients.fetch.attempts",
            Self::FetchBoxes(_) | Self::Boxes => "clients.fetch.boxes",
            Self::BootstrapAttempts => "clients.bootstrap_attempts",
            Self::BootstrapRetry => "clients.bootstrap_retry_us",
            Self::BackoffCeiling => "backoff_ceiling_us",
            Self::SilenceFloor => "silence_floor_us",
            Self::Sources | Self::PacketRoom(_) => "dataplane.pools",
            Self::EntryRoom => "body_cap",
            Self::Entries | Self::EntryBytes(_) => "entries",
            Self::EngineBytes { .. } => "dataplane.engine_bytes",
        }
    }

    /// This refusal as the refusal of the client at `index` among `clients`: itself for the first client, and under [`Client`](Self::Client) with the index for a later one.
    fn of_client(self, index: u32) -> Self {
        match index {
            0 => self,
            index => Self::Client {
                index,
                refusal: Box::new(self),
            },
        }
    }
}

/// The refusal as one line for a log, under A REFUSAL'S LINE OPENS WITH ITS FIELD AND STATES ITS BOUND of this module's invariants. The arena's and the endpoint's validators' refusals read in the hosted module's own words for them. A refusal of a client behind the first opens with the field of the refusal it holds, names that client by its index among `clients`, and then reads as the first client's same refusal reads.
impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: ", self.field())?;
        self.bound(f)
    }
}

impl ConfigError {
    /// Writes the refusal's sentence behind its field: the bound the value failed.
    fn bound(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let last_port = "lies above the last port number";
        match self {
            Self::Arena(refused) => write!(f, "{}", Worded(refused)),
            Self::Recovery => f.write_str(
                "the deadline of an in-place recovery of the port is zero, and a watched deadline is above zero",
            ),
            Self::Teardown => f.write_str(
                "the deadline of the release's watched steps is zero, and a watched deadline is above zero",
            ),
            Self::Port => write!(
                f,
                "the last of the {SOURCE_PORTS} consecutive source ports that start at this host's base port {last_port}, {}",
                u16::MAX
            ),
            Self::PeerPort => write!(
                f,
                "the last of the {SOURCE_PORTS} consecutive source ports that start at a peer's base port {last_port}, {}",
                u16::MAX
            ),
            Self::HugepageDir => f.write_str(
                "the directory is a relative path, or its bytes are no UTF-8 or hold a NUL byte",
            ),
            Self::DataplaneBatch => f.write_str(
                "the burst cannot size its retained state for this batch, the peers of `dataplane.peers` and the `ReadResponse` buffers of `dataplane.pools`",
            ),
            Self::Mappings(refusal) => f.write_str(refusal.sentence()),
            Self::Supervisor(refused) => f.write_str(match refused {
                EndpointError::Empty => {
                    "the controller's endpoint id is empty, so a request of the containment channel would name nothing"
                }
                EndpointError::LineBreak => {
                    "the controller's endpoint id holds a line break, so a request of the containment channel would span frames"
                }
                EndpointError::Long => {
                    "the controller's endpoint id is too long for the containment channel's frames"
                }
            }),
            Self::Clients => f.write_str(
                "the list is not the one the runtime's one slot names: the slot of `slots` lists an owner and its standbys, with one client for each, and it stands over the peers of `dataplane.peers` and not over this list, so an endpoint the slot lists has no client or a client stands that the slot does not list",
            ),
            Self::Peers => f.write_str(
                "the list is not one the clients and the wire take: it holds another count of peers than `clients` holds clients, where client `i` serves peer `i`, more peers than a peer index names, or two peers at one address whose source ports overlap",
            ),
            Self::Slots => f.write_str(
                "the list is not one slot, under a shard number from 1, that lists each endpoint that may serve its shard once, the owner and its standbys: it holds no slot or a second one, the slot declares shard zero, or the slot lists no endpoint, an endpoint twice, or an endpoint that neither a client of `clients` nor a peer of `dataplane.peers` stands for, or leaves out an endpoint that a client and a peer stand for",
            ),
            Self::Client { index, refusal } => {
                write!(f, "the client at index {index} of `clients`: ")?;
                refusal.bound(f)
            }
            Self::Principal => f.write_str(
                "the client authenticates as another principal, `clients.principal`, than the runtime's",
            ),
            Self::Batch => write!(
                f,
                "the batch lies outside 1 through {INVALIDATED_INBOX}, the INVALIDATED frames the engine keeps between two turns"
            ),
            Self::Endpoint(refused) => write!(f, "{}", Worded(refused)),
            Self::Caps => write!(
                f,
                "a session cap lies outside the engine's range: `slots` in 1 through {MAX_SLOT_CAP}, `window` in 1 through {MAX_WINDOW}"
            ),
            Self::FetchLadder(FetchLadderError::RetryUs { found }) => write!(
                f,
                "a retry time of {found} microseconds is below the engine's low end, {}",
                FetchConfig::MIN_RETRY_US
            ),
            Self::FetchLadder(FetchLadderError::Attempts {
                found,
                retry_us,
                least,
            }) => write!(
                f,
                "{found} resends are below {least}, the engine's low end for a retry time, `clients.fetch.retry_us`, of {retry_us} microseconds"
            ),
            Self::FetchBoxes(FetchBoxesError { found, window }) => write!(
                f,
                "{found} boxes are below the client's fetch window as the fetch core clamps it, {window} fragments, so a get granted its full window could never start"
            ),
            Self::BootstrapAttempts => write!(
                f,
                "the bootstrap resends do not exceed the engine's CONFIRM repeats, {CONFIRM_REPEATS}"
            ),
            Self::BootstrapRetry => f.write_str(
                "the client's opening time, `clients.bootstrap_attempts` resends and one more, each this interval apart, is zero or past the range of a count of microseconds, so no `backoff_ceiling_us` covers it",
            ),
            Self::BackoffCeiling => f.write_str(
                "the ceiling lies below the client's opening time: `clients.bootstrap_attempts` resends and one more, each `clients.bootstrap_retry_us` microseconds apart",
            ),
            Self::SilenceFloor => f.write_str(
                "the floor lies below the larger of the client's two retry intervals, `clients.fetch.retry_us` and `clients.upload.retry_us`",
            ),
            Self::Boxes => f.write_str(
                "the clients' fetch boxes together pass the data capacity of the receive pool, the count of the `PacketReceive` pool of `dataplane.pools` less `dataplane.reserve`",
            ),
            Self::Sources => write!(
                f,
                "the list holds no `ReadResponse` buffer of at least one fragment, {FRAGMENT_LEN} bytes, for a put of each client of `clients` to send from: no buffer of that kind, fewer buffers than clients, or buffers shorter than one fragment"
            ),
            Self::PacketRoom(kind) => write!(
                f,
                "the `{kind:?}` pool's buffers have a room the native pool or the port's start refuses: no packet layout, a data room past an mbuf's, or, for the receive kind, no room for a frame of the port's MTU, {MTU} bytes"
            ),
            Self::EntryRoom => f.write_str(
                "`metadata_cap` and `body_cap` are both zero, so an entry's buffer would hold no byte; one byte or more in either corrects it",
            ),
            Self::Entries => {
                f.write_str("fewer entries than a client's request slots, `clients.caps.slots`")
            }
            Self::EntryBytes(_) => f.write_str(
                "the entries' bytes cannot be counted: `entries` times the sum of `metadata_cap` and `body_cap`, the entries' fixed bytes or the sum of the two overflows",
            ),
            Self::EngineBytes { exceeded, part } => write!(
                f,
                "the limit does not hold the whole of what the start charges, and `{part}` is the first part past it: {}",
                Worded(exceeded)
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

/// A configuration that passed every check, with the endpoint's validated shape and the start's budget, which holds the one debit of the completion table's entries and nothing else. ONE DEBIT, ONE TABLE: the three fields are this module's alone and the value is not `Clone`, so nothing changes or copies it between the debit and the build, and [`table`](Self::table), the one way to a table from it, consumes it. The table's own constructor stays callable in the crate; what is held is that a validated value pays for one table of its own entries and caps.
#[derive(Debug)]
pub(crate) struct Valid {
    config: Config,
    endpoint: ValidEndpointConfig<ClientRequest>,
    budget: EngineBudget,
}

/// What a start goes on with once its table is built: the checked configuration, the endpoint's validated shape, and the budget, which holds the debit of the table that was built beside this value and no other charge yet.
#[derive(Debug)]
pub(crate) struct Charged {
    pub(crate) config: Config,
    pub(crate) endpoint: ValidEndpointConfig<ClientRequest>,
    pub(crate) budget: EngineBudget,
}

#[cfg(test)]
thread_local! {
    /// Whether a negative control on this thread planted the unjudged reserve.
    pub(super) static RESERVE_UNJUDGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The fixed bytes of one entry beside its buffer: its record in the table and its waiter in the lock, each at the size its own module states.
const ENTRY_FIXED_BYTES: usize = RECORD_BYTES + WAITER_BYTES;

/// What a start charges its one budget: each part's name and its bytes, in the order the start charges them, a part that the start builds for each client once, summed over the clients, in the place of the first client's.
type Parts = [(&'static str, usize); 21];

/// The sum of `parts`, where `limit` holds it. The parts are added in the start's order, in the form of the activation envelope's check: the first part whose running sum passes `limit` is named, and so is a part whose addition passes `usize`, unless an earlier part already passed `limit`, which then keeps its name.
///
/// # Errors
///
/// `EngineBytes` naming the first part past `limit`, with `limit`, the bytes of the parts ahead of that part as `used`, and the bytes needed from that part on as `requested`, so the two together are the sum; or, where the running sum passes `usize`, with `requested` at `usize::MAX`, a sum that cannot be counted, naming the first part past `limit` where one stands ahead of that addition and the part whose addition passed `usize` where none does. `used` is the bytes ahead of the named part, at most `limit`, either way.
fn held(parts: &Parts, limit: usize) -> Result<usize, ConfigError> {
    let mut sum = 0_usize;
    // The first part past the limit, with the bytes of the parts ahead of it.
    let mut short = None;
    for &(part, bytes) in parts {
        let Some(through) = sum.checked_add(bytes) else {
            // AN EARLIER SHORTAGE KEEPS ITS NAME: the limit already failed at the first part past it, so the refusal names that part with the bytes the limit holds; the part whose addition passed `usize` is named only where the limit held every part ahead of it.
            let (part, used) = short.unwrap_or((part, sum));
            let exceeded = EngineBudgetExceeded {
                limit,
                used,
                requested: usize::MAX,
            };
            return Err(ConfigError::EngineBytes { exceeded, part });
        };
        if through > limit && short.is_none() {
            short = Some((part, sum));
        }
        sum = through;
    }
    let Some((part, used)) = short else {
        return Ok(sum);
    };
    let exceeded = EngineBudgetExceeded {
        limit,
        used,
        requested: sum - used,
    };
    Err(ConfigError::EngineBytes { exceeded, part })
}

/// The name under which a negative control drops the entries' fixed bytes from the sum, which are no part of their own.
#[cfg(test)]
pub(super) const FIXED_BYTES: &str = "entries' fixed bytes";

#[cfg(test)]
thread_local! {
    /// What a negative control on this thread drops from the sum: a part by its name, or the entries' fixed bytes by [`FIXED_BYTES`].
    pub(super) static DROPPED: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// A negative control's planted defect: `parts` with what the control on this thread names left out of the sum, the fixed bytes of `entries` entries where it names them. The start's stages charge as they do without the control.
#[cfg(test)]
fn dropped(mut parts: Parts, entries: u32) -> Parts {
    let Some(name) = DROPPED.get() else {
        return parts;
    };
    for (part, bytes) in &mut parts {
        if *part == name {
            *bytes = 0;
        }
    }
    if name == FIXED_BYTES {
        parts[0].1 -= entries as usize * ENTRY_FIXED_BYTES;
    }
    parts
}

impl Valid {
    /// The checked configuration, for a case's reads.
    #[cfg(test)]
    pub(crate) fn config(&self) -> &Config {
        &self.config
    }

    /// The completion table, built from the entries and the caps whose bytes the budget was debited, at the configured key epoch, with what the start goes on with. It consumes the validated value, so one debit stands behind one table. A start builds its table here alone, behind the debit, and its lock over this table.
    pub(crate) fn table(self) -> (Table, Charged) {
        let table = Table::new(self.config.entries, self.config.limits())
            .at_key_epoch(self.config.key_epoch);
        let charged = Charged {
            config: self.config,
            endpoint: self.endpoint,
            budget: self.budget,
        };
        (table, charged)
    }
}

/// Whether `deadline` leaves a watchdog of the bring-up any time: true for every deadline above zero. A WATCHED DEADLINE IS POSITIVE is stated here once, since a watchdog reads a deadline of zero as one already passed. [`Config::validate`] asks it of the recovery's and the teardown's deadline, and [`parse`](super::parse), which reads the words of `kestrike-client`, asks it of the value of `--recovery-ms` and of `--teardown-ms`, so that program refuses a word by the rule that refuses its field.
pub(super) fn watchable(deadline: Duration) -> bool {
    !deadline.is_zero()
}

impl Config {
    /// The caps of the completion table and of the driver.
    pub(crate) fn limits(&self) -> Limits {
        Limits {
            metadata_cap: self.metadata_cap,
            body_cap: self.body_cap,
        }
    }

    /// The request slots of every client's request table and release board: the largest request-slot cap among the clients, and zero for a list of no client, which the checks refuse. ONE SHAPE FOR EVERY CLIENT'S TABLE: the request driver builds each client's table from one shape, and under this count no client's table is shorter than the cap its sessions negotiate within.
    pub(crate) fn request_slots(&self) -> u32 {
        let caps = self.clients.iter().map(|client| client.caps.slots);
        caps.max().unwrap_or(0)
    }

    /// The session policy the runtime passes its request driver: the configuration's two values, each as given. The checks judge this value, so the policy a start validates is the one its driver is built with.
    pub(crate) fn policy(&self) -> SessionPolicy {
        SessionPolicy {
            backoff_ceiling_us: self.backoff_ceiling_us,
            silence_floor_us: self.silence_floor_us,
        }
    }

    /// The slot list in the request driver's borrowed form, for the driver's own rule and its build: `None` where a slot declares zero, which is no shard number.
    pub(crate) fn slots(&self) -> Option<Vec<driver::Slot<'_>>> {
        let borrowed = self.slots.iter().map(|slot| {
            Some(driver::Slot {
                shard: Shard::new(slot.shard)?,
                endpoints: &slot.endpoints,
            })
        });
        borrowed.collect()
    }

    /// Checks the value: the whole of what a start refuses ahead of any native step, but for the mappings' lock and file, which the start reads. THE WHOLE IS HELD AT LOAD is the last check: the sum of the start's parts is compared with the stated limit, `dataplane.engine_bytes`, and nothing is debited for it; the entries' one debit follows on the budget built from that limit.
    ///
    /// # Errors
    ///
    /// The first failing check, in the order of [`ConfigError`]'s variants, with two exceptions: the slot list is judged ahead of the peers' count, since its own rule names the clients or the slots, and each check of a client's own value, `Principal` through `SilenceFloor`, runs for every client in index order ahead of the checks behind them, so a later client's refusal stands ahead of the clients' boxes together, the pools' and the entries'.
    pub(crate) fn validate(self) -> Result<Valid, ConfigError> {
        // THE WHOLE IS HELD AT LOAD: the checks' last step is a comparison and no debit, ahead of the reservation, the arena's map and the environment's start. Each stage keeps its own charge behind it.
        let (endpoint, _) = self.checked(self.dataplane.engine_bytes)?;
        // THE TABLE'S ENTRIES ARE THE START'S FIRST CHARGE: the budget is new here, so the debit is held against the stated limit whole.
        let mut budget = EngineBudget::new(self.dataplane.engine_bytes);
        self.charge_entries(&mut budget)?;
        Ok(Valid {
            config: self,
            endpoint,
            budget,
        })
    }

    /// The bytes a start from this value charges its one budget, as one checked sum: the least `dataplane.engine_bytes` the value's start is admitted with. A service calls it before it sets its limit: the value's own `dataplane.engine_bytes` is not read, and the sum depends on the fields that size a part alone.
    ///
    /// The sum is the build's own charge functions composed, each the function its part's constructor charges by, in the order a start charges: the completion table's entries (their buffers, and for each entry its record in the table and its waiter in the lock), the arena's backing, the arena's pool records, the header pool, the payload pool, the receive pool, the wire, the peers' station table, the burst, the release board, the polling side's storage, the source slots, the shard routes, and the request driver's eight: its own records with its waiting queue, the client's request table, the key ring, the sessions, the client's scratch, its wire slots, the fetch core and the upload core. It counts shared storage once, the arena's backing, the receive view and the shard routes, and one build of each part: for each client of the slot one release board, its source slots, one request table, one key ring, its sessions, its scratch, its wire slots, one fetch core and one upload core, each summed over the clients under the part's one name. A start builds no part a second time behind its return, so no charge follows the sum.
    ///
    /// The sum is a limit on what the runtime charges and no bound on the process's memory: it leaves out the native library's own allocations, the environment's hugepages, thread stacks, allocator overhead, and the storage a start allocates without a charge. What it asks of the native library is the computation of an object's size, which reserves, maps and initializes nothing. A payload pool of no descriptor has no size by its own function: it is counted at no byte, and the bring-up's own check of its values refuses that value ahead of its first stage. The two sizes the checks themselves form are refused by the call where they cannot be formed: the burst's retained state, as `DataplaneBatch`, and the entries' bytes, as `EntryBytes`.
    ///
    /// # Errors
    ///
    /// The first failing check of the value other than the budget's, as a start refuses it; `EntryBytes`, naming `entries`, where the entries' bytes cannot be formed; and `EngineBytes`, naming `dataplane.engine_bytes` and the overflowing part, where the running sum of the parts passes `usize`.
    pub fn engine_bytes_needed(&self) -> Result<usize, ConfigError> {
        let (_, sum) = self.checked(usize::MAX)?;
        Ok(sum)
    }

    /// Every check of the value, in the order of [`ConfigError`]'s variants, the budget's last: the endpoint's validated shape and the sum of what the value's start charges, which `limit` holds. `limit` is the one limit the value is held against, which a refusal of the entries' bytes and of the sum carries: the stated one for a start, and `usize::MAX` for the sizing call, which reads no limit of the value.
    fn checked(
        &self,
        limit: usize,
    ) -> Result<(ValidEndpointConfig<ClientRequest>, usize), ConfigError> {
        let arena = (self.dataplane.arena().validate()).map_err(ConfigError::Arena)?;
        // A WATCHED DEADLINE IS POSITIVE: the bring-up's watchdogs read a zero deadline as one already passed.
        if !watchable(self.dataplane.recovery) {
            return Err(ConfigError::Recovery);
        }
        if !watchable(self.dataplane.teardown) {
            return Err(ConfigError::Teardown);
        }
        // CALLED, NOT COPIED: the wire's stage refuses a station whose source ports pass the port numbers; the same predicate, with the dataplane's own count of source ports, refuses it here.
        if !ports_in_range(self.dataplane.port, SOURCE_PORTS) {
            return Err(ConfigError::Port);
        }
        let ranged = |&(_, port): &(Ipv4Addr, u16)| ports_in_range(port, SOURCE_PORTS);
        if !self.dataplane.peers.iter().all(ranged) {
            return Err(ConfigError::PeerPort);
        }
        // The path's form alone: a relative directory is refused as the configuration's loader refuses it, and the encoding by the function the environment's initialization calls. Its existence and its mount are the initialization's.
        let hugepages = &self.dataplane.hugepage_dir;
        if !hugepages.is_absolute() || hugedir(hugepages).is_none() {
            return Err(ConfigError::HugepageDir);
        }
        // The burst's payload descriptors reference the `ReadResponse` pool, so its retained state is sized by that pool's count, the peers and the batch; the burst's own charge says whether it can be formed.
        let translations = arena.pool(PoolKind::ReadResponse).count as usize;
        let (peers, batch) = (self.dataplane.peers.len(), self.dataplane.batch);
        let Some(burst) = Burst::<EnaPort<'_>>::charge(translations, peers, batch) else {
            return Err(ConfigError::DataplaneBatch);
        };
        if !self.mappings.is_absolute() || !crate::soak::names_mappings(&self.mappings) {
            let refusal = format!(
                "{:?} is no absolute path of a `mappings` file",
                self.mappings
            );
            return Err(ConfigError::Mappings(MappingsRefusal::new(
                MappingsKind::Path,
                refusal,
            )));
        }
        // CALLED, NOT COPIED: the controller supervisor's own rule judges its endpoint's id, which its construction runs again on the polling thread.
        if let Supervision::Controller(controller) = &self.supervisor {
            containment::endpoint(&controller.endpoint).map_err(ConfigError::Supervisor)?;
        }
        // ONE SLOT, BY THE DRIVER'S RULE: the request driver's own rule judges the slot list over the clients, the check its build runs again behind the stages, and one slot alone is this runtime's bound. THE LIST AT FAULT IS NAMED BY THE SAME RULE: a slot list that stands over the peers is one the clients fall short of or pass, and names the clients; any other names the slots.
        let (clients, peers) = (self.clients.len(), self.dataplane.peers.len());
        if !self.one_slot_over(clients) {
            let peered = self.one_slot_over(peers);
            return Err(if peered {
                ConfigError::Clients
            } else {
                ConfigError::Slots
            });
        }
        // CALLED, NOT COPIED: client `i` serves the transport's peer `i`, so the two lists are of one length, and the wire's own charge and its own predicate refuse here what its stage refuses behind the reservation: more peers than a peer index names, and two peers that a frame could name alike.
        let wired =
            Wire::charge(peers).is_some() && !overlapping(&self.dataplane.peers, SOURCE_PORTS);
        if peers != clients || !wired {
            return Err(ConfigError::Peers);
        }
        // EACH CLIENT'S CHECKS, FOR EACH CLIENT: in index order, each refusal under its client's index. The shape the start keeps is the first of the largest request-slot cap, by [`request_slots`](Self::request_slots). A REQUEST TABLE'S SLOTS ALONE ARE READ FROM IT: the request driver builds each client's table from the kept shape and each client from its own value, so a client's batch is its own and never the kept shape's.
        let slots = self.request_slots();
        let mut widest = None;
        for (index, client) in (0..).zip(&self.clients) {
            let checked = self.check_client(client, &arena);
            let shape = checked.map_err(|refusal| refusal.of_client(index))?;
            if widest.is_none() && client.caps.slots == slots {
                widest = Some(shape);
            }
        }
        // The slot list stands over the clients, so a client stands; a list of none is the clients' refusal all the same.
        let Some(endpoint) = widest else {
            return Err(ConfigError::Clients);
        };
        // CALLED, NOT COPIED: the request driver's own predicate holds the clients' fetch boxes together to the nominal data capacity of the one receive view they share, the receive pool's count less the reserve; its build runs the check again behind the stages over the live view. THE LOAD REFUSES ONLY WHAT THE DRIVER'S BUILD REFUSES WHEREVER A START REACHES IT: a start's view keeps the reserve from data use, so its capacity is that count less the reserve, less the buffers retired since and no less than zero, and the load asks with the count less the reserve. The reserve is read from the validated shape, whose validator held it below that count, so the difference stands.
        let receive = arena.pool(PoolKind::PacketReceive).count;
        if !boxes_fit(&self.clients, receive - endpoint.receive_reserve()) {
            return Err(ConfigError::Boxes);
        }
        // A put sends from a `ReadResponse` buffer of one fragment or more, the bound the engine's own source slots hold a buffer to behind the stages. EACH CLIENT PUTS FROM SLOTS OF ITS OWN: the start gives each client an equal share of the pool's buffers, by the function it shares them out with, and a share of no buffer would leave a client that can only read.
        let sources = arena.pool(PoolKind::ReadResponse);
        if source_slots(&arena, clients) == 0 || sources.buffer_len < FRAGMENT_LEN {
            return Err(ConfigError::Sources);
        }
        // The native code states each packet buffer's room to the device and refuses a stride behind the reservation by two predicates of its own: the pool's construction a room it cannot state, and the port's start a receive room that holds no frame of its MTU. The same two, ahead of the stages.
        for kind in [PoolKind::PacketReceive, PoolKind::PacketHeader] {
            let room = mbuf_room(kind, arena.pool(kind).buffer_len as usize);
            let framed = |room| kind != PoolKind::PacketReceive || holds_frame(room);
            if !room.is_some_and(framed) {
                return Err(ConfigError::PacketRoom(kind));
            }
        }
        // ONE BUFFER, ONE PLACE: the completion table tells an entry's buffer from another's by its place, which buffers of no byte share, so one of the two limits gives every entry a byte.
        if self.metadata_cap == 0 && self.body_cap == 0 {
            return Err(ConfigError::EntryRoom);
        }
        let unheld = |(_, client): &(u32, &ClientConfig)| self.entries < client.caps.slots;
        if let Some((index, _)) = (0..).zip(&self.clients).find(unheld) {
            return Err(ConfigError::Entries.of_client(index));
        }
        let parts = self.parts(&arena, &endpoint, burst, limit)?;
        Ok((endpoint, held(&parts, limit)?))
    }

    /// Whether the slot list is this runtime's over `endpoints` endpoints: one slot, under a shard number, that the request driver's own rule, [`slots_stand`], takes over that many endpoints. One slot is this runtime's bound; every other part of the answer is the driver's rule, which this module calls and does not copy.
    fn one_slot_over(&self, endpoints: usize) -> bool {
        let stands =
            |slots: Vec<driver::Slot<'_>>| slots.len() == 1 && slots_stand(&slots, endpoints);
        self.slots().is_some_and(stands)
    }

    /// The checks of one client's own value against `arena` and the runtime's values, with the endpoint's shape that the client and the dataplane give.
    ///
    /// # Errors
    ///
    /// The first failing check, in the order of [`ConfigError`]'s variants from `Principal` through `SilenceFloor`, as the first client's refusal reads.
    fn check_client(
        &self,
        client: &ClientConfig,
        arena: &ValidatedBufferConfig,
    ) -> Result<ValidEndpointConfig<ClientRequest>, ConfigError> {
        if client.principal != self.principal {
            return Err(ConfigError::Principal);
        }
        // The upper bound is the request driver's own constant, which its build holds a client to behind the stages: a turn reads at most that many INVALIDATED frames, so a larger batch could bring acknowledgments no turn reads.
        if !(1..=INVALIDATED_INBOX).contains(&client.batch) {
            return Err(ConfigError::Batch);
        }
        // CALLED, NOT COPIED: the engine's own validator judges the request slots, the batch against the reserve, the packet pools and the reserve against the receive count.
        let receive_reserve = self.dataplane.reserve;
        // A negative control's planted defect: the reserve reaches the validator as the least one it admits, so the value's own reserve is let through unjudged.
        #[cfg(test)]
        let receive_reserve = if RESERVE_UNJUDGED.get() {
            client.batch
        } else {
            receive_reserve
        };
        let shape = EndpointConfig {
            peers: 1,
            request_slots: client.caps.slots,
            peer_requests: client.caps.slots,
            receive_reserve,
            batch: client.batch,
        };
        // The ring is the started port's, which no field of the configuration holds: the engine client's construction, at the start's `Driver` stage, holds the reserve to the ring plus the batch. A stated ring of zero leaves this call the batch against the reserve and the reserve against the receive count.
        let endpoint = shape.validate(arena, 0).map_err(ConfigError::Endpoint)?;
        // CALLED, NOT COPIED: the engine's own range check judges both session caps, the window among them, which no check ahead of it reads.
        if !client.caps.in_range() {
            return Err(ConfigError::Caps);
        }
        // CALLED, NOT COPIED: the engine's own check holds the fetch ladder to its low ends, the retry time first.
        (client.fetch.check_ladder()).map_err(ConfigError::FetchLadder)?;
        // CALLED, NOT COPIED: the fetch configuration's own check holds the boxes to one clamped window, the check the fetch core's construction runs again behind the stages. The boxes' upper end is no client's own: the load holds the clients' boxes together to the receive pool behind this loop.
        (client.fetch.check_boxes()).map_err(ConfigError::FetchBoxes)?;
        if client.bootstrap_attempts <= CONFIRM_REPEATS {
            return Err(ConfigError::BootstrapAttempts);
        }
        // CALLED, NOT COPIED: the session policy's own bound judges the two values the runtime passes its driver, the check the driver's build runs again behind the stages.
        let policy = self.policy();
        match policy.check(client) {
            Ok(()) => {}
            Err(DriverError::SilenceFloor) => return Err(ConfigError::SilenceFloor),
            Err(_) => {
                // The bound refuses a ceiling below the opening time, and an opening time that is zero or past its range under every ceiling. The same bound, asked with the largest ceiling, tells the two apart, so this module forms no opening time of its own.
                let widest = SessionPolicy {
                    backoff_ceiling_us: u64::MAX,
                    ..policy
                };
                return Err(match widest.check(client) {
                    Err(DriverError::BackoffCeiling) => ConfigError::BootstrapRetry,
                    _ => ConfigError::BackoffCeiling,
                });
            }
        }
        Ok(endpoint)
    }

    /// What a start from this value charges its one budget, part by part, each under the name a refusal gives it and in the order the start charges them for one client. CALLED, NOT COPIED: each part's bytes come from the size function its own constructor charges by, and no arithmetic of a charge stands here. `arena` is the validated arena's part, `endpoint` the validated shape the start keeps, from which the request driver builds each client's request table, and `burst` the burst's charge, which the checks formed. ONE NAME FOR WHAT EACH CLIENT BUILDS: the start builds a release board, source slots, a request table, a key ring, sessions, a scratch, wire slots, a fetch core and an upload core for each client of the slot, and each of those nine parts is the sum over the clients under the part's one name, in the place where the start charges the first client's, so that for a slot of several clients the first name whose summed bytes pass a limit can stand behind the charge the start would have reached first. A PART WITH NO SIZE IS THE BRING-UP'S TO REFUSE: where a part's own function gives no size, the part is counted at no byte, and the bring-up refuses the value as it does without this sum. Among the values that reach this call the rule holds a payload pool of no descriptor, which the bring-up's own check of its values refuses ahead of its first stage: the checks ahead of it refuse a burst whose retained state cannot be formed, and this call refuses entries whose bytes cannot be.
    ///
    /// # Errors
    ///
    /// `EntryBytes` where the entries' bytes cannot be formed, with `limit` as its limit, as [`charge_entries`](Self::charge_entries) refuses them against a new budget of that limit.
    fn parts(
        &self,
        arena: &ValidatedBufferConfig,
        endpoint: &ValidEndpointConfig<ClientRequest>,
        burst: usize,
        limit: usize,
    ) -> Result<Parts, ConfigError> {
        let Some(entries) = self.entry_bytes() else {
            return Err(ConfigError::EntryBytes(EngineBudgetExceeded {
                limit,
                used: 0,
                requested: usize::MAX,
            }));
        };
        let clients = self.clients.len();
        let [backing, pools] = arena.charges();
        let peers = self.dataplane.peers.len();
        // ONE SHAPE FOR EVERY CLIENT'S TABLE: the kept shape's request slots are the largest cap among the clients, for one peer that holds them all, and each client's wire slots, fetch core and upload core are sized by the table built from it.
        let slots = self.request_slots();
        let sized = |size: Option<usize>| size.unwrap_or(0);
        // What the start builds once for each client: a figure that is one for every client, times the clients, and a figure of a client's own values, summed over them. A product or a sum past `usize` reads `usize::MAX`, which the parts' checked sum then refuses.
        let each = |bytes: usize| bytes.saturating_mul(clients);
        let summed = |of: &dyn Fn(&ClientConfig) -> usize| {
            let add = |sum: usize, client| sum.saturating_add(of(client));
            self.clients.iter().fold(0_usize, add)
        };
        let payload = PacketMempool::payload_charge(self.dataplane.descriptors);
        let parts = [
            ("entries", entries),
            ("arena backing", backing),
            ("arena pool records", pools),
            ("header pool", PacketMempool::ARENA_CHARGE),
            ("payload pool", sized(payload)),
            ("receive pool", PacketMempool::ARENA_CHARGE),
            ("wire", sized(Wire::charge(peers))),
            ("station table", stations_charge(peers)),
            ("burst", burst),
            ("release board", each(Releases::charge(slots))),
            ("polling side", sized(Polling::bytes(self.entries))),
            (
                "source slots",
                each(sources_charge(source_slots(arena, clients))),
            ),
            ("shard routes", ShardRoutes::charge(route_places(self))),
            ("driver", driver_charge(self)),
            ("request table", each(endpoint.charge())),
            // Each engine client holds the key of the runtime's one principal and the sessions of its one owner.
            ("key ring", each(KeyRing::charge(1))),
            (
                "sessions",
                summed(&|client| Sessions::charge(1, client.caps.window)),
            ),
            (
                "client scratch",
                summed(&|client| client.charges(slots, 1, slots).0),
            ),
            (
                "wire slots",
                summed(&|client| sized(client.charges(slots, 1, slots).1)),
            ),
            (
                "fetch core",
                summed(&|client| sized(FetchCore::charge(&client.fetch, slots))),
            ),
            (
                "upload core",
                summed(&|client| client.charges(slots, 1, slots).2),
            ),
        ];
        #[cfg(test)]
        let parts = dropped(parts, self.entries);
        Ok(parts)
    }

    /// The bytes of the completion table's entries, formed by checked arithmetic: the buffers' `entries × (metadata_cap + body_cap)` bytes, exact and first, then the entries' fixed bytes, a record and a waiter for each, then their sum. `None` where the product, the fixed bytes, their sum or its conversion overflows. The entries' one debit and the sum of the start's parts both read it.
    fn entry_bytes(&self) -> Option<usize> {
        let entries = u64::from(self.entries);
        let room = u64::from(self.metadata_cap) + u64::from(self.body_cap);
        let buffers = room.checked_mul(entries);
        let fixed =
            (u64::try_from(ENTRY_FIXED_BYTES).ok()).and_then(|fixed| fixed.checked_mul(entries));
        (buffers.zip(fixed))
            .and_then(|(buffers, fixed)| buffers.checked_add(fixed))
            .and_then(|bytes| usize::try_from(bytes).ok())
    }

    /// Debits `budget` once with the bytes of the completion table's entries, formed by checked arithmetic: the buffers' `entries × (metadata_cap + body_cap)` bytes, then the entries' fixed bytes, a record and a waiter for each, then their sum.
    ///
    /// # Errors
    ///
    /// `EntryBytes` for a debit that cannot be formed, where the product, the fixed bytes, their sum or its conversion overflows, and `EngineBytes` with the part `entries` for one that passes what `budget` has left; `budget` is unchanged.
    pub(crate) fn charge_entries(&self, budget: &mut EngineBudget) -> Result<(), ConfigError> {
        // ONE DEBIT: the buffers' product first and exact, then the entries' fixed bytes, then their sum, each step checked. The budget refunds nothing, so it is debited once, with the sum.
        // A debit that cannot be formed is refused uncharged, as a request for the largest count.
        let Some(bytes) = self.entry_bytes() else {
            return Err(ConfigError::EntryBytes(EngineBudgetExceeded {
                limit: budget.limit(),
                used: budget.used(),
                requested: usize::MAX,
            }));
        };
        // A SHORTAGE NAMES THE BUDGET: the debit that passes what the budget has left is the budget's refusal, with the table's entries as the part past its limit.
        let short = |exceeded| ConfigError::EngineBytes {
            exceeded,
            part: "entries",
        };
        budget.charge(bytes).map_err(short)
    }
}
