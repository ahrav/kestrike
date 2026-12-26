//! The store-class contract: the record keys and versions, the conditional writes a class offers, its replies,
//! and the [`Store`] trait each class implements.
//!
//! A class gives linearizable reads and conditional writes on one record, every commit raising the record's
//! version by one, and one reply per request that is a commit, a documented "not committed" refusal, or unknown.
//! Every write is a create or an exact-version compare-and-swap of a whole value, so the client knows the value
//! each of its commits holds.
//!
//! - UNKNOWN-MAY-COMMIT: The class returns [`Outcome::Unknown`] when the write may have committed.
//!   A class that sends its writes to a service returns it only when a request byte may have reached the service.
//!   Such a class returns [`Refusal::Unsent`] for a write whose call ended at its credential refresh or its
//!   connection setup.

use core::num::NonZeroU64;

use crate::failover::loss::RECEIPT_FENCE_LEN;
use crate::failover::records::{Namespace, SINGLE_REACH_LEN, VOLUME_MAX, VolumeId};
use crate::failover::standbys::{CENSUS_MAX, Zone};
use crate::net::ownership::Shard;

/// A store record's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Shard(Shard),
    Volume(VolumeId),
    /// Coverage page `i` of the shard, `i < B`.
    Page(Shard, u16),
    /// The standby census of the AZ.
    Standbys(Zone),
    /// The replacement receipt of the shard.
    Replacement(Shard),
}

/// A record version. The first commit of a record writes version 1 and every later commit raises it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Version(NonZeroU64);

impl Version {
    pub const FIRST: Self = Self(NonZeroU64::MIN);

    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }

    /// The version the next commit writes, or `None` at `u64::MAX`.
    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

/// A record's encoded value at a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub version: Version,
    pub value: Vec<u8>,
}

/// One conditional write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    /// Commits `value` at [`Version::FIRST`] only when the record is absent.
    Create(Vec<u8>),
    /// Commits `value` at `expect + 1` only when the record is at `expect`.
    Exact { expect: Version, value: Vec<u8> },
}

/// A store reply to a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The write committed at this version.
    Committed(Version),
    /// The class documents that the write did not commit.
    NotCommitted(Refusal),
    /// The write may or may not have committed: a timeout, a failure that may commit, or a lost reply.
    Unknown,
}

/// The largest record value a store class accepts, 400 KiB. The simulated and soak stores accept a value of this
/// size; a class that stores the value beside other attributes in one item accepts a value smaller by their size.
pub const ITEM_LIMIT: usize = 400 * 1024;

// The codec lengths stand in for the class's item size; the store qualification measures the production item's
// stored form against this limit.
const _: () = assert!(
    SINGLE_REACH_LEN <= ITEM_LIMIT
        && VOLUME_MAX <= ITEM_LIMIT
        && CENSUS_MAX <= ITEM_LIMIT
        && RECEIPT_FENCE_LEN <= ITEM_LIMIT
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The condition did not hold.
    Condition,
    /// The class rejected the request, for example a value over its size limit.
    Rejected,
    /// The principal may not make the write.
    Denied,
    /// The call ended during credential refresh or connection setup, before sending its first request byte.
    /// The call is permanently uncommitted; an earlier write with an unknown outcome stays unknown.
    Unsent,
}

/// The read returned no value: the store is unreachable, the read timed out, or the class returned an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unavailable;

/// What tells one store instance from each other store that exists beside it: the value [`Store::instance`]
/// returns. The client copies it into each read and refuses an exact-version write of a read whose copy differs
/// from its store's. No check tells a directory's value from a namespace of the same sixteen bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instance([u8; 16]);

impl Instance {
    /// The instance `namespace` names, for a class whose namespace is one instance's own.
    pub(crate) fn of(namespace: Namespace) -> Self {
        Self(namespace.bytes())
    }

    /// The instance of a store that keeps its records in a directory of this host, by the directory's device and
    /// inode. The two name one directory while it exists, so they tell apart the stores that exist at one time. A
    /// directory made after its removal can take the same two.
    pub(crate) fn directory(device: u64, inode: u64) -> Self {
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&device.to_be_bytes());
        bytes[8..].copy_from_slice(&inode.to_be_bytes());
        Self(bytes)
    }
}

/// A store class. A `read` and a `write` each issue at most one request and make no retry, because a retry
/// reports a condition failure when the first conditional write committed. A `read_ahead` issues the requests its
/// class states, each once.
pub trait Store {
    /// A linearizable read: the record's value at one point between the call and its return, reflecting every
    /// commit acknowledged before the call, or `None` when the record is absent at that point. A write that overlaps
    /// the call may be missing from the result. Where [`read_ahead`](Self::read_ahead) keeps an answer for `key`,
    /// the call returns that answer and makes no request: the point then lies in the `read_ahead` call that read
    /// it.
    ///
    /// # Errors
    ///
    /// [`Unavailable`] when the class returns no value.
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable>;

    /// READ-AHEAD: reads ahead of the reads a caller is about to make. A class that reads several records in one
    /// request reads each key of `keys` now, each as [`read`](Self::read) reads one, and keeps each answer, a
    /// failed one among them, for the next `read` of its key. That `read` returns the kept answer once and makes
    /// no request. The call returns the records it read in the order of `keys`, with `None` for a key it read no
    /// record at: the record is absent, its read failed, or the class reads nothing ahead. A later call replaces
    /// the answer it kept for a key it names again. A `write` and [`forget_ahead`](Self::forget_ahead) drop every
    /// kept answer, so no kept answer stands behind a commit of this store's holder. A caller that reads ahead
    /// ends with `forget_ahead`, so no answer outlives the reads it was made for.
    ///
    /// The default reads nothing: it returns `None` for each key, and each later `read` is a request of its own.
    fn read_ahead(&mut self, keys: &[Key]) -> Vec<Option<Item>> {
        vec![None; keys.len()]
    }

    /// Drops every answer [`read_ahead`](Self::read_ahead) keeps.
    fn forget_ahead(&mut self) {}

    fn write(&mut self, key: &Key, write: &Write) -> Outcome;

    /// The identity of this store instance. The production class returns the identity of the table instance its
    /// exchange read when it was built: one value for the life of one table instance and a different value for every
    /// other instance, a restored or repointed table included. The holder of a production store rebuilds the store
    /// when the table name refers to a different instance. The soak store reports one value for its whole class,
    /// which tells a soak store from a production table and tells no two store directories apart;
    /// [`Store::instance`] tells those apart. The client writes the store's namespace into each shard record and
    /// withdraws when a shard record names a different namespace.
    fn namespace(&self) -> Namespace;

    /// What tells this store instance from each other store that exists beside it, which the client holds each
    /// exact-version write's read to. The default is the namespace, the instance's own in the production class. A
    /// class whose namespace is one value for many instances overrides it. A store that wraps another reports
    /// the wrapped store's instance only where it hands this method on; with the default it is told apart by its
    /// namespace alone.
    fn instance(&self) -> Instance {
        Instance::of(self.namespace())
    }
}
