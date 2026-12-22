//! The hosted client's configuration: one owned value, and the checks a start runs on it ahead of any native step.
//!
//! Invariants owned by this module:
//!
//! - OWNED: [`Config`] borrows nothing, so a start moves it to the polling thread whole; [`Dataplane::config`] lends the bring-up its own borrowed form.
//! - CALLED, NOT COPIED: the arena's part is judged by [`BufferConfig::validate`], the endpoint's shape by [`EndpointConfig::validate`], the client's session caps by [`Caps::in_range`](crate::net::Caps::in_range) and the fetch ladder's two values by [`FetchConfig::check_ladder`](crate::net::FetchConfig::check_ladder), the checks the bring-up and the engine themselves state, and the session policy's two values by the request driver's own bound, the check its build runs again on the policy this runtime passes it, and the slot list by the request driver's own rule, [`slots_stand`], over the clients, which its build runs again on the list this runtime passes it; a declared number of zero is no shard number by the shard's own constructor, and this module writes no comparison of the rule. Where that bound refuses the ceiling, the same bound asked with the largest ceiling says whether any ceiling covers the client's opening time, so this module forms no opening time and writes no bound of the policy. The engine's client holds its caps to the same range in its own construction; this module's call refuses them first, and writes no bound of the range. The engine's client and its fetch core take any ladder, so this start is the caller that holds the retry time and the resend count to the engine's low ends. This module adds only the bounds no validator holds: one client for the one peer under the runtime's principal, a client's batch of 1 through the request driver's own bound, [`INVALIDATED_INBOX`], read from the driver and never copied, a bootstrap limit above the engine's CONFIRM repeats, a `ReadResponse` pool a put can send from, by the engine's own fragment length, packet buffers whose room the native code takes, by the native pool's and the port's own predicates, [`mbuf_room`] and [`holds_frame`], source ports within the port numbers, a hugepage directory in an encoding the environment takes and a retained state the burst can form from the batch, the peers and the `ReadResponse` buffers its payload descriptors reference, by the wire's, the environment's and the burst's own predicates, [`ports_in_range`], [`hugedir`] and [`Burst::charge`], each the expression by which its stage refuses the same value behind the reservation, an absolute hugepage directory, entries whose buffers hold a byte, a table of at least the request slots, and a mappings path that names a `mappings` file.
//! - THE TABLE'S ENTRIES ARE THE START'S FIRST CHARGE, IN ONE DEBIT: [`Config::validate`] builds the start's one budget from the stated limit, `dataplane.engine_bytes`, and debits it once with the bytes of the completion table's entries, ahead of any allocation of the table or of its lock and of any native step. The debit is formed by checked arithmetic in this order: the buffers' product, `entries × (metadata_cap + body_cap)` bytes; then the entries' fixed bytes, for each entry its record in the table and its waiter in the table's lock, at the sizes this build gives the two ([`RECORD_BYTES`] and [`WAITER_BYTES`]); then their sum. A debit that cannot be formed is refused as the configuration's, naming `entries`; one that passes the limit is refused naming `dataplane.engine_bytes`, with the bytes needed, the limit and `entries` as the part past it, whether the buffers or the fixed bytes pass it. The budget's use is unchanged and nothing is allocated either way. A start builds the table only behind the debit, through [`Valid::table`], and the lock only over that table. The bring-up's stages, the client's memory and the driver charge the same budget behind it, and nothing charges an entry's bytes a second time: the request driver's own records are the driver's charge. The one block a runtime and its handles share for each start belongs to no entry and stays outside the debit. The budget limits what the runtime charges, not the memory of the process.
//! - A [`Valid`] value exists only behind every check, and each refusal names its field through [`ConfigError::field`].
//! - A REFUSAL'S LINE OPENS WITH ITS FIELD AND STATES ITS BOUND: a [`ConfigError`] prints as one line that opens with the path [`ConfigError::field`] gives and a colon, so the field stands in a log that holds the line alone, and then states what the check holds that field to. A bound between two fields names both by their paths: `field` names one, and the edit that corrects the refusal may be the other's. Where a constant of the engine, the request driver or the dataplane states the bound's number the line reads that constant, and it prints the value an error carries: the line copies no number, as the checks copy no comparison. A kind that carries no value states its bound alone, since the service's own configuration holds the value.
//! - A REFUSED MAPPINGS PATH NAMES ITS STATE BY A KIND: [`ConfigError::Mappings`] holds a [`MappingsRefusal`], the [`MappingsKind`] of the state the path is in beside the sentence that states it. One kind stands for each state that asks an operator for another act, and each place that forms the refusal names the kind of the one state it found: this module for the path's form, the rule of owner's two functions that take a host for the states they tell apart, and the start for every other. The sentence is the kind's text and the refusal's whole printed form: a kind adds no word to a line. The refusal stays one variant of [`ConfigError`]: `field` names `mappings` under every kind, and a caller that numbers the configuration's errors by their fields keeps one number for it. The kinds are open to additions, so a match outside this crate keeps an arm for a kind it does not name.
//! - A WATCHED DEADLINE IS POSITIVE: the dataplane's recovery and teardown deadlines are refused at zero, which the bring-up's watchdogs read as a deadline already passed. The check holds the zero value alone: a positive deadline is no promise that a recovery or a release ends within it.
//! - THE CREDENTIAL IS NO OBJECT KEY: [`PrincipalKey`] is a type of its own over the credential's 32 bytes, so no call that takes an object's key takes it. Its one public constructor changes no byte and refuses no value; the bytes are read back in this crate alone, for the engine's key entry; and it compares with nothing and prints no byte, so [`Config`] compares with nothing either and its printed form holds no key.
//!
//! Some refusals are not this module's. Two are made on the polling thread, at the start's driver stage behind the bring-up's stages, with the process's one start spent; a value that passes this module's check of the caps is promised neither. The first is the engine client's alone, made inside its own construction, and needs the transport, which a start acquires: a control reserve below the transport's effective receive ring plus the client's batch. The second has no check that a start can call ahead of its receive view: `fetch.boxes` below the fetch window as the fetch core clamps it, which the engine client refuses inside its own construction, or above the receive pool's data capacity, which the request driver's build refuses ahead of that construction. The hugepage directory is judged here by its form alone: whether the directory exists and is a hugepage mount is the environment's initialization's to find, behind the reservation. The bring-up's payload pool refuses a zero descriptor count at its own stage, its burst a batch of zero, and its view stage a reserve the receive pool's count does not exceed, which this module's call of the endpoint's validator refuses first. So a configuration meets `ring + batch <= reserve < receive count`: the right half is refused here, ahead of any native step, and the left half at the start's driver stage, behind the ordered release of what the start acquired.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use super::super::bringup::DataplaneConfig;
use super::super::burst::Burst;
use super::super::dataplane::SOURCE_PORTS;
use super::super::dma::DmaPolicy;
use super::super::ena::{EnaPort, MTU, holds_frame};
use super::super::env::hugedir;
use super::super::mempool::mbuf_room;
use super::super::wire::ports_in_range;
use super::lock::WAITER_BYTES;
use super::worded::Worded;
use crate::net::driver::table::{RECORD_BYTES, Table};
use crate::net::driver::{
    self, DriverError, INVALIDATED_INBOX, Limits, SessionPolicy, slots_stand,
};
use crate::net::ownership::Shard;
use crate::net::{
    CONFIRM_REPEATS, ClientConfig, ClientRequest, EndpointConfig, EndpointConfigError,
    FRAGMENT_LEN, FetchConfig, FetchLadderError, MAX_SLOT_CAP, MAX_WINDOW, PacketPoolError,
    ValidEndpointConfig,
};
use crate::storage::{
    BufferConfig, BufferConfigError, EngineBudget, EngineBudgetExceeded, HugepageSize, NodeMask,
    PoolKind, PoolSpec,
};

/// The dataplane's bring-up value, owned: the fields of [`DataplaneConfig`], whose receive ring's bound is the count of the packet receive pool, and the limit of the budget the bring-up's stages charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dataplane {
    /// The arena's pools: the packet kinds, and the `ReadResponse` buffers the puts' fragments leave from.
    pub pools: Vec<PoolSpec>,
    pub page: HugepageSize,
    pub nodes: NodeMask,
    /// Receive buffers the view keeps from data use: below the receive pool's count, which is refused ahead of any native step, and at least the transport's effective receive ring plus the client's batch, which the engine's client alone refuses, at the start's driver stage.
    pub reserve: u32,
    /// Descriptors of the payload pool; the payload pool's stage refuses zero.
    pub descriptors: u32,
    /// Datagrams one transport call carries at most.
    pub batch: usize,
    /// This host's base UDP port.
    pub port: u16,
    pub hugepage_dir: PathBuf,
    pub dma: DmaPolicy,
    /// The deadline of each in-place recovery of the port; zero is refused.
    pub recovery: Duration,
    /// The deadline of the release's watched steps together; zero is refused.
    pub teardown: Duration,
    /// Each peer's address and base UDP port.
    pub peers: Vec<(Ipv4Addr, u16)>,
    /// The bytes the start may charge, the limit of its one budget: the completion table's entries, their buffers, records and waiters, first, then the bring-up's stages, the client's memory and the driver. It limits what the runtime charges, not the memory of the process.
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

/// What one hosted client starts from.
///
/// The completion table's memory is process heap, allocated once at the start: `entries` buffers of `metadata_cap + body_cap` bytes each, every entry at both caps whether or not a request uses it, and for each entry the fixed bytes of its record in the table and of its waiter in the table's lock, at the sizes the build gives them. The start charges the total to its budget of `dataplane.engine_bytes` in one debit, first, ahead of the allocation and of any native step: the buffers' `entries × (metadata_cap + body_cap)` bytes, then the entries' fixed bytes. It refuses a total that cannot be formed as a configuration error that names `entries`, and one that passes the budget as a configuration error that names `dataplane.engine_bytes`, with the bytes needed, the limit and `entries` as the part past it. The budget limits what the runtime charges, not the memory of the process.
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
    /// The engine's client configuration, one for every peer in the dataplane's order. This runtime serves one owner endpoint, so one peer and one client.
    pub clients: Vec<ClientConfig>,
    /// The slots in configuration order: the shard each declares and the endpoints that may serve it. This runtime serves one owner endpoint, so one slot that holds endpoint 0 alone. The owner at that endpoint is offered a request only while its activating READY named the declared shard.
    pub slots: Vec<Slot>,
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
    /// A floor below the client's fetch ladder is taken. With it, one request's silence can open a session again sooner than a get in flight would itself have given up, so a put admitted into a short pause of the owner can cost the gets beside it. A service that wants its gets to ride out such a pause sets the floor at or above its fetch ladder; one that wants the session opened again sooner shortens the ladder with the floor. The floor counts from the admission of the oldest request that ended in silence and from no other get's, so a get admitted later than that request can still lose its session ahead of its own ladder's end. The ladder's length follows from the client's `fetch.retry_us` and `fetch.attempts` as the engine's fetch configuration states it: the wait before each resend, doubled up to the engine's cap of doublings, with one more wait behind the last resend. At the engine's two defaults it lasts 693 milliseconds.
    pub silence_floor_us: u64,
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
            .field("entries", &self.entries)
            .field("metadata_cap", &self.metadata_cap)
            .field("body_cap", &self.body_cap)
            .field("idle_sleep_us", &self.idle_sleep_us)
            .field("backoff_ceiling_us", &self.backoff_ceiling_us)
            .field("silence_floor_us", &self.silence_floor_us)
            .finish_non_exhaustive()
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
    /// The burst cannot form its retained state for the dataplane's batch, the peers and the arena's `ReadResponse` buffers: the burst's own charge, `Burst::charge`, which its construction calls, gives no size for them. No width of the batch is judged here, and a batch of zero stays the burst's to refuse.
    DataplaneBatch,
    /// The mappings path was refused: at the configuration's check of the path's form, or at the start, which holds the directory, the file and the inventory to its rules ahead of every stage. The refusal holds the kind of the state the path is in, which a caller matches, and the sentence that states it.
    Mappings(MappingsRefusal),
    /// The client list does not hold exactly one client: this runtime serves one owner endpoint.
    Clients,
    /// The dataplane's peer list does not hold exactly one peer, the one owner endpoint the runtime's one client serves.
    Peers,
    /// The slot list is not one the request driver's own rule, [`slots_stand`], takes over the clients, or a slot declares zero, which is no shard number. Over this runtime's one client the rule takes one slot that holds endpoint 0 alone: a list of no slot declares no shard and is refused, and so is a second slot, a slot of no endpoint, of another endpoint, or of endpoint 0 twice. The driver's build refuses the same list behind the bring-up's stages; this refusal comes ahead of any native step.
    Slots,
    /// The client authenticates as another principal than the runtime's.
    Principal,
    /// The client's batch is zero, or above the INVALIDATED frames the engine keeps between two turns, the most the request driver's build takes for a batch. The driver's own build refuses the upper bound too, behind the bring-up's stages; this refusal comes ahead of any native step, from the driver's own constant.
    Batch,
    /// The engine's endpoint validator refused the shape the client and the dataplane give: the client's slot cap as the request slots, the client's batch, and the dataplane's pools and reserve.
    Endpoint(EndpointConfigError),
    /// A session cap of the client lies outside the range the engine negotiates, by the engine's own check of both caps, [`Caps::in_range`](crate::net::Caps::in_range). A value the endpoint's validator refuses keeps that refusal. Passing this check promises neither bound the engine's client still judges alone at the start's driver stage: the reserve against the transport's receive ring, and the fetch boxes.
    Caps,
    /// The engine's check of the client's fetch ladder refused the retry time or the resend count as under its low end. The engine's client takes any ladder, so the refusal is made here, ahead of any native step.
    FetchLadder(FetchLadderError),
    /// The client's bootstrap resends do not exceed the engine's CONFIRM repeats, so a handshake that an owner's restart interrupted could never start afresh.
    BootstrapAttempts,
    /// The client's bootstrap timing gives an opening time, its bootstrap resends and one more each `bootstrap_retry_us` apart, that no backoff ceiling covers: zero, as a retry time of zero gives it, or past the range of a count of microseconds. An opening of no length would be abandoned in the turn that starts it. The session policy's own bound decides it, asked with the largest ceiling. It is corrected at the client's bootstrap values, since no value of `backoff_ceiling_us` admits it.
    BootstrapRetry,
    /// `backoff_ceiling_us` lies below the client's opening time, by the session policy's own bound. The request driver's build refuses the same value behind the bring-up's stages; this refusal comes ahead of any native step.
    BackoffCeiling,
    /// `silence_floor_us` lies below the larger retry interval of the client's fetch and upload, by the session policy's own bound, which the request driver's build runs again behind the stages.
    SilenceFloor,
    /// The arena holds no `ReadResponse` buffer a put can send from: no buffer of that kind, or buffers shorter than one fragment. A hosted client puts, and its uploads leave from source slots of that pool: one slot for each of its buffers, up to the 65,536 a frame's slot index names. The engine itself admits a client with no source slot, which can only read.
    Sources,
    /// A packet pool's buffers have a room the native code refuses behind the reservation: their stride has no packet layout, the data room of that layout with the native headroom passes the room an mbuf holds, or, for the receive kind, the room holds no frame of the port's MTU. The native pool and the port's start refuse the same strides at their own stages; this refusal comes ahead of any native step, from their own predicates.
    PacketRoom(PoolKind),
    /// Both byte limits, `metadata_cap` and `body_cap`, are zero, so an entry's buffer would hold no byte. One of the two may be zero. The completion table tells an entry's buffer from another's by its address and length, and buffers of no byte share one place, so a table of such entries could not refuse a terminal reported over another request's buffer. The refusal names `body_cap` for both limits: one byte or more in either limit corrects it, and each entry then owns a buffer of that room, which the start charges.
    EntryRoom,
    /// Fewer entries than the client's request slots.
    Entries,
    /// The entries' bytes cannot be counted: the buffers' `entries × (metadata_cap + body_cap)` bytes, the entries' fixed bytes or the sum of the two overflow, where `requested` reads `usize::MAX`. The one refusal of a budget's charge that names `entries`.
    EntryBytes(EngineBudgetExceeded),
    /// The start's budget is short: a charge passes what `dataplane.engine_bytes` leaves. `exceeded` is the budget's own refusal, with the bytes needed as `used` and `requested` together and the stated limit, and `part` names the first part of the start's charges past the limit: `entries` where the completion table's entries, their buffers, records and waiters, are it.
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
            Self::Clients => "clients",
            Self::Peers => "dataplane.peers",
            Self::Slots => "slots",
            Self::Principal => "principal",
            Self::Batch | Self::Endpoint(EndpointConfigError::Batch) => "clients.batch",
            Self::Endpoint(EndpointConfigError::Receive(PacketPoolError::Reserve)) => {
                "dataplane.reserve"
            }
            Self::Endpoint(
                EndpointConfigError::MissingKind(_)
                | EndpointConfigError::ReceiveRoom { .. }
                | EndpointConfigError::Receive(_),
            ) => "dataplane.pools",
            Self::Endpoint(_) | Self::Caps => "clients.caps",
            Self::FetchLadder(FetchLadderError::RetryUs { .. }) => "clients.fetch.retry_us",
            Self::FetchLadder(FetchLadderError::Attempts { .. }) => "clients.fetch.attempts",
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
}

/// The refusal as one line for a log, under A REFUSAL'S LINE OPENS WITH ITS FIELD AND STATES ITS BOUND of this module's invariants. The arena's and the endpoint's validators' refusals read in the hosted module's own words for them.
impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: ", self.field())?;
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
            Self::Mappings(refusal) => write!(f, "{refusal}"),
            Self::Clients => f.write_str(
                "the list does not hold exactly one client, the one of the one peer of `dataplane.peers`",
            ),
            Self::Peers => f.write_str(
                "the list does not hold exactly one peer, the one owner endpoint of the one client of `clients`",
            ),
            Self::Slots => f.write_str(
                "the list is not one slot that holds endpoint 0 alone, the index of the one client of `clients`, under a shard number from 1",
            ),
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
            Self::FetchLadder(FetchLadderError::Attempts { found }) => write!(
                f,
                "{found} resends are below the engine's low end, {}",
                FetchConfig::MIN_ATTEMPTS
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
            Self::Sources => write!(
                f,
                "the list holds no `ReadResponse` buffer of at least one fragment, {FRAGMENT_LEN} bytes, for a put to send from"
            ),
            Self::PacketRoom(kind) => write!(
                f,
                "the `{kind:?}` pool's buffers have a room the native pool or the port's start refuses: no packet layout, a data room past an mbuf's, or, for the receive kind, no room for a frame of the port's MTU, {MTU} bytes"
            ),
            Self::EntryRoom => f.write_str(
                "`metadata_cap` and `body_cap` are both zero, so an entry's buffer would hold no byte; one byte or more in either corrects it",
            ),
            Self::Entries => {
                f.write_str("fewer entries than the client's request slots, `clients.caps.slots`")
            }
            Self::EntryBytes(_) => f.write_str(
                "the entries' bytes cannot be counted: `entries` times the sum of `metadata_cap` and `body_cap`, the entries' fixed bytes or the sum of the two overflows",
            ),
            Self::EngineBytes { exceeded, part } => write!(
                f,
                "the limit does not hold the start's charges through `{part}`: {}",
                Worded(exceeded)
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

/// A refused mappings path, under A REFUSED MAPPINGS PATH NAMES ITS STATE BY A KIND of this module's invariants: the state the path is in, as a kind a caller matches, and the sentence that states it.
///
/// The value prints as its sentence, and [`ConfigError`]'s line is that sentence behind the field, `mappings`. A service that logs the refusal reads the sentence; a service that acts on it matches `kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingsRefusal {
    /// The state the path is in.
    pub kind: MappingsKind,
    /// What was refused and why, as text for a log. It names the path, the directory or the file where the state is one of theirs, and what could not be read where the state is the host's.
    pub sentence: String,
}

impl std::fmt::Display for MappingsRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.sentence)
    }
}

/// The state a refused mappings path is in: one kind for each state that asks an operator for another act. [`Path`](Self::Path) is the configuration's own check of the path's form. The start finds every other state on its polling thread, behind its reservation and ahead of every stage, so a start refused by any kind leaves the process's one start unspent.
///
/// The kinds are open to additions: a state that shares a kind today may gain one of its own, as a cause of a refused directory may. A match outside this crate therefore keeps an arm for a kind it does not name. The start below is refused for a relative path, ahead of any native step:
///
/// ```
/// # use std::net::Ipv4Addr;
/// # use std::path::PathBuf;
/// # use std::time::Duration;
/// # use kestrike::native::DmaPolicy;
/// # use kestrike::native::hosted::{Config, Dataplane, PrincipalKey};
/// # use kestrike::storage::{HugepageSize, NodeMask, PoolKind, PoolSpec};
/// use kestrike::native::hosted::{ConfigError, MappingsKind, StartError, start};
///
/// # let config = Config {
/// #     dataplane: Dataplane {
/// #         pools: vec![
/// #             PoolSpec { kind: PoolKind::ReadResponse, count: 1, buffer_len: 16_384 },
/// #             PoolSpec { kind: PoolKind::PacketReceive, count: 1_024, buffer_len: 16_384 },
/// #             PoolSpec { kind: PoolKind::PacketHeader, count: 508, buffer_len: 4_096 },
/// #         ],
/// #         page: HugepageSize::TwoMiB,
/// #         nodes: NodeMask::from_nodes(&[0]).expect("node 0 is a node"),
/// #         reserve: 600,
/// #         descriptors: 256,
/// #         batch: 8,
/// #         port: 9_000,
/// #         hugepage_dir: PathBuf::from("/dev/hugepages"),
/// #         dma: DmaPolicy { allow_no_iommu: false },
/// #         recovery: Duration::from_secs(30),
/// #         teardown: Duration::from_secs(60),
/// #         peers: vec![(Ipv4Addr::new(10, 0, 2, 7), 9_000)],
/// #         engine_bytes: 64 << 20,
/// #     },
/// #     mappings: PathBuf::from("bind/mappings"),
/// #     principal: 7,
/// #     key: PrincipalKey::from_bytes([0x5a; 32]),
/// #     key_epoch: 1,
/// #     clients: Vec::new(),
/// #     slots: Vec::new(),
/// #     entries: 64,
/// #     metadata_cap: 1_024,
/// #     body_cap: 65_536,
/// #     idle_sleep_us: 0,
/// #     backoff_ceiling_us: 1_000_000,
/// #     silence_floor_us: 1_000_000,
/// # };
/// // `config.mappings` reads `bind/mappings`, and the dataplane's values pass their checks,
/// // which stand ahead of the path's.
/// match start(config) {
///     Err(StartError::Config(ConfigError::Mappings(refusal))) => match refusal.kind {
///         MappingsKind::Path => assert_eq!(
///             refusal.sentence,
///             "\"bind/mappings\" is no absolute path of a `mappings` file"
///         ),
///         // A kind this match does not name, one a later version adds among them.
///         other => panic!("{other:?}: {refusal}"),
///     },
///     Err(refused) => panic!("{refused}"),
///     Ok(_) => panic!("a relative mappings path started"),
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MappingsKind {
    /// The path is relative or names no `mappings` file. No start of the value passes.
    Path,
    /// The file's directory, or a directory above it, fails the rule of owner: it does not stand, it stands on a file system type that is not local, or another user than root and the starting thread's user owns it or can write it, an owner that reads as the kernel's overflow user ID among them. The sentence names the failing directory and states the rule whole.
    Directory,
    /// The path reads an entry of a proc file system, which names another directory or file to another process: the directory, a directory above it, or the file's own entry.
    Proc,
    /// The lock of the file's directory is held by another holder, a binding or another client's start, or cannot be taken.
    Lock,
    /// The file fails the rule of owner: another user than root and the starting thread's user owns it, an owner that reads as the kernel's overflow user ID among them, or another user can write it.
    File,
    /// The file cannot be read: it is absent or cannot be opened, is no regular file, is larger than a mappings file may be, or holds bytes that are no UTF-8.
    Unread,
    /// The file reads and is no inventory of the format this build reads and writes: it holds no line of that format, a field of it is missing, repeated, unknown or malformed, or it records no device.
    Format,
    /// The inventory is no client's: it records a storage controller, as an owner's does, with a network interface or without one.
    Role,
    /// The inventory is not this host's from this boot: the file was written on another instance or during another boot.
    Stale,
    /// A read of the host that the rule of owner needs cannot be made: of the starting thread's user, of the kernel's overflow user ID or of the mount table. The sentence names what could not be read and no mappings path.
    Host,
    /// The running host's own instance ID or boot ID cannot be read, so no inventory can be held to this host and this boot. A new bind corrects nothing here.
    Identity,
}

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

impl Valid {
    /// The checked configuration, for a case's reads.
    #[cfg(test)]
    pub(crate) fn config(&self) -> &Config {
        &self.config
    }

    /// The completion table, built from the entries and the caps whose bytes the budget was debited, with what the start goes on with. It consumes the validated value, so one debit stands behind one table. A start builds its table here alone, behind the debit, and its lock over this table.
    pub(crate) fn table(self) -> (Table, Charged) {
        let table = Table::new(self.config.entries, self.config.limits());
        let charged = Charged {
            config: self.config,
            endpoint: self.endpoint,
            budget: self.budget,
        };
        (table, charged)
    }
}

impl Config {
    /// The caps of the completion table and of the driver.
    pub(crate) fn limits(&self) -> Limits {
        Limits {
            metadata_cap: self.metadata_cap,
            body_cap: self.body_cap,
        }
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

    /// Checks the value: the whole of what a start refuses ahead of any native step, but for the mappings' lock and file, which the start reads.
    ///
    /// # Errors
    ///
    /// The first failing check, in the order of [`ConfigError`]'s variants.
    pub(crate) fn validate(self) -> Result<Valid, ConfigError> {
        let arena = (self.dataplane.arena().validate()).map_err(ConfigError::Arena)?;
        // A WATCHED DEADLINE IS POSITIVE: the bring-up's watchdogs read a zero deadline as one already passed.
        if self.dataplane.recovery.is_zero() {
            return Err(ConfigError::Recovery);
        }
        if self.dataplane.teardown.is_zero() {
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
        if Burst::<EnaPort<'_>>::charge(translations, peers, batch).is_none() {
            return Err(ConfigError::DataplaneBatch);
        }
        if !self.mappings.is_absolute() || !crate::soak::names_mappings(&self.mappings) {
            let sentence = format!(
                "{:?} is no absolute path of a `mappings` file",
                self.mappings
            );
            return Err(ConfigError::Mappings(MappingsRefusal {
                kind: MappingsKind::Path,
                sentence,
            }));
        }
        let [client] = self.clients[..] else {
            return Err(ConfigError::Clients);
        };
        if self.dataplane.peers.len() != 1 {
            return Err(ConfigError::Peers);
        }
        // CALLED, NOT COPIED: the request driver's own rule judges the slot list over the clients, the check its build runs again behind the stages.
        let slots = self.slots();
        if !slots.is_some_and(|slots| slots_stand(&slots, self.clients.len())) {
            return Err(ConfigError::Slots);
        }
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
        let endpoint = shape.validate(&arena).map_err(ConfigError::Endpoint)?;
        // CALLED, NOT COPIED: the engine's own range check judges both session caps, the window among them, which no check ahead of it reads.
        if !client.caps.in_range() {
            return Err(ConfigError::Caps);
        }
        // CALLED, NOT COPIED: the engine's own check holds the fetch ladder to its low ends, the retry time first.
        (client.fetch.check_ladder()).map_err(ConfigError::FetchLadder)?;
        if client.bootstrap_attempts <= CONFIRM_REPEATS {
            return Err(ConfigError::BootstrapAttempts);
        }
        // CALLED, NOT COPIED: the session policy's own bound judges the two values the runtime passes its driver, the check the driver's build runs again behind the stages.
        let policy = self.policy();
        match policy.check(&client) {
            Ok(()) => {}
            Err(DriverError::SilenceFloor) => return Err(ConfigError::SilenceFloor),
            Err(_) => {
                // The bound refuses a ceiling below the opening time, and an opening time that is zero or past its range under every ceiling. The same bound, asked with the largest ceiling, tells the two apart, so this module forms no opening time of its own.
                let widest = SessionPolicy {
                    backoff_ceiling_us: u64::MAX,
                    ..policy
                };
                return Err(match widest.check(&client) {
                    Err(DriverError::BackoffCeiling) => ConfigError::BootstrapRetry,
                    _ => ConfigError::BackoffCeiling,
                });
            }
        }
        // A put sends from a `ReadResponse` buffer of one fragment or more, the bound the engine's own source slots hold a buffer to behind the stages.
        let sources = arena.pool(PoolKind::ReadResponse);
        if sources.count == 0 || sources.buffer_len < FRAGMENT_LEN {
            return Err(ConfigError::Sources);
        }
        // The native code states each packet buffer's room to the device and refuses a stride behind the reservation by two predicates of its own: the pool's construction a room it cannot state, and the port's start a receive room that holds no frame of its MTU. The same two, ahead of the stages.
        for kind in [PoolKind::PacketReceive, PoolKind::PacketHeader] {
            let room = mbuf_room(arena.pool(kind).buffer_len as usize);
            let framed = |room| kind != PoolKind::PacketReceive || holds_frame(room);
            if !room.is_some_and(framed) {
                return Err(ConfigError::PacketRoom(kind));
            }
        }
        // ONE BUFFER, ONE PLACE: the completion table tells an entry's buffer from another's by its place, which buffers of no byte share, so one of the two limits gives every entry a byte.
        if self.metadata_cap == 0 && self.body_cap == 0 {
            return Err(ConfigError::EntryRoom);
        }
        if self.entries < client.caps.slots {
            return Err(ConfigError::Entries);
        }
        // THE TABLE'S ENTRIES ARE THE START'S FIRST CHARGE: the budget is new here, so the debit is held against the stated limit whole.
        let mut budget = EngineBudget::new(self.dataplane.engine_bytes);
        self.charge_entries(&mut budget)?;
        Ok(Valid {
            config: self,
            endpoint,
            budget,
        })
    }

    /// Debits `budget` once with the bytes of the completion table's entries, formed by checked arithmetic: the buffers' `entries × (metadata_cap + body_cap)` bytes, then the entries' fixed bytes, a record and a waiter for each, then their sum.
    ///
    /// # Errors
    ///
    /// `EntryBytes` for a debit that cannot be formed, where the product, the fixed bytes, their sum or its conversion overflows, and `EngineBytes` with the part `entries` for one that passes what `budget` has left; `budget` is unchanged.
    pub(crate) fn charge_entries(&self, budget: &mut EngineBudget) -> Result<(), ConfigError> {
        let entries = u64::from(self.entries);
        let room = u64::from(self.metadata_cap) + u64::from(self.body_cap);
        // ONE DEBIT: the buffers' product first and exact, then the entries' fixed bytes, then their sum, each step checked. The budget refunds nothing, so it is debited once, with the sum.
        let buffers = room.checked_mul(entries);
        let fixed =
            (u64::try_from(ENTRY_FIXED_BYTES).ok()).and_then(|fixed| fixed.checked_mul(entries));
        let bytes = (buffers.zip(fixed))
            .and_then(|(buffers, fixed)| buffers.checked_add(fixed))
            .and_then(|bytes| usize::try_from(bytes).ok());
        // A debit that cannot be formed is refused uncharged, as a request for the largest count.
        let Some(bytes) = bytes else {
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
