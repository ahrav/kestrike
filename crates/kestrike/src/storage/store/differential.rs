//! A differential store for coverage pages: under the [`Store`] contract, one page record is kept as two store
//! records, a base that holds the page's value as of its last fold and a tail that holds the page's header, the
//! base entries dropped since the fold and the entries added since. A write that adds one entry to a page of `n`
//! entries commits the tail, whose size follows the changes since the fold, where a store that keeps the page as
//! one record commits all `n` entries.
//!
//! The form is the differential file (Severance and Lohman, *Differential Files: Their Application to the
//! Maintenance of Large Databases*, ACM TODS 1(3), 1976): changes go to a small file beside the main one, a read
//! joins the two, and a reorganization folds the small file into the main one. A page's value is a header of
//! [`Shape::head`] bytes and entries of [`Shape::chunk`] bytes each; every entry the base or the tail holds has an
//! id, the base's entries first and the tail's added entries behind them, and the value is its header and the
//! entries the tail has not dropped, by id. A value of another form is kept whole in the base.
//!
//! Invariants owned by this module:
//!
//! - ONE-COMMIT: a logical write commits by one conditional write of one store record, the tail for an append and
//!   the base for a fold, and a logical commit at version `v` writes `v + 1` into the record it commits. A read
//!   answers the tail's version and the joined value where the tail names the base's store version, and the base's
//!   own otherwise, so every read between two commits answers one value and one version.
//! - CLOSED-BEFORE-FOLD: an append commits by an exact-version write, or the create, of an open tail that names the
//!   base's store version. A base write is issued only behind a tail that is closed and names the base's store
//!   version, so no append commits between a fold's close and its base write, and of an append and a fold on one
//!   logical version at most one commits.
//! - A closed tail is replaced only by a tail that names a later store version of the base, which only a committed
//!   base write gives: a write that finds the tail closed over the current base issues the base write itself. So
//!   the base write of a writer that stalled behind its close commits on the base version its close named or fails
//!   its condition, and no tail opened behind a close is left naming a base that such a write replaces.
//! - FOLD-RULE: a write folds once the appends since the last fold, its own included, would cost more write units
//!   than the base write of its value, at [`Shape::unit`] bytes a unit, so the appends between two folds cost at
//!   most one base write. Where each append costs in proportion to the tail it writes, that count of appends is
//!   the one that costs the fewest units an append: the order quantity (Harris, *How Many Parts to Make at Once*,
//!   Factory, The Magazine of Management 10(2), 1913), at which the price of ordering equals the price of holding.
//! - A read reads the tail and then the base, so a base that a fold replaced between the two reads shows a tail
//!   that names an earlier version, and the read answers the base's own value.
//! - A write whose value is over the limit of [`Store::limit`] is refused before any store request, as the store
//!   refuses it.
//!
//! The store keeps each held page's value in memory beside its caller's copy.

use std::collections::BTreeMap;

use super::{Instance, Item, Key, Outcome, Refusal, Store, Unavailable, Version, Write};
use crate::failover::records::Namespace;

/// The page number bit of a tail record's key. A logical page number has it clear.
const TAIL: u16 = 1 << 15;

const BASE_MARK: &[u8; 4] = b"KDB1";
const TAIL_MARK: &[u8; 4] = b"KDT1";

/// The bytes of a base record ahead of the page's value: the mark and the logical version.
const BASE_HEAD: usize = 12;

/// The bytes of a tail record ahead of its header, its dropped ids and its added entries: the mark, the logical
/// version, the base's store version, the closed flag, the units spent, the header's length and the count of
/// dropped ids.
const TAIL_FIXED: usize = 4 + 8 + 8 + 1 + 4 + 1 + 4;

/// The form of a page's value and the size of a write unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    /// The bytes of the value's header.
    pub(crate) head: usize,
    /// The bytes of one entry.
    pub(crate) chunk: usize,
    /// The bytes of one write unit of the store class.
    pub(crate) unit: usize,
}

impl Shape {
    /// The entries of `value`, or `None` for a value that is not a header and whole entries.
    fn entries(&self, value: &[u8]) -> Option<usize> {
        let entries = value.len().checked_sub(self.head)?;
        entries
            .is_multiple_of(self.chunk)
            .then_some(entries / self.chunk)
    }

    /// The write units of a record of `len` bytes.
    fn price(&self, len: usize) -> u32 {
        u32::try_from(len.div_ceil(self.unit)).unwrap_or(u32::MAX)
    }
}

/// A tail record's value.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tail {
    /// The page's logical version while the tail names the base's store version.
    logical: u64,
    /// The store version of the base this tail joins.
    base: u64,
    /// Whether a fold has closed the tail to appends.
    closed: bool,
    /// The write units of the tail writes since the last fold.
    spent: u32,
    /// The page's header, or nothing where the tail changes nothing of the base's value.
    head: Vec<u8>,
    /// The ids of the dropped entries.
    dropped: Vec<u32>,
    /// The added entries, whose ids follow the base's.
    added: Vec<u8>,
}

impl Tail {
    /// A tail that changes nothing of the base at store version `base`, whose value stands at `logical`.
    fn of(base: Version, logical: Version, closed: bool) -> Self {
        Self {
            logical: logical.get(),
            base: base.get(),
            closed,
            spent: 0,
            head: Vec::new(),
            dropped: Vec::new(),
            added: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        TAIL_FIXED + self.head.len() + 4 * self.dropped.len() + self.added.len()
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len());
        out.extend_from_slice(TAIL_MARK);
        out.extend(self.logical.to_be_bytes());
        out.extend(self.base.to_be_bytes());
        out.push(u8::from(self.closed));
        out.extend(self.spent.to_be_bytes());
        out.push(self.head.len() as u8);
        out.extend((self.dropped.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.head);
        for id in &self.dropped {
            out.extend(id.to_be_bytes());
        }
        out.extend_from_slice(&self.added);
        out
    }

    /// The tail `bytes` encode, or `None` for bytes that [`Tail::encode`] does not write.
    fn decode(bytes: &[u8]) -> Option<Self> {
        let (fixed, rest) = bytes.split_first_chunk::<TAIL_FIXED>()?;
        let word = |at: usize| u64::from_be_bytes(fixed[at..at + 8].try_into().expect("8 bytes"));
        let short = |at: usize| u32::from_be_bytes(fixed[at..at + 4].try_into().expect("4 bytes"));
        if &fixed[..4] != TAIL_MARK || fixed[20] > 1 {
            return None;
        }
        let (head, rest) = rest.split_at_checked(usize::from(fixed[25]))?;
        let (dropped, added) = rest.split_at_checked(4 * usize::try_from(short(26)).ok()?)?;
        let (ids, _) = dropped.as_chunks::<4>();
        Some(Self {
            logical: word(4),
            base: word(12),
            closed: fixed[20] == 1,
            spent: short(21),
            head: head.to_vec(),
            dropped: ids.iter().map(|id| u32::from_be_bytes(*id)).collect(),
            added: added.to_vec(),
        })
    }
}

/// The base record's value for the page value `value` at `logical`.
fn based(logical: Version, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(BASE_HEAD + value.len());
    out.extend_from_slice(BASE_MARK);
    out.extend(logical.get().to_be_bytes());
    out.extend_from_slice(value);
    out
}

/// The logical version and the page value a base record's `bytes` hold.
fn base_of(bytes: &[u8]) -> Option<(Version, &[u8])> {
    let (head, value) = bytes.split_first_chunk::<BASE_HEAD>()?;
    let logical = u64::from_be_bytes(head[4..].try_into().expect("8 bytes"));
    (&head[..4] == BASE_MARK).then_some((Version::new(logical)?, value))
}

/// The key of the tail record of the page `key` names, or `None` for a key that names no logical page.
fn tail_of(key: &Key) -> Option<Key> {
    match *key {
        Key::Page(shard, page) if page & TAIL == 0 => Some(Key::Page(shard, page | TAIL)),
        _ => None,
    }
}

/// What the store holds of one page, as its last read or commit through this store left it.
#[derive(Debug, Clone)]
struct Held {
    logical: Version,
    value: Vec<u8>,
    /// The base record's store version.
    base: Version,
    /// The tail record's store version and value, where the record stands.
    tail: Option<(Version, Tail)>,
    /// The id of each entry of `value`, in order, where the base's value has the page's form.
    ids: Option<Vec<u32>>,
    /// The entries of the base's value, where it has the page's form.
    based: u32,
}

impl Held {
    /// The tail where it names the base's store version.
    fn joined(&self) -> Option<&Tail> {
        let (_, tail) = self.tail.as_ref()?;
        (tail.base == self.base.get()).then_some(tail)
    }
}

/// The steps one logical write takes.
enum Plan {
    /// The write ends with no store request.
    Done(Outcome),
    /// The base's create commits the write.
    Create { base: Write, value: Vec<u8> },
    /// The tail's write commits the write and leaves `next`.
    Append { tail: Write, next: Held },
    /// The tail's close where one is due, then the base's write, which commits the write.
    Fold {
        close: Option<(Write, Tail)>,
        base: Write,
        value: Vec<u8>,
        logical: Version,
    },
}

/// The differential store over `S`.
pub(crate) struct Differential<S> {
    store: S,
    shape: Shape,
    held: BTreeMap<Key, Held>,
}

impl<S: Store> Differential<S> {
    pub(crate) fn over(store: S, shape: Shape) -> Self {
        assert!(
            shape.chunk > 0 && shape.unit > 0 && shape.head <= usize::from(u8::MAX),
            "a shape has entries and units of a byte or more, and a header a byte counts"
        );
        Self {
            store,
            shape,
            held: BTreeMap::new(),
        }
    }

    /// The page value that `tail` makes of the base value `payload`, and the id of each of its entries where the
    /// base has the page's form. `None` for a tail that does not fit the base.
    fn join(&self, payload: &[u8], tail: &Tail) -> Option<(Vec<u8>, Option<Vec<u32>>)> {
        let Shape { head, chunk, .. } = self.shape;
        let based = self.shape.entries(payload);
        if tail.head.is_empty() {
            let ids = based.map(|entries| (0..entries as u32).collect());
            return (tail.dropped.is_empty() && tail.added.is_empty())
                .then(|| (payload.to_vec(), ids));
        }
        let based = based?;
        if tail.head.len() != head || !tail.added.len().is_multiple_of(chunk) {
            return None;
        }
        let mut gone = vec![false; based + tail.added.len() / chunk];
        for &id in &tail.dropped {
            let slot = gone.get_mut(usize::try_from(id).ok()?)?;
            if std::mem::replace(slot, true) {
                return None;
            }
        }
        let entries = (payload[head..].chunks_exact(chunk)).chain(tail.added.chunks_exact(chunk));
        let mut value = tail.head.clone();
        let mut ids = Vec::new();
        for ((id, entry), gone) in (0..).zip(entries).zip(gone) {
            if !gone {
                value.extend_from_slice(entry);
                ids.push(id);
            }
        }
        Some((value, Some(ids)))
    }

    /// Holds and answers the page the two records make: the tail's version and joined value where the tail names
    /// the base's store version, the base's own where the tail names an earlier one or is absent.
    ///
    /// # Errors
    ///
    /// [`Unavailable`], with nothing held, for records that no commit of this store leaves: a tail with no base,
    /// a tail that names a later base, or a record that does not decode.
    fn settle(
        &mut self,
        key: &Key,
        base: Option<Item>,
        tail: Option<Item>,
    ) -> Result<Option<Item>, Unavailable> {
        self.held.remove(key);
        let Some(base) = base else {
            return if tail.is_none() {
                Ok(None)
            } else {
                Err(Unavailable)
            };
        };
        let (logical, payload) = base_of(&base.value).ok_or(Unavailable)?;
        let tail = match tail {
            Some(item) => Some((item.version, Tail::decode(&item.value).ok_or(Unavailable)?)),
            None => None,
        };
        let based = self.shape.entries(payload);
        let mut held = Held {
            logical,
            value: payload.to_vec(),
            base: base.version,
            ids: based.map(|entries| (0..entries as u32).collect()),
            based: based.unwrap_or(0) as u32,
            tail,
        };
        if let Some((_, tail)) = &held.tail {
            if tail.base > base.version.get() {
                return Err(Unavailable);
            }
            if tail.base == base.version.get() {
                let (value, ids) = self.join(payload, tail).ok_or(Unavailable)?;
                held.logical = Version::new(tail.logical).ok_or(Unavailable)?;
                (held.value, held.ids) = (value, ids);
            }
        }
        let item = Item {
            version: held.logical,
            value: held.value.clone(),
        };
        self.held.insert(*key, held);
        Ok(Some(item))
    }

    /// Reads the tail of the page `key` names and then its base, so a base that a fold replaced between the two
    /// reads shows a tail that names an earlier version.
    fn load(&mut self, key: &Key, tail: &Key) -> Result<Option<Item>, Unavailable> {
        self.held.remove(key);
        let tail = self.store.read(tail)?;
        let base = self.store.read(key)?;
        self.settle(key, base, tail)
    }

    /// The ids of the entries of `old` that `new` leaves out, and the count of `new`'s entries that stand in `old`:
    /// `new`'s entries are `old`'s without those, in order, and behind them the rest of `new`.
    fn dropped(&self, old: &[u8], ids: &[u32], new: &[u8]) -> (Vec<u32>, usize) {
        let Shape { head, chunk, .. } = self.shape;
        let mut now = new[head..].chunks_exact(chunk).peekable();
        let (mut dropped, mut kept) = (Vec::new(), 0);
        for (entry, &id) in old[head..].chunks_exact(chunk).zip(ids) {
            if now.next_if_eq(&entry).is_some() {
                kept += 1;
            } else {
                dropped.push(id);
            }
        }
        (dropped, kept)
    }

    /// The steps of `write` on the page `key` names, whose tail record is `tail_key`.
    fn plan(&mut self, key: &Key, tail_key: &Key, write: &Write) -> Plan {
        let Shape { head, chunk, .. } = self.shape;
        let (expect, value) = match write {
            Write::Create(value) => (None, value),
            Write::Exact { expect, value } => (Some(*expect), value),
        };
        if value.len() > self.limit(key) {
            return Plan::Done(Outcome::NotCommitted(Refusal::Rejected));
        }
        let Some(expect) = expect else {
            return Plan::Create {
                base: Write::Create(based(Version::FIRST, value)),
                value: value.clone(),
            };
        };
        let stale = |held: &Held| held.logical != expect;
        if self.held.get(key).is_none_or(stale) && self.load(key, tail_key).is_err() {
            return Plan::Done(Outcome::NotCommitted(Refusal::Unsent));
        }
        let held = self.held.get(key).filter(|held| !stale(held));
        let (Some(held), Some(logical)) = (held, expect.next()) else {
            return Plan::Done(Outcome::NotCommitted(Refusal::Condition));
        };
        let joined = held.joined();
        let closed = joined.is_some_and(|tail| tail.closed);
        let stands = held.tail.as_ref().map(|(version, _)| *version);
        let next = match stands {
            Some(version) => version.next(),
            None => Some(Version::FIRST),
        };
        let Some(next) = next else {
            return Plan::Done(Outcome::NotCommitted(Refusal::Rejected));
        };
        let exact = |value: Vec<u8>| match stands {
            Some(expect) => Write::Exact { expect, value },
            None => Write::Create(value),
        };
        let formed = held.ids.as_ref().filter(|_| !closed);
        let append = formed.zip(self.shape.entries(value)).and_then(|(ids, _)| {
            let (dropped, kept) = self.dropped(&held.value, ids, value);
            let mut tail = match joined {
                Some(tail) => tail.clone(),
                None => Tail::of(held.base, logical, false),
            };
            let added = &value[head + kept * chunk..];
            let first = held.based + (tail.added.len() / chunk) as u32;
            let mut gone = dropped.iter().peekable();
            let mut ids: Vec<u32> = (ids.iter().copied())
                .filter(|id| gone.next_if_eq(&id).is_none())
                .collect();
            ids.extend(first..first + (added.len() / chunk) as u32);
            tail.logical = logical.get();
            tail.head = value[..head].to_vec();
            tail.dropped.extend(dropped);
            tail.added.extend_from_slice(added);
            tail.spent = (tail.spent).saturating_add(self.shape.price(tail.len()));
            let fits = tail.len() <= self.store.limit(tail_key)
                && tail.spent <= self.shape.price(BASE_HEAD + value.len());
            fits.then_some((tail, ids))
        });
        if let Some((tail, ids)) = append {
            return Plan::Append {
                tail: exact(tail.encode()),
                next: Held {
                    logical,
                    value: value.clone(),
                    base: held.base,
                    tail: Some((next, tail)),
                    ids: Some(ids),
                    based: held.based,
                },
            };
        }
        let close = (!closed).then(|| {
            let mut tail = match joined {
                Some(tail) => tail.clone(),
                None => Tail::of(held.base, held.logical, true),
            };
            tail.closed = true;
            (exact(tail.encode()), tail)
        });
        Plan::Fold {
            close,
            base: Write::Exact {
                expect: held.base,
                value: based(logical, value),
            },
            value: value.clone(),
            logical,
        }
    }

    /// Ends an append whose tail write the store answered with `outcome`.
    fn appended(&mut self, key: &Key, mut next: Held, outcome: Outcome) -> Outcome {
        match outcome {
            Outcome::Committed(version) => {
                let logical = next.logical;
                if let Some((stands, _)) = &mut next.tail {
                    *stands = version;
                }
                self.held.insert(*key, next);
                Outcome::Committed(logical)
            }
            Outcome::NotCommitted(Refusal::Condition) | Outcome::Unknown | Outcome::Throttled => {
                self.held.remove(key);
                outcome
            }
            Outcome::NotCommitted(_) => outcome,
        }
    }

    /// Runs a fold of the page `key` names: the close of its tail where `close` holds one, then `base`, whose
    /// commit is the logical write's and leaves `value` at `logical`.
    fn fold(
        &mut self,
        key: &Key,
        tail_key: &Key,
        close: Option<(Write, Tail)>,
        base: &Write,
        value: Vec<u8>,
        logical: Version,
    ) -> Outcome {
        if let Some((write, tail)) = close {
            match self.store.write(tail_key, &write) {
                Outcome::Committed(version) => {
                    let held = self.held.get_mut(key).expect("the plan held the page");
                    held.tail = Some((version, tail));
                }
                outcome @ Outcome::NotCommitted(refusal) => {
                    if refusal == Refusal::Condition {
                        self.held.remove(key);
                    }
                    return outcome;
                }
                outcome @ (Outcome::Unknown | Outcome::Throttled) => {
                    self.held.remove(key);
                    return outcome;
                }
            }
        }
        match self.store.write(key, base) {
            Outcome::Committed(version) => {
                let based = self.shape.entries(&value);
                let held = self.held.get_mut(key).expect("the plan held the page");
                held.ids = based.map(|entries| (0..entries as u32).collect());
                held.based = based.unwrap_or(0) as u32;
                (held.logical, held.value, held.base) = (logical, value, version);
                Outcome::Committed(logical)
            }
            outcome @ Outcome::NotCommitted(refusal) => {
                if refusal == Refusal::Condition {
                    self.held.remove(key);
                }
                outcome
            }
            outcome @ (Outcome::Unknown | Outcome::Throttled) => {
                self.held.remove(key);
                outcome
            }
        }
    }

    /// Runs the steps of `plan` for the page `key` names, whose tail record is `tail`.
    fn run(&mut self, key: &Key, tail: &Key, plan: Plan) -> Outcome {
        match plan {
            Plan::Done(outcome) => outcome,
            Plan::Create { base, value } => match self.store.write(key, &base) {
                Outcome::Committed(version) => {
                    let based = self.shape.entries(&value);
                    let held = Held {
                        logical: Version::FIRST,
                        value,
                        base: version,
                        tail: None,
                        ids: based.map(|entries| (0..entries as u32).collect()),
                        based: based.unwrap_or(0) as u32,
                    };
                    self.held.insert(*key, held);
                    Outcome::Committed(Version::FIRST)
                }
                outcome => {
                    self.held.remove(key);
                    outcome
                }
            },
            Plan::Append { tail: write, next } => {
                let outcome = self.store.write(tail, &write);
                self.appended(key, next, outcome)
            }
            Plan::Fold {
                close,
                base,
                value,
                logical,
            } => self.fold(key, tail, close, &base, value, logical),
        }
    }
}

impl<S: Store> Store for Differential<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        match (tail_of(key), key) {
            (Some(tail), _) => self.load(key, &tail),
            (None, Key::Page(..)) => Err(Unavailable),
            (None, _) => self.store.read(key),
        }
    }

    /// Reads the tails of the call's pages in one call of the store and then every record the call names in a
    /// second.
    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let tails: Vec<Key> = keys.iter().filter_map(tail_of).collect();
        let mut tails = match tails.is_empty() {
            true => Vec::new(),
            false => self.store.read_all(&tails),
        }
        .into_iter();
        let bases = self.store.read_all(keys);
        let mut read = Vec::with_capacity(keys.len());
        for (key, base) in keys.iter().zip(bases) {
            read.push(match (tail_of(key), key) {
                (Some(_), _) => {
                    let tail = tails.next().expect("the store answers each tail read");
                    self.held.remove(key);
                    match (base, tail) {
                        (Ok(base), Ok(tail)) => self.settle(key, base, tail),
                        _ => Err(Unavailable),
                    }
                }
                (None, Key::Page(..)) => Err(Unavailable),
                (None, _) => base,
            });
        }
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let Some(tail) = tail_of(key) else {
            return match key {
                Key::Page(..) => Outcome::NotCommitted(Refusal::Rejected),
                _ => self.store.write(key, write),
            };
        };
        let plan = self.plan(key, &tail, write);
        self.run(key, &tail, plan)
    }

    /// Issues the tail writes of the call's appends and the writes of its other records in one call of the store,
    /// and behind them each create and each fold, in the call's order.
    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let mut outcomes = vec![None; writes.len()];
        let (mut batch, mut appends, mut later) = (Vec::new(), Vec::new(), Vec::new());
        for (at, (key, write)) in writes.iter().enumerate() {
            match (tail_of(key), key) {
                (Some(tail), _) => match self.plan(key, &tail, write) {
                    Plan::Done(outcome) => outcomes[at] = Some(outcome),
                    Plan::Append { tail: write, next } => {
                        batch.push((tail, write));
                        appends.push((at, Some(next)));
                    }
                    plan => later.push((at, tail, plan)),
                },
                (None, Key::Page(..)) => {
                    outcomes[at] = Some(Outcome::NotCommitted(Refusal::Rejected));
                }
                (None, _) => {
                    batch.push((*key, write.clone()));
                    appends.push((at, None));
                }
            }
        }
        if !batch.is_empty() {
            let answered = self.store.write_all(&batch);
            for ((at, next), outcome) in appends.into_iter().zip(answered) {
                outcomes[at] = Some(match next {
                    Some(next) => self.appended(&writes[at].0, next, outcome),
                    None => outcome,
                });
            }
        }
        for (at, tail, plan) in later {
            outcomes[at] = Some(self.run(&writes[at].0, &tail, plan));
        }
        let outcomes = outcomes.into_iter();
        outcomes
            .map(|outcome| outcome.expect("each write of the call has its outcome"))
            .collect()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.store.pause(us)
    }

    fn at_once(&self) -> usize {
        self.store.at_once()
    }

    fn call_bytes(&self) -> usize {
        self.store.call_bytes()
    }

    /// The store's limit, less the base record's own bytes for a page.
    fn limit(&self, key: &Key) -> usize {
        let limit = self.store.limit(key);
        match tail_of(key) {
            Some(_) => limit.saturating_sub(BASE_HEAD),
            None => limit,
        }
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn instance(&self) -> Instance {
        self.store.instance()
    }
}
