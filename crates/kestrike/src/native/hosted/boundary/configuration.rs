//! The read of a C configuration record and the one build of the handle's configuration from it.
//!
//! Invariants owned by this module:
//!
//! - ONE BUILD: [`build`] is the one place that forms a hosted [`Config`], by a literal that names every field of it and of the values it holds, so a later field of the handle's configuration stops the build here until the record holds its member or the literal names the one value every start through the boundary takes for it.
//! - CALLED, NOT COPIED: the build refuses only what it cannot form, a pointer, a count, a length, a node or an enumerator the record's own types rule out, an endpoint's id that is no text and a descriptor that is not open or does not duplicate, and judges no value of the configuration: the handle's checks refuse those, each by its field.
//! - BOUNDED AHEAD OF THE COPIES: each list and each path is read under its cap, and the slots' lists of endpoints, which the build copies, are held together under the lists' cap ahead of the first read through a slot's pointer, so the bytes one start copies are bounded by the caps and not by their product.
//! - THE CALLER'S DESCRIPTORS STAY THE CALLER'S: the controller's channel is given as two open descriptors, and the build keeps a duplicate of each and neither of the caller's. Neither end is a duplicate of the build's own other end: an acknowledgements' number that the requests' duplicate took named no open descriptor, and its record builds nothing. A record that is refused, here or by the handle, closes the duplicates alone, so the caller's two stand as they stood behind every answer of the start.

use std::ffi::OsStr;
use std::fs::File;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::super::{Config, Controller, Dataplane, PrincipalKey, Slot, Supervision};
use super::abi::{self, LIST_CAP, PATH_CAP};
use super::reads::{key, list};
use crate::native::dma::DmaPolicy;
use crate::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
use crate::storage::{NodeMask, PoolSpec};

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

/// A file over a duplicate of the open descriptor `caller`, or `None` for a number that names no open descriptor and where the process can open no further one. THE CALLER'S DESCRIPTORS STAY THE CALLER'S: the duplicate is this build's own, closed with the file, and `caller` is neither kept nor closed.
fn duplicated(caller: i32) -> Option<File> {
    // SAFETY: the call passes three integers and reads no memory of a caller's; the kernel refuses a number that names no open descriptor. The third is the least number the duplicate may take, which keeps it off the three standard streams.
    let own = unsafe { libc::fcntl(caller, libc::F_DUPFD_CLOEXEC, 3) };
    // SAFETY: a result that is not negative is a descriptor this call opened, which no other value owns.
    (own >= 0).then(|| unsafe { File::from_raw_fd(own) })
}

/// The controller supervisor's channel that `record` gives: the endpoint's id and a duplicate of each of the two descriptors. `None` for an id whose pointer and length are refused as a path's are or whose bytes are no UTF-8, for a descriptor [`duplicated`] refuses, and for an acknowledgements' number that the requests' duplicate took. A duplicate takes a number that names no open descriptor, so that number was closed when the duplicate was made, and a duplicate of it would be one of the build's own descriptor, which the kernel does not refuse.
///
/// A NUMBER DOES NOT SHOW WHOSE DESCRIPTOR IT IS: the comparison holds for one build over a table of descriptors that nothing else changes meanwhile. Two starts at one time, each with a record whose acknowledgements' number is closed, can lend each other a number: while the first build holds its requests' duplicate under that number, the second build's requests' duplicate takes another, so its comparison passes, and its second duplicate is one of the first build's descriptor. That start goes on to its reservation with a channel that is not its caller's. Nothing here can tell that number from a caller's open descriptor, so the refusal of a closed number is stated for a caller whose other threads open, close and name no descriptor of the two numbers while the call runs.
///
/// # Safety
///
/// As [`list`], for the `controller_endpoint_len` bytes at `controller_endpoint`.
unsafe fn controller(record: &abi::Config) -> Option<Controller> {
    let (id, len) = (record.controller_endpoint, record.controller_endpoint_len);
    // SAFETY: the caller's contract.
    let endpoint = unsafe { list(id, len, PATH_CAP) }?;
    let endpoint = String::from_utf8(endpoint.to_vec()).ok()?;
    let requests = duplicated(record.controller_requests)?;
    if requests.as_raw_fd() == record.controller_acknowledgements {
        return None;
    }
    Some(Controller {
        endpoint,
        requests: Arc::new(requests),
        acknowledgements: Arc::new(duplicated(record.controller_acknowledgements)?),
    })
}

/// The handle's configuration that `record` states, or `None` where the record holds what no configuration can be formed from: a null pointer beside a count or a length that is not zero, a list pointer off its element's alignment beside such a count, a null credential, a count above [`LIST_CAP`], the slots' counts of endpoints together above [`LIST_CAP`], a length above [`PATH_CAP`], a node the mask cannot hold, a number that fits no `usize`, an enumerator that numbers nothing, or, where the record names the controller supervisor, an endpoint's id that is no UTF-8 or a descriptor that is not open or does not duplicate.
///
/// # Safety
///
/// Each list of `record` whose count is neither zero nor above its cap is null, off its element's alignment, or points to its count of initialized elements in one allocation, each slot's endpoints likewise, each path and the controller's endpoint id likewise for its length of bytes, and the credential is null or points to 32 initialized bytes; all of them stay allocated, and nothing writes them, for this call.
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
    // SAFETY: by the caller's contract the credential is null or points to 32 initialized bytes.
    let key = unsafe { key(record.key) }?;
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
    // The channel's members are read only where the record names the controller supervisor.
    let supervisor = |controlled: bool| match controlled {
        false => Some(Supervision::Parking),
        // SAFETY: the caller's contract, for the endpoint's id.
        true => unsafe { controller(record) }.map(Supervision::Controller),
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
        key_function: abi::key_function_of(record.key_function)?,
        entries: record.entries,
        metadata_cap: record.metadata_cap,
        body_cap: record.body_cap,
        idle_sleep_us: record.idle_sleep_us,
        backoff_ceiling_us: record.backoff_ceiling_us,
        silence_floor_us: record.silence_floor_us,
        supervisor: supervisor(abi::supervisor_of(record.supervisor)?)?,
    })
}
