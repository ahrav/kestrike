//! What a request driver is built from: its configuration, the memory its clients take, the key functions of the closed set, and the refusals of a build.
//!
//! Invariants owned by this module:
//!
//! - ONE ORDER OF SLOTS: [`slots_stand`] holds a slot list to one form. Every slot holds an endpoint, every endpoint stands in exactly one slot, and the declared shard numbers rise strictly in slot order, so no number repeats and two configurations of one shard set list their slots in one order. Nothing is sorted. A zero is no shard number: [`Shard`] holds none.
//! - THE KEY FUNCTION READS BYTE 0: [`key_number`] maps a key to a slot by the slot count alone, from the key's first byte, as its text states, so it names at most 256 slots.
//! - A JUMP MOVES A KEY TO THE NEW SLOT ALONE: [`key_jump`] maps a key to a slot by the slot count alone, from a word of all 32 bytes that every process derives alike. Under one more slot a key keeps its slot or takes the new last one, and under one fewer only the keys of the last slot move; over keys whose words are uniform a key takes the new slot of `n + 1` with chance about `1 / (n + 1)`, so each slot of any count holds about an equal share. The function visits at most `slots` candidates and allocates nothing.

use std::sync::Arc;

use crate::index::word_under;
use crate::net::client::route::ShardRoutes;
use crate::net::client::{ClientConfig, ClientError};
use crate::net::client_namespace::ClientRequest;
use crate::net::datagram::MAX_PEERS;
use crate::net::fetch::Releases;
use crate::net::memory::ValidEndpointConfig;
use crate::net::ownership::Shard;
use crate::net::packet::PacketPool;
use crate::net::upload::SourceSlot;
use crate::storage::EngineBudgetExceeded;

use super::Limits;
use super::policy::SessionPolicy;
#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};

/// Maps a key to a slot index by the slot count alone; an index at or above the count names no slot. A service gives every client of one shard set the same function beside the same slot order and count; nothing on the wire checks any of the three.
pub type KeyFunction = fn(key: &[u8; 32], slots: u32) -> u32;

/// The base the cluster simulation profiles add to a key's number to form the first byte of its 32-byte key: their fixture builds key number `k` as the key whose byte 0 is `100 + k` (`KEY_BASE` and `key_bytes` of `net/world_tests/cluster.rs`, over `key` of `net/owner_tests.rs`).
pub const KEY_NUMBER_BASE: u8 = 100;

/// The first key function of the closed set: the cluster profiles' key number modulo the slot count. The key's number is its byte 0 less [`KEY_NUMBER_BASE`], wrapping within a byte; bytes 1 through 31 are not read. So a key whose first byte is 100 goes to slot 0, and one whose first byte is 99 has the number 255. A key's number is below 256, so the function names at most 256 slots: of a longer list it gives no key a slot at or above 256, and under a count that does not divide 256 the lower slots take one more first byte each. With no slot the function returns 0, which names none.
pub fn key_number(key: &[u8; 32], slots: u32) -> u32 {
    let first = key[0];
    // A negative control's planted defect: the key is read from its other end.
    #[cfg(test)]
    let first = if planted(Plant::KeyReadBackwards) {
        key[31]
    } else {
        first
    };
    u32::from(first.wrapping_sub(KEY_NUMBER_BASE))
        .checked_rem(slots)
        .unwrap_or(0)
}

/// The key pair of [`key_jump`]'s word: the word is SipHash-1-3 of the key's 32 bytes under this pair, so it is a function of the key alone and the same in every client.
const JUMP_PAIR: (u64, u64) = (0, 0);

/// The multiplier of [`key_jump`]'s generator, a linear congruential generator modulo 2^64 with the increment 1.
const JUMP_MULTIPLIER: u64 = 2_862_933_555_777_941_757;

/// The second key function of the closed set: a jump over the slot counts (Lamping and Veach, *A Fast, Minimal Memory, Consistent Hash Algorithm*, 2014), with its quotient taken in integers. It is a sample of one slot kept over the growing list: the slot a key holds under `n` slots is the last candidate below `n` of a rising sequence that the key alone decides, and the candidate behind `b` is `((b + 1) × 2^31) / r` rounded down, where `r` in `1..=2^31` is one more than the high 31 bits of the generator's next word. So a key's slot under `n + 1` slots is its slot under `n` or the new slot `n`, which it takes with chance about `1 / (n + 1)` over uniform words, and no key moves between two slots that both lists hold. A candidate lies above the one before it, so the loop visits at most `slots` of them, and `1 + 1/2 + ... + 1/slots` on average, near the natural logarithm of `slots`. The word reads all 32 bytes, so keys that share a prefix spread as others do. With no slot the function returns 0, which names none.
pub fn key_jump(key: &[u8; 32], slots: u32) -> u32 {
    let (k0, k1) = JUMP_PAIR;
    jump(word_under(k0, k1, key), slots)
}

/// The slot of [`key_jump`] for a key whose word is `word`: the last candidate below `slots`, or 0 with no slot.
pub(crate) fn jump(mut word: u64, slots: u32) -> u32 {
    let (mut slot, mut candidate) = (0u64, 0u64);
    while candidate < u64::from(slots) {
        slot = candidate;
        word = word.wrapping_mul(JUMP_MULTIPLIER).wrapping_add(1);
        // `slot` is below a `u32` count, so the shifted product stays below 2^63.
        candidate = ((slot + 1) << 31) / ((word >> 33) + 1);
    }
    slot as u32
}

/// One slot: a shard and the endpoints that may serve it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot<'c> {
    /// The shard number the configuration declares for the slot. It serves the READY check alone: an endpoint of the slot whose activating READY names another shard is offered no request. It never places a key.
    pub shard: Shard,
    /// Every endpoint that may be designated for the shard, the owner and its standbys, each by its index among the driver's clients.
    pub endpoints: &'c [u32],
}

/// A driver's engine clients, its table and its routing.
#[derive(Debug, Clone, Copy)]
pub struct DriverConfig<'c> {
    /// The engine client of each endpoint, in endpoint order: client `i` serves the transport's peer `i`. A build refuses a `batch` above 64, the INVALIDATED frames the engine keeps between two turns, with [`DriverError::Batch`].
    pub clients: &'c [ClientConfig],
    /// Operations the table holds at once; at least one.
    pub entries: u32,
    pub limits: Limits,
    /// The slots in configuration order, which with their count is what the key function maps a key by. [`slots_stand`] states the form a build holds them to.
    pub slots: &'c [Slot<'c>],
    pub key_function: KeyFunction,
    /// When the driver opens a session with an endpoint again.
    pub policy: SessionPolicy,
}

/// Whether `slots` is a slot list over `endpoints` endpoints: at least one slot, no slot without an endpoint, every endpoint index below `endpoints` in exactly one slot, and declared shard numbers that rise strictly in slot order. A count other than the count of the slots' entries is no such list and is refused ahead of the check's one allocation, so the check allocates no more than its list names, whatever count it is handed.
#[must_use = "an unread check refuses nothing"]
pub fn slots_stand(slots: &[Slot<'_>], endpoints: usize) -> bool {
    let entries = |sum: usize, slot: &Slot<'_>| sum.saturating_add(slot.endpoints.len());
    if slots.iter().fold(0, entries) != endpoints {
        return false;
    }
    let mut listed = vec![false; endpoints];
    let once = |&endpoint: &u32| {
        (listed.get_mut(endpoint as usize)).is_some_and(|listed| !std::mem::replace(listed, true))
    };
    let filled = slots.iter().all(|slot| !slot.endpoints.is_empty());
    let each_once = slots.iter().flat_map(|slot| slot.endpoints).all(once);
    let rising = slots.windows(2).all(|pair| pair[0].shard < pair[1].shard);
    !slots.is_empty() && filled && each_once && rising && listed.iter().all(|&listed| listed)
}

/// Whether the fetch boxes of `clients` together stay within `data_cap`, the data capacity of the one receive view they share. Each engine client holds its own boxes to the whole capacity; the sum is the driver's to hold.
#[must_use = "an unread check refuses nothing"]
pub fn boxes_fit(clients: &[ClientConfig], data_cap: u32) -> bool {
    let boxes = |client: &ClientConfig| u64::from(client.fetch.boxes);
    // A negative control's planted defect: each client's boxes are held to the capacity alone.
    #[cfg(test)]
    if planted(Plant::BoxesUnsummed) {
        return clients
            .iter()
            .all(|client| boxes(client) <= u64::from(data_cap));
    }
    clients.iter().map(boxes).sum::<u64>() <= u64::from(data_cap)
}

/// The routes a driver of `slots` slots and `endpoints` endpoints asks of its shard route table: a place for each declared shard, which the build holds as its last refusal, ahead of its first turn, and one spare place for each endpoint. The engine client merges an activating READY and an authenticated ownership frame into the table under the shard each names before the router can refuse it, and a route keeps its place for the table's life: the spare places go to the first undeclared shards that reach the table, the table refuses the frames of each further one, and a declared shard keeps its place whatever the endpoints announce.
pub fn routes_needed(slots: usize, endpoints: usize) -> usize {
    slots.saturating_add(endpoints)
}

/// What one endpoint's engine client borrows or takes for itself.
pub struct PeerMemory<'m> {
    /// The endpoint's release board, which serves this client alone.
    pub releases: &'m Releases,
    /// The source slots the endpoint's uploads leave from.
    pub sources: Box<[SourceSlot<'m>]>,
}

/// The memory a driver's clients borrow or take: the parts of a [`ClientMemory`](crate::net::ClientMemory) for each endpoint, with each client's request table built from `endpoint` and charged to the driver's budget.
pub struct DriverMemory<'m> {
    /// The one receive view, which every client shares through the driver's hub.
    pub receive: &'m PacketPool<'m>,
    /// The shape each client's request table is built from.
    pub endpoint: ValidEndpointConfig<ClientRequest>,
    /// One for each endpoint, in endpoint order.
    pub peers: Vec<PeerMemory<'m>>,
    /// The shard routes every client shares, of at least [`routes_needed`] routes, in which the build holds a place for each slot's declared shard.
    pub routes: Arc<ShardRoutes>,
}

/// Why a driver could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverError {
    /// The table would hold no operation.
    Entries,
    /// There is no client, there are more than a peer index names, or the memory holds another count of boards and sources than there are clients.
    Clients,
    /// The slots are not a slot list over the clients, as [`slots_stand`] judges them.
    Slots,
    /// A client's batch is above the INVALIDATED frames the engine keeps between two turns: one receive could bring more acknowledgments than the engine holds for the turn's one read of them, and the engine drops the rest.
    Batch,
    /// `policy.backoff_ceiling_us` lies below a client's opening time `(bootstrap_attempts + 1) × bootstrap_retry_us`, or that time is zero or passes `u64`.
    BackoffCeiling,
    /// `policy.silence_floor_us` lies below the larger retry interval of a client's fetch and upload.
    SilenceFloor,
    /// The clients' fetch boxes together pass the data capacity of the receive view they share.
    Boxes,
    /// The shard route table holds fewer routes than [`routes_needed`] asks, or has no place left to hold for a slot's declared shard.
    Routes,
    /// The boot-nonce fill handed two clients one nonce. The driver's premise on the engine's CONFIRM asks of each client a boot nonce that no earlier client bore, and the client built before is one.
    Nonce,
    /// The budget does not hold the driver's table, its hub, what the driver holds of each endpoint, or a client's request table.
    Budget(EngineBudgetExceeded),
    /// An engine client refused its own build.
    Client(ClientError),
}

/// Whether `clients` is a count of clients a driver takes, with `memory` the count of boards and sources its memory holds for them: at least one client, no more than a peer index names, and as many in the memory.
pub(super) fn clients_stand(clients: usize, memory: usize) -> bool {
    (1..=MAX_PEERS).contains(&clients) && clients == memory
}
