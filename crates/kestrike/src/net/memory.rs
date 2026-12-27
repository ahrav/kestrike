//! One endpoint's fixed memory: its receive packet pool, a view over the
//! arena's `PacketReceive` kind, and its request table, validated together;
//! each request table is charged when it is built.
//!
//! Invariants owned by this module:
//!
//! - The arena already maps and charges the packet backing, its alignment
//!   padding, the pool records and the device reference counts; this
//!   module's constructors charge only what they allocate themselves, the
//!   request tables and the source slots of [`sources`], and a client's or
//!   an owner's initialization charges its own state. To the engine
//!   budget the native transport charges the boxed ops state of each
//!   [`PacketMempool`](crate::native::PacketMempool), with the descriptor
//!   stack, out flags and descriptor memory of the payload descriptor
//!   pool, in its constructor; the source table and header templates of a
//!   [`Wire`](crate::native::Wire) in
//!   [`Wire::new`](crate::native::Wire::new); and the translations, routes
//!   and batch arrays of a [`Burst`](crate::native::Burst) in
//!   [`Burst::over`](crate::native::Burst::over). So each of these bytes
//!   is charged by the one that allocates it. From the host's hugepage
//!   reservation under
//!   [`EnvConfig::hugepage_dir`](crate::native::EnvConfig::hugepage_dir),
//!   outside the engine budget, DPDK allocates each mempool's native pool
//!   structure and the host-side queue allocations of an
//!   [`EnaPort`](crate::native::EnaPort) when it starts. The transmit
//!   submission ring is not one of them: under the low-latency placement
//!   an `EnaPort` requires, that ring lives in the device's memory, and
//!   the host allocates its bookkeeping, its bounce buffers and a header
//!   staging buffer.
//!   [`crate::native`] states the accounts.
//! - [`EndpointConfig::validate`] checks the configuration against the
//!   arena's configuration. It refuses a configuration with no peers,
//!   request slots that are zero or above [`MAX_REQUEST_SLOTS`], a peer
//!   share that is zero or that, taken once for each peer, exceeds the
//!   slots, an arena without both packet kinds, a receive data room
//!   shorter than one whole frame, a batch that is zero or above the
//!   receive reserve, a reserve at or above the receive pool's count, and
//!   a request table whose bytes overflow `usize`. It takes the peers'
//!   shares as a `u16` times a `u32` in `u64`, which holds every such
//!   product. The charge it computes is the bytes of one request table,
//!   from [`RequestTable::metadata_bytes`]: the slots times one slot's
//!   bytes under `checked_mul`, added under `checked_add` to the peer
//!   count times the size of one peer's counts, a product the count's
//!   `u16` range and that fixed size bound. Each role's start checks the
//!   receive pool it is given:
//!   [`Client::initialize`](super::Client::initialize) refuses with
//!   [`ClientError::Pool`](super::ClientError::Pool) a control reserve
//!   below its transport's receive ring plus its batch, a data cap below
//!   its fetch boxes, or a data room below [`MAX_DATAGRAM`], and
//!   [`Owner::start`](super::Owner::start) refuses with
//!   [`OwnerError::Batch`](super::OwnerError::Batch) a batch below two or
//!   a control reserve below its transport's receive ring plus its batch,
//!   and with [`OwnerError::Puts`](super::OwnerError::Puts) a data cap
//!   below `put.puts` times `put.window`.
//! - [`ValidEndpointConfig::request_table`] is the module's one body that
//!   charges and allocates a request table, and
//!   [`ValidEndpointConfig::initialize`] takes its table from it. A build
//!   charges exactly [`ValidEndpointConfig::charge`] to a copy of the
//!   caller's [`EngineBudget`] before it allocates, and writes the copy back
//!   only after every allocation, so a refusal leaves the caller's budget,
//!   and its configuration, unchanged.
//! - Every table is charged when it is built, and nothing is returned when
//!   it drops: an [`EngineBudget`] has no refund, so a caller that builds a
//!   table again holds budget for each build.
//! - The receive pool's control reserve covers a whole batch, so while no
//!   control lease or posting from an earlier batch holds them, a receive
//!   finds its buffers even when data leases hold every buffer data may take.
//! - Peer shares sum within the request slots, so one peer's requests never
//!   take a slot another peer's share needs; table pressure then means
//!   retired slots.

use std::collections::TryReserveError;
use std::marker::PhantomData;

use crate::storage::{
    BufferArena, EngineBudget, EngineBudgetExceeded, PacketLayout, Platform, PoolKind,
    ValidatedBufferConfig,
};

use super::datagram::{FRAME_OVERHEAD, MAX_DATAGRAM};
use super::geometry::FRAGMENT_LEN;
use super::packet::{PacketPool, PacketPoolError};
use super::requests::{MAX_REQUEST_SLOTS, RequestRoom, RequestTable};
use super::upload::SourceSlot;

/// The fixed memory of one endpoint, of either role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointConfig {
    /// Configured peers; at least one.
    pub peers: u16,
    /// Request slots in total, at most [`MAX_REQUEST_SLOTS`].
    pub request_slots: u32,
    /// Live requests one peer may hold, active and draining together; at most `request_slots`.
    pub peer_requests: u32,
    /// Receive buffers data use can never take; at least `batch`, below the receive pool's count.
    pub receive_reserve: u32,
    /// Datagrams one receive or send call handles.
    pub batch: u32,
}

/// Why a configuration was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointConfigError {
    NoPeers,
    /// `request_slots` is zero or above [`MAX_REQUEST_SLOTS`].
    RequestSlots,
    /// `peer_requests` is zero, or `peers * peer_requests` exceeds `request_slots`.
    PeerRequests,
    /// The arena holds no pool of this packet kind.
    MissingKind(PoolKind),
    /// A receive buffer's data room is shorter than one frame of [`MAX_DATAGRAM`] bytes after [`FRAME_OVERHEAD`].
    ReceiveRoom {
        data_room: usize,
    },
    /// The batch is zero or above the receive reserve.
    Batch,
    Receive(PacketPoolError),
    /// The total charge overflows `usize`.
    Overflow,
}

/// A configuration that passed every check for request state `T` against one arena configuration, with the exact bytes each request table it builds charges.
///
/// Its traits do not depend on `T`, which only names the table it initializes.
pub struct ValidEndpointConfig<T> {
    config: EndpointConfig,
    /// The arena configuration the checks ran against; [`initialize`](Self::initialize) accepts an arena of this configuration alone.
    arena: ValidatedBufferConfig,
    charge: usize,
    state: PhantomData<fn() -> T>,
}

/// One endpoint's receive pool and request table, built together.
///
/// The fields are public so an endpoint can own the table while the pool and
/// the arena outlive it in the caller's frame, which lets packet leases
/// outlive the endpoint's polling and close.
pub struct EndpointMemory<'a, T> {
    /// The configuration these parts were validated for.
    pub config: EndpointConfig,
    pub receive: PacketPool<'a>,
    pub requests: RequestTable<T>,
}

impl EndpointConfig {
    /// Checks the shape against `arena` and computes the charge of a table holding `T` request state.
    ///
    /// # Errors
    ///
    /// The first failing check, in this order: `NoPeers`, `RequestSlots`,
    /// `PeerRequests`, `MissingKind` for each packet kind, `ReceiveRoom`,
    /// `Batch`, `Receive` for a reserve not below the receive count,
    /// then `Overflow`.
    pub fn validate<T>(
        &self,
        arena: &ValidatedBufferConfig,
    ) -> Result<ValidEndpointConfig<T>, EndpointConfigError> {
        if self.peers == 0 {
            return Err(EndpointConfigError::NoPeers);
        }
        if self.request_slots == 0 || self.request_slots > MAX_REQUEST_SLOTS {
            return Err(EndpointConfigError::RequestSlots);
        }
        let shares = u64::from(self.peers) * u64::from(self.peer_requests);
        if self.peer_requests == 0 || shares > u64::from(self.request_slots) {
            return Err(EndpointConfigError::PeerRequests);
        }
        if let Some(kind) = PoolKind::PACKET
            .into_iter()
            .find(|kind| arena.pool(*kind).count == 0)
        {
            return Err(EndpointConfigError::MissingKind(kind));
        }
        let stride = arena.pool(PoolKind::PacketReceive).buffer_len as usize;
        let receive = PacketLayout::of(stride).map_or(0, |layout| layout.data_room);
        if receive < FRAME_OVERHEAD + MAX_DATAGRAM {
            return Err(EndpointConfigError::ReceiveRoom { data_room: receive });
        }
        if self.batch == 0 || self.batch > self.receive_reserve {
            return Err(EndpointConfigError::Batch);
        }
        if self.receive_reserve >= arena.pool(PoolKind::PacketReceive).count {
            return Err(EndpointConfigError::Receive(PacketPoolError::Reserve));
        }
        let charge = RequestTable::<T>::metadata_bytes(self.request_slots, self.peers)
            .ok_or(EndpointConfigError::Overflow)?;
        Ok(ValidEndpointConfig {
            config: *self,
            arena: *arena,
            charge,
            state: PhantomData,
        })
    }
}

impl<T> Clone for ValidEndpointConfig<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ValidEndpointConfig<T> {}

impl<T> PartialEq for ValidEndpointConfig<T> {
    fn eq(&self, other: &Self) -> bool {
        (self.config, self.arena, self.charge) == (other.config, other.arena, other.charge)
    }
}

impl<T> Eq for ValidEndpointConfig<T> {}

impl<T> std::fmt::Debug for ValidEndpointConfig<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ValidEndpointConfig")
            .field("config", &self.config)
            .field("charge", &self.charge)
            .finish()
    }
}

impl<T> ValidEndpointConfig<T> {
    /// The configuration the checks passed: its request slots, its peers and each peer's share.
    pub fn config(&self) -> &EndpointConfig {
        &self.config
    }

    /// Bytes one request table of this configuration costs: what each [`request_table`](Self::request_table) call charges, the one inside [`initialize`](Self::initialize) included.
    pub fn charge(&self) -> usize {
        self.charge
    }

    /// Allocates a request table of the validated slots, peers and peer share after charging [`charge`](Self::charge) bytes to a copy of `budget`, then writes the copy back.
    ///
    /// The table comes from the validated configuration alone, so the call may be repeated. Each call charges, and nothing is returned to `budget` when the table drops: an [`EngineBudget`] has no refund, so a caller that builds again holds budget for each build.
    ///
    /// A table is one part of a client's memory. A client built again over the arena of an earlier [`initialize`](Self::initialize) also takes:
    ///
    /// - that call's receive view, by reference. The arena gives one view of each packet kind at a time, so every build shares it. Each client checks its own fetch boxes against the view's whole data cap, and its transport's receive ring plus its batch against the view's whole control reserve, so the caller sizes both for the sum over the clients that live together. A transport that posts its receive buffers through the view, and that a closed client handed back, can still hold buffers it posted; a successor over another such transport leaves room for them in the control reserve until they return. A native receive mempool ([`PacketMempool::receive`](crate::native::PacketMempool::receive)) serves the view's kind alone and claims it only while every receive buffer is free, so a native successor keeps the earlier client's mempools and reuses what its close returned. The returned transport, a [`Burst`](crate::native::Burst), borrows its pools and carries its addressing. Where that addressing still fits, the successor takes the `Burst` whole. Otherwise, from a `Burst` that is not [poisoned](crate::native::Burst::poisoned), it takes the port out with [`Burst::into_port`](crate::native::Burst::into_port), which stops the port of a poisoned one, and passes the port and a new [`Wire`](crate::native::Wire) to [`Burst::over`](crate::native::Burst::over) with the same pools; the new `Wire` and the new `Burst` each charge their state to the budget they are given. Only replacing the receive mempool itself needs the earlier mempool's [`release`](crate::native::PacketMempool::release), which takes the device's stop proof and so ends the port's use, and every receive buffer free. Dropping a `PacketMempool` does not end its claim. A refused rebuild returns the transport: [`Client::initialize`](super::Client::initialize) takes it by value, reads its receive ring's size alone and hands it back with the cause in a [`ClientRefusal`](super::ClientRefusal), so the caller still holds the `Burst` and the [`EnaPort`](crate::native::EnaPort) it owns. The caller builds again over it, with a new table, or ends its use: it takes the port out with `Burst::into_port`, stops it for the device's stop proof, `release`s that device's mempools with the proof and then undoes the registration. A port that is dropped instead stops a started device and never returns its lease, so a caller that drops the refusal has no stop proof and can do neither; only a proven stop does either.
    /// - a release board ([`Releases`](super::Releases)) of at least the table's slots. A board serves one live client at a time and passes to a successor once the earlier client is closed and dropped. On the earlier client's board, the fragment leases the application still holds from it stay counted against the successor's fetch boxes until they drop; for a client on another board, the caller leaves room for them in the view's data cap.
    /// - source slots of its own for the PUT data it streams, from [`sources`], which charges them to the budget it is given; a client that streams none takes an empty slice.
    /// - the application's one [`ShardRoutes`](super::ShardRoutes) table, which all its clients share.
    ///
    /// Every table starts its slots' generations anew, so a [`RequestId`](super::RequestId) of an earlier build can name another request of a later one: the caller discards a closed client's ids with it.
    ///
    /// Code outside `net` builds a client's table through this method:
    ///
    /// ```
    /// use kestrike::net::{ClientRequest, RequestTable, ValidEndpointConfig};
    /// use kestrike::storage::{EngineBudget, EngineBudgetExceeded};
    ///
    /// fn rebuild(
    ///     valid: &ValidEndpointConfig<ClientRequest>,
    ///     budget: &mut EngineBudget,
    /// ) -> Result<RequestTable<ClientRequest>, EngineBudgetExceeded> {
    ///     valid.request_table(budget)
    /// }
    /// ```
    ///
    /// The raw constructors stay inside `net`, so code outside it builds no table without its charge:
    ///
    /// ```compile_fail,E0624
    /// use kestrike::net::{ClientRequest, RequestTable};
    ///
    /// let uncharged = RequestTable::<ClientRequest>::new(4, 1, 4);
    /// ```
    ///
    /// ```compile_fail,E0624
    /// use kestrike::net::{ClientRequest, RequestTable};
    ///
    /// let uncharged = RequestTable::<ClientRequest>::with_generation_limit(4, 1, 4, 1);
    /// ```
    ///
    /// # Errors
    ///
    /// `EngineBudgetExceeded` when the charge does not fit; `budget` is unchanged and nothing is allocated.
    pub fn request_table(
        &self,
        budget: &mut EngineBudget,
    ) -> Result<RequestTable<T>, EngineBudgetExceeded> {
        self.charged(budget, |config| {
            RequestTable::new(config.request_slots, config.peers, config.peer_requests)
        })
    }

    /// Room for the table [`request_table`](Self::request_table) builds: three reservations, which together ask the allocator for the bytes that table charges. The room charges no budget. A caller that must not meet the allocator's refusal where it builds the table reserves this first and builds with [`request_table_over`](Self::request_table_over).
    ///
    /// # Errors
    ///
    /// The allocator's refusal of one of the three, with nothing kept.
    pub fn request_room(&self) -> Result<RequestRoom<T>, TryReserveError> {
        RequestRoom::reserve(self.config.request_slots, self.config.peers)
    }

    /// Whether `room` was reserved for this configuration's table, by [`request_room`](Self::request_room) of it or of a configuration of the same request slots and peers.
    pub fn rooms(&self, room: &RequestRoom<T>) -> bool {
        room.holds(self.config.request_slots, self.config.peers)
    }

    /// The table [`request_table`](Self::request_table) builds, with the same charge, filled into `room`, so the build allocates nothing. `room` is one this configuration [`rooms`](Self::rooms): the table has the slots and the peers the room was reserved for.
    ///
    /// # Errors
    ///
    /// `EngineBudgetExceeded` when the charge does not fit; `budget` is unchanged and nothing is filled.
    pub fn request_table_over(
        &self,
        room: RequestRoom<T>,
        budget: &mut EngineBudget,
    ) -> Result<RequestTable<T>, EngineBudgetExceeded> {
        debug_assert!(self.rooms(&room), "the room of another configuration");
        self.charged(budget, |config| {
            RequestTable::filling(room, config.peer_requests)
        })
    }

    /// The one body of both entries: the table's charge to a copy of `budget`, then the table `build` gives, which is called behind the charge alone, then the copy written back.
    fn charged(
        &self,
        budget: &mut EngineBudget,
        build: impl FnOnce(&EndpointConfig) -> RequestTable<T>,
    ) -> Result<RequestTable<T>, EngineBudgetExceeded> {
        let mut staged = *budget;
        staged.charge(self.charge)?;
        let table = build(&self.config);
        *budget = staged;
        Ok(table)
    }

    /// Builds the receive pool over `arena`, whose configuration must equal
    /// the one this configuration was validated against, and takes the
    /// request table from [`request_table`](Self::request_table), which
    /// charges `budget`, once the receive view stands.
    ///
    /// The charge is checked ahead of the view, so a budget that cannot hold
    /// it is refused first. The receive view is the arena's one view of its
    /// kind: a call while any view of that kind lives, an earlier call's or
    /// one taken with [`PacketPool::new`], panics on the refusal `InUse`,
    /// with `budget` unchanged and no table built. A later build shares the
    /// view and takes its table from
    /// [`request_table`](Self::request_table).
    ///
    /// # Errors
    ///
    /// `EngineBudgetExceeded` when the charge does not fit; `budget` is unchanged and nothing is allocated.
    ///
    /// # Panics
    ///
    /// When `arena.config()` differs from the configuration validated against, or [`PacketPool::new`] refuses the receive view.
    pub fn initialize<'a, P: Platform>(
        &self,
        arena: &'a BufferArena<P>,
        budget: &mut EngineBudget,
    ) -> Result<EndpointMemory<'a, T>, EngineBudgetExceeded> {
        assert_eq!(
            *arena.config(),
            self.arena,
            "an endpoint initializes over the arena its configuration was validated against"
        );
        // The refusal of the charge stands ahead of the view; the copy is dropped, and `request_table` charges `budget`.
        let mut fits = *budget;
        fits.charge(self.charge)?;
        let config = &self.config;
        let receive = PacketPool::new(arena, PoolKind::PacketReceive, config.receive_reserve)
            .expect("the validated arena's receive pool, viewed once");
        let requests = self.request_table(budget)?;
        Ok(EndpointMemory {
            config: *config,
            receive,
            requests,
        })
    }
}

/// Why [`sources`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourcesError {
    /// `count` exceeds the arena's `ReadResponse` buffers or 65,536.
    Count,
    /// A `ReadResponse` buffer is shorter than one fragment, for a `count` above zero.
    Capacity,
    /// Fewer than `count` `ReadResponse` buffers are free, or the arena refuses an acquire.
    Exhausted,
    Budget(EngineBudgetExceeded),
}

/// Acquires `count` of `arena`'s `ReadResponse` buffers as source slots after charging `count * size_of::<SourceSlot>()` bytes, which are the bytes the slots allocate, to a copy of `budget`, then writes the copy back. Each call charges, and nothing is returned to `budget` when the slots drop. A slot holds its buffer until it drops; the buffer returns to the pool's free stack only after the device's last reference to it. The slots' one block is allocated at the first acquire, and the process ends where the allocator refuses it; [`source_room`] and [`sources_over`] are the same slots in two steps, for a caller that must be handed the refusal.
///
/// # Errors
///
/// The first failing check, in this order: `Count`, `Capacity`, `Budget`, then `Exhausted`, when fewer than `count` `ReadResponse` buffers are free, refused before a buffer leaves the pool, or when the arena refuses an acquire, at the first one before the slots allocate. Each leaves `budget` unchanged and holds no buffer.
pub fn sources<'a, P: Platform>(
    arena: &'a BufferArena<P>,
    count: u32,
    budget: &mut EngineBudget,
) -> Result<Box<[SourceSlot<'a>]>, SourcesError> {
    acquired(arena, count, Vec::new(), budget)
}

/// The room of a list of source slots, reserved ahead of the slots and holding none: what [`source_room`] gives and [`sources_over`] fills. A source slot borrows its arena, so the thread that will hold the arena reserves the room, and the room does not cross to another thread.
pub struct SourcesRoom {
    slots: Vec<SourceSlot<'static>>,
    /// The source slots the room was reserved for.
    count: u32,
}

/// Room for `count` source slots: one reservation, of exactly `count * size_of::<SourceSlot>()` bytes, the bytes [`sources`] charges. The room charges no budget and takes no buffer.
///
/// # Errors
///
/// The allocator's refusal, with nothing kept.
pub fn source_room(count: u32) -> Result<SourcesRoom, TryReserveError> {
    let mut slots = Vec::new();
    slots.try_reserve_exact(count as usize)?;
    Ok(SourcesRoom { slots, count })
}

/// The source slots [`sources`] builds for the count `room` was reserved for, with the same checks and the same charge, filled into that room, so the build allocates nothing.
///
/// # Errors
///
/// As [`sources`], each with `budget` unchanged, no buffer held and the room dropped.
pub fn sources_over<'a, P: Platform>(
    arena: &'a BufferArena<P>,
    room: SourcesRoom,
    budget: &mut EngineBudget,
) -> Result<Box<[SourceSlot<'a>]>, SourcesError> {
    let SourcesRoom { slots, count } = room;
    acquired(arena, count, slots, budget)
}

/// The one body of [`sources`] and [`sources_over`]: the checks, the charge and the acquires of `count` source slots, pushed into `slots`, which holds none: an empty vector, whose block the first acquire allocates, or the room of exactly `count`, which is filled as it stands.
fn acquired<'a, P: Platform>(
    arena: &'a BufferArena<P>,
    count: u32,
    mut slots: Vec<SourceSlot<'a>>,
    budget: &mut EngineBudget,
) -> Result<Box<[SourceSlot<'a>]>, SourcesError> {
    let spec = arena.config().pool(PoolKind::ReadResponse);
    if count > spec.count || count > u32::from(u16::MAX) + 1 {
        return Err(SourcesError::Count);
    }
    if count > 0 && spec.buffer_len < FRAGMENT_LEN {
        return Err(SourcesError::Capacity);
    }
    let mut staged = *budget;
    staged
        .charge(count as usize * size_of::<SourceSlot<'a>>())
        .map_err(SourcesError::Budget)?;
    // A pool known to be short refuses before a buffer leaves it.
    if arena.pools().pool(PoolKind::ReadResponse).free_count() < count {
        return Err(SourcesError::Exhausted);
    }
    for at in 0..count {
        // The arena can still refuse an acquire behind the count; a refusal at the first one stands before the vector allocates. Slots built ahead of a later refusal drop with the vector and release their buffers.
        let buffer = arena
            .acquire(PoolKind::ReadResponse)
            .map_err(|_| SourcesError::Exhausted)?;
        if at == 0 {
            // A capacity of exactly `count` holds the build to the charged bytes, and the boxed slice takes the vector's allocation as it stands. Over a room of `count` the call reserves nothing.
            slots.reserve_exact(count as usize);
        }
        slots.push(SourceSlot::new(buffer));
    }
    let slots = slots.into_boxed_slice();
    *budget = staged;
    Ok(slots)
}
