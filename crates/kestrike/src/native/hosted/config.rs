//! The hosted client's configuration: one owned value, and the checks a start runs on it ahead of any native step.
//!
//! Invariants owned by this module:
//!
//! - OWNED: [`Config`] borrows nothing, so a start moves it to the polling thread whole; [`Dataplane::config`] lends the bring-up its own borrowed form.
//! - CALLED, NOT COPIED: the arena's part is judged by [`BufferConfig::validate`], the endpoint's shape by [`EndpointConfig::validate`] and the fetch ladder's two values by [`FetchConfig::check_ladder`](crate::net::FetchConfig::check_ladder), the checks the bring-up and the engine themselves state. The engine's client and its fetch core take any ladder, so this start is the caller that holds the retry time and the resend count to the engine's low ends. This module adds only the bounds no validator holds: one client for the one peer under the runtime's principal, a client's batch of 1 through the request driver's own bound, [`INVALIDATED_INBOX`], read from the driver and never copied, a bootstrap limit above the engine's CONFIRM repeats, a `ReadResponse` pool a put can send from, by the engine's own fragment length, packet buffers whose room the native code takes, by the native pool's and the port's own predicates, [`mbuf_room`] and [`holds_frame`], a table of at least the request slots, and a mappings path that names a `mappings` file.
//! - THE TABLE'S ENTRIES ARE THE START'S FIRST CHARGE, IN ONE DEBIT: [`Config::validate`] builds the start's one budget from the stated limit, `dataplane.engine_bytes`, and debits it once with the bytes of the completion table's entries, ahead of any allocation of the table or of its lock and of any native step. The debit is formed by checked arithmetic in this order: the buffers' product, `entries × (metadata_cap + body_cap)` bytes; then the entries' fixed bytes, for each entry its record in the table and its waiter in the table's lock, at the sizes this build gives the two ([`RECORD_BYTES`] and [`WAITER_BYTES`]); then their sum. A debit that cannot be formed is refused as the configuration's, naming `entries`; one that passes the limit is refused naming `dataplane.engine_bytes`, with the bytes needed, the limit and `entries` as the part past it, whether the buffers or the fixed bytes pass it. The budget's use is unchanged and nothing is allocated either way. A start builds the table only behind the debit, through [`Valid::table`], and the lock only over that table. The bring-up's stages, the client's memory and the driver charge the same budget behind it, and nothing charges an entry's bytes a second time: the request driver's own records are the driver's charge. The one block a runtime and its handles share for each start belongs to no entry and stays outside the debit. The budget limits what the runtime charges, not the memory of the process.
//! - A [`Valid`] value exists only behind every check, and each refusal names its field through [`ConfigError::field`].
//! - A WATCHED DEADLINE IS POSITIVE: the dataplane's recovery and teardown deadlines are refused at zero, which the bring-up's watchdogs read as a deadline already passed. The check holds the zero value alone: a positive deadline is no promise that a recovery or a release ends within it.
//!
//! Three refusals are not this module's, since the code that judges them needs what a start acquires. The engine's client checks its batch, its session caps' ranges and the receive pool it is given inside its own construction, which takes the transport: a control reserve below the transport's receive ring plus the client's batch is refused there, on the polling thread behind the bring-up's stages. The bring-up's payload pool refuses a zero descriptor count at its own stage, and its view stage a reserve the receive pool's count does not exceed, which this module's call of the endpoint's validator refuses first. So a configuration meets `ring + batch <= reserve < receive count`: the right half is refused here, ahead of any native step, and the left half at the start's driver stage, behind the ordered release of what the start acquired.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use super::super::bringup::DataplaneConfig;
use super::super::dma::DmaPolicy;
use super::super::ena::holds_frame;
use super::super::mempool::mbuf_room;
use super::lock::WAITER_BYTES;
use crate::net::driver::table::{RECORD_BYTES, Table};
use crate::net::driver::{INVALIDATED_INBOX, Limits};
use crate::net::{
    CONFIRM_REPEATS, ClientConfig, ClientRequest, EndpointConfig, EndpointConfigError,
    FRAGMENT_LEN, FetchLadderError, PacketPoolError, ValidEndpointConfig,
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
    /// Receive buffers the view keeps from data use: at least the port's receive ring plus the client's batch, and below the receive pool's count.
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

/// What one hosted client starts from.
///
/// The completion table's memory is process heap, allocated once at the start: `entries` buffers of `metadata_cap + body_cap` bytes each, every entry at both caps whether or not a request uses it, and for each entry the fixed bytes of its record in the table and of its waiter in the table's lock, at the sizes the build gives them. The start charges the total to its budget of `dataplane.engine_bytes` in one debit, first, ahead of the allocation and of any native step: the buffers' `entries × (metadata_cap + body_cap)` bytes, then the entries' fixed bytes. It refuses a total that cannot be formed as a configuration error that names `entries`, and one that passes the budget as a configuration error that names `dataplane.engine_bytes`, with the bytes needed, the limit and `entries` as the part past it. The budget limits what the runtime charges, not the memory of the process.
#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    pub dataplane: Dataplane,
    /// The `mappings` file of the state directory `kestrike-bind` wrote for this host's network device, as an absolute path. The start holds that directory's lock while the dataplane is up.
    pub mappings: PathBuf,
    /// The principal the runtime authenticates as, with its key and the key's epoch.
    pub principal: u32,
    pub key: [u8; 32],
    pub key_epoch: u32,
    /// The engine's client configuration, one for every peer in the dataplane's order. This runtime serves one owner endpoint, so one peer and one client.
    pub clients: Vec<ClientConfig>,
    /// Requests the handle holds at once: the entries of the completion table, and of the driver's.
    pub entries: u32,
    /// The caps every get asks with and every put's lengths stay within; each entry owns one buffer of both.
    pub metadata_cap: u32,
    pub body_cap: u32,
    /// The longest the polling thread sleeps between two turns while it holds no request, in microseconds: the period at which an idle runtime services its device. Zero polls without sleeping.
    pub idle_sleep_us: u64,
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
            .field("entries", &self.entries)
            .field("metadata_cap", &self.metadata_cap)
            .field("body_cap", &self.body_cap)
            .field("idle_sleep_us", &self.idle_sleep_us)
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
    /// The mappings path is relative or names no `mappings` file; or, at the start, the lock of its directory could not be taken, the file could not be read, or it records another host's or another boot's devices, as the text says.
    Mappings(String),
    /// The client list does not hold exactly one client: this runtime serves one owner endpoint.
    Clients,
    /// The dataplane's peer list does not hold exactly one peer, the one owner endpoint the runtime's one client serves.
    Peers,
    /// The client authenticates as another principal than the runtime's.
    Principal,
    /// The client's batch is zero, or above the INVALIDATED frames the engine keeps between two turns, the most the request driver's build takes for a batch. The driver's own build refuses the upper bound too, behind the bring-up's stages; this refusal comes ahead of any native step, from the driver's own constant.
    Batch,
    /// The engine's endpoint validator refused the shape the client and the dataplane give: the client's slot cap as the request slots, the client's batch, and the dataplane's pools and reserve.
    Endpoint(EndpointConfigError),
    /// The engine's check of the client's fetch ladder refused the retry time or the resend count as under its low end. The engine's client takes any ladder, so the refusal is made here, ahead of any native step.
    FetchLadder(FetchLadderError),
    /// The client's bootstrap resends do not exceed the engine's CONFIRM repeats, so a handshake that an owner's restart interrupted could never start afresh.
    BootstrapAttempts,
    /// The arena holds no `ReadResponse` buffer a put can send from: no buffer of that kind, or buffers shorter than one fragment. A hosted client puts, and its uploads leave from source slots of that pool: one slot for each of its buffers, up to the 65,536 a frame's slot index names. The engine itself admits a client with no source slot, which can only read.
    Sources,
    /// A packet pool's buffers have a room the native code refuses behind the reservation: their stride has no packet layout, the data room of that layout with the native headroom passes the room an mbuf holds, or, for the receive kind, the room holds no frame of the port's MTU. The native pool and the port's start refuse the same strides at their own stages; this refusal comes ahead of any native step, from their own predicates.
    PacketRoom(PoolKind),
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
            Self::Mappings(_) => "mappings",
            Self::Clients => "clients",
            Self::Peers => "dataplane.peers",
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
            Self::Endpoint(_) => "clients.caps",
            Self::FetchLadder(FetchLadderError::RetryUs { .. }) => "clients.fetch.retry_us",
            Self::FetchLadder(FetchLadderError::Attempts { .. }) => "clients.fetch.attempts",
            Self::BootstrapAttempts => "clients.bootstrap_attempts",
            Self::Sources | Self::PacketRoom(_) => "dataplane.pools",
            Self::Entries | Self::EntryBytes(_) => "entries",
            Self::EngineBytes { .. } => "dataplane.engine_bytes",
        }
    }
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
        if !self.mappings.is_absolute() || !crate::soak::names_mappings(&self.mappings) {
            let refusal = format!(
                "{:?} is no absolute path of a `mappings` file",
                self.mappings
            );
            return Err(ConfigError::Mappings(refusal));
        }
        let [client] = self.clients[..] else {
            return Err(ConfigError::Clients);
        };
        if self.dataplane.peers.len() != 1 {
            return Err(ConfigError::Peers);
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
        // CALLED, NOT COPIED: the engine's own check holds the fetch ladder to its low ends, the retry time first.
        (client.fetch.check_ladder()).map_err(ConfigError::FetchLadder)?;
        if client.bootstrap_attempts <= CONFIRM_REPEATS {
            return Err(ConfigError::BootstrapAttempts);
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
