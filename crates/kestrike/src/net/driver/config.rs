//! What a request driver is built from: its configuration, the memory its client takes, and the refusals of a build.

use std::sync::Arc;

use crate::net::client::route::ShardRoutes;
use crate::net::client::{ClientConfig, ClientError};
use crate::net::client_namespace::ClientRequest;
use crate::net::fetch::Releases;
use crate::net::memory::ValidEndpointConfig;
use crate::net::packet::PacketPool;
use crate::net::upload::SourceSlot;
use crate::storage::EngineBudgetExceeded;

use super::Limits;
use super::policy::SessionPolicy;

/// Maps a key to a slot index by the slot count alone; an index at or above the count names no slot.
pub type KeyFunction = fn(key: &[u8; 32], slots: u32) -> u32;

/// A driver's engine client, its table and its routing.
#[derive(Debug, Clone, Copy)]
pub struct DriverConfig<'c> {
    /// The engine client of the one endpoint. A build refuses a `batch` above 64, the INVALIDATED frames the engine keeps between two turns, with [`DriverError::Batch`].
    pub client: ClientConfig,
    /// Operations the table holds at once; at least one.
    pub entries: u32,
    pub limits: Limits,
    /// The slots in configuration order, each the endpoints that may serve it by index. This driver takes one slot that holds endpoint 0 alone.
    pub slots: &'c [&'c [u32]],
    pub key_function: KeyFunction,
    /// When the driver opens a session again.
    pub policy: SessionPolicy,
}

/// The memory a driver's client borrows or takes: the parts of a [`ClientMemory`](crate::net::ClientMemory), with the request table built from `endpoint` and charged to the driver's budget.
pub struct DriverMemory<'m> {
    pub receive: &'m PacketPool<'m>,
    pub releases: &'m Releases,
    pub endpoint: ValidEndpointConfig<ClientRequest>,
    pub sources: Box<[SourceSlot<'m>]>,
    pub routes: Arc<ShardRoutes>,
}

/// Why a driver could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverError {
    /// The table would hold no operation.
    Entries,
    /// The slots are not one slot that holds endpoint 0 alone.
    Slots,
    /// The client's batch is above the INVALIDATED frames the engine keeps between two turns: one receive could bring more acknowledgments than the engine holds for the turn's one read of them, and the engine drops the rest.
    Batch,
    /// `policy.backoff_ceiling_us` lies below the client's opening time `(bootstrap_attempts + 1) × bootstrap_retry_us`, or that time is zero or passes `u64`.
    BackoffCeiling,
    /// `policy.silence_floor_us` lies below the larger retry interval of the client's fetch and upload.
    SilenceFloor,
    /// The budget does not hold the driver's table or the client's request table.
    Budget(EngineBudgetExceeded),
    /// The engine client refused its own build.
    Client(ClientError),
}
