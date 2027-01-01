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
//!   receive reserve, a reserve below the receive ring its caller states
//!   plus the batch, a reserve at or above the receive pool's count, and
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
//!   below `put.puts` times `put.window`. The data cap is the receive
//!   view's [`PacketPool::data_cap`]: the receive pool's count less the
//!   control reserve and less each retired buffer of that pool, and no
//!   less than zero.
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

use std::marker::PhantomData;

use crate::storage::{
    BufferArena, EngineBudget, EngineBudgetExceeded, PacketLayout, Platform, PoolKind,
    ValidatedBufferConfig,
};

use super::datagram::{FRAME_OVERHEAD, MAX_DATAGRAM};
use super::geometry::FRAGMENT_LEN;
use super::packet::{PacketPool, PacketPoolError};
use super::requests::{MAX_REQUEST_SLOTS, RequestTable};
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
    /// Receive buffers the view keeps for control use: at least the stated receive ring plus `batch`, and below the receive pool's count.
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
    /// `reserve` is below `ring + batch`, where `ring` is the receive ring [`EndpointConfig::validate`] was given.
    Ring {
        reserve: u32,
        ring: u32,
        batch: u32,
    },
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
    /// Validation checks the endpoint configuration against `arena` and computes the request table's byte charge for `T`. `ring` counts receive buffers the caller's transport keeps posted. Validation requires `ring + batch <= receive_reserve` and computes the sum in `u64`.
    /// Passing `0` for `ring` reduces the reserve check to `batch <= receive_reserve`.
    ///
    /// # Errors
    ///
    /// The first failing check, in this order: `NoPeers`, `RequestSlots`,
    /// `PeerRequests`, `MissingKind` for each packet kind, `ReceiveRoom`,
    /// `Batch`, `Ring` for a reserve below `ring` plus the batch, `Receive`
    /// for a reserve at or above the receive count, then `Overflow`.
    pub fn validate<T>(
        &self,
        arena: &ValidatedBufferConfig,
        ring: u32,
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
        let private = PacketLayout::private(PoolKind::PacketReceive);
        let receive = PacketLayout::of(stride, private).map_or(0, |layout| layout.data_room);
        if receive < FRAME_OVERHEAD + MAX_DATAGRAM {
            return Err(EndpointConfigError::ReceiveRoom { data_room: receive });
        }
        if self.batch == 0 || self.batch > self.receive_reserve {
            return Err(EndpointConfigError::Batch);
        }
        if u64::from(ring) + u64::from(self.batch) > u64::from(self.receive_reserve) {
            return Err(EndpointConfigError::Ring {
                reserve: self.receive_reserve,
                ring,
                batch: self.batch,
            });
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
    /// Bytes one request table of this configuration costs: what each [`request_table`](Self::request_table) call charges, the one inside [`initialize`](Self::initialize) included.
    pub fn charge(&self) -> usize {
        self.charge
    }

    pub fn request_slots(&self) -> u32 {
        self.config.request_slots
    }

    /// The receive buffers the validated configuration keeps from data use, which validation held below the count of the arena's receive pool. That count less this reserve is the most a view built with it serves to data: the view's data capacity is that figure less the pool's retired buffers, and no less than zero.
    pub fn receive_reserve(&self) -> u32 {
        self.config.receive_reserve
    }

    /// Allocates a request table of the validated slots, peers and peer share after charging [`charge`](Self::charge) bytes to a copy of `budget`, then writes the copy back.
    ///
    /// The table comes from the validated configuration alone, so the call may be repeated. Each call charges, and nothing is returned to `budget` when the table drops: an [`EngineBudget`] has no refund, so a caller that builds again holds budget for each build.
    ///
    /// A table is one part of a client's memory. A client built again over the arena of an earlier [`initialize`](Self::initialize) also takes:
    ///
    /// - that call's receive view, by reference. The arena gives one view of each packet kind at a time, so every build shares it. Each client checks its own fetch boxes against the view's whole data cap, [`PacketPool::data_cap`], which is the receive pool's count less the control reserve and less each retired buffer of that pool, and no less than zero, and its transport's receive ring plus its batch against the view's whole control reserve, so the caller sizes both for the sum over the clients that live together. A transport that posts its receive buffers through the view, and that a closed client handed back, can still hold buffers it posted; a successor over another such transport leaves room for them in the control reserve until they return. A native receive mempool ([`PacketMempool::receive`](crate::native::PacketMempool::receive)) serves the view's kind alone and claims it only while every receive buffer is free, so a native successor keeps the earlier client's mempools and reuses what its close returned. The returned transport, a [`Burst`](crate::native::Burst), borrows its pools and carries its addressing. Where that addressing still fits, the successor takes the `Burst` whole. Otherwise, from a `Burst` that is not [poisoned](crate::native::Burst::poisoned), it takes the port out with [`Burst::into_port`](crate::native::Burst::into_port), which stops the port of a poisoned one, and passes the port and a new [`Wire`](crate::native::Wire) to [`Burst::over`](crate::native::Burst::over) with the same pools; the new `Wire` and the new `Burst` each charge their state to the budget they are given. Only replacing the receive mempool itself needs the earlier mempool's [`release`](crate::native::PacketMempool::release), which takes the device's stop proof and so ends the port's use, and every receive buffer free. Dropping a `PacketMempool` does not end its claim. A refused rebuild returns the transport: [`Client::initialize`](super::Client::initialize) takes it by value, reads its receive ring's size alone and hands it back with the cause in a [`ClientRefusal`](super::ClientRefusal), so the caller still holds the `Burst` and the [`EnaPort`](crate::native::EnaPort) it owns. The caller builds again over it, with a new table, or ends its use: it takes the port out with `Burst::into_port`, stops it for the device's stop proof, `release`s that device's mempools with the proof and then undoes the registration. A port that is dropped instead stops a started device and never returns its lease, so a caller that drops the refusal has no stop proof and can do neither; only a proven stop does either.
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
        let mut staged = *budget;
        staged.charge(self.charge)?;
        let config = &self.config;
        let table = RequestTable::new(config.request_slots, config.peers, config.peer_requests);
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

/// Bytes [`sources`] charges for `count` source slots: the bytes the slots allocate.
pub fn sources_charge(count: u32) -> usize {
    count as usize * size_of::<SourceSlot<'_>>()
}

/// Acquires `count` of `arena`'s `ReadResponse` buffers as source slots after charging [`sources_charge`] of `count` bytes, which are the bytes the slots allocate, to a copy of `budget`, then writes the copy back. Each call charges, and nothing is returned to `budget` when the slots drop. A slot holds its buffer until it drops; the buffer returns to the pool's free stack only after the device's last reference to it.
///
/// # Errors
///
/// The first failing check, in this order: `Count`, `Capacity`, `Budget`, then `Exhausted`, when fewer than `count` `ReadResponse` buffers are free, refused before a buffer leaves the pool, or when the arena refuses an acquire, at the first one before the slots allocate. Each leaves `budget` unchanged and holds no buffer.
pub fn sources<'a, P: Platform>(
    arena: &'a BufferArena<P>,
    count: u32,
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
        .charge(sources_charge(count))
        .map_err(SourcesError::Budget)?;
    // A pool known to be short refuses before a buffer leaves it.
    if arena.pools().pool(PoolKind::ReadResponse).free_count() < count {
        return Err(SourcesError::Exhausted);
    }
    let mut slots = Vec::new();
    for at in 0..count {
        // The arena can still refuse an acquire behind the count; a refusal at the first one stands before the vector allocates. Slots built ahead of a later refusal drop with the vector and release their buffers.
        let buffer = arena
            .acquire(PoolKind::ReadResponse)
            .map_err(|_| SourcesError::Exhausted)?;
        if at == 0 {
            // A capacity of exactly `count` holds the build to the charged bytes, and the boxed slice takes the vector's allocation as it stands.
            slots.reserve_exact(count as usize);
        }
        slots.push(SourceSlot::new(buffer));
    }
    let slots = slots.into_boxed_slice();
    *budget = staged;
    Ok(slots)
}
