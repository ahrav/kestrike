//! The store client: exact-version writes on read values, adoption only from acknowledged commits, and the durable
//! watermark every result is checked against.
//!
//! - EXACT-VERSION: [`Client::replace`], [`Client::flip`], [`Client::bump`], [`Client::bump_bound`],
//!   [`Client::take_over`], [`Client::transfer`], [`Client::designate`], [`Client::supersede`] and [`Client::retire`]
//!   submit
//!   [`Write::Exact`] expecting the version
//!   their [`Read`] holds, with the whole next value; the flip, the bump, [`Client::bump_bound`], the takeover, the
//!   transfer, the designation, the supersession and the retirement compute it from the read value. [`Client::replace`]
//!   returns [`StoreError::Successor`] for a successor that breaks [`Record::succeeds`], before the client
//!   issues a request. [`Client::supersede`] writes the record [`superseded`] computes from `read.value`, `volume`
//!   and `host`. If [`superseded`] returns an error, the client returns [`StoreError::Flip`] before issuing a
//!   request.
//! - ACKNOWLEDGED-ADOPTION: the client adopts a value, and creates a witness such as [`Bumped`] or [`Transferred`],
//!   only from its own acknowledged successful write. Only [`Bumped`] activates a session.
//! - WATERMARK: a [`Regression`] withdraws the client, and so does a failed record of the raised watermark or a
//!   batch that unwinds before it records the marks its elements raised. The marks of shard records and of
//!   coverage pages are the client's durable floors: the log holds each one that an admitted client holds in
//!   memory. A volume's mark stands in memory alone. Between an answer of the store and its compare, its raise
//!   and its log stands no call that can unwind with the client admitted. A read, a create and an exact-version
//!   write ask the store what it reports of itself ahead of their request, and behind an answer that holds a
//!   value or a commit they call the store at no place. The log's write and the check of [`Client::read_where`]
//!   run with the client withdrawn, and the later calls of a group stand under the batch's guard. So a store
//!   call that unwinds leaves no answer uncompared and no floor in memory that the log does not hold. One call
//!   of a caller's code stands at that place with the client admitted: a resent read (RESEND) reads its
//!   caller's clock behind the second answer and ahead of that answer's compare. The one caller outside the
//!   cases is the zone loop's resends: its clock, the reconciler program's, answers an error where it cannot
//!   read and unwinds at no place, and no code of that program catches an unwind. A clock of another caller
//!   stands under no such reading.
//! - SERIAL-ISSUE: a request whose outcome is unknown may still commit after the client issues the next request.
//! - NAMESPACE: a shard record that names another store instance than [`Store::namespace`] withdraws the client. A
//!   read checks the decoded value before the watermark observes it; a create or exact-version write checks the value
//!   it would write before issuing any request; a replacement receipt, which names its replacement's namespace, is
//!   checked the same way. Volume records, coverage pages and the standby census carry no namespace, so a client
//!   checks a value of theirs it reads or creates against the store instance only through the shard records it
//!   reads. Every [`Read`] carries the [`Store::instance`] of the store its client read or wrote it at, whatever
//!   its record kind, and an exact-version write through a client whose store reports another instance withdraws
//!   that client before any request.
//! - MONITORS-OBSERVE: the client counts the outcome of each store request that returns [`StoreError::Unknown`],
//!   [`StoreError::Unavailable`] or [`StoreError::Refused`], and each result that its failed watermark log write
//!   turned into [`StoreError::Log`], once, under the record class of the key, in a [`Tally`]. A request counts
//!   whatever the call that issued it returns: a page create that [`Client::create_shard`] finds refused on an empty
//!   page counts as refused though the call continues. The client keeps the first cause that withdrew it as an
//!   [`Alarm`], which reads [`Alarm::Clear`] exactly while the client is admitted. [`Client::outcomes`] and
//!   [`Client::alarm`] return copies through a shared borrow, and only the client changes either value. Admission
//!   reads only whether the alarm is clear; the tally and the cause the alarm holds are report inputs alone.
//! - VOLUME-MEMO: [`Client::read_volume`] returns what [`Client::read`] returns for the same stored bytes, version
//!   and key, and decodes the bytes only where they differ from the bytes its last decode kept (`volume_memo`).
//! - RESEND: [`Client::read_resent`] and [`Client::read_census_resent`] use the caller's `resends` budget. If the
//!   first send returns [`ReadFailure::Lost`] and `*resends > 0`, the client decrements `*resends` and sends the
//!   read once more. The client uses the second result to complete the read. Each failed send counts in the
//!   [`Tally`].
//! - ASK-GIVES-WAY: inside [`Client::asking`], the client sends each exact-version write through
//!   [`Store::write_asked`]. [`Client::open`] sets `patient`. While `patient` is set, the client sends the write
//!   once, as [`Ask::Full`]. A [`Pace::Brisk`] reply that acknowledges a commit clears `patient`. While
//!   `patient` is clear, the client sends the write as [`Ask::Short`]. A short ask that ends [`Pace::Silent`]
//!   sets `patient` and counts once in [`Client::silent`]; after that call returns, the client sends the same
//!   write once more, as [`Ask::Rest`]. After a silent ask, the call returns the second ask's acknowledged
//!   commit, and [`StoreError::Unknown`] for every other reply, because the silent ask may have moved the
//!   version. Both asks expect one version, so at most one of them commits.
//! - PAGE-WRITES: every coverage page the client writes names [`PageFormat::Hashed`], the one format this build
//!   writes, and the client sends no request for a page that names another: where no earlier check of the call
//!   refuses it, a create or a replacement of such a page returns [`StoreError::Codec`] with `CodecError::Version`.
//!   A replacement names the format of the page it replaces, or it breaks the page's successor rule and returns
//!   [`StoreError::Successor`] before any request. So a page read in format 1 is stored in format 2 by one write
//!   alone, a tenure's fence write ([`Client::fence_within`]), which holds its pages to the rule without that
//!   clause, and no caller of another write changes a stored page's format.

use std::collections::BTreeSet;
use std::io;
use std::panic::{self, AssertUnwindSafe};

use self::volume_memo::VolumeMemo;
use super::watermark::{Regression, Watermark, WatermarkLog};
use super::{
    AT_ONCE, Ask, CallTimes, Instance, Item, Key, Outcome, Pace, ReadFailure, Refusal, Store,
    Unavailable, Version, Write,
};
use crate::failover::flip::{
    FlipRefusal, TenureRefusal, bound, bumped, designated, dropped, flipped, label_committed,
    label_pending, superseded, taken_over, transferred,
};
use crate::failover::loss::{self, Cause, Receipt};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    CodecError, CoveragePage, Host, NamedCheckpoint, Namespace, PageFormat, Record, ShardRecord,
    SuccessorRule, TenureBinding, VolumeId, VolumeRecord,
};
use crate::failover::retire::{Admitted, Retirement, Stale, Target};
use crate::failover::standbys::Census;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::FormatId;
use crate::storage::checkpoint::suffix_spent;

mod volume_memo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    /// The read returned no value: the store was unreachable, the read timed out, or the class returned an error.
    Unavailable,
    /// The class reported that the write did not commit.
    Refused(Refusal),
    /// The write's outcome is unknown; nothing was adopted.
    Unknown,
    /// The store class returned [`Outcome::Throttled`] for a write of [`Client::replace_all`], which may have
    /// committed. Each other write of the client returns [`StoreError::Unknown`] for that reply.
    Throttled,
    /// The store holds no record under the key, and the watermark holds no mark for it.
    Absent,
    /// The stored bytes, or the encoding of a value to write, did not decode as a record of the key.
    Codec(CodecError),
    /// The successor value breaks the record's successor rule, [`Record::succeeds`]; no request was made.
    Successor(SuccessorRule),
    /// [`flipped`](crate::failover::flip::flipped) or [`superseded`](crate::failover::flip::superseded) refused the
    /// read value, ending the operation before request dispatch.
    Flip(FlipRefusal),
    /// The client returns `Stale` before issuing a request if any condition holds:
    /// - Retirement admission rejects the read.
    /// - Admission accepts a `Client::retire` request for the active volume.
    /// - A takeover reads another target, no standby or another standby than its successor, or `E = 0`.
    /// - A designation reads another target, `E = 0`, or its standby as owner.
    /// - A planned transfer reads another shard or `(g, owner, E)` than its outgoing tenure, `E = 0`, no standby or
    ///   another standby than its target, its target as owner, or no named checkpoint.
    Stale(Stale),
    /// `E` is [`ATTEMPTS_MAX`](crate::failover::records::ATTEMPTS_MAX); the shard admits no further attempt at this
    /// generation. A planned transfer also refuses at `E = ATTEMPTS_MAX - 1`, where a bump still fits: it needs room
    /// for its own attempt and the target's restart bump.
    AttemptsExhausted,
    /// A result failed the watermark check. The client is withdrawn, and [`Client::alarm`] keeps the first withdrawal
    /// cause.
    Regression(Regression),
    /// An earlier cause withdrew the client, and the client refuses each call before contacting the store.
    /// [`Client::alarm`] names the first withdrawal cause.
    Withdrawn,
    /// The shard record or replacement receipt names another store instance than the store's, or the read an
    /// exact-version write conditions on came from another store instance; the client is withdrawn.
    Namespace,
    /// The log failed to record the raised watermark, and the client is withdrawn. On a write the store may hold
    /// the written value, and the call returns no value or witness.
    Log,
}

impl StoreError {
    /// A `true` result means the write may already have committed or may still commit after the call returns.
    /// Callers must establish that the error came from a write before interpreting `may_commit`.
    pub(crate) fn may_commit(&self) -> bool {
        match self {
            Self::Unknown | Self::Throttled | Self::Log | Self::Regression(_) => true,
            Self::Unavailable
            | Self::Refused(_)
            | Self::Absent
            | Self::Codec(_)
            | Self::Successor(_)
            | Self::Flip(_)
            | Self::Stale(_)
            | Self::AttemptsExhausted
            | Self::Withdrawn
            | Self::Namespace => false,
        }
    }
}

impl From<TenureRefusal> for StoreError {
    /// A tenure writer's refusal as the error its store call returns before any request.
    fn from(refusal: TenureRefusal) -> Self {
        match refusal {
            TenureRefusal::AttemptsExhausted => Self::AttemptsExhausted,
            TenureRefusal::Target => Self::Stale(Stale::Target),
        }
    }
}

/// Defines one axis of a [`Tally`]: a closed enum and its `ALL` table, which lists every variant in declaration
/// order, so each variant's discriminant is its index in the table and in the tally.
macro_rules! axis {
    ($(#[$meta:meta])* $name:ident, [$($(#[$doc:meta])* $variant:ident),+ $(,)?]) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($(#[$doc])* $variant,)+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: [$name; [$($name::$variant),+].len()] = [$($name::$variant),+];
        }
    };
}

axis! {
    /// The record class of a store key: one per [`Key`] variant.
    RecordClass, [
        /// [`Key::Shard`].
        Shard,
        /// [`Key::Volume`].
        Volume,
        /// [`Key::Page`].
        Page,
        /// [`Key::Standbys`], the standby census.
        Census,
        /// [`Key::Replacement`], the replacement receipt.
        Receipt,
    ]
}

axis! {
    /// A store outcome the client tallies: a request whose outcome is unknown, a read that returned no value, a
    /// write the store reported not committed, and a result its failed watermark log write turned into `Log`.
    Tallied, [Unknown, Unavailable, Refused, Log]
}

impl RecordClass {
    pub fn of(key: &Key) -> Self {
        match key {
            Key::Shard(_) => Self::Shard,
            Key::Volume(_) => Self::Volume,
            Key::Page(..) => Self::Page,
            Key::Standbys(_) => Self::Census,
            Key::Replacement(_) => Self::Receipt,
        }
    }
}

/// The client's tallied outcomes since it opened, by record class and outcome. Each count only rises, saturating at
/// `u64::MAX`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally([[u64; Tallied::ALL.len()]; RecordClass::ALL.len()]);

impl Tally {
    /// The count of `outcome` under `class`.
    pub fn get(&self, class: RecordClass, outcome: Tallied) -> u64 {
        self.0[class as usize][outcome as usize]
    }

    /// The count of `outcome` summed over every record class, saturating at `u64::MAX`.
    pub fn total(&self, outcome: Tallied) -> u64 {
        RecordClass::ALL.iter().fold(0, |sum: u64, &class| {
            sum.saturating_add(self.get(class, outcome))
        })
    }

    /// The counts this tally gained over `earlier`, a tally the same client returned before it, cell by cell; a
    /// cell that saturated reads its gain up to the saturation.
    pub fn since(&self, earlier: &Self) -> Self {
        let mut gained = *self;
        for (cells, before) in gained.0.iter_mut().zip(&earlier.0) {
            for (count, before) in cells.iter_mut().zip(before) {
                *count = count.saturating_sub(*before);
            }
        }
        gained
    }

    fn add(&mut self, key: &Key, outcome: Tallied) {
        let count = &mut self.0[RecordClass::of(key) as usize][outcome as usize];
        *count = count.saturating_add(1);
    }
}

/// The store client's watermark alarm: the first cause that withdrew the client, or `Clear` while it is admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alarm {
    Clear,
    /// A [`Regression::Value`]: a record's version or value fell below or reused its mark, a record whose mark is
    /// held was absent or failed to decode at or below the marked version, or a create or exact-version write
    /// committed at a version other than the one it names.
    Regression,
    /// A shard record triggered [`Regression::Checkpoint`].
    Checkpoint,
    /// The log failed to record a raised watermark, or a batch unwound.
    Log,
    /// A shard record or replacement receipt named another store instance than the store's, or the read an
    /// exact-version write conditioned on came from another store instance.
    Namespace,
}

/// The client retries [`ReadFailure::Lost`] once when `left > 0` and `took_us < bound_us`.
pub(crate) struct Resends<'a> {
    left: u32,
    took_us: u64,
    bound_us: u64,
    tick_us: u64,
    relost: Option<&'a mut Relost>,
    /// The caller supplies clock readings in microseconds.
    clock: Option<&'a mut dyn FnMut() -> Option<u64>>,
}

#[derive(Debug, Default)]
pub(crate) struct Relost {
    before: BTreeSet<Key>,
    now: BTreeSet<Key>,
}

impl Relost {
    /// Starts a tick: `now` becomes `before`.
    pub(crate) fn turn(&mut self) {
        self.before = std::mem::take(&mut self.now);
    }
}

impl<'a> Resends<'a> {
    pub(crate) fn none() -> Self {
        Self {
            left: 0,
            took_us: 0,
            bound_us: 0,
            tick_us: 0,
            relost: None,
            clock: None,
        }
    }

    pub(crate) fn timed(
        left: u32,
        (took_us, tick_us): (u64, u64),
        clock: &'a mut dyn FnMut() -> Option<u64>,
    ) -> Self {
        Self {
            left,
            took_us,
            bound_us: tick_us / 2,
            tick_us,
            relost: None,
            clock: Some(clock),
        }
    }

    pub(crate) fn over(mut self, relost: &'a mut Relost) -> Self {
        self.relost = Some(relost);
        self
    }

    pub(crate) fn left(&self) -> u32 {
        self.left
    }

    pub(crate) fn took_us(&self) -> u64 {
        self.took_us
    }

    fn take(&mut self, key: &Key, sends: Option<(u64, u64)>) -> bool {
        let held = (self.relost.as_ref()).is_some_and(|relost| relost.before.contains(key));
        let late = sends.is_some_and(|(first_us, second_us)| {
            let first_took_us = second_us.saturating_sub(first_us);
            second_us < self.tick_us && second_us.saturating_add(first_took_us) >= self.tick_us
        });
        if held && late {
            return false;
        }
        let left = self.left.checked_sub(1);
        let left = left.filter(|_| self.took_us < self.bound_us);
        left.map(|left| self.left = left).is_some()
    }

    fn lost(&mut self, key: &Key, resent: bool) {
        if let Some(relost) = self.relost.as_mut()
            && (resent || relost.before.contains(key))
        {
            relost.now.insert(*key);
        }
    }

    fn now_us(&mut self) -> Option<u64> {
        self.clock.as_mut().and_then(|clock| clock())
    }
}

/// A record value at a version: one the client read, or one its own acknowledged create or exact-version write
/// committed.
/// Only the client makes one, so every exact-version write the client issues conditions on a value it knows was
/// current at that version. Each carries the instance of the store its client read or wrote it at, and a client
/// of a store that reports another instance refuses to write on it (NAMESPACE). Reads with matching keys,
/// versions and values compare equal across read and write origins and across store instances; only
/// [`Read::naming`] consults the origin.
#[derive(Clone)]
pub struct Read<R> {
    key: Key,
    version: Version,
    value: R,
    /// For a [`Client::read_sent`] read, `sent_at` holds the serving-clock sample the caller took before sending the
    /// request.
    sent_at: Option<u64>,
    /// The [`Store::instance`] of the store the client read or wrote the value at.
    instance: Instance,
}

impl<R: std::fmt::Debug> std::fmt::Debug for Read<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Read")
            .field("key", &self.key)
            .field("version", &self.version)
            .field("value", &self.value)
            .finish()
    }
}

impl<R: PartialEq> PartialEq for Read<R> {
    fn eq(&self, other: &Self) -> bool {
        (self.key, self.version) == (other.key, other.version) && self.value == other.value
    }
}

impl<R: Eq> Eq for Read<R> {}

impl<R> Read<R> {
    pub fn version(&self) -> Version {
        self.version
    }

    pub fn value(&self) -> &R {
        &self.value
    }

    pub fn into_value(self) -> R {
        self.value
    }

    /// Whether `self` and `other` carry the instance of one store. The equality of two reads leaves the instance
    /// out, so a holder that must not take one store's read for another's asks this beside it.
    pub(crate) fn of_one_store(&self, other: &Self) -> bool {
        self.instance == other.instance
    }
}

/// A `Naming` identifies an acknowledged shard-record read, sent at `sent_at`, whose record names the tenure's shard,
/// generation, owner, attempt and active volume. Only [`Read::naming`] constructs one, from a read sent through
/// [`Client::read_sent`], and its `sent_at` is the sample that read carries. A renewal takes the value by move, so
/// each `Naming` can renew a record-basis window at most once.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Naming {
    sent_at: u64,
    shard: Shard,
    target: Target,
    active: crate::failover::records::VolumeId,
    single_reach: bool,
}

impl Naming {
    pub(crate) fn sent_at(&self) -> u64 {
        self.sent_at
    }

    pub(crate) fn single_reach(&self) -> bool {
        self.single_reach
    }

    /// `names` compares the read's shard, `(g, owner, E)` and active volume with those of `session`.
    pub(crate) fn names(&self, session: &crate::storage::Session) -> bool {
        (self.shard, self.target, self.active)
            == (session.shard(), session.target(), session.active())
    }
}

impl Read<ShardRecord> {
    /// Returns the [`Naming`] of a read sent through [`Client::read_sent`] at the sample it carries, when the record
    /// names the shard, `(g, owner, E)` and active volume of `session`.
    pub(crate) fn naming(&self, session: &crate::storage::Session) -> Option<Naming> {
        let sent_at = self.sent_at?;
        names(&self.value, session).then_some(Naming {
            sent_at,
            shard: session.shard(),
            target: session.target(),
            active: session.active(),
            single_reach: self.value.single_reach(),
        })
    }

    /// For both `Some(_)` and `None` in `sent_at`, `names_tenure` returns true exactly when the record matches `session`
    /// on shard, `(g, owner, E)`, and active volume.
    pub(crate) fn names_tenure(&self, session: &crate::storage::Session) -> bool {
        identity(&self.value, session)
    }
}

fn names(record: &ShardRecord, session: &crate::storage::Session) -> bool {
    #[cfg(test)]
    if plant::NAMES_ANY.get() {
        return true;
    }
    identity(record, session)
}

fn named_by<'e>(
    enrolled: &'e Enrolled,
    session: &crate::storage::Session,
) -> Result<&'e Read<ShardRecord>, StoreError> {
    if identity(&enrolled.0.value, session) {
        Ok(&enrolled.0)
    } else {
        Err(StoreError::Stale(Stale::Target))
    }
}

fn identity(record: &ShardRecord, session: &crate::storage::Session) -> bool {
    record.shard == session.shard()
        && Target::of(record) == session.target()
        && record.active == session.active()
}

/// The record window's planted breaks: while `NAMES_ANY` is set, the naming check treats every record as naming the
/// tenure, and [`restamp`] replaces the sample a read carries.
#[cfg(test)]
pub(crate) mod plant {
    use std::cell::Cell;

    thread_local! {
        pub(crate) static NAMES_ANY: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn restamp<R>(read: &mut super::Read<R>, sent_at: u64) {
        read.sent_at = Some(sent_at);
    }
}

/// The acknowledged success of the client's own flip: the record of `shard` holds `generation` with `E = 0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flipped {
    shard: Shard,
    generation: ShardGeneration,
}

impl Flipped {
    fn of(written: &ShardRecord) -> Self {
        Self {
            shard: written.shard,
            generation: written.generation,
        }
    }

    pub fn shard(&self) -> Shard {
        self.shard
    }

    pub fn generation(&self) -> ShardGeneration {
        self.generation
    }
}

/// The acknowledged success of the client's own `E` bump of `shard` from `attempt` to `attempt + 1` at
/// `generation`, on a record naming `owner` after the write: the same owner for [`Client::bump`] and
/// [`Client::bump_bound`], the standby for `Client::take_over`. Only these three methods produce [`Bumped`], each
/// from an acknowledged commit, and an attempt adopts `n` only from this value.
#[derive(Debug, PartialEq, Eq)]
pub struct Bumped {
    committed: Read<ShardRecord>,
}

impl Bumped {
    pub fn shard(&self) -> Shard {
        self.committed.value.shard
    }

    pub fn generation(&self) -> ShardGeneration {
        self.committed.value.generation
    }

    pub fn owner(&self) -> Host {
        self.committed.value.owner
    }

    /// `n`, the value of `E` the bump conditioned on: the committed record holds `n + 1`.
    pub fn attempt(&self) -> u32 {
        self.committed.value.attempts - 1
    }

    /// The shard record at the version the bump committed.
    pub fn committed(&self) -> &Read<ShardRecord> {
        &self.committed
    }

    pub(crate) fn enrolled(&self) -> Enrolled {
        Enrolled(self.committed.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enrolled(Read<ShardRecord>);

impl Enrolled {
    pub fn read(&self) -> &Read<ShardRecord> {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn planted(read: Read<ShardRecord>) -> Self {
        Self(read)
    }
}

/// `Outgoing` identifies the activated session's tenure for a planned transfer.
#[derive(Debug, PartialEq, Eq)]
pub struct Outgoing {
    shard: Shard,
    own: Target,
}

impl Outgoing {
    /// The tenure `session` activated: its shard and `(g, owner, E)`. The value proves no withdrawal and no certify.
    pub fn of(session: &crate::storage::Session) -> Self {
        Self {
            shard: session.shard(),
            own: session.target(),
        }
    }
}

/// `Transferred` confirms that the client's planned transfer committed. A session activates only from [`Bumped`]:
///
/// ```compile_fail,E0308
/// fn activate(transferred: kestrike::storage::store::Transferred) {
///     let _ = kestrike::storage::Session::activate(transferred);
/// }
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct Transferred {
    committed: Read<ShardRecord>,
}

impl Transferred {
    /// The shard record at the version the transfer committed.
    pub fn committed(&self) -> &Read<ShardRecord> {
        &self.committed
    }
}

mod sealed {
    use crate::failover::records::{CoveragePage, ShardRecord, VolumeRecord};

    /// The record kinds this module implements [`super::Tracked`] for.
    pub trait Sealed {}

    impl Sealed for ShardRecord {}
    impl Sealed for CoveragePage {}
    impl Sealed for VolumeRecord {}
    impl Sealed for super::Census {}
    impl Sealed for super::Receipt {}

    /// Only the client can construct `Loan`, which authorizes a store write to borrow a record's encoding through
    /// [`super::Tracked::lend`] and return it through [`super::Tracked::restore`].
    pub struct Loan(pub(super) ());
}

/// A record kind the client reads and writes: the key it must name, its codec at the store boundary and the
/// watermark entry its results check. This module implements it for the shard record, the coverage page, the
/// volume record, the standby census and the replacement receipt, and no other.
///
/// [`Tracked::lend`] and [`Tracked::restore`] take a loan that only the client constructs:
///
/// ```compile_fail,E0277
/// # use kestrike::failover::standbys::Census;
/// # use kestrike::storage::store::{Key, Tracked};
/// fn take(census: &mut Census, key: &Key) -> Vec<u8> {
///     Tracked::lend(census, key, Default::default()).unwrap()
/// }
/// ```
///
/// ```compile_fail,E0277
/// # use kestrike::failover::standbys::Census;
/// # use kestrike::storage::store::Tracked;
/// fn put(census: &mut Census) {
///     Tracked::restore(census, Vec::new(), Default::default())
/// }
/// ```
///
/// Both methods require the loan as their last argument:
///
/// ```compile_fail,E0061
/// # use kestrike::failover::standbys::Census;
/// # use kestrike::storage::store::{Key, Tracked};
/// fn take(census: &mut Census, key: &Key) -> Vec<u8> {
///     Tracked::lend(census, key).unwrap()
/// }
/// ```
///
/// ```compile_fail,E0061
/// # use kestrike::failover::standbys::Census;
/// # use kestrike::storage::store::Tracked;
/// fn put(census: &mut Census) {
///     Tracked::restore(census, Vec::new())
/// }
/// ```
pub trait Tracked: Record + sealed::Sealed {
    fn names(&self, key: &Key) -> bool;

    /// `self`'s encoding for a write under `key`, refused unless it decodes back as a record of `key`.
    fn encoded(&self, key: &Key) -> Result<Vec<u8>, CodecError> {
        let bytes = self.encode();
        match &Self::decode(&bytes) {
            Ok(decoded) if decoded.names(key) => Ok(bytes),
            Ok(_) => Err(CodecError::Field),
            Err(error) => Err(*error),
        }
    }

    /// Record kinds can override `creation` to restrict which formats a create writes.
    fn creation(&self, key: &Key, _store: &impl Store) -> Result<Vec<u8>, CodecError> {
        self.encoded(key)
    }

    /// Record kinds can return `Err` to reject `self` as a successor to `prior`.
    fn admits(&self, _prior: &Self) -> Result<(), SuccessorRule> {
        Ok(())
    }

    /// LENT-ENCODING: the bytes [`Tracked::encoded`] returns, for one store write. A record kind that holds its
    /// encoding lends those bytes for one store write; [`Tracked::restore`] returns them to the record.
    fn lend(&mut self, key: &Key, _loan: sealed::Loan) -> Result<Vec<u8>, CodecError> {
        self.encoded(key)
    }

    /// Takes back the bytes [`Tracked::lend`] handed over.
    fn restore(&mut self, _bytes: Vec<u8>, _loan: sealed::Loan) {}

    /// The store instance the value names; a record kind that names none returns `None`.
    fn namespace(&self) -> Option<Namespace> {
        None
    }

    /// Decodes a value the store returned, taking ownership of its bytes.
    fn decoded(bytes: Vec<u8>) -> Result<Self, CodecError> {
        Self::decode(&bytes)
    }

    /// Checks the value read or committed at `version` under `key` and raises the watermark to it, returning
    /// whether the watermark changed; a record kind without a watermark entry returns `Ok(false)`. A regression
    /// returns before the watermark changes.
    fn observe(
        &self,
        _key: Key,
        _version: Version,
        _mark: &mut Watermark,
    ) -> Result<bool, Regression> {
        Ok(false)
    }

    /// Records in the watermark what the client adopts from its own acknowledged write of `self`.
    fn adopt(&self, _mark: &mut Watermark) {}
}

impl Tracked for ShardRecord {
    fn names(&self, key: &Key) -> bool {
        *key == Key::Shard(self.shard)
    }

    /// A `Shared` record that holds a label or a binding encodes bytes that decode without them, so `encoded`
    /// returns `Field` for it before any request.
    fn encoded(&self, key: &Key) -> Result<Vec<u8>, CodecError> {
        let bytes = self.encode();
        match Self::decode(&bytes) {
            Ok(decoded) if decoded == *self && decoded.names(key) && self.storable() => Ok(bytes),
            Ok(_) => Err(CodecError::Field),
            Err(error) => Err(error),
        }
    }

    /// Encoding errors take precedence over `CodecError::Version` when [`ShardRecord::creatable`] rejects the
    /// record. A named checkpoint must identify an activated session of the record's generation at or below
    /// `g * 2^32 + 2E`; any other name returns `CodecError::Field` before the `creatable` check.
    ///
    /// `creation` returns `CodecError::PageCap` with both sizes when the page cap exceeds the smallest
    /// [`Store::limit`] of the record's page keys, after the [`ShardRecord::loadable`] check and before the
    /// `creatable` check.
    fn creation(&self, key: &Key, store: &impl Store) -> Result<Vec<u8>, CodecError> {
        let bytes = self.encoded(key)?;
        if !self.names_own_session() || !crate::storage::page_coverage::fence_fits(self.pages) {
            return Err(CodecError::Field);
        }
        self.loadable()?;
        let cap = u64::from(self.page_cap.get());
        let limit = (0..self.pages.get())
            .map(|page| store.limit(&Key::Page(self.shard, page)))
            .min()
            .map_or(0, |limit| u64::try_from(limit).unwrap_or(u64::MAX));
        if cap > limit {
            return Err(CodecError::PageCap { cap, limit });
        }
        match self.creatable() {
            true => Ok(bytes),
            false => Err(CodecError::Version),
        }
    }

    fn namespace(&self) -> Option<Namespace> {
        Some(self.namespace)
    }

    fn observe(
        &self,
        key: Key,
        version: Version,
        mark: &mut Watermark,
    ) -> Result<bool, Regression> {
        mark.check_checkpoint(self)?;
        mark.check_presence(self, version)?;
        let raised = mark.observe(key, (version, (self.generation.get(), self.attempts)))?;
        // A presence that differs from the one the mark held is written with the mark, so the log holds what
        // the client last observed: a client that reopens compares it as this one does.
        let noted = mark.note_presence(self);
        Ok(raised || noted)
    }

    fn adopt(&self, mark: &mut Watermark) {
        mark.adopt_checkpoint(self);
    }
}

impl Tracked for CoveragePage {
    fn names(&self, key: &Key) -> bool {
        matches!(key, Key::Page(..))
    }

    /// A page decodes back exactly when its entry count fits the encoding's `u32` length field, so the client
    /// encodes a page that names `key` once. A page that names another format than the one this build writes
    /// returns `Version` (PAGE-WRITES).
    fn encoded(&self, key: &Key) -> Result<Vec<u8>, CodecError> {
        if self.format != PageFormat::Hashed {
            return Err(CodecError::Version);
        }
        u32::try_from(self.entries.len()).map_err(|_| CodecError::Length)?;
        self.names(key)
            .then(|| self.encode())
            .ok_or(CodecError::Field)
    }

    /// Decodes the page in place, reusing the store's buffer for its entries.
    fn decoded(bytes: Vec<u8>) -> Result<Self, CodecError> {
        Self::decode_owned(bytes)
    }

    fn observe(
        &self,
        key: Key,
        version: Version,
        mark: &mut Watermark,
    ) -> Result<bool, Regression> {
        mark.observe(key, (version, (self.fence, 0)))
    }
}

impl Tracked for VolumeRecord {
    fn names(&self, key: &Key) -> bool {
        matches!(key, Key::Volume(volume) if *volume == self.volume)
    }

    fn observe(
        &self,
        _key: Key,
        version: Version,
        mark: &mut Watermark,
    ) -> Result<bool, Regression> {
        mark.observe_volume(self.volume, version).map(|()| false)
    }

    /// [`Record::decode`], which a test build counts ([`probe::volume_decodes`]).
    #[cfg(test)]
    fn decoded(bytes: Vec<u8>) -> Result<Self, CodecError> {
        probe::decoded_volume();
        Self::decode(&bytes)
    }
}

/// A test build's count of the volume-record decodes the clients of a thread make for their reads.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::Cell;

    thread_local! {
        static VOLUME_DECODES: Cell<u64> = const { Cell::new(0) };
    }

    /// Counts one decode of a volume record's stored bytes for a read on this thread.
    pub(super) fn decoded_volume() {
        VOLUME_DECODES.with(|count| count.set(count.get() + 1));
    }

    /// The decodes of a volume record's stored bytes that the clients of this thread made for their reads since
    /// the thread started. A write's check of its own encoding stands outside the count.
    pub(crate) fn volume_decodes() -> u64 {
        VOLUME_DECODES.with(Cell::get)
    }
}

impl Tracked for Census {
    fn names(&self, key: &Key) -> bool {
        *key == Key::Standbys(self.zone())
    }

    fn lend(&mut self, key: &Key, _loan: sealed::Loan) -> Result<Vec<u8>, CodecError> {
        let named = self.names(key);
        let bytes = Census::lend(self)?;
        if named {
            return Ok(bytes);
        }
        Census::restore(self, bytes);
        Err(CodecError::Field)
    }

    fn restore(&mut self, bytes: Vec<u8>, _loan: sealed::Loan) {
        Census::restore(self, bytes);
    }

    fn decoded(bytes: Vec<u8>) -> Result<Self, CodecError> {
        Self::decode_owned(bytes)
    }
}

impl Tracked for Receipt {
    fn names(&self, key: &Key) -> bool {
        *key == Key::Replacement(self.request.shard)
    }

    fn creation(&self, key: &Key, _store: &impl Store) -> Result<Vec<u8>, CodecError> {
        let fence = self.fence.is_some() && !loss::marks_written();
        let judged = self.judged.is_some() && !loss::judged_written();
        if fence || judged {
            return Err(CodecError::Version);
        }
        if self.cause != Cause::Loss {
            return Err(CodecError::Field);
        }
        self.encoded(key)
    }

    fn admits(&self, prior: &Self) -> Result<(), SuccessorRule> {
        let attempt = |receipt: &Self| (receipt.request, receipt.attempt, receipt.fence);
        let tenure = |receipt: &Self| (receipt.request, receipt.judged);
        let fence = self.fence.is_some() && attempt(prior) != attempt(self);
        let judged = self.judged.is_some() && tenure(prior) != tenure(self);
        let caused =
            self.cause != Cause::Loss && (prior.request, prior.cause) != (self.request, self.cause);
        let unwritten = (fence && !loss::marks_written())
            || (judged && !loss::judged_written())
            || (caused && !loss::causes_written());
        match unwritten {
            true => Err(SuccessorRule::State),
            false => Ok(()),
        }
    }

    fn namespace(&self) -> Option<Namespace> {
        Some(self.request.namespace)
    }
}

/// The one store client. It makes one store call at a time and adopts a value only from its own acknowledged
/// write. Whenever a call returns while the client is not withdrawn, the watermark it checks results against equals
/// the one its log holds.
///
/// Callers outside the crate flip generations through the gated `Reconciler::flip_to` and `Reconciler::flip_for`
/// methods. `Client::flip`, `Client::retire` and `Client::supersede` are crate-private:
///
/// ```compile_fail,E0624
/// use kestrike::storage::store::{Client, Store, WatermarkLog};
/// fn named<S: Store, L: WatermarkLog>() {
///     let _ = Client::<S, L>::flip;
/// }
/// ```
///
/// ```compile_fail,E0624
/// use kestrike::storage::store::{Client, Store, WatermarkLog};
/// fn named<S: Store, L: WatermarkLog>() {
///     let _ = Client::<S, L>::retire;
/// }
/// ```
///
/// ```compile_fail,E0624
/// use kestrike::storage::store::{Client, Store, WatermarkLog};
/// fn named<S: Store, L: WatermarkLog>() {
///     let _ = Client::<S, L>::supersede;
/// }
/// ```
///
/// ```compile_fail,E0624
/// use kestrike::storage::store::{Client, Store, WatermarkLog};
/// fn named<S: Store, L: WatermarkLog>() {
///     let _ = Client::<S, L>::drop_checkpoint;
/// }
/// ```
///
/// Callers outside the crate can name `Client::bump`:
///
/// ```
/// use kestrike::storage::store::{Client, Store, WatermarkLog};
/// fn named<S: Store, L: WatermarkLog>() {
///     let _ = Client::<S, L>::bump;
/// }
/// ```
pub struct Client<S, L> {
    store: S,
    log: L,
    mark: Watermark,
    /// The first cause that withdrew the client; the client is admitted exactly while it reads [`Alarm::Clear`].
    alarm: Alarm,
    tally: Tally,
    /// The decode of the last volume record [`Client::read_volume`] decoded (VOLUME-MEMO).
    volumes: VolumeMemo,
    watch: Option<Watch>,
    /// `beside` holds page writes during [`Client::replace_beside`] and is `None` otherwise.
    beside: Option<Beside>,
    asking: bool,
    again: Option<(u64, u64)>,
    patient: bool,
    silent: u64,
}

/// `Beside` groups page writes and their results for one [`Client::replace_beside`] call.
#[derive(Default)]
struct Beside {
    /// `issued` holds checked writes awaiting submission to the store.
    issued: Vec<(Key, Write)>,
    passed: Vec<(usize, CoveragePage, Instance)>,
    results: Vec<Result<(Read<CoveragePage>, bool), StoreError>>,
}

/// The writes of one store call, and for each its place among the results, the value it writes and the instance
/// of the read it conditions on, which [`Client::same_store`] held to the store's ahead of the call.
type Group<'g, R> = (&'g mut Vec<(Key, Write)>, &'g mut Vec<(usize, R, Instance)>);

/// What a store reports of itself. A read asks it ahead of its request and holds the answer to it, so that no
/// call of the store stands between a request's answer and the checks, the raise and the log write behind it
/// (WATERMARK). No call keeps one for a later call.
#[derive(Clone, Copy)]
struct Reported {
    namespace: Namespace,
    instance: Instance,
}

/// The rule a replacement is held to over the value it replaces: the record's successor rule, or for a fence's
/// page writes [`CoveragePage::fences`].
type Rule<R> = fn(&R, &R) -> Result<(), SuccessorRule>;

pub type Watch = Box<dyn FnMut(u64, u64) + Send>;

impl<S: Store, L: WatermarkLog> Client<S, L> {
    /// A client over `store` whose results are checked against the watermark `log` holds. A host records
    /// [`Watermark::default`] to its log before its first open, and only then. The client takes the watermark from
    /// [`WatermarkLog::reload`], which makes the watermark it returns durable before the client issues a
    /// request: behind a record whose directory sync was unconfirmed, or a raise whose sync did not return,
    /// each mark the reload read is durable at the value it read, its value before or after that write. The
    /// open promises nothing of the interrupted record or raise itself. A sync that reported a
    /// failed writeback stands outside that, as [`WatermarkLog::reload`] states: behind one, an open that
    /// succeeds is no proof that the log's bytes and its directory entry reached the device, and a caller that
    /// saw the failure does not take the next open's success for a repair. The failure is held by the process
    /// that saw it alone: no opener carries it across a restart.
    ///
    /// # Errors
    ///
    /// The log's reload error; a log that holds no watermark reports `NotFound`.
    pub fn open(store: S, mut log: L) -> io::Result<Self> {
        let mark = log.reload()?.without_volume_marks();
        Ok(Self {
            store,
            log,
            mark,
            alarm: Alarm::Clear,
            tally: Tally::default(),
            volumes: VolumeMemo::default(),
            watch: None,
            beside: None,
            asking: false,
            again: None,
            patient: true,
            silent: 0,
        })
    }

    /// Whether a regression, a namespace mismatch or a log failure withdrew the client, which then refuses every
    /// request with [`StoreError::Withdrawn`].
    pub fn withdrawn(&self) -> bool {
        self.alarm != Alarm::Clear
    }

    pub fn pause(&mut self, us: u64) -> Option<u64> {
        self.store.pause(us)
    }

    pub fn watch(&mut self, watch: Option<Watch>) -> Option<Watch> {
        std::mem::replace(&mut self.watch, watch)
    }

    pub fn gained(&mut self, begun_us: u64, at_us: u64) {
        if let Some(watch) = &mut self.watch {
            watch(begun_us, at_us);
        }
    }

    #[cfg(test)]
    pub fn watermark(&self) -> &Watermark {
        &self.mark
    }

    /// The outcomes the client tallied since it opened (MONITORS-OBSERVE).
    pub fn outcomes(&self) -> Tally {
        self.tally
    }

    /// The first cause that withdrew the client, [`Alarm::Clear`] while it is admitted (MONITORS-OBSERVE).
    pub fn alarm(&self) -> Alarm {
        self.alarm
    }

    /// Counts short asks that ended [`Pace::Silent`] since [`Client::open`] (ASK-GIVES-WAY). Each such ask also
    /// counts as an unknown outcome in [`Client::outcomes`].
    pub fn silent(&self) -> u64 {
        self.silent
    }

    pub fn call_times(&self) -> Option<CallTimes> {
        self.store.call_times()
    }

    pub(crate) fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }

    /// During `step`, the client uses ASK-GIVES-WAY for each exact-version write. The scope ends when `step`
    /// returns or unwinds.
    pub(crate) fn asking<T>(&mut self, step: impl FnOnce(&mut Self) -> T) -> T {
        let outer = std::mem::replace(&mut self.asking, true);
        let stepped = panic::catch_unwind(AssertUnwindSafe(|| step(&mut *self)));
        self.asking = outer;
        stepped.unwrap_or_else(|payload| panic::resume_unwind(payload))
    }

    pub(crate) fn again<T>(&mut self, holds: (u64, u64), step: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.again.replace(holds);
        let stepped = panic::catch_unwind(AssertUnwindSafe(|| step(&mut *self)));
        self.again = outer;
        stepped.unwrap_or_else(|payload| panic::resume_unwind(payload))
    }

    /// Reads `key`, checks the value against the watermark and raises it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Regression`] withdraws the client, including for an absent record the watermark holds and for
    /// bytes at or below the watermark's version that do not decode as a record of `key`. Such bytes above that
    /// version, or for a key without a mark, return [`StoreError::Codec`].
    /// [`StoreError::Namespace`] withdraws it for a shard record of another store instance, after the read and before
    /// the watermark observes the value.
    pub fn read<R: Tracked>(&mut self, key: Key) -> Result<Read<R>, StoreError> {
        let read = self.read_one(key);
        self.settle_one(read)
    }

    /// Reads `key` as [`Client::read`] does and retries [`ReadFailure::Lost`] once when `resends` permits.
    ///
    /// # Errors
    ///
    /// The errors of [`Client::read`].
    pub(crate) fn read_resent<R: Tracked>(
        &mut self,
        key: Key,
        resends: &mut Resends<'_>,
    ) -> Result<Read<R>, StoreError> {
        let read = self.fetch(key, R::decoded, resends);
        self.settle_one(read)
    }

    /// Reads `key` as [`Client::read`] does. The result carries `sent_at`, a serving-clock sample the caller took
    /// before the call. Only a read made here builds a [`Naming`].
    ///
    /// # Errors
    ///
    /// The errors of [`Client::read`].
    pub(crate) fn read_sent<R: Tracked>(
        &mut self,
        key: Key,
        sent_at: u64,
    ) -> Result<Read<R>, StoreError> {
        let read = self.read_one(key).map(|(mut read, raised)| {
            read.sent_at = Some(sent_at);
            (read, raised)
        });
        self.settle_one(read)
    }

    /// Reads `key` as [`Client::read`] does and calls `admits` on the record after the watermark check and
    /// before the log write. The client withdraws with [`Alarm::Log`] while `admits` runs because any mark
    /// the read raised exists in memory alone (WATERMARK). If `admits` returns `Err(e)`, the client remains
    /// withdrawn with that alarm, and the call returns `Ok(Err(e))`.
    ///
    /// # Errors
    ///
    /// `read_one` can return a `StoreError` before `admits` runs. After `admits` succeeds, `settle_one` can
    /// return a `StoreError` while recording a raised watermark.
    pub(crate) fn read_where<R: Tracked, E>(
        &mut self,
        key: Key,
        admits: impl FnOnce(&R) -> Result<(), E>,
    ) -> Result<Result<Read<R>, E>, StoreError> {
        let (read, raised) = self.read_one(key)?;
        let alarm = self.alarm;
        self.withdraw(Alarm::Log);
        if let Err(refused) = admits(read.value()) {
            return Ok(Err(refused));
        }
        self.alarm = alarm;
        self.settle_one(Ok((read, raised))).map(Ok)
    }

    /// # Errors
    ///
    /// Each key's result carries [`Client::read`]'s errors. When the log fails to make the raised marks durable, the
    /// client withdraws and replaces every `Ok` result whose key is among the raised keys with [`StoreError::Log`],
    /// including a read of a repeated key that raised nothing itself.
    pub fn read_all<R: Tracked>(&mut self, keys: &[Key]) -> Vec<Result<Read<R>, StoreError>> {
        self.read_until(keys, usize::MAX, |_| false)
    }

    /// Reads `keys` as [`Client::read_all`] does, in store calls of at most `width(bytes).min(AT_ONCE)` keys. A key
    /// whose first send returns [`ReadFailure::Lost`] gets one retry if `resends` admits it.
    ///
    /// # Errors
    ///
    /// The errors of [`Client::read_all`].
    pub(crate) fn read_all_resent<R: Tracked>(
        &mut self,
        keys: &[Key],
        bytes: usize,
        resends: &mut Resends<'_>,
    ) -> Vec<Result<Read<R>, StoreError>> {
        let width = self.width(bytes).min(AT_ONCE);
        self.read_groups(keys, width, resends, |_| false)
    }

    /// `read_until` reads records of at most `bytes` bytes by key and passes each result to `refuses` in key order
    /// before the log write. The first
    /// result for which `refuses` answers `true` ends the reads. One log write then makes every mark raised by
    /// those reads durable, including the refused result's mark,
    /// and none is made where they raised no mark; the results of the keys read return after it, in key order, the
    /// refused one last. `refuses` sees the record a read returned, or the read's error, and no [`Read`]: no witness
    /// of a read stands ahead of the log write that makes its mark durable. What a caller decides from a record it
    /// was shown stands only with the returned result of the same key. A read or a `refuses` that unwinds withdraws
    /// the client before the unwind leaves the call.
    ///
    /// # Errors
    ///
    /// Those of [`Client::read_all`] for the keys read: a failed log write replaces each `Ok` result of a raised
    /// key with [`StoreError::Log`], the refused result where its key is among them. A refused result whose key
    /// raised no mark returns as it was read, so the log's error shows in the results of the raised keys and not
    /// always in the refused one.
    pub(in crate::storage) fn read_until<R: Tracked>(
        &mut self,
        keys: &[Key],
        bytes: usize,
        refuses: impl FnMut(Result<&R, StoreError>) -> bool,
    ) -> Vec<Result<Read<R>, StoreError>> {
        let width = self.width(bytes);
        self.read_groups(keys, width, &mut Resends::none(), refuses)
    }

    fn read_groups<R: Tracked>(
        &mut self,
        keys: &[Key],
        width: usize,
        resends: &mut Resends<'_>,
        mut refuses: impl FnMut(Result<&R, StoreError>) -> bool,
    ) -> Vec<Result<Read<R>, StoreError>> {
        let results = self.batch(|client| {
            let mut results = Vec::with_capacity(keys.len());
            let mut ended = false;
            let mut rest = keys;
            while !rest.is_empty() {
                // The loop judges each read of a key before it issues another read of that key.
                let most = rest.len().min(width);
                let repeat = (1..most).find(|&at| rest[..at].contains(&rest[at]));
                let (group, later) = rest.split_at(repeat.unwrap_or(most));
                rest = later;
                let issued = client.admit().is_ok();
                // Asked once for the group, ahead of its request; an unwind here stands under the batch's guard.
                let reported = issued.then(|| client.reported());
                let mut items = match issued {
                    true => client.sent_all(group, resends).into_iter(),
                    false => Vec::new().into_iter(),
                };
                for &key in group {
                    let item = items.next().unwrap_or(Err(Unavailable));
                    if ended {
                        if issued {
                            let _ = client.available(&key, item);
                        }
                        continue;
                    }
                    let read = match reported {
                        Some(reported) => client.taken(key, item, R::decoded, reported),
                        None => Err(StoreError::Withdrawn),
                    };
                    let shown = read.as_ref().map(|(read, _)| read.value());
                    ended = refuses(shown.map_err(|&error| error));
                    results.push(read);
                }
                if ended {
                    break;
                }
            }
            results
        });
        self.settle(results)
    }

    /// # Errors
    ///
    /// The errors of [`Client::read`].
    pub(crate) fn read_census(
        &mut self,
        key: Key,
        memo: &Option<Census>,
    ) -> Result<Read<Census>, StoreError> {
        self.read_census_resent(key, memo, &mut Resends::none())
    }

    pub(crate) fn read_census_resent(
        &mut self,
        key: Key,
        memo: &Option<Census>,
        resends: &mut Resends<'_>,
    ) -> Result<Read<Census>, StoreError> {
        let read = self.fetch(key, |bytes| Census::decode_like(bytes, memo), resends);
        self.settle_one(read)
    }

    /// Reads the record of `volume` as [`Client::read`] does, through the client's memo (VOLUME-MEMO): stored bytes
    /// equal to those the memo keeps return the kept value in place of a decode, under this read's version and
    /// every check of a read. A read
    /// that unwinds leaves the memo empty.
    ///
    /// # Errors
    ///
    /// The errors of [`Client::read`].
    pub fn read_volume(&mut self, volume: VolumeId) -> Result<Read<VolumeRecord>, StoreError> {
        let mut memo = std::mem::take(&mut self.volumes);
        let none = &mut Resends::none();
        let read = self.fetch(Key::Volume(volume), |bytes| memo.decoded(bytes), none);
        self.volumes = memo;
        self.settle_one(read)
    }

    /// The client requests the volume and shard records in one [`Store::read_all`] call. The client retries the
    /// shard read when the volume read succeeds without reusing the watermark version, unless the paired shard
    /// result is an error and the client is withdrawn. The client uses the same `sent_at` for the paired shard
    /// read and the retry. When the retry returns [`StoreError::Unavailable`] and the paired shard read succeeded,
    /// the client returns the paired shard read and [`StoreError::Unavailable`] for the volume read.
    ///
    /// # Errors
    ///
    /// If `admit` fails, the client returns its error for both reads before contacting the store.
    pub(crate) fn read_view(
        &mut self,
        volume: VolumeId,
        shard: Shard,
        sent_at: u64,
    ) -> (
        Result<Read<VolumeRecord>, StoreError>,
        Result<Read<ShardRecord>, StoreError>,
    ) {
        if let Err(error) = self.admit() {
            return (Err(error), Err(error));
        }
        let keys = [Key::Volume(volume), Key::Shard(shard)];
        let reported = self.reported();
        let mut memo = std::mem::take(&mut self.volumes);
        let mut items = whole(self.store.read_all(&keys), keys.len()).into_iter();
        let mut item = || items.next().unwrap_or(Err(Unavailable));
        let (first, second) = (item(), item());
        let stood = matches!(&first, Ok(Some(item)) if self.mark.reuses(&keys[0], item.version));
        let read = self.taken(keys[0], first, |bytes| memo.decoded(bytes), reported);
        self.volumes = memo;
        let volume = self.settle_one(read);
        let paired = self.taken(keys[1], second, <ShardRecord as Tracked>::decoded, reported);
        let paired = paired.map(|(mut read, raised)| {
            read.sent_at = Some(sent_at);
            (read, raised)
        });
        let paired = self.settle_one(paired);
        match paired {
            Err(_) if self.withdrawn() => (volume, paired),
            _ if volume.is_ok() && !stood => match self.read_sent(keys[1], sent_at) {
                Err(StoreError::Unavailable) if paired.is_ok() => {
                    (Err(StoreError::Unavailable), paired)
                }
                again => (volume, again),
            },
            _ => (volume, paired),
        }
    }

    /// The bytes and the value the volume memo keeps.
    #[cfg(test)]
    pub(crate) fn kept_volume(&self) -> Option<(&[u8], &VolumeRecord)> {
        self.volumes.kept()
    }

    fn read_one<R: Tracked>(&mut self, key: Key) -> Result<(Read<R>, bool), StoreError> {
        self.fetch(key, R::decoded, &mut Resends::none())
    }

    /// Reads `key` as [`Client::read`] does, decoding the store's bytes with `decode`, and returns the read and
    /// whether its mark rose in memory; settling makes the raised mark durable. It asks the store what it reports
    /// of itself ahead of the request.
    fn fetch<R: Tracked>(
        &mut self,
        key: Key,
        decode: impl FnOnce(Vec<u8>) -> Result<R, CodecError>,
        resends: &mut Resends<'_>,
    ) -> Result<(Read<R>, bool), StoreError> {
        self.admit()?;
        let reported = self.reported();
        let read = self.sent(&key, resends);
        self.taken(key, read, decode, reported)
    }

    /// Judges a read's answer against what the store `reported` ahead of the request and against the watermark,
    /// and raises the mark in memory. It calls the store at no place, so nothing that can unwind stands between
    /// the answer and its compare with the mark, or between that compare and the raise (WATERMARK).
    fn taken<R: Tracked>(
        &mut self,
        key: Key,
        read: Result<Option<Item>, Unavailable>,
        decode: impl FnOnce(Vec<u8>) -> Result<R, CodecError>,
        reported: Reported,
    ) -> Result<(Read<R>, bool), StoreError> {
        let item = self.available(&key, read)?;
        self.admit()?;
        let Some(Item { version, value }) = item else {
            self.mark
                .absent(key)
                .map_err(|regression| self.regress(regression))?;
            return Err(StoreError::Absent);
        };
        let decoded = decode(value).and_then(|value| {
            (value.names(&key))
                .then_some(value)
                .ok_or(CodecError::Field)
        });
        let value = match decoded {
            Ok(value) => value,
            // WATERMARK: a decode failure at or below the held version is a regression.
            Err(_) if self.mark.held(&key).is_some_and(|held| version <= held) => {
                return Err(self.regress(Regression::Value(key)));
            }
            Err(error) => return Err(StoreError::Codec(error)),
        };
        self.named(&value, reported.namespace)?;
        let raised = value
            .observe(key, version, &mut self.mark)
            .map_err(|regression| self.regress(regression))?;
        Ok((
            Read {
                key,
                version,
                value,
                sent_at: None,
                instance: reported.instance,
            },
            raised,
        ))
    }

    /// Creates `key` holding `value` when the record is absent, and returns the value the acknowledged create
    /// committed. For a shard record that names a checkpoint, that checkpoint becomes the one adopted at its
    /// generation, the floor [`Regression::Checkpoint`] enforces.
    ///
    /// # Errors
    ///
    /// Before any request: [`StoreError::Withdrawn`] once the client is withdrawn, [`StoreError::Namespace`], which
    /// withdraws the client, for a shard record of another store instance, and [`StoreError::Codec`] when `value`
    /// does not encode as a record of `key`. After the request: the errors of the write and of the watermark check.
    /// For a shard record outside CREATE-WITHIN-WRITES, `create` returns [`StoreError::Codec`] before issuing a
    /// request.
    /// A shard record's named checkpoint must identify an activated session of the record's generation at or below
    /// `g * 2^32 + 2E`; any other name returns [`StoreError::Codec`] with `CodecError::Field` before any request.
    pub fn create<R: Tracked>(&mut self, key: Key, value: R) -> Result<Read<R>, StoreError> {
        self.admit()?;
        self.namespaced(&value)?;
        let bytes = value
            .creation(&key, &self.store)
            .map_err(StoreError::Codec)?;
        let instance = self.store.instance();
        let version = self.submit(&key, &Write::Create(bytes))?;
        let created = self.adopt(key, version, value, instance);
        self.settle_one(created)
    }

    /// Creates the shard's `B` empty coverage pages, each by conditional create, and then its shard record. A page
    /// create refused on its condition passes only when the page it finds is empty at [`Version::FIRST`], in the
    /// format this build writes or the one before it, so a call
    /// that ended with an unknown outcome or a crash can be repeated and a page another writer changed refuses. The
    /// check reads the page through the store directly, outside [`Client::read`], because the client adopts no page
    /// state from it and keeps no watermark mark for a page it creates. It judges the page it finds against a mark
    /// the client already holds for that page, as a read does, and raises no mark.
    ///
    /// # Errors
    ///
    /// [`StoreError::Codec`] or [`StoreError::Namespace`] before any request when `record` does not encode as a shard
    /// record, [`Tracked::creation`] refuses its format, or it names another store instance;
    /// [`StoreError::Refused`] with [`Refusal::Condition`] for a page that exists with another value or version;
    /// [`StoreError::Unavailable`] when the read of such a page returns no value;
    /// [`StoreError::Regression`], which withdraws the client, when such a page reads below the mark the client holds
    /// for it, or reads absent while the client holds a mark for it.
    /// The record's named checkpoint must identify an activated session of the record's generation at or below
    /// `g * 2^32 + 2E`; any other name returns [`StoreError::Codec`] with `CodecError::Field` before any request.
    /// The record's page cap must fit within the smallest [`Store::limit`] among the shard's page keys.
    pub fn create_shard(&mut self, record: ShardRecord) -> Result<Read<ShardRecord>, StoreError> {
        self.check_shard(&record)?;
        let empty = Write::Create(CoveragePage::default().encode());
        for page in 0..record.pages.get() {
            let key = Key::Page(record.shard, page);
            match self.submit(&key, &empty) {
                Ok(_) => {}
                Err(StoreError::Refused(Refusal::Condition)) => {
                    if !self.unwritten(key)? {
                        return Err(StoreError::Refused(Refusal::Condition));
                    }
                }
                Err(error) => return Err(error),
            }
        }
        self.create(Key::Shard(record.shard), record)
    }

    pub(crate) fn check_shard(&mut self, record: &ShardRecord) -> Result<(), StoreError> {
        self.admit()?;
        self.namespaced(record)?;
        record
            .creation(&Key::Shard(record.shard), &self.store)
            .map(drop)
            .map_err(StoreError::Codec)
    }

    /// Whether the store holds the page of `key` empty at [`Version::FIRST`]. The page is checked against the
    /// watermark first, without raising it: a regression withdraws the client (WATERMARK). A page that decodes is
    /// checked as a read checks it, an absent page regresses under any mark, and a page that does not decode
    /// regresses at or below the mark's version, since every mark was raised over bytes that decoded.
    fn unwritten(&mut self, key: Key) -> Result<bool, StoreError> {
        let held = self.read_store(&key, &mut Resends::none())?;
        let Some(Item { version, value }) = held else {
            self.mark
                .absent(key)
                .map_err(|regression| self.regress(regression))?;
            return Ok(false);
        };
        let Ok(page) = CoveragePage::decoded(value) else {
            let regressed = self.mark.held(&key).is_some_and(|held| version <= held);
            if regressed {
                return Err(self.regress(Regression::Value(key)));
            }
            return Ok(false);
        };
        self.mark
            .check(key, (version, (page.fence, 0)))
            .map_err(|regression| self.regress(regression))?;
        // The empty page a build of the earlier format created blocks nothing under either format, so it counts as
        // unwritten as this build's does.
        Ok(version == Version::FIRST && page.blank())
    }

    /// Writes `next` over `read` by an exact-version compare-and-swap on `read`'s version, after the caller checked
    /// its predicate over `read`'s value, and returns the value the acknowledged write committed. For a shard record,
    /// once the committed value passes the watermark check, the checkpoint `next` names becomes the one adopted at
    /// its generation, the floor [`Regression::Checkpoint`] enforces.
    ///
    /// # Errors
    ///
    /// Before any request: [`StoreError::Withdrawn`] once the client is withdrawn, [`StoreError::Successor`] when
    /// `next` breaks [`Record::succeeds`] against `read`, [`StoreError::Namespace`], which withdraws the client, when
    /// `next` is a shard record of another store instance or `read` came from another store instance, and
    /// [`StoreError::Codec`] when `next` does not encode. After
    /// the request: [`StoreError::Refused`] when the store refused the write, [`StoreError::Unknown`] when its outcome
    /// is unknown, and [`StoreError::Regression`] or [`StoreError::Log`] after the store committed it.
    /// If [`Tracked::admits`] rejects `next`, `replace` returns [`StoreError::Successor`] before its request.
    pub fn replace<R: Tracked>(&mut self, read: &Read<R>, next: R) -> Result<Read<R>, StoreError> {
        let written = self.replace_one(read, next);
        self.settle_one(written)
    }

    /// The client checks each `(read, next)` pair as [`Client::replace`] does, submits the writes that pass in groups
    /// of at most `Client::width` distinct keys, one [`Store::write_all`] call each, and judges the outcomes in order. One
    /// log write after the last call makes every mark the acknowledged writes raised durable; the results return
    /// after that write completes.
    /// A pair checked after a withdrawal returns [`StoreError::Withdrawn`] at the client. Once a result withdraws
    /// the client, the client reports [`StoreError::Unknown`] for each later commit or unknown outcome.
    /// A step that unwinds, the iteration of `writes` included, withdraws the client before the unwind leaves the
    /// call.
    ///
    /// # Errors
    ///
    /// Each pair's result carries [`Client::replace`]'s errors, with [`StoreError::Throttled`] for a write the store
    /// throttled. When the log fails to make the raised marks durable,
    /// the client withdraws and replaces every `Ok` result whose key is among the raised keys with
    /// [`StoreError::Log`]; the store may hold the written value.
    pub fn replace_all<'r, R: Tracked + 'r>(
        &mut self,
        writes: impl IntoIterator<Item = (&'r Read<R>, R)>,
    ) -> Vec<Result<Read<R>, StoreError>> {
        let results = self.batch(|client| client.exact_all(usize::MAX, R::succeeds, writes));
        self.settle(results)
    }

    /// A tenure's fence writes of `pages`: [`Client::replace_all`] with store calls sized for pages of at most
    /// `bytes` bytes, and with each page held to [`CoveragePage::fences`] in place of its successor rule. So it is
    /// the one write that stores in format 2 a page read in format 1 (PAGE-WRITES); its caller has asked the table
    /// of the formats for each page it read.
    pub(in crate::storage) fn fence_within<'r>(
        &mut self,
        bytes: usize,
        pages: impl IntoIterator<Item = (&'r Read<CoveragePage>, CoveragePage)>,
    ) -> Vec<Result<Read<CoveragePage>, StoreError>> {
        let results = self.batch(|client| client.exact_all(bytes, CoveragePage::fences, pages));
        self.settle(results)
    }

    /// The client checks each write of `pages` as [`Client::replace_all`] does and holds the leading run of writes
    /// on distinct keys, at most `Client::width - 1` of them, while `lead` runs. The first write that `lead` submits
    /// through [`Client::exact_one`] leaves in one [`Store::write_all`] call behind the held writes. The client
    /// judges that call's outcomes in order, as [`Client::replace_all`] does, and one log write makes every mark
    /// the call raised durable before the lead's result returns to `lead`. When `lead` returns, the client sends
    /// the remaining held writes in one call. The remaining writes of `pages` follow as [`Client::replace_all`]
    /// sends them. The results return in the order of `pages`, with `lead`'s value.
    ///
    /// A withdrawn client resolves each held write locally with [`StoreError::Withdrawn`]. When `lead` unwinds,
    /// the client drops the held writes before the unwind leaves the call.
    ///
    /// # Errors
    ///
    /// Each page result carries [`Client::replace_all`]'s errors.
    pub(crate) fn replace_beside<'r, T>(
        &mut self,
        pages: impl IntoIterator<Item = (&'r Read<CoveragePage>, CoveragePage)>,
        lead: impl FnOnce(&mut Self) -> T,
    ) -> (Vec<Result<Read<CoveragePage>, StoreError>>, T) {
        let mut pages = pages.into_iter().peekable();
        let mut held = Beside::default();
        let width = self.width(usize::MAX) - 1;
        let group = (&mut held.issued, &mut held.passed);
        self.stage(
            &mut pages,
            width,
            CoveragePage::succeeds,
            group,
            &mut held.results,
        );
        let outer = self.beside.replace(held);
        let led = panic::catch_unwind(AssertUnwindSafe(|| lead(&mut *self)));
        let held = std::mem::replace(&mut self.beside, outer).unwrap_or_default();
        let led = led.unwrap_or_else(|payload| panic::resume_unwind(payload));
        let Beside {
            mut issued,
            mut passed,
            mut results,
        } = held;
        let rest = self.batch(|client| {
            if !issued.is_empty() {
                client.send((&mut issued, &mut passed), &mut results);
            }
            client.exact_all(usize::MAX, CoveragePage::succeeds, pages)
        });
        results.extend(rest);
        (self.settle(results), led)
    }

    /// Sends `write` under `key` in one [`Store::write_all`] call behind the page writes `beside` holds, judges
    /// the page writes in order, and returns `write` with its own judgment.
    fn submit_beside(&mut self, key: Key, write: Write) -> (Write, Result<Version, StoreError>) {
        let mut held = self.beside.take().unwrap_or_default();
        let last = held.issued.len();
        held.issued.push((key, write));
        let ask = self.first_ask();
        let (outcomes, pace) = match ask {
            Some(ask) => self.store.write_asked(&held.issued, ask),
            None => (self.store.write_all(&held.issued), Pace::Slow),
        };
        let outcomes = whole(outcomes, held.issued.len());
        let mut outcomes = outcomes.into_iter();
        let (key, write) = held.issued.remove(last);
        let group = (&mut held.issued, &mut held.passed);
        self.answer(group, Some(&mut outcomes), &mut held.results);
        let outcome = outcomes.next().unwrap_or(Outcome::Unknown);
        let judged = match ask {
            Some(ask) => self.judge_first(&key, &write, (outcome, pace), ask),
            None => self.judge_one(&key, &write, outcome),
        };
        self.beside = Some(held);
        (write, judged)
    }

    /// One log write makes durable the marks raised by `lead` and by the page results `beside` holds. A failed log
    /// write replaces `lead` and each such page result with [`StoreError::Log`].
    fn settle_beside<R>(
        &mut self,
        lead: Result<(Read<R>, bool), StoreError>,
    ) -> Result<(Read<R>, bool), StoreError> {
        let mut held = self.beside.take().unwrap_or_default();
        let pages = held.results.iter().filter_map(|result| match result {
            Ok((page, true)) => Some(page.key),
            _ => None,
        });
        let led = matches!(&lead, Ok((_, true)));
        let keys: Vec<Key> = pages
            .chain(lead.iter().filter(|_| led).map(|(read, _)| read.key))
            .collect();
        let logged = keys.is_empty() || self.record(&keys);
        for result in &mut held.results {
            let Ok((page, raised @ true)) = result else {
                continue;
            };
            match logged {
                true => *raised = false,
                false => {
                    self.tally.add(&page.key, Tallied::Log);
                    *result = Err(StoreError::Log);
                }
            }
        }
        self.beside = Some(held);
        match lead {
            Ok((read, true)) if !logged => {
                self.tally.add(&read.key, Tallied::Log);
                Err(StoreError::Log)
            }
            lead => lead.map(|(read, _)| (read, false)),
        }
    }

    /// Runs the steps of [`Client::replace_all`] that precede its log write, leaving raised marks in memory for
    /// the settle step.
    fn exact_all<'r, R: Tracked + 'r>(
        &mut self,
        bytes: usize,
        rule: Rule<R>,
        writes: impl IntoIterator<Item = (&'r Read<R>, R)>,
    ) -> Vec<Result<(Read<R>, bool), StoreError>> {
        let mut writes = writes.into_iter().peekable();
        let mut results = Vec::with_capacity(writes.size_hint().0);
        let width = self.width(bytes);
        let (mut issued, mut passed) = (Vec::with_capacity(AT_ONCE), Vec::with_capacity(AT_ONCE));
        loop {
            let group = (&mut issued, &mut passed);
            self.stage(&mut writes, width, rule, group, &mut results);
            if issued.is_empty() {
                debug_assert!(writes.peek().is_none(), "an empty group ends the input");
                break;
            }
            self.send((&mut issued, &mut passed), &mut results);
        }
        results
    }

    fn stage<'r, R: Tracked + 'r>(
        &mut self,
        writes: &mut std::iter::Peekable<impl Iterator<Item = (&'r Read<R>, R)>>,
        width: usize,
        rule: Rule<R>,
        (issued, passed): Group<'_, R>,
        results: &mut Vec<Result<(Read<R>, bool), StoreError>>,
    ) {
        while issued.len() < width
            && let Some((read, mut next)) =
                writes.next_if(|(read, _)| !issued.iter().any(|(key, _)| *key == read.key))
        {
            let lent = self
                .permits(read, &next, rule)
                .and_then(|()| self.same_store(read, &next))
                .and_then(|()| {
                    next.lend(&read.key, sealed::Loan(()))
                        .map_err(StoreError::Codec)
                });
            match lent {
                Ok(value) => {
                    let expect = read.version;
                    issued.push((read.key, Write::Exact { expect, value }));
                    passed.push((results.len(), next, read.instance));
                    results.push(Err(StoreError::Unknown));
                }
                Err(error) => results.push(Err(error)),
            }
        }
    }

    fn send<R: Tracked>(
        &mut self,
        (issued, passed): Group<'_, R>,
        results: &mut [Result<(Read<R>, bool), StoreError>],
    ) {
        let mut outcomes = match self.admit() {
            Ok(()) => Some(whole(self.store.write_all(issued), issued.len()).into_iter()),
            Err(_) => None,
        };
        self.answer((issued, passed), outcomes.as_mut(), results);
    }

    /// Judges each write of `issued` by the next outcome of `outcomes`, in order, and stores its result in
    /// `results`. When `outcomes` is `None`, the client records [`StoreError::Withdrawn`] for each issued write.
    fn answer<R: Tracked>(
        &mut self,
        (issued, passed): Group<'_, R>,
        mut outcomes: Option<&mut std::vec::IntoIter<Outcome>>,
        results: &mut [Result<(Read<R>, bool), StoreError>],
    ) {
        for ((key, write), (at, mut next, instance)) in issued.drain(..).zip(passed.drain(..)) {
            let judged = match &mut outcomes {
                Some(outcomes) => {
                    let outcome = outcomes.next().unwrap_or(Outcome::Unknown);
                    self.judge(&key, &write, outcome)
                }
                None => Err(StoreError::Withdrawn),
            };
            let (Write::Create(value) | Write::Exact { value, .. }) = write;
            next.restore(value, sealed::Loan(()));
            results[at] = judged.and_then(|version| self.adopt(key, version, next, instance));
        }
    }

    /// `replace_one` leaves raised marks in memory for the settle step to persist.
    fn replace_one<R: Tracked>(
        &mut self,
        read: &Read<R>,
        next: R,
    ) -> Result<(Read<R>, bool), StoreError> {
        self.permits(read, &next, R::succeeds)?;
        self.exact_one(read, next)
    }

    /// Whether `next` may replace `read` under `rule`, the record's successor rule for every write but a fence's
    /// ([`Client::fence_within`]).
    fn permits<R: Tracked>(
        &self,
        read: &Read<R>,
        next: &R,
        rule: Rule<R>,
    ) -> Result<(), StoreError> {
        self.admit()?;
        rule(next, &read.value).map_err(StoreError::Successor)?;
        next.admits(&read.value).map_err(StoreError::Successor)
    }

    /// Writes `next` over `read` by an exact-version compare-and-swap on `read`'s version, after the checks of
    /// `next`'s namespace and of `read`'s store instance (NAMESPACE) and [`Tracked::lend`], and leaves raised marks
    /// in memory for the settle step to persist. Every exact-version write goes through it or through
    /// [`Client::exact_all`], which makes the same checks, so no writer conditions
    /// a write to this client's store on a read of another store instance. The read's check refuses what the
    /// value's check passes: a value that names no namespace, and one of a store whose namespace is one value for
    /// many instances.
    fn exact_one<R: Tracked>(
        &mut self,
        read: &Read<R>,
        mut next: R,
    ) -> Result<(Read<R>, bool), StoreError> {
        self.same_store(read, &next)?;
        let value = next
            .lend(&read.key, sealed::Loan(()))
            .map_err(StoreError::Codec)?;
        let expect = read.version;
        let write = Write::Exact { expect, value };
        let held = (self.beside.as_ref()).is_some_and(|held| !held.issued.is_empty());
        if held && self.alarm == Alarm::Clear {
            return self.batch(|client| {
                let (write, submitted) = client.submit_beside(read.key, write);
                let (Write::Create(value) | Write::Exact { value, .. }) = write;
                next.restore(value, sealed::Loan(()));
                let adopted = submitted
                    .and_then(|version| client.adopt(read.key, version, next, read.instance));
                client.settle_beside(adopted)
            });
        }
        let (write, submitted) = match self.first_ask() {
            Some(ask) => {
                let alone = [(read.key, write)];
                let (outcomes, pace) = self.store.write_asked(&alone, ask);
                let outcome = whole(outcomes, 1).pop().unwrap_or(Outcome::Unknown);
                let [(key, write)] = alone;
                let judged = self.judge_first(&key, &write, (outcome, pace), ask);
                (write, judged)
            }
            None => {
                let submitted = self.submit(&read.key, &write);
                (write, submitted)
            }
        };
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        next.restore(value, sealed::Loan(()));
        self.adopt(read.key, submitted?, next, read.instance)
    }

    /// Flips the shard of `read` to its spare: writes [`flipped`]'s record by an exact-version compare-and-swap on
    /// `read`'s version. The caller must first make the spare, hold and receipt checks that `Reconciler::flip_to` and
    /// `Reconciler::flip_for` make under their gates.
    ///
    /// # Errors
    ///
    /// [`StoreError::Flip`] before any request when `read` names no spare distinct from its active volume or is at
    /// the last generation, and [`StoreError::Namespace`], which withdraws the client, when `read`'s record names
    /// another store instance or `read` came from one.
    pub(crate) fn flip(&mut self, read: &Read<ShardRecord>) -> Result<Flipped, StoreError> {
        self.admit()?;
        let next = flipped(&read.value).map_err(StoreError::Flip)?;
        self.shard_write(read, &next)?;
        Ok(Flipped::of(&next))
    }

    /// If [`superseded`] returns a record for `read`'s value, the client writes it with a compare-and-swap on
    /// `read`'s version.
    ///
    /// # Errors
    ///
    /// Before request dispatch, `supersede` can return either [`StoreError::Withdrawn`] or [`StoreError::Flip`].
    pub(crate) fn supersede(
        &mut self,
        read: &Read<ShardRecord>,
        volume: VolumeId,
        host: Host,
    ) -> Result<Flipped, StoreError> {
        self.admit()?;
        let next = superseded(&read.value, volume, host).map_err(StoreError::Flip)?;
        let written = self.shard_write(read, &next);
        #[cfg(test)]
        if crate::failover::loss::tests::planted(crate::failover::loss::tests::Plant::Unconditional)
            && written == Err(StoreError::Refused(Refusal::Condition))
        {
            let current = self.read::<ShardRecord>(read.key)?;
            self.shard_write(&current, &next)?;
            return Ok(Flipped::of(&next));
        }
        written.map(|_| Flipped::of(&next))
    }

    /// If [`Retirement::admit`] approves removing the spare from `read`'s value, the client writes the updated value
    /// with a compare-and-swap on `read`'s version.
    ///
    /// # Errors
    ///
    /// If [`Retirement::admit`] rejects `read`'s value, the client returns [`StoreError::Stale`] before sending a
    /// store request. If admission accepts a request for the active volume, the client returns
    /// [`StoreError::Stale`] with [`Stale::Volume`] before sending a store request: `Reconciler::flip_for` handles
    /// that case through [`Client::flip`]. Other errors are those of [`Client::replace`].
    pub(crate) fn retire(
        &mut self,
        read: &Read<ShardRecord>,
        request: &Retirement,
    ) -> Result<Read<ShardRecord>, StoreError> {
        self.admit()?;
        match request.admit(&read.value).map_err(StoreError::Stale)? {
            Admitted::Flip => Err(StoreError::Stale(Stale::Volume)),
            Admitted::DropSpare => self.replace(
                read,
                ShardRecord {
                    spare: None,
                    ..read.value
                },
            ),
        }
    }

    /// Bumps `E` from `n`, the value `read` holds, to `n + 1` at `read`'s generation by an exact-version
    /// compare-and-swap on `read`'s version. The caller verifies that `read`'s value names its host as owner
    /// before calling. `bump` adopts the committed record's checkpoint at the record's generation.
    ///
    /// # Errors
    ///
    /// [`StoreError::AttemptsExhausted`] before any request when `n` is
    /// [`ATTEMPTS_MAX`](crate::failover::records::ATTEMPTS_MAX), and [`StoreError::Namespace`], which withdraws the
    /// client, when `read`'s record names another store instance or `read` came from one. `Log` and `Regression`
    /// follow a committed write.
    pub fn bump(&mut self, read: &Read<ShardRecord>) -> Result<Bumped, StoreError> {
        self.admit()?;
        let next = bumped(&read.value)?;
        self.consume(read, &next)
    }

    /// A single-reach bump increments `E` by one and records `binding` in one exact-version compare-and-swap on
    /// `read`'s version ([`bound`]). Only the acknowledged write returns [`Bumped`].
    ///
    /// The caller verifies that `read`'s value names its host as owner and supplies the instance and execution
    /// incarnation of that host's current execution.
    ///
    /// # Errors
    ///
    /// Before any request: [`StoreError::Withdrawn`] after an earlier withdrawal,
    /// [`StoreError::AttemptsExhausted`] when `read` holds `E` at
    /// [`ATTEMPTS_MAX`](crate::failover::records::ATTEMPTS_MAX), [`StoreError::Namespace`], which withdraws the
    /// client, when the record names another store instance or `read` came from one, and [`StoreError::Codec`] for
    /// a `read` of
    /// [`Reach::Shared`](crate::failover::records::Reach::Shared). Only the single-reach format encodes `binding`.
    /// After the request: [`StoreError::Refused`] when the class reports the write as uncommitted, including when the
    /// exact-version condition fails; [`StoreError::Unknown`] for a write that may have committed; and
    /// [`StoreError::Log`] and [`StoreError::Regression`], which withdraw the client after the store reported the
    /// commit.
    pub fn bump_bound(
        &mut self,
        read: &Read<ShardRecord>,
        binding: TenureBinding,
    ) -> Result<Bumped, StoreError> {
        self.admit()?;
        let next = bound(&read.value, binding)?;
        self.consume(read, &next)
    }

    /// The takeover CAS: writes `read`'s record with `successor` as owner, `E` consumed (`n -> n + 1`) and no standby,
    /// by an exact-version compare-and-swap on `read`'s version. Every other field is the read value's, so the
    /// retained volume keeps `g`, its identity, `ck` and the recovery manifest, and the witness names the successor.
    ///
    /// The CAS checks use `read`, `target` and `successor`. The predecessor's recorded pair and the zone loop's fence
    /// mark (`VolumeRecord::deposed`) are the caller's checks. After `read`, [`Takeover::run`] reads the active
    /// volume's record and returns `Unfenced` at step 1, before this CAS, if that record lacks the predecessor's mark
    /// (TAKEOVER-FENCE). After `read`, any other caller reads the active volume's record and sends this CAS only if
    /// the record shows the predecessor's mark.
    ///
    /// [`Takeover::run`]: crate::failover::takeover::Takeover::run
    ///
    /// # Errors
    ///
    /// [`StoreError::Stale`] with [`Stale::Target`] before any request when `read` holds another `(g, owner, E)` than
    /// `target`, names no standby or another standby than `successor`, or holds `E = 0`, before
    /// [`StoreError::AttemptsExhausted`]; otherwise the errors of [`Client::bump`].
    pub(crate) fn take_over(
        &mut self,
        read: &Read<ShardRecord>,
        target: Target,
        successor: Host,
    ) -> Result<Bumped, StoreError> {
        self.admit()?;
        let next = taken_over(&read.value, target, successor)?;
        self.consume(read, &next)
    }

    /// The planned transfer write: hands the shard to `target`, the standby `read` names, by an exact-version
    /// compare-and-swap on `read`'s version. The committed record names `target` owner at `E + 1` with no standby and
    /// keeps every other field of `read` ([`transferred`]); it activates no session, and the target's own restart bump
    /// opens its tenure.
    ///
    /// The caller owns the planned exit's order, which neither `outgoing`, `_gate` nor the record's checkpoint proves:
    /// `read` is the read the current drain's acknowledged certify committed, over the checkpoint that drain's
    /// acknowledged Publish named, and the caller stopped emitting and withdrew its authority before this call.
    /// `outgoing` names the tenure of an activated session, so a transfer conditions on that tenure only. This method
    /// reads no volume record: the caller reads the volume record of `read`'s active volume after `read` and calls
    /// this method only when that record enrolls a pair for `target`'s live attach, as [`Job::Transfer`] does. The
    /// volume read and the shard write are separate requests, so an attach end can commit between them.
    ///
    /// [`Job::Transfer`]: crate::host::lane::Job::Transfer
    ///
    /// # Errors
    ///
    /// Before any request: [`StoreError::Withdrawn`] after an earlier withdrawal, [`StoreError::Stale`] with
    /// [`Stale::Target`] and [`StoreError::AttemptsExhausted`] as [`transferred`] refuses,
    /// [`StoreError::Namespace`], which withdraws the client, when the record names another store instance or `read`
    /// came from one, and
    /// [`StoreError::Codec`] for a record the codec cannot encode. After the request: [`StoreError::Refused`] for a
    /// write the class reports uncommitted, its condition included; [`StoreError::Unknown`] for a write that may have
    /// committed, which may still commit after the call returns; and [`StoreError::Log`] and
    /// [`StoreError::Regression`], which withdraw the client after the store reported the commit. Only an acknowledged and adopted write returns
    /// [`Transferred`].
    pub fn transfer(
        &mut self,
        _gate: &StandbyGate,
        read: &Read<ShardRecord>,
        outgoing: &Outgoing,
        target: Host,
    ) -> Result<Transferred, StoreError> {
        self.admit()?;
        let next = transferred(&read.value, (outgoing.shard, outgoing.own), target)?;
        let committed = self.shard_write(read, &next)?;
        Ok(Transferred { committed })
    }

    /// The designation write: writes `read`'s record naming `standby` as its standby, by an exact-version
    /// compare-and-swap on `read`'s version. Every other field is the read value's, so the tenure `(g, owner, E)`,
    /// `ck` and the recovery manifest stay, and a takeover CAS conditioned on an earlier version fails its condition.
    ///
    /// # Errors
    ///
    /// [`StoreError::Stale`] with [`Stale::Target`] before any request when `read` holds another `(g, owner, E)`
    /// than `target`, holds `E = 0` or names `standby` as owner; [`StoreError::Codec`] before any request when the
    /// designated record has no encoding, as for a record of `Instance` or `Attached` reach; otherwise the errors of
    /// [`Client::replace`] after its request.
    pub(crate) fn designate(
        &mut self,
        read: &Read<ShardRecord>,
        target: Target,
        standby: Host,
    ) -> Result<Read<ShardRecord>, StoreError> {
        self.admit()?;
        let next = designated(&read.value, target, standby)?;
        self.shard_write(read, &next)
    }

    /// Writes `next`, the record [`bumped`], [`bound`] or [`taken_over`] computed from `read`'s value, by an
    /// exact-version compare-and-swap: the shared write of [`Client::bump`], [`Client::bump_bound`] and
    /// [`Client::take_over`].
    fn consume(
        &mut self,
        read: &Read<ShardRecord>,
        next: &ShardRecord,
    ) -> Result<Bumped, StoreError> {
        let committed = self.shard_write(read, next)?;
        Ok(Bumped { committed })
    }

    pub(crate) fn label_pending(
        &mut self,
        enrolled: &Enrolled,
        session: &crate::storage::Session,
        id: FormatId,
    ) -> Result<Enrolled, StoreError> {
        self.admit()?;
        let read = named_by(enrolled, session)?;
        let next = label_pending(&read.value, (session.shard(), session.target()), id)?;
        self.shard_write(read, &next).map(Enrolled)
    }

    /// The client marks `id` committed on the shard record of `session`'s tenure using an exact-version
    /// compare-and-swap on `enrolled`'s version ([`label_committed`]), and returns the acknowledged write as the next
    /// witness.
    ///
    /// # Errors
    ///
    /// [`StoreError::Stale`] with [`Stale::Target`] before any request when `enrolled` does not name `session`'s
    /// shard, `(g, owner, E)` and active volume; if [`label_committed`] refuses the transition, the client returns the
    /// error before calling `shard_write`.
    pub(crate) fn label_commit(
        &mut self,
        enrolled: &Enrolled,
        session: &crate::storage::Session,
        id: FormatId,
    ) -> Result<Enrolled, StoreError> {
        self.admit()?;
        let read = named_by(enrolled, session)?;
        let next = label_committed(&read.value, (session.shard(), session.target()), id)?;
        self.shard_write(read, &next).map(Enrolled)
    }

    pub(crate) fn confirm_shard(
        &mut self,
        read: &Read<ShardRecord>,
    ) -> Result<Enrolled, StoreError> {
        self.replace(read, read.value).map(Enrolled)
    }

    /// On success, `drop_checkpoint` clears the checkpoint, cut and ancestry and preserves every other field.
    ///
    /// # Errors
    ///
    /// `drop_checkpoint` returns [`StoreError::Stale`] with [`Stale::Target`] when `read.value.checkpoint !=
    /// Some(refused)` or the replacement fails `cleared`. It returns the same error before any request when
    /// [`suffix_spent`] holds for `read.value` and `session`.
    pub(crate) fn drop_checkpoint(
        &mut self,
        read: &Read<ShardRecord>,
        session: &crate::storage::Session,
        refused: NamedCheckpoint,
    ) -> Result<Read<ShardRecord>, StoreError> {
        self.admit()?;
        if !identity(&read.value, session) || suffix_spent(&read.value, session.get()) {
            return Err(StoreError::Stale(Stale::Target));
        }
        let next = dropped(&read.value, session.target(), refused)?;
        self.shard_write(read, &next)
    }

    /// Writes the flipped, bumped, taken-over, transferred or designated `next` over `read` and persists its raised
    /// marks. Its callers compute `next` from `read`'s value by the flip, the bump, the takeover, the planned transfer
    /// or the designation, the tenure changes [`Record::succeeds`] refuses, so it skips that check.
    fn shard_write(
        &mut self,
        read: &Read<ShardRecord>,
        next: &ShardRecord,
    ) -> Result<Read<ShardRecord>, StoreError> {
        let written = self.exact_one(read, *next);
        self.settle_one(written)
    }

    fn admit(&self) -> Result<(), StoreError> {
        (self.alarm == Alarm::Clear)
            .then_some(())
            .ok_or(StoreError::Withdrawn)
    }

    /// Each [`Store::read_all`] or [`Store::write_all`] call for records of at most `bytes` bytes handles at most
    /// `width(bytes)` records.
    pub(crate) fn width(&self, bytes: usize) -> usize {
        let within = self.store.call_bytes() / bytes.max(1);
        self.store.at_once().min(within).max(AT_ONCE)
    }

    /// Withdraws the client when `value` names another store instance than the store's (NAMESPACE). It asks the
    /// store for its namespace where `value` names one, so its callers stand ahead of their request.
    fn namespaced<R: Tracked>(&mut self, value: &R) -> Result<(), StoreError> {
        match value.namespace() {
            Some(_) => {
                let own = self.store.namespace();
                self.named(value, own)
            }
            None => Ok(()),
        }
    }

    /// Withdraws the client when `value` names another namespace than `own`, the one its store reported
    /// (NAMESPACE).
    fn named<R: Tracked>(&mut self, value: &R, own: Namespace) -> Result<(), StoreError> {
        if value.namespace().is_some_and(|named| named != own) {
            self.withdraw(Alarm::Namespace);
            return Err(StoreError::Namespace);
        }
        Ok(())
    }

    /// What the store reports of itself now. A read asks ahead of its request; see [`Reported`].
    fn reported(&self) -> Reported {
        Reported {
            namespace: self.store.namespace(),
            instance: self.store.instance(),
        }
    }

    /// Holds an exact-version write to its read's store, ahead of the write's request: `next` names no other
    /// namespace than the store's, and `read` carries the instance the store reports now. The write's result
    /// then carries `read`'s instance, the one compared here.
    fn same_store<R: Tracked>(&mut self, read: &Read<R>, next: &R) -> Result<(), StoreError> {
        self.namespaced(next)?;
        if read.instance != self.store.instance() {
            self.withdraw(Alarm::Namespace);
            return Err(StoreError::Namespace);
        }
        Ok(())
    }

    /// Reads `key` from the store for every client read; a store read error counts as unavailable under the key's
    /// record class. `resends` is the caller's count of second sends (RESEND).
    fn read_store(
        &mut self,
        key: &Key,
        resends: &mut Resends<'_>,
    ) -> Result<Option<Item>, StoreError> {
        let read = self.sent(key, resends);
        self.available(key, read)
    }

    fn sent(&mut self, key: &Key, resends: &mut Resends<'_>) -> Result<Option<Item>, Unavailable> {
        let first_us = resends.now_us();
        let mut read = self.store.read_cause(key);
        if read != Err(ReadFailure::Lost) {
            return read.map_err(|_| Unavailable);
        }
        let second_us = resends.now_us();
        let resent = resends.take(key, first_us.zip(second_us));
        if resent {
            self.tally.add(key, Tallied::Unavailable);
            read = self.store.read_cause(key);
            // A read lost at both sends adds the time of both to `took_us`; any other second send adds its own.
            let from_us = match read {
                Err(ReadFailure::Lost) => first_us,
                _ => second_us,
            };
            // The caller's clock, read behind the second answer and ahead of that answer's compare: the one call
            // of a caller's code at that place (WATERMARK).
            if let Some((from_us, after_us)) = from_us.zip(resends.now_us()) {
                let took_us = after_us.saturating_sub(from_us);
                resends.took_us = resends.took_us.saturating_add(took_us);
            }
        }
        if read == Err(ReadFailure::Lost) {
            resends.lost(key, resent);
        }
        read.map_err(|_| Unavailable)
    }

    fn sent_all(
        &mut self,
        keys: &[Key],
        resends: &mut Resends<'_>,
    ) -> Vec<Result<Option<Item>, Unavailable>> {
        let first_us = resends.now_us();
        let mut read = whole(self.store.read_all_cause(keys), keys.len());
        let second_us = resends.now_us();
        let lost = |item: &Result<Option<Item>, ReadFailure>| *item == Err(ReadFailure::Lost);
        let sends = first_us.zip(second_us);
        let again: Vec<usize> = (0..read.len())
            .filter(|&at| lost(&read[at]) && resends.take(&keys[at], sends))
            .collect();
        if !again.is_empty() {
            let resent: Vec<Key> = again.iter().map(|&at| keys[at]).collect();
            for key in &resent {
                self.tally.add(key, Tallied::Unavailable);
            }
            let second = whole(self.store.read_all_cause(&resent), resent.len());
            let from_us = match second.iter().any(lost) {
                true => first_us,
                false => second_us,
            };
            if let Some((from_us, after_us)) = from_us.zip(resends.now_us()) {
                let took_us = after_us.saturating_sub(from_us);
                resends.took_us = resends.took_us.saturating_add(took_us);
            }
            let mut second = second.into_iter();
            for &at in &again {
                read[at] = second.next().unwrap_or(Err(ReadFailure::Other));
            }
        }
        for at in (0..read.len()).filter(|&at| lost(&read[at])) {
            resends.lost(&keys[at], again.contains(&at));
        }
        let read = read.into_iter();
        read.map(|item| item.map_err(|_| Unavailable)).collect()
    }

    fn available(
        &mut self,
        key: &Key,
        read: Result<Option<Item>, Unavailable>,
    ) -> Result<Option<Item>, StoreError> {
        read.map_err(|_| {
            self.tally.add(key, Tallied::Unavailable);
            StoreError::Unavailable
        })
    }

    /// Submits `write` and returns the version it committed. A commit at or below the version the watermark holds
    /// for `key` is a regression: the client observed that version before this request, so the store reused it. A
    /// create commits at [`Version::FIRST`] and an exact-version write at the version after its condition's; a
    /// commit at any other version is a regression.
    fn submit(&mut self, key: &Key, write: &Write) -> Result<Version, StoreError> {
        let outcome = self.store.write(key, write);
        self.judge_one(key, write, outcome)
    }

    fn judge_one(
        &mut self,
        key: &Key,
        write: &Write,
        outcome: Outcome,
    ) -> Result<Version, StoreError> {
        self.judge(key, write, outcome)
            .map_err(|error| match error {
                StoreError::Throttled => StoreError::Unknown,
                error => error,
            })
    }

    fn ask(&self) -> Option<Ask> {
        self.asking.then_some(match self.patient {
            true => Ask::Full,
            false => Ask::Short,
        })
    }

    fn first_ask(&self) -> Option<Ask> {
        self.ask().or(self.again.map(|_| Ask::Full))
    }

    fn judge_first(
        &mut self,
        key: &Key,
        write: &Write,
        (outcome, pace): (Outcome, Pace),
        ask: Ask,
    ) -> Result<Version, StoreError> {
        match (outcome, self.again) {
            (Outcome::Throttled, Some(holds)) => self.asked_again(key, write, holds),
            _ if self.asking => self.judge_asked(key, write, (outcome, pace), ask),
            _ => self.judge_one(key, write, outcome),
        }
    }

    /// After a silent short ask, an admitted client sends the second ask (ASK-GIVES-WAY).
    fn judge_asked(
        &mut self,
        key: &Key,
        write: &Write,
        (outcome, pace): (Outcome, Pace),
        ask: Ask,
    ) -> Result<Version, StoreError> {
        if (ask, pace) != (Ask::Short, Pace::Silent) {
            let judged = self.judge_one(key, write, outcome);
            if judged.is_ok() && pace == Pace::Brisk {
                self.patient = false;
            }
            return judged;
        }
        self.tally.add(key, Tallied::Unknown);
        self.silent = self.silent.saturating_add(1);
        self.patient = true;
        self.admit().map_err(|_| StoreError::Unknown)?;
        let again = [(*key, write.clone())];
        let (outcomes, _) = self.store.write_asked(&again, Ask::Rest);
        let outcome = whole(outcomes, 1).pop().unwrap_or(Outcome::Unknown);
        match self.judge_one(key, write, outcome) {
            Err(StoreError::Refused(_)) => Err(StoreError::Unknown),
            judged => judged,
        }
    }

    fn asked_again(
        &mut self,
        key: &Key,
        write: &Write,
        (first, longest): (u64, u64),
    ) -> Result<Version, StoreError> {
        let mut hold = first.max(1);
        loop {
            self.tally.add(key, Tallied::Unknown);
            self.admit().map_err(|_| StoreError::Unknown)?;
            if self.store.pause(hold).is_none() {
                return Err(StoreError::Unknown);
            }
            let again = [(*key, write.clone())];
            let (outcomes, _) = self.store.write_asked(&again, Ask::Rest);
            let outcome = whole(outcomes, 1).pop().unwrap_or(Outcome::Unknown);
            if outcome != Outcome::Throttled {
                return match self.judge_one(key, write, outcome) {
                    Err(StoreError::Refused(_)) => Err(StoreError::Unknown),
                    judged => judged,
                };
            }
            if hold >= longest {
                self.tally.add(key, Tallied::Unknown);
                return Err(StoreError::Unknown);
            }
            hold = hold.saturating_mul(2).min(longest);
        }
    }

    /// If an earlier outcome withdraws the client, the client counts each later commit in the same
    /// [`Store::write_all`] call as unknown.
    fn judge(&mut self, key: &Key, write: &Write, outcome: Outcome) -> Result<Version, StoreError> {
        let version = match outcome {
            Outcome::Committed(version) if self.alarm == Alarm::Clear => version,
            Outcome::NotCommitted(refusal) => {
                self.tally.add(key, Tallied::Refused);
                return Err(StoreError::Refused(refusal));
            }
            Outcome::Committed(_) | Outcome::Unknown => {
                self.tally.add(key, Tallied::Unknown);
                return Err(StoreError::Unknown);
            }
            Outcome::Throttled => {
                self.tally.add(key, Tallied::Unknown);
                return Err(StoreError::Throttled);
            }
        };
        let reused = self.mark.reuses(key, version);
        let expected = match write {
            Write::Create(_) => Some(Version::FIRST),
            Write::Exact { expect, .. } => expect.next(),
        };
        if reused || expected != Some(version) {
            return Err(self.regress(Regression::Value(*key)));
        }
        Ok(version)
    }

    fn regress(&mut self, regression: Regression) -> StoreError {
        self.withdraw(match regression {
            Regression::Value(_) => Alarm::Regression,
            Regression::Checkpoint(_) => Alarm::Checkpoint,
        });
        StoreError::Regression(regression)
    }

    /// Withdraws the client, keeping the first withdrawal cause.
    fn withdraw(&mut self, cause: Alarm) {
        if self.alarm == Alarm::Clear {
            self.alarm = cause;
        }
    }

    /// Checks the value the client's own acknowledged create or exact-version write committed at `version` against
    /// the watermark, raises the mark in memory and adopts the value, returning whether the mark rose. A regression
    /// withdraws the client. `instance` is what the store reported ahead of the write's request: a create asks
    /// for it there, and an exact-version write hands in its read's, which [`Client::same_store`] held to the
    /// store's. So no call of the store stands between the store's acknowledgment and this check (WATERMARK).
    fn adopt<R: Tracked>(
        &mut self,
        key: Key,
        version: Version,
        value: R,
        instance: Instance,
    ) -> Result<(Read<R>, bool), StoreError> {
        let raised = value
            .observe(key, version, &mut self.mark)
            .map_err(|regression| self.regress(regression))?;
        value.adopt(&mut self.mark);
        Ok((
            Read {
                key,
                version,
                value,
                sent_at: None,
                instance,
            },
            raised,
        ))
    }

    /// Makes the marks of `keys` durable with one log write and returns whether the log recorded them. The client
    /// is withdrawn while the write runs and returns to its earlier alarm when the write succeeds, so every admitted
    /// client's watermark is one the log holds (WATERMARK). A write that fails or unwinds keeps the client withdrawn,
    /// with the alarm at `Log` when it was clear before the write.
    fn record(&mut self, keys: &[Key]) -> bool {
        let alarm = self.alarm;
        self.withdraw(Alarm::Log);
        let logged = self.log.raise(&self.mark, keys).is_ok();
        if logged {
            self.alarm = alarm;
        }
        logged
    }

    /// Runs a batch's per-element steps. An earlier element may have raised a mark in memory when a later step
    /// unwinds, and the unwind skips the log write that records it, so the client withdraws before the unwind
    /// continues and no later call returns while its watermark is ahead of the log (WATERMARK).
    fn batch<T>(&mut self, steps: impl FnOnce(&mut Self) -> T) -> T {
        panic::catch_unwind(AssertUnwindSafe(|| steps(&mut *self))).unwrap_or_else(|payload| {
            self.withdraw(Alarm::Log);
            panic::resume_unwind(payload)
        })
    }

    /// Makes the mark `result` raised durable with one log write and returns the result; a failed write withdraws
    /// the client and replaces the result with [`StoreError::Log`].
    fn settle_one<R>(
        &mut self,
        result: Result<(Read<R>, bool), StoreError>,
    ) -> Result<Read<R>, StoreError> {
        let (read, raised) = result?;
        if raised && !self.record(&[read.key]) {
            self.tally.add(&read.key, Tallied::Log);
            return Err(StoreError::Log);
        }
        Ok(read)
    }

    /// Makes the marks `results` raised durable with one log write and returns the results; a failed write
    /// withdraws the client and replaces every `Ok` result whose key is among the raised keys with
    /// [`StoreError::Log`], including a repeated key's result that raised nothing itself.
    fn settle<R>(
        &mut self,
        results: Vec<Result<(Read<R>, bool), StoreError>>,
    ) -> Vec<Result<Read<R>, StoreError>> {
        let raised: BTreeSet<Key> = results
            .iter()
            .filter_map(|result| match result {
                Ok((read, true)) => Some(read.key),
                _ => None,
            })
            .collect();
        let keys: Vec<Key> = raised.iter().copied().collect();
        let logged = keys.is_empty() || self.record(&keys);
        results
            .into_iter()
            .map(|result| match result {
                Ok((read, _)) if !logged && raised.contains(&read.key) => {
                    self.tally.add(&read.key, Tallied::Log);
                    Err(StoreError::Log)
                }
                result => result.map(|(read, _)| read),
            })
            .collect()
    }
}

fn whole<T>(mut results: Vec<T>, asked: usize) -> Vec<T> {
    if results.len() != asked {
        results.clear();
    }
    results
}
#[cfg(test)]
mod again_tests;
#[cfg(test)]
mod ask_tests;
#[cfg(test)]
mod successor_control_tests;
#[cfg(test)]
pub(super) mod tally_saturation_tests;
#[cfg(test)]
test_module! { mod view_pair_tests; }
#[cfg(test)]
test_module! { mod volume_mark_tests; }
#[cfg(test)]
mod volume_memo_tests;
