//! The simulated store double. Each request takes the next scheduled [`Arm`], [`Arm::Pass`] when none is
//! scheduled, and the store keeps every committed version of every record so a stale read can return an older one.
//!
//! A clone of a [`SimStore`] shares with its source the tables that few requests change: the committed versions,
//! their writers, the reply counts, the acknowledged positions, the parked writes and the request counts of every
//! key but the one that received the latest request. A store copies a table at its first change to it behind the
//! clone, so nothing one store commits, parks or counts shows in the other, and a clone that commits nothing copies
//! no version.
//!
//! Contract arms: delay, duplication, reorder, a hold that a test releases, a timeout or failure that may commit,
//! size rejection (any value over [`SimStore::limit`]), a stale read, unavailability and a request that ends
//! before transmission. Kill arms, which break the
//! store contract: a lost write (acknowledged, never applied), a double win (applied over a failed condition) and a
//! stale current read.
//!
//! The store counts the requests each key receives ([`SimStore::requests`]), so a test can show that an actor sent no
//! request on a key.
//!
//! [`Faulted`] scopes faults to one actor of a world that shares the store: each actor's requests take arms from that
//! actor's own queue in [`ActorFaults`], and an outage window of the actor stops its requests before they reach the
//! store. [`ActorFaults`] also counts each actor's requests by key, those an outage stopped included, and charges the
//! actor's requests inside a latency window virtual time that [`ActorFaults::charge`] returns.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::rc::Rc;
use std::sync::Arc;

use super::dynamo::{Dynamo, Exchange, Fault};
#[cfg(test)]
use super::{Ask, Pace};
use super::{
    Item, Key, Outcome, Refusal, Store, Unavailable, Version, Watermark, WatermarkLog, Write,
};
use crate::failover::records::{Namespace, Record, ShardRecord};

/// The namespace a [`SimStore`] starts with.
pub(crate) const NAMESPACE: Namespace =
    Namespace::new(*b"simulated-store1").expect("nonzero namespace");

/// [`SimStore::write_asked`] gives the last write this deadline for [`Ask::Short`].
#[cfg(test)]
pub(crate) const ASK_US: u64 = 250_000;

/// By default, an [`Arm::Takes`] write returns [`Outcome::Unknown`] when `us >= FULL_US`.
pub(crate) const FULL_US: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the measure build arms no fault")
)]
pub(crate) enum Arm {
    Pass,
    /// The write is held, its reply is unknown, and it applies at the next request that holds nothing.
    Delay,
    /// The write is held ahead of every held write, so held writes apply in the reverse of their order.
    Reorder,
    /// The write is parked, its reply is unknown, and it applies only at [`SimStore::release`], so later writes can
    /// commit and be acknowledged before it.
    Hold,
    /// The write applies and is acknowledged, and a second delivery of it is held.
    Duplicate,
    /// A timeout: the write applies when `commit`, and the reply is unknown.
    Timeout {
        commit: bool,
    },
    /// The write applies on receipt and its reply takes `us` microseconds: a write whose deadline is longer
    /// than `us` returns the store's reply, and every other write returns unknown.
    Takes {
        us: u64,
    },
    /// An error reply that may accompany a commit: the write applies when `commit`, and the reply is unknown.
    Failure {
        commit: bool,
    },
    /// A read returns no value; a write is unknown and does not apply.
    Unavailable,
    /// The exchange returns [`Fault::Unsent`], preserving store state. [`Dynamo`] maps the fault to its production
    /// reply.
    Unsent,
    /// The exchange returns a throttling code for the write, and the store applies the write only when `commit` is
    /// true. [`Dynamo`] maps the code to its production reply.
    Throttled {
        commit: bool,
    },
    /// Contract arm: a read that overlaps a write's commit misses it and returns the record's previous version. A
    /// stale arm on a record with fewer than two committed versions panics, so a schedule that tests nothing fails.
    StaleRead,
    /// Kill arm: the write is acknowledged at the next version and never applies.
    LostWrite,
    /// Kill arm: the write applies at the next version whether or not its condition holds.
    DoubleWin,
    /// Kill arm: a read issued after a commit was acknowledged misses it and returns the record's previous version.
    StaleCurrentRead,
}

/// The requests each key received. The count of the key that received the latest request stands in `last`, outside
/// the table a clone shares, so a run of requests on one key writes no table.
#[derive(Clone, Default)]
struct Received {
    /// The count of each key that received a request before `last`'s key did; the entry under `last`'s key is
    /// stale.
    earlier: Arc<BTreeMap<Key, u64>>,
    last: Option<(Key, u64)>,
}

impl Received {
    fn count(&self, key: &Key) -> u64 {
        match &self.last {
            Some((last, count)) if last == key => *count,
            _ => self.earlier.get(key).copied().unwrap_or(0),
        }
    }

    fn receive(&mut self, key: &Key) {
        let count = self.count(key) + 1;
        if let Some((last, kept)) = self.last.replace((*key, count))
            && last != *key
        {
            Arc::make_mut(&mut self.earlier).insert(last, kept);
        }
    }

    #[cfg(test)]
    fn total(&self) -> u64 {
        let last = self.last.as_ref();
        let earlier =
            (self.earlier.iter()).filter(|(key, _)| last.is_none_or(|(last, _)| last != *key));
        earlier.map(|(_, count)| count).sum::<u64>() + last.map_or(0, |(_, count)| *count)
    }
}

#[derive(Clone)]
pub(crate) struct SimStore {
    /// The largest value the store commits; a larger one is rejected.
    pub(crate) limit: usize,
    pub(crate) namespace: Namespace,
    arms: VecDeque<Arm>,
    held: VecDeque<(Key, Write)>,
    parked: Arc<VecDeque<(Key, Write)>>,
    /// `held_serials[i]` is the serial of `held[i]`, and `parked_serials[i]` of `parked[i]`.
    held_serials: VecDeque<u64>,
    parked_serials: Arc<VecDeque<u64>>,
    received: u64,
    /// The deadline, in microseconds, of the write under way.
    within_us: u64,
    history: Arc<BTreeMap<Key, Vec<Item>>>,
    /// `writers[key][i]` is the serial of the write that committed `history[key][i]`.
    writers: Arc<BTreeMap<Key, Vec<u64>>>,
    /// The outcome of every held write a later request applied, in order.
    pub(crate) drained: Vec<Outcome>,
    pub(crate) replied: Arc<BTreeMap<Key, usize>>,
    /// For each key, the commit positions, counted from one, of the versions whose write returned an acknowledged
    /// commit to its caller, in commit order. A commit whose reply was unknown, a held write a later request applied,
    /// a parked write [`SimStore::release`] applied and a write acknowledged with no commit hold no position.
    acknowledged: Arc<BTreeMap<Key, Vec<usize>>>,
    /// The source generation of every committed shard-record write that changed the generation, in commit order:
    /// the generation of the value at the write's expected version, or of the value it replaced when that version
    /// was never stored.
    pub(crate) flips: Vec<u64>,
    /// The store counts each read and write on receipt, regardless of arm or outcome.
    requests: Received,
    /// While set, the requests of one [`Store::read_all`] or [`Store::write_all`] call reach the store in an order
    /// drawn from this generator. Each request takes the next scheduled arm on arrival, and the results return in
    /// the call's order.
    #[cfg(test)]
    pub(crate) shuffled: Option<crate::storage::seeded::SplitMix64>,
}

impl SimStore {
    pub(crate) fn new() -> Self {
        Self {
            limit: super::contract::ITEM_LIMIT,
            namespace: NAMESPACE,
            arms: VecDeque::new(),
            held: VecDeque::new(),
            parked: Arc::default(),
            held_serials: VecDeque::new(),
            parked_serials: Arc::default(),
            received: 0,
            within_us: FULL_US,
            history: Arc::default(),
            writers: Arc::default(),
            drained: Vec::new(),
            replied: Arc::default(),
            acknowledged: Arc::default(),
            flips: Vec::new(),
            requests: Received::default(),
            #[cfg(test)]
            shuffled: None,
        }
    }

    /// `arrivals` returns the positions `0..count` in the order in which the requests of one call reach the store:
    /// ascending, or drawn from `shuffled` while it is set.
    #[cfg(test)]
    fn arrivals(&mut self, count: usize) -> Vec<usize> {
        let mut order: Vec<usize> = (0..count).collect();
        if let Some(drawn) = &mut self.shuffled {
            for at in (1..count).rev() {
                order.swap(at, drawn.below(at as u64 + 1) as usize);
            }
        }
        order
    }

    #[cfg(test)]
    pub(crate) fn requests(&self, key: &Key) -> u64 {
        self.requests.count(key)
    }

    /// The requests received on all keys, including keys with no committed version.
    #[cfg(test)]
    pub(crate) fn asked(&self) -> u64 {
        self.requests.total()
    }

    /// Every key that holds a committed version.
    #[cfg(test)]
    pub(crate) fn keys(&self) -> impl Iterator<Item = &Key> {
        self.history.keys()
    }

    /// Every committed version of `key`, oldest first.
    #[cfg(test)]
    pub(crate) fn versions(&self, key: &Key) -> &[Item] {
        self.history.get(key).map_or(&[], Vec::as_slice)
    }

    #[cfg(test)]
    pub(crate) fn schedule(&mut self, arm: Arm) {
        self.arms.push_back(arm);
    }

    /// Schedules `arm` ahead of every scheduled arm, so the next request takes it.
    #[cfg(test)]
    fn schedule_next(&mut self, arm: Arm) {
        self.arms.push_front(arm);
    }

    #[cfg(test)]
    pub(crate) fn unschedule(&mut self) {
        self.arms.clear();
    }

    /// Applies every parked write in its order and returns each outcome.
    #[cfg(test)]
    pub(crate) fn release(&mut self) -> Vec<Outcome> {
        let parked = std::mem::take(&mut self.parked);
        let serials = std::mem::take(&mut self.parked_serials);
        (parked.iter().zip(serials.iter()))
            .map(|((key, write), serial)| self.apply(key, write, *serial, false))
            .collect()
    }

    /// `delay_parked` appends parked writes to `held` in queue order.
    #[cfg(test)]
    pub(crate) fn delay_parked(&mut self) {
        let parked = Arc::unwrap_or_clone(std::mem::take(&mut self.parked));
        let serials = Arc::unwrap_or_clone(std::mem::take(&mut self.parked_serials));
        self.held.extend(parked);
        self.held_serials.extend(serials);
    }

    #[cfg(test)]
    pub(crate) fn received(&self) -> u64 {
        self.received
    }

    /// `writer` returns the serial of the write that committed `key`'s version at commit position `at`, from zero.
    #[cfg(test)]
    pub(crate) fn writer(&self, key: &Key, at: usize) -> Option<u64> {
        self.writers.get(key)?.get(at).copied()
    }

    /// The parked writes, in the order [`SimStore::release`] applies them.
    #[cfg(test)]
    pub(crate) fn parked(&self) -> &VecDeque<(Key, Write)> {
        &self.parked
    }

    /// The writes of `key` the store has yet to apply: the held ones, which the next request that holds nothing
    /// applies, and then the parked ones.
    #[cfg(test)]
    pub(crate) fn deferred(&self, key: &Key) -> impl Iterator<Item = &Write> {
        let waiting = self.held.iter().chain(self.parked.iter());
        waiting
            .filter(move |(of, _)| of == key)
            .map(|(_, write)| write)
    }

    /// The commit positions of `key`, counted from one, whose write returned an acknowledged commit to its caller.
    #[cfg(test)]
    pub(crate) fn acknowledged(&self, key: &Key) -> &[usize] {
        self.acknowledged.get(key).map_or(&[], Vec::as_slice)
    }

    /// The number of commits of `key`.
    pub(crate) fn commit_count(&self, key: &Key) -> usize {
        self.history.get(key).map_or(0, Vec::len)
    }

    pub(crate) fn current(&self, key: &Key) -> Option<&Item> {
        self.history.get(key).and_then(|versions| versions.last())
    }

    fn arm(&mut self) -> Arm {
        let arm = self.arms.pop_front().unwrap_or(Arm::Pass);
        if !matches!(arm, Arm::Delay | Arm::Reorder | Arm::Hold) {
            while let Some((key, write)) = self.held.pop_front() {
                let serial = self
                    .held_serials
                    .pop_front()
                    .expect("a held write's serial");
                let outcome = self.apply(&key, &write, serial, false);
                self.drained.push(outcome);
            }
        }
        arm
    }

    /// Applies `write` when its condition holds, or regardless when `force`; returns the committed version.
    fn apply(&mut self, key: &Key, write: &Write, serial: u64, force: bool) -> Outcome {
        let current = self.current(key).map(|item| item.version);
        let next = current.map_or(Some(Version::FIRST), Version::next);
        let Some(next) = next else {
            return Outcome::NotCommitted(Refusal::Rejected);
        };
        let (Write::Create(bytes) | Write::Exact { value: bytes, .. }) = write;
        if bytes.len() > self.limit {
            return Outcome::NotCommitted(Refusal::Rejected);
        }
        let value = match (write, current) {
            (Write::Create(value), None) => Some(value.clone()),
            (Write::Exact { expect, value }, Some(version)) if version == *expect => {
                Some(value.clone())
            }
            (Write::Create(value) | Write::Exact { value, .. }, _) if force => Some(value.clone()),
            _ => None,
        };
        let Some(value) = value else {
            return Outcome::NotCommitted(Refusal::Condition);
        };
        let generation = |bytes: &[u8]| ShardRecord::decode(bytes).ok().map(|r| r.generation.get());
        let source = match (key, write) {
            (Key::Shard(_), Write::Exact { expect, .. }) => {
                let versions = self.history.get(key).map_or(&[][..], Vec::as_slice);
                let at = usize::try_from(expect.get() - 1).ok();
                let replaced = at.and_then(|at| versions.get(at)).or(versions.last());
                replaced.and_then(|item| generation(&item.value))
            }
            _ => None,
        };
        let written = generation(&value);
        if let Some(source) = source.filter(|&source| written.is_some_and(|g| g != source)) {
            self.flips.push(source);
        }
        let versions = Arc::make_mut(&mut self.history).entry(*key).or_default();
        versions.push(Item {
            version: next,
            value,
        });
        let writers = Arc::make_mut(&mut self.writers).entry(*key).or_default();
        writers.push(serial);
        Outcome::Committed(next)
    }
}

impl Store for SimStore {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.requests.receive(key);
        let arm = self.arm();
        let versions = self.history.get(key).map_or(&[][..], Vec::as_slice);
        match arm {
            Arm::Pass => Ok(self.current(key).cloned()),
            Arm::Unavailable => Err(Unavailable),
            Arm::Unsent => Dynamo(Faulting(Fault::Unsent)).read(key),
            Arm::StaleRead | Arm::StaleCurrentRead => {
                assert!(
                    versions.len() >= 2,
                    "{arm:?} on {key:?} with fewer than two versions"
                );
                Ok(Some(versions[versions.len() - 2].clone()))
            }
            arm => panic!("{arm:?} scheduled on a read of {key:?}"),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.requests.receive(key);
        self.received += 1;
        let before = self.commit_count(key);
        let outcome = self.reply(key, write);
        if let Outcome::Committed(version) = outcome {
            *Arc::make_mut(&mut self.replied).entry(*key).or_default() += 1;
            // The reply names this write's commit when the key's last version is the one it returned.
            let at = self.commit_count(key);
            let own = (self.current(key)).is_some_and(|item| item.version == version);
            if at > before && own {
                let positions = Arc::make_mut(&mut self.acknowledged)
                    .entry(*key)
                    .or_default();
                positions.push(at);
            }
        }
        outcome
    }

    #[cfg(test)]
    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let mut read: Vec<_> = keys.iter().map(|_| Err(Unavailable)).collect();
        for at in self.arrivals(keys.len()) {
            read[at] = self.read(&keys[at]);
        }
        read
    }

    #[cfg(test)]
    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let mut written = vec![Outcome::Unknown; writes.len()];
        for at in self.arrivals(writes.len()) {
            let (key, write) = &writes[at];
            written[at] = self.write(key, write);
        }
        written
    }

    /// The writes reach the store in input order. The last write's deadline is [`ASK_US`] for [`Ask::Short`],
    /// [`FULL_US`] less [`ASK_US`] for [`Ask::Rest`] and [`FULL_US`] for [`Ask::Full`]. A short ask is silent
    /// under `Delay`, `Reorder`, `Hold`, `Timeout`, and `Takes` of at least its deadline. An unarmed write and
    /// a `Takes` under half of [`ASK_US`] are brisk.
    #[cfg(test)]
    fn write_asked(&mut self, writes: &[(Key, Write)], ask: Ask) -> (Vec<Outcome>, Pace) {
        let Some(((key, write), beside)) = writes.split_last() else {
            return (Vec::new(), Pace::Slow);
        };
        let mut written: Vec<_> = (beside.iter())
            .map(|(key, write)| self.write(key, write))
            .collect();
        let within_us = match ask {
            Ask::Short => ASK_US,
            Ask::Rest => FULL_US - ASK_US,
            Ask::Full => FULL_US,
        };
        let armed = self.arms.front().copied().unwrap_or(Arm::Pass);
        self.within_us = within_us;
        written.push(self.write(key, write));
        self.within_us = FULL_US;
        let unanswered = match armed {
            Arm::Takes { us } => us >= within_us,
            Arm::Delay | Arm::Reorder | Arm::Hold | Arm::Timeout { .. } => true,
            _ => false,
        };
        let pace = match armed {
            _ if unanswered && ask == Ask::Short => Pace::Silent,
            Arm::Pass => Pace::Brisk,
            Arm::Takes { us } if !unanswered && us < ASK_US / 2 => Pace::Brisk,
            _ => Pace::Slow,
        };
        (written, pace)
    }

    fn namespace(&self) -> Namespace {
        self.namespace
    }

    fn limit(&self, _key: &Key) -> usize {
        self.limit
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

impl SimStore {
    fn reply(&mut self, key: &Key, write: &Write) -> Outcome {
        let serial = self.received;
        match self.arm() {
            Arm::Delay => {
                self.held.push_back((*key, write.clone()));
                self.held_serials.push_back(serial);
                Outcome::Unknown
            }
            Arm::Reorder => {
                self.held.push_front((*key, write.clone()));
                self.held_serials.push_front(serial);
                Outcome::Unknown
            }
            Arm::Hold => {
                Arc::make_mut(&mut self.parked).push_back((*key, write.clone()));
                Arc::make_mut(&mut self.parked_serials).push_back(serial);
                Outcome::Unknown
            }
            Arm::Duplicate => {
                self.held.push_back((*key, write.clone()));
                self.held_serials.push_back(serial);
                self.apply(key, write, serial, false)
            }
            Arm::Timeout { commit } | Arm::Failure { commit } => {
                if commit {
                    self.apply(key, write, serial, false);
                }
                Outcome::Unknown
            }
            Arm::Takes { us } => {
                let reply = self.apply(key, write, serial, false);
                match us < self.within_us {
                    true => reply,
                    false => Outcome::Unknown,
                }
            }
            Arm::Unavailable => Outcome::Unknown,
            Arm::Unsent => Dynamo(Faulting(Fault::Unsent)).write(key, write),
            Arm::Throttled { commit } => {
                if commit {
                    self.apply(key, write, serial, false);
                }
                let code = "com.amazonaws.dynamodb.v20120810#ThrottlingException";
                Dynamo(Faulting(Fault::Error(code.to_owned()))).write(key, write)
            }
            Arm::LostWrite => {
                let next = self
                    .current(key)
                    .map_or(Some(Version::FIRST), |item| item.version.next());
                next.map_or(Outcome::Unknown, Outcome::Committed)
            }
            Arm::DoubleWin => self.apply(key, write, serial, true),
            Arm::Pass => self.apply(key, write, serial, false),
            arm @ (Arm::StaleRead | Arm::StaleCurrentRead) => {
                panic!("{arm:?} scheduled on a write of {key:?}")
            }
        }
    }
}

/// `get` and `write` return the configured fault so simulated requests use [`Dynamo`]'s production fault mapping.
pub(crate) struct Faulting(pub(crate) Fault);

impl Exchange for Faulting {
    fn get(&mut self, _key: &str) -> Result<Option<Item>, Fault> {
        Err(self.0.clone())
    }

    fn write(&mut self, _key: &str, _write: &Write) -> Result<Version, Fault> {
        Err(self.0.clone())
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// A [`SimStore`] several clients share, as several hosts share one table.
#[derive(Clone)]
pub(crate) struct Shared(pub(crate) Rc<RefCell<SimStore>>);

impl Shared {
    pub(crate) fn new() -> Self {
        Self(Rc::new(RefCell::new(SimStore::new())))
    }

    #[cfg(test)]
    pub(crate) fn schedule(&self, arm: Arm) {
        self.0.borrow_mut().schedule(arm);
    }

    #[cfg(test)]
    pub(crate) fn release(&self) -> Vec<Outcome> {
        self.0.borrow_mut().release()
    }
}

impl Store for Shared {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.borrow_mut().read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.0.borrow_mut().write(key, write)
    }

    #[cfg(test)]
    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.0.borrow_mut().read_all(keys)
    }

    #[cfg(test)]
    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.0.borrow_mut().write_all(writes)
    }

    fn namespace(&self) -> Namespace {
        self.0.borrow().namespace
    }

    fn limit(&self, key: &Key) -> usize {
        self.0.borrow().limit(key)
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// `Asking` sends the final write of each nonempty batch to [`SimStore::write_asked`] after issuing the preceding
/// writes individually. Each shard-record write pops and schedules the next arm from `record`. When `record` is
/// empty, the write schedules `every`'s arm if set, leaving `every` unchanged. For each nonempty `write_asked`
/// call, `asks` records all keys in order, the supplied `ask`, and the returned `Pace`.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Asking {
    pub(crate) inner: Shared,
    pub(crate) record: Rc<RefCell<VecDeque<Arm>>>,
    pub(crate) every: Rc<Cell<Option<Arm>>>,
    pub(crate) asks: Rc<RefCell<Vec<Asked>>>,
    /// The next nonempty `write_asked` call with [`Ask::Rest`] takes and runs the callback before the batch's
    /// final write.
    pub(crate) rest: Rc<RefCell<Option<Before>>>,
    /// `clock` holds the time [`Store::pause`] returns, in microseconds, or `None` for a store with no clock.
    pub(crate) clock: Rc<Cell<Option<u64>>>,
    /// A throttled [`Ask::Short`] or [`Ask::Full`] starts the `FULL_US` deadline at `clock`; a throttled
    /// [`Ask::Rest`] preserves that start time.
    throttled: Rc<Cell<Option<u64>>>,
    pub(crate) leads: Rc<RefCell<Vec<Write>>>,
}

#[cfg(test)]
pub(crate) type Asked = (Vec<Key>, Ask, Pace);

#[cfg(test)]
pub(crate) type Before = Box<dyn FnOnce()>;

#[cfg(test)]
impl Asking {
    pub(crate) fn over(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            record: Rc::default(),
            every: Rc::default(),
            asks: Rc::default(),
            rest: Rc::default(),
            clock: Rc::default(),
            throttled: Rc::default(),
            leads: Rc::default(),
        }
    }

    /// `clocked` starts the clock at zero, so [`Store::pause`] returns a time.
    pub(crate) fn clocked(self) -> Self {
        self.clock.set(Some(0));
        self
    }

    fn arm(&self, key: &Key) {
        if !matches!(key, Key::Shard(_)) {
            return;
        }
        let queued = self.record.borrow_mut().pop_front();
        if let Some(arm) = queued.or(self.every.get()) {
            self.inner.schedule(arm);
        }
    }
}

#[cfg(test)]
impl Store for Asking {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.arm(key);
        self.inner.write(key, write)
    }

    fn write_asked(&mut self, writes: &[(Key, Write)], ask: Ask) -> (Vec<Outcome>, Pace) {
        let Some((lead, beside)) = writes.split_last() else {
            return (Vec::new(), Pace::Slow);
        };
        let mut written: Vec<_> = (beside.iter())
            .map(|(key, write)| self.write(key, write))
            .collect();
        let before = (ask == Ask::Rest).then(|| self.rest.borrow_mut().take());
        if let Some(before) = before.flatten() {
            before();
        }
        let keys: Vec<Key> = writes.iter().map(|(key, _)| *key).collect();
        self.leads.borrow_mut().push(lead.1.clone());
        let first = match ask {
            Ask::Rest => self.throttled.get(),
            Ask::Short | Ask::Full => None,
        };
        let spent = (first.zip(self.clock.get()))
            .is_some_and(|(first, now)| now.saturating_sub(first) >= FULL_US);
        if spent {
            self.throttled.set(None);
            written.push(Outcome::NotCommitted(Refusal::Unsent));
            self.asks.borrow_mut().push((keys, ask, Pace::Slow));
            return (written, Pace::Slow);
        }
        self.arm(&lead.0);
        let asked = std::slice::from_ref(lead);
        let (outcomes, pace) = self.inner.0.borrow_mut().write_asked(asked, ask);
        let throttled = matches!(outcomes.last(), Some(Outcome::Throttled));
        self.throttled
            .set(first.or(self.clock.get()).filter(|_| throttled));
        written.extend(outcomes);
        self.asks.borrow_mut().push((keys, ask, pace));
        (written, pace)
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        let now = self.clock.get()?.saturating_add(us);
        let spent =
            (self.throttled.get()).is_some_and(|first| now.saturating_sub(first) >= FULL_US);
        if us > 0 && spent {
            return None;
        }
        self.clock.set(Some(now));
        Some(now)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn limit(&self, key: &Key) -> usize {
        self.inner.limit(key)
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// A store whose requests can take an arm scheduled for the next request alone.
#[cfg(test)]
pub(crate) trait Armed: Store {
    /// Schedules `arm` for the next request and returns the arms scheduled before it.
    fn arm_next(&mut self, arm: Arm) -> usize;

    /// Removes the arm [`Armed::arm_next`] scheduled when no request took it, given the count that call returned.
    fn disarm(&mut self, before: usize);

    /// A wrapper that forwards individual reads from [`Store::read_all`] calls `batch(true)` before the first read
    /// and `batch(false)` after the last.
    fn batch(&mut self, _open: bool) {}
}

#[cfg(test)]
impl Armed for Shared {
    fn arm_next(&mut self, arm: Arm) -> usize {
        let mut store = self.0.borrow_mut();
        let before = store.arms.len();
        store.schedule_next(arm);
        before
    }

    fn disarm(&mut self, before: usize) {
        let mut store = self.0.borrow_mut();
        if store.arms.len() > before {
            store.arms.pop_front();
        }
    }
}

#[cfg(test)]
impl<S: Armed> Armed for AsReconciler<S> {
    fn arm_next(&mut self, arm: Arm) -> usize {
        self.0.arm_next(arm)
    }

    fn disarm(&mut self, before: usize) {
        self.0.disarm(before);
    }
}

/// A [`Faulted`] store passes an arm to its inner store, so two actors' reaches stack. An outage of the outer actor
/// stops a request before the inner reach sees it, and the inner reach then sees each request the outer one passed.
/// When both reaches arm one request, the inner reach's arm applies and the outer arm is withdrawn untaken.
#[cfg(test)]
impl<S: Armed> Armed for Faulted<S> {
    fn arm_next(&mut self, arm: Arm) -> usize {
        self.inner.arm_next(arm)
    }

    fn disarm(&mut self, before: usize) {
        self.inner.disarm(before);
    }
}

/// Actors sharing a store through [`Faulted`] have separate arm queues and per-key counts. Outage, latency and
/// unknown-reply windows use the time set by [`ActorFaults::set_now`].
#[derive(Debug, Default)]
#[cfg(test)]
pub(crate) struct ActorFaults {
    /// Each actor's queued arms, each with the ticket [`ActorFaults::arm`] returned for it.
    arms: BTreeMap<u32, VecDeque<(u64, Arm)>>,
    /// The tickets given so far.
    tickets: u64,
    /// Arms that only a write takes, after the arms of `arms`, each with the ticket [`ActorFaults::arm_write`]
    /// returned for it.
    writes: BTreeMap<u32, VecDeque<(u64, Arm)>>,
    /// Each window's actor, `None` for every actor, and its half-open span `[from, until)`.
    outages: Vec<(Option<u32>, u64, u64)>,
    /// Each latency window's actor, `None` for every actor, its half-open span and the time it charges a request.
    latencies: Vec<(Option<u32>, u64, u64, u64)>,
    /// Each unknown-reply window's actor, `None` for every actor, its half-open span and the arm a write in it takes.
    unknowns: Vec<(Option<u32>, u64, u64, Arm)>,
    charged: BTreeMap<u32, u64>,
    counts: Counts,
    now: u64,
}

/// One actor's requests on one key: the reads and writes it sent, and how many of them an outage window stopped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg(test)]
pub(crate) struct Sent {
    pub(crate) reads: u64,
    pub(crate) writes: u64,
    pub(crate) stopped: u64,
}

#[cfg(test)]
impl Sent {
    /// The requests no outage window stopped, which the [`Faulted`] reach handed to its inner store. A store wrapper
    /// below the reach may still refuse one of them before the shared store.
    pub(crate) fn passed(self) -> u64 {
        (self.reads + self.writes).saturating_sub(self.stopped)
    }

    /// The requests sent after `earlier`, a count of the same actor and key.
    pub(crate) fn since(self, earlier: Self) -> Self {
        Self {
            reads: self.reads.saturating_sub(earlier.reads),
            writes: self.writes.saturating_sub(earlier.writes),
            stopped: self.stopped.saturating_sub(earlier.stopped),
        }
    }
}

/// Request counts by actor and key.
#[cfg(test)]
pub(crate) type Counts = BTreeMap<(u32, Key), Sent>;

#[cfg(test)]
impl ActorFaults {
    /// Queues `arm` for `actor`'s next request that finds no earlier arm of its own, and returns the arm's ticket.
    pub(crate) fn arm(&mut self, actor: u32, arm: Arm) -> u64 {
        self.tickets += 1;
        let queue = self.arms.entry(actor).or_default();
        queue.push_back((self.tickets, arm));
        self.tickets
    }

    /// Queues `arm` for `actor`'s next write that finds no earlier arm of its own, and returns the arm's ticket;
    /// reads pass the arm by.
    pub(crate) fn arm_write(&mut self, actor: u32, arm: Arm) -> u64 {
        self.tickets += 1;
        let queue = self.writes.entry(actor).or_default();
        queue.push_back((self.tickets, arm));
        self.tickets
    }

    /// Takes the arm of `ticket` off `actor`'s queue, or off its write arms, when no request took it, and returns
    /// whether it was still queued. A ticket names one arm of one queue, so an equal arm under another ticket stays
    /// queued.
    pub(crate) fn withdraw(&mut self, actor: u32, ticket: u64) -> bool {
        let mut queued = false;
        for queues in [&mut self.arms, &mut self.writes] {
            if let Some(queue) = queues.get_mut(&actor) {
                let before = queue.len();
                queue.retain(|(of, _)| *of != ticket);
                queued |= queue.len() < before;
            }
        }
        queued
    }

    /// Stops `actor`'s requests, every actor's for `None`, from `from` until `until`.
    pub(crate) fn outage(&mut self, actor: Option<u32>, from: u64, until: u64) {
        self.outages.push((actor, from, until));
    }

    /// Each request of `actor` in `[from, until)` incurs `charge` units of virtual time. `None` matches every actor.
    pub(crate) fn latency(&mut self, actor: Option<u32>, from: u64, until: u64, charge: u64) {
        self.latencies.push((actor, from, until, charge));
    }

    /// Each write of `actor` in `[from, until)` that finds no queued arm of its own takes `arm`; reads pass. `None`
    /// matches every actor.
    pub(crate) fn unknown(&mut self, actor: Option<u32>, from: u64, until: u64, arm: Arm) {
        self.unknowns.push((actor, from, until, arm));
    }

    /// Returns and clears `actor`'s accumulated latency.
    pub(crate) fn charge(&mut self, actor: u32) -> u64 {
        self.charged.remove(&actor).unwrap_or(0)
    }

    pub(crate) fn sent(&self, actor: u32, key: &Key) -> Sent {
        self.counts.get(&(actor, *key)).copied().unwrap_or_default()
    }

    /// The requests on `key` that every actor's reach handed to its inner store. Stacked reaches count a request once
    /// a layer: an outer reach's count holds the requests it handed to the inner reach.
    pub(crate) fn passed(&self, key: &Key) -> u64 {
        let counts = self.counts.iter();
        let of_key = counts.filter(|((_, of), _)| of == key);
        of_key.map(|(_, sent)| sent.passed()).sum()
    }

    /// `actor`'s counts by key.
    pub(crate) fn sent_by(&self, actor: u32) -> Vec<(Key, Sent)> {
        let counts = self.counts.iter();
        let of_actor = counts.filter(|((of, _), _)| *of == actor);
        of_actor.map(|((_, key), sent)| (*key, *sent)).collect()
    }

    pub(crate) fn counts(&self) -> &Counts {
        &self.counts
    }

    pub(crate) fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    /// The arms `actor` has yet to take, write arms included.
    pub(crate) fn queued(&self, actor: u32) -> usize {
        let arms = self.arms.get(&actor).map_or(0, VecDeque::len);
        arms + self.writes.get(&actor).map_or(0, VecDeque::len)
    }

    pub(crate) fn out(&self, actor: u32) -> bool {
        let now = self.now;
        (self.outages.iter()).any(|&(of, from, until)| {
            of.is_none_or(|of| of == actor) && (from..until).contains(&now)
        })
    }

    /// Counts one request of `actor` on `key`, charges it the latency of every window in force, and returns whether
    /// an outage window stops it.
    fn send(&mut self, actor: u32, key: &Key, write: bool) -> bool {
        let now = self.now;
        let charge: u64 = (self.latencies.iter())
            .filter(|&&(of, from, until, _)| {
                of.is_none_or(|of| of == actor) && (from..until).contains(&now)
            })
            .map(|&(.., charge)| charge)
            .sum();
        if charge > 0 {
            *self.charged.entry(actor).or_default() += charge;
        }
        let out = self.out(actor);
        let sent = self.counts.entry((actor, *key)).or_default();
        match write {
            true => sent.writes += 1,
            false => sent.reads += 1,
        }
        sent.stopped += u64::from(out);
        out
    }

    /// `actor`'s next queued arm, a write's next write arm when none is queued, and then the arm of the first
    /// unknown-reply window in force for a write.
    fn take(&mut self, actor: u32, write: bool) -> Option<Arm> {
        let taken = self.arms.get_mut(&actor).and_then(VecDeque::pop_front);
        let queued = match (taken, write) {
            (None, true) => self.writes.get_mut(&actor).and_then(VecDeque::pop_front),
            (taken, _) => taken,
        };
        let queued = queued.map(|(_, arm)| arm);
        let now = self.now;
        let window = (self.unknowns.iter()).find(|&&(of, from, until, _)| {
            of.is_none_or(|of| of == actor) && (from..until).contains(&now)
        });
        queued.or(window.filter(|_| write).map(|&(.., arm)| arm))
    }
}

/// One actor's reach of a shared store. Inside an outage window of the actor a read returns no value and a write is
/// unknown, and neither reaches the store, so the store counts neither. Otherwise the request takes the actor's next
/// queued arm, a write then its next write arm and then the arm of an unknown-reply window in force, [`Arm::Pass`]
/// when none applies, and a request of another actor never takes it.
#[cfg(test)]
pub(crate) struct Faulted<S> {
    pub(crate) inner: S,
    pub(crate) actor: u32,
    pub(crate) faults: Rc<RefCell<ActorFaults>>,
}

#[cfg(test)]
impl<S: Armed> Faulted<S> {
    /// Records the request on `key` under the actor, then runs `request` on the inner store under the actor's next
    /// arm, or returns `outage` inside an outage window.
    fn reach<T>(
        &mut self,
        (key, write): (&Key, bool),
        outage: T,
        request: impl FnOnce(&mut S) -> T,
    ) -> T {
        let arm = {
            let mut faults = self.faults.borrow_mut();
            if faults.send(self.actor, key, write) {
                return outage;
            }
            faults.take(self.actor, write)
        };
        let Some(arm) = arm else {
            return request(&mut self.inner);
        };
        let before = self.inner.arm_next(arm);
        let reply = request(&mut self.inner);
        self.inner.disarm(before);
        reply
    }
}

#[cfg(test)]
impl<S: Armed> Store for Faulted<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.reach((key, false), Err(Unavailable), |inner| inner.read(key))
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.inner.batch(true);
        let reads = keys.iter().map(|key| self.read(key)).collect();
        self.inner.batch(false);
        reads
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.reach((key, true), Outcome::Unknown, |inner| {
            inner.write(key, write)
        })
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// One request a [`Recorder`] passed to its store, or a device command a test's device double traced beside them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Request {
    Read(Key),
    Write(Key, Write),
    Device(&'static str),
}

/// A store over [`Shared`] that records every request it passes on, in order, with each write's whole value.
#[derive(Clone)]
#[cfg(test)]
pub(crate) struct Recorder {
    inner: Shared,
    requests: Rc<RefCell<Vec<Request>>>,
    pub(crate) request_us: Option<u64>,
}

#[cfg(test)]
impl Recorder {
    pub(crate) fn new(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            requests: Rc::default(),
            request_us: None,
        }
    }

    /// The requests recorded so far, which leaves the record empty.
    pub(crate) fn take(&self) -> Vec<Request> {
        self.requests.take()
    }

    /// Traces the device command `name` in order with the store requests.
    pub(crate) fn device(&self, name: &'static str) {
        self.requests.borrow_mut().push(Request::Device(name));
    }
}

#[cfg(test)]
impl Store for Recorder {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.requests.borrow_mut().push(Request::Read(*key));
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.requests
            .borrow_mut()
            .push(Request::Write(*key, write.clone()));
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.request_us
    }
}

/// Where a [`Hook`] runs its step inside a request on its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Point {
    /// After the inner read returned, before the caller sees it.
    AfterRead,
    /// Before the write is forwarded to the inner store.
    BeforeWrite,
    /// After the inner write replied, before the caller sees the reply.
    AfterWrite,
}

/// A store over [`Shared`] that runs its step once, at the first request of its point's kind on its key, so
/// another actor's step runs inside one actor's request sequence. Requests on other keys pass through.
#[cfg(test)]
pub(crate) struct Hook {
    inner: Shared,
    key: Key,
    point: Point,
    then: Option<Box<dyn FnOnce()>>,
    /// The arm [`Armed::arm_next`] gave this store's next request, scheduled on the inner store only when that
    /// request is forwarded, after a `BeforeWrite` step, so a request the step makes cannot take it.
    armed: Option<Arm>,
}

#[cfg(test)]
impl Hook {
    fn run(&mut self, key: &Key, at: Point) {
        if self.point == at
            && *key == self.key
            && let Some(then) = self.then.take()
        {
            then();
        }
    }
}

#[cfg(test)]
impl Store for Hook {
    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.forward_arm();
        let read = self.inner.read(key);
        self.run(key, Point::AfterRead);
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.run(key, Point::BeforeWrite);
        self.forward_arm();
        let outcome = self.inner.write(key, write);
        self.run(key, Point::AfterWrite);
        outcome
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[cfg(test)]
impl Hook {
    fn forward_arm(&mut self) {
        if let Some(arm) = self.armed.take() {
            self.inner.0.borrow_mut().schedule_next(arm);
        }
    }
}

/// The hook holds the arm it was given until the request it is for forwards it, and that request's inner store takes
/// it at once, so a withdrawal drops only the arm the hook still holds and leaves every arm on the inner store,
/// among them those its step scheduled, to the requests after it.
#[cfg(test)]
impl Armed for Hook {
    fn arm_next(&mut self, arm: Arm) -> usize {
        self.armed = Some(arm);
        self.inner.0.borrow().arms.len()
    }

    fn disarm(&mut self, _before: usize) {
        self.armed = None;
    }
}

/// A [`Hook`] over `store` that runs `then` at `point` of the first such request on `key`.
#[cfg(test)]
pub(crate) fn hooked(
    store: &Shared,
    key: Key,
    point: Point,
    then: impl FnOnce() + 'static,
) -> Hook {
    Hook {
        inner: store.clone(),
        key,
        point,
        then: Some(Box::new(then)),
        armed: None,
    }
}

/// The requests a store received: reads, then writes.
#[derive(Clone, Default)]
#[cfg(test)]
pub(crate) struct Requests {
    reads: Rc<Cell<usize>>,
    writes: Rc<Cell<usize>>,
}

#[cfg(test)]
impl Requests {
    pub(crate) fn seen(&self) -> (usize, usize) {
        (self.reads.get(), self.writes.get())
    }
}

/// A store that counts every read and write before handing it on, failed requests included.
#[cfg(test)]
pub(crate) struct Counting<S> {
    pub(crate) store: S,
    pub(crate) requests: Requests,
}

#[cfg(test)]
impl<S: Store> Store for Counting<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.requests.reads.set(self.requests.reads.get() + 1);
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.requests.writes.set(self.requests.writes.get() + 1);
        self.store.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// A host-local watermark log that survives a simulated crash of the client that wrote it. It starts holding the
/// empty watermark, and while `fail` is set every record fails and leaves the held watermark.
#[derive(Clone, Default)]
pub(crate) struct MemLog {
    mark: Rc<RefCell<Watermark>>,
    pub(crate) fail: Rc<Cell<bool>>,
    pub(crate) unwind: Rc<Cell<bool>>,
}

impl MemLog {
    pub(crate) fn held(&self) -> Watermark {
        self.mark.borrow().clone()
    }
}

impl WatermarkLog for MemLog {
    fn load(&self) -> io::Result<Watermark> {
        Ok(self.held())
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        assert!(!self.unwind.get(), "the log's write unwinds");
        if self.fail.get() {
            return Err(io::ErrorKind::Other.into());
        }
        *self.mark.borrow_mut() = mark.clone();
        Ok(())
    }
}

/// One log write a [`Journal`] passed to its [`MemLog`]: the keys of a raise, or `None` for a whole record, and
/// the watermark it wrote.
#[cfg(test)]
pub(crate) type Entry = (Option<Vec<Key>>, Watermark);

/// A [`MemLog`] that keeps every log write it passes on, in order.
#[derive(Clone, Default)]
#[cfg(test)]
pub(crate) struct Journal {
    pub(crate) log: MemLog,
    writes: Rc<RefCell<Vec<Entry>>>,
}

#[cfg(test)]
impl Journal {
    /// The writes kept so far, which leaves the journal empty.
    pub(crate) fn take(&self) -> Vec<Entry> {
        self.writes.take()
    }
}

#[cfg(test)]
impl WatermarkLog for Journal {
    fn load(&self) -> io::Result<Watermark> {
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.writes.borrow_mut().push((None, mark.clone()));
        self.log.record(mark)
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        self.writes
            .borrow_mut()
            .push((Some(keys.to_vec()), mark.clone()));
        self.log.raise(mark, keys)
    }
}

/// A store as the long-running reconciler's principal reaches it under the deployed table policy: it writes shard and
/// volume records, standby censuses and replacement receipts and no coverage page, neither a create nor a replacement,
/// so it can write neither page entries nor fences nor a page's version.
#[cfg(test)]
pub(crate) struct AsReconciler<S>(pub(crate) S);

#[cfg(test)]
thread_local! {
    static PAGE_ZERO_GRANTED: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct PageZeroGranted;

#[cfg(test)]
impl PageZeroGranted {
    pub(crate) fn set() -> Self {
        PAGE_ZERO_GRANTED.set(true);
        Self
    }
}

#[cfg(test)]
impl Drop for PageZeroGranted {
    fn drop(&mut self) {
        PAGE_ZERO_GRANTED.set(false);
    }
}

#[cfg(test)]
impl<S: Store> Store for AsReconciler<S> {
    fn limit(&self, key: &Key) -> usize {
        self.0.limit(key)
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match key {
            Key::Page(_, 0) if PAGE_ZERO_GRANTED.get() => self.0.write(key, write),
            Key::Page(..) => Outcome::NotCommitted(Refusal::Denied),
            Key::Shard(_) | Key::Volume(_) | Key::Standbys(_) | Key::Replacement(_) => {
                self.0.write(key, write)
            }
        }
    }

    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

#[cfg(test)]
pub(crate) struct AsProvisioner<S>(pub(crate) S);

#[cfg(test)]
impl<S: Store> Store for AsProvisioner<S> {
    fn limit(&self, key: &Key) -> usize {
        self.0.limit(key)
    }

    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match key {
            Key::Volume(_) | Key::Standbys(_) | Key::Replacement(_) => Err(Unavailable),
            Key::Shard(_) | Key::Page(..) => self.0.read(key),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match (key, write) {
            (Key::Volume(_), Write::Exact { .. }) | (Key::Standbys(_) | Key::Replacement(_), _) => {
                Outcome::NotCommitted(Refusal::Denied)
            }
            (Key::Volume(_), Write::Create(_)) | (Key::Shard(_) | Key::Page(..), _) => {
                self.0.write(key, write)
            }
        }
    }

    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}
