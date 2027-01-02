//! The store-class contract: the record keys and versions, the conditional writes a class offers, its replies,
//! and the [`Store`] trait each class implements.
//!
//! A class gives linearizable reads and conditional writes on one record, every commit raising the record's
//! version by one, and one reply per request that is a commit, a documented "not committed" refusal, a throttled
//! reply, or unknown.
//! Every write is a create or an exact-version compare-and-swap of a whole value, so the client knows the value
//! each of its commits holds.
//!
//! - UNKNOWN-MAY-COMMIT: The class returns [`Outcome::Unknown`] when the write may have committed.
//!   A class that sends its writes to a service returns it only when a request byte may have reached the service.
//!   Such a class returns [`Refusal::Unsent`] for a write whose call ended at its credential refresh or its
//!   connection setup.
//! - THROTTLED-MAY-COMMIT: The class returns [`Outcome::Throttled`] when the store replies that the request exceeds
//!   its rate limit. The write may have committed.
//! - REPORT-OPAQUE: a record under [`Key::Report`] holds one sealed report of a host, byte for byte as the
//!   host's agent sealed it: the seal of the last commit of the host's writer (`host::report_writer`), which
//!   the host may have followed by newer ones. The store holds no report key and opens no seal: a class stores
//!   and returns the bytes, no record codec of the client reads them, a typed read of the key is turned down
//!   ahead of any request, and the watermark keeps no entry for them. A reader that holds the host's report
//!   key judges them (`failover::report::Reader`).

use core::num::NonZeroU64;

use crate::failover::loss::RECEIPT_CAUSE_LEN;
use crate::failover::records::{Host, Namespace, SINGLE_REACH_LEN, VOLUME_MAX, VolumeId};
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
    /// A sealed report of the host, the one its writer committed last, byte for byte as its agent sealed it
    /// (REPORT-OPAQUE).
    Report(Host),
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
    /// The store replied that the request exceeds its rate limit. The write may have committed.
    Throttled,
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
        && RECEIPT_CAUSE_LEN <= ITEM_LIMIT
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFailure {
    Lost,
    /// The store refused the request, or the class gives no cause.
    Other,
}

/// [`Store::at_once`] defaults to this limit on concurrent requests per [`Store::read_all`] or [`Store::write_all`]
/// call.
pub const AT_ONCE: usize = 16;

/// For a class with call deadlines, [`Ask`] selects the deadline of the last write in [`Store::write_asked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Short,
    /// The rest of the class's full deadline, counted from the start of the last short ask that ended in
    /// silence. With nothing left the class sends no request and returns [`Refusal::Unsent`].
    Rest,
    /// The deadline of [`Store::write`].
    Full,
}

/// The pace of an asked write's reply, as the class observed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// The reply came in under half the class's short deadline.
    Brisk,
    /// The reply arrived at or after half the class's short deadline, or a write outside an [`Ask::Short`] ask
    /// ended without a reply.
    Slow,
    /// An [`Ask::Short`] write ended at the short deadline with no reply, after a request byte may have left. Its
    /// outcome is [`Outcome::Unknown`]: the write may have committed and may still commit.
    Silent,
}

/// A class counts a call that took longer than this many microseconds in [`CallTimes::slow`].
pub const SLOW_CALL_US: u64 = 150_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallTimes {
    /// Counts calls whose duration exceeds [`SLOW_CALL_US`].
    pub slow: u64,
    pub longest_us: u64,
}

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

/// Each call attempts each named record at most once. Repeating a committed conditional write can report a condition
/// failure.
pub trait Store {
    /// A linearizable read: the record's value at one point between the call and its return, reflecting every
    /// commit acknowledged before the call, or `None` when the record is absent at that point. A write that overlaps
    /// the call may be missing from the result.
    ///
    /// # Errors
    ///
    /// [`Unavailable`] when the class returns no value.
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable>;

    fn read_cause(&mut self, key: &Key) -> Result<Option<Item>, ReadFailure> {
        self.read(key).map_err(|Unavailable| ReadFailure::Other)
    }

    /// `read_all` issues one read per slice entry and returns results in input order. An implementation may issue
    /// the reads of one call concurrently; each result follows [`Store::read`]'s contract. The default
    /// implementation reads the keys sequentially.
    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        keys.iter().map(|key| self.read(key)).collect()
    }

    fn read_all_cause(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, ReadFailure>> {
        let read = self.read_all(keys).into_iter();
        read.map(|item| item.map_err(|Unavailable| ReadFailure::Other))
            .collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome;

    /// Issues one write for each element, on distinct keys, and returns the outcomes in the elements' order. Each
    /// element gets one attempt under [`Store::write`]'s contract. Implementations may issue the writes of one call
    /// concurrently. This default issues them in order, each after the previous reply.
    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        writes
            .iter()
            .map(|(key, write)| self.write(key, write))
            .collect()
    }

    /// Issues `writes` as one call and returns the outcomes in input order with the [`Pace`] of the last write.
    /// The last write runs under the deadline `ask` selects, and every other write under the class's full
    /// deadline. The call returns once each write has ended. Each element gets one attempt under
    /// [`Store::write`]'s contract. For a class with no call deadline, the default reports [`Pace::Brisk`].
    fn write_asked(&mut self, writes: &[(Key, Write)], _ask: Ask) -> (Vec<Outcome>, Pace) {
        let outcomes = match writes {
            [(key, write)] => vec![self.write(key, write)],
            writes => self.write_all(writes),
        };
        (outcomes, Pace::Brisk)
    }

    fn request_us(&self) -> Option<u64>;

    /// [`Store::call_times`] returns `Some` with the class's timing measurements when the class tracks call
    /// durations, and `None` otherwise.
    fn call_times(&self) -> Option<CallTimes> {
        None
    }

    fn pause(&mut self, _us: u64) -> Option<u64> {
        None
    }

    /// [`Store::at_once`] returns the concurrency limit for each [`Store::read_all`] or [`Store::write_all`] call.
    fn at_once(&self) -> usize {
        AT_ONCE
    }

    /// [`Store::call_bytes`] returns the byte limit for each [`Store::read_all`] or [`Store::write_all`] call.
    fn call_bytes(&self) -> usize {
        usize::MAX
    }

    fn limit(&self, _key: &Key) -> usize {
        ITEM_LIMIT
    }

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
