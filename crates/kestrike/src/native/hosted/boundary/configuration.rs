//! The read of a C configuration record and the one build of the handle's configuration from it.
//!
//! Invariants owned by this module:
//!
//! - ONE BUILD: [`build`] is the one place that forms a hosted [`Config`], by a literal that names every field of it and of the values it holds, so a later field of the handle's configuration stops the build here until the record holds its member.
//! - CALLED, NOT COPIED: the build refuses only what it cannot form, a pointer, a count, a length, a node or an enumerator the record's own types rule out, and judges no value of the configuration: the handle's checks refuse those, each by its field.
//! - BOUNDED AHEAD OF THE COPIES: each list and each path is read under its cap, and the slots' lists of endpoints, which the build copies, are held together under the lists' cap ahead of the first read through a slot's pointer, so the bytes one start copies are bounded by the caps and not by their product.

use std::ffi::OsStr;
use std::net::Ipv4Addr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

use super::super::{Config, Dataplane, PrincipalKey, Slot};
use super::abi::{self, LIST_CAP, PATH_CAP};
use super::checks::counted;
use crate::native::dma::DmaPolicy;
use crate::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
use crate::storage::{NodeMask, PoolSpec};

/// The elements of the list of `count` at `pointer`, or `None` for a list [`counted`] refuses under `cap`.
///
/// # Safety
///
/// Where `count` is neither zero nor above `cap`, `pointer` is null, off `T`'s alignment, or points to `count` initialized elements in one allocation, which stays allocated, and which nothing writes, for the whole of the lifetime `'a` the caller gives the returned slice.
unsafe fn list<'a, T>(pointer: *const T, count: u32, cap: u32) -> Option<&'a [T]> {
    match counted(pointer, count, cap)? {
        0 => Some(&[]),
        // SAFETY: the pointer is not null and stands on the element's alignment, and by the caller's contract it points to this many initialized elements in one allocation that stands unwritten for the slice's lifetime.
        count => Some(unsafe { std::slice::from_raw_parts(pointer, count) }),
    }
}

/// The path of the `len` bytes at `pointer`, each byte as given.
///
/// # Safety
///
/// As [`list`], for `len` bytes.
unsafe fn path(pointer: *const u8, len: u32) -> Option<PathBuf> {
    // SAFETY: the caller's contract.
    let bytes = unsafe { list(pointer, len, PATH_CAP) }?;
    Some(PathBuf::from(OsStr::from_bytes(bytes)))
}

/// The handle's configuration that `record` states, or `None` where the record holds what no configuration can be formed from: a null pointer beside a count or a length that is not zero, a list pointer off its element's alignment beside such a count, a null credential, a count above [`LIST_CAP`], the slots' counts of endpoints together above [`LIST_CAP`], a length above [`PATH_CAP`], a node the mask cannot hold, a number that fits no `usize`, or an enumerator that numbers nothing.
///
/// # Safety
///
/// Each list of `record` whose count is neither zero nor above its cap is null, off its element's alignment, or points to its count of initialized elements in one allocation, each slot's endpoints likewise, each path likewise for its length of bytes, and the credential is null or points to 32 initialized bytes; all of them stay allocated, and nothing writes them, for this call.
pub(super) unsafe fn build(record: &abi::Config) -> Option<Config> {
    // SAFETY: the caller's contract, for each of the seven reads.
    let (pools, nodes, peers, clients, slots, hugepage_dir, mappings) = unsafe {
        (
            list(record.pools, record.pools_count, LIST_CAP)?,
            list(record.nodes, record.nodes_count, LIST_CAP)?,
            list(record.peers, record.peers_count, LIST_CAP)?,
            list(record.clients, record.clients_count, LIST_CAP)?,
            list(record.slots, record.slots_count, LIST_CAP)?,
            path(record.hugepage_dir, record.hugepage_dir_len)?,
            path(record.mappings, record.mappings_len)?,
        )
    };
    // BOUNDED AHEAD OF THE COPIES: the sum is read from the borrowed slots, ahead of the first read through a slot's pointer. The request driver's own rule holds it equal to the count of clients, which stands under the same cap, so no record the handle takes is refused here.
    let listed: u64 = (slots.iter())
        .map(|slot| u64::from(slot.endpoints_count))
        .sum();
    if listed > u64::from(LIST_CAP) {
        return None;
    }
    let slot = |slot: &abi::Slot| {
        // SAFETY: the caller's contract, for this slot's endpoints.
        let endpoints = unsafe { list(slot.endpoints, slot.endpoints_count, LIST_CAP) }?;
        Some(Slot {
            shard: slot.shard,
            endpoints: endpoints.to_vec(),
        })
    };
    if record.key.is_null() {
        return None;
    }
    // SAFETY: the credential is not null, and by the caller's contract it points to 32 initialized bytes, which have no alignment.
    let key = unsafe { record.key.cast::<[u8; 32]>().read() };
    let pool = |pool: &abi::Pool| {
        Some(PoolSpec {
            kind: abi::pool_kind_of(pool.kind)?,
            count: pool.count,
            buffer_len: pool.buffer_len,
        })
    };
    let node = |node: &u32| usize::try_from(*node).ok();
    let client = |client: &abi::Client| ClientConfig {
        endpoint: client.endpoint,
        principal: client.principal,
        caps: Caps {
            slots: client.slots,
            window: client.window,
        },
        fetch: FetchConfig {
            retry_us: client.fetch_retry_us,
            attempts: client.fetch_attempts,
            window: client.fetch_window,
            boxes: client.fetch_boxes,
        },
        upload: UploadConfig {
            retry_us: client.upload_retry_us,
            attempts: client.upload_attempts,
        },
        bootstrap_retry_us: client.bootstrap_retry_us,
        bootstrap_attempts: client.bootstrap_attempts,
        batch: client.batch,
    };
    Some(Config {
        dataplane: Dataplane {
            pools: pools.iter().map(pool).collect::<Option<_>>()?,
            page: abi::page_of(record.page)?,
            nodes: NodeMask::from_nodes(&nodes.iter().map(node).collect::<Option<Vec<_>>>()?)?,
            reserve: record.reserve,
            descriptors: record.descriptors,
            batch: usize::try_from(record.batch).ok()?,
            port: record.port,
            hugepage_dir,
            dma: DmaPolicy {
                allow_no_iommu: abi::no_iommu_of(record.no_iommu)?,
            },
            recovery: Duration::from_micros(record.recovery_us),
            teardown: Duration::from_micros(record.teardown_us),
            peers: (peers.iter())
                .map(|peer| (Ipv4Addr::from(peer.address), peer.port))
                .collect(),
            engine_bytes: usize::try_from(record.engine_bytes).ok()?,
        },
        mappings,
        principal: record.principal,
        key: PrincipalKey::from_bytes(key),
        key_epoch: record.key_epoch,
        clients: clients.iter().map(client).collect(),
        slots: slots.iter().map(slot).collect::<Option<_>>()?,
        entries: record.entries,
        metadata_cap: record.metadata_cap,
        body_cap: record.body_cap,
        idle_sleep_us: record.idle_sleep_us,
        backoff_ceiling_us: record.backoff_ceiling_us,
        silence_floor_us: record.silence_floor_us,
    })
}
