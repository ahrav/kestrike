//! The road of a host's sealed reports to the zone's store: a place for one seal, which the caller of the host
//! agent fills through the agent's [`ReportSink`] seam, and the writer that hands the newest seal on as the
//! host's one report record (`Key::Report`). The module opens no seal and holds no report key. It reads what a
//! sealed report states of itself in its header, the writer and the sequence (`failover::report::stated`), to
//! tell its own boot's seals from another's and a newer one from an older.
//!
//! Invariants:
//!
//! - NEWEST-SEAL: the writer sends one store request at a time and each write on the version it last knew,
//!   a create where it knows the record absent. At each write it takes the seal the place holds at that
//!   moment, so a write carries the newest seal there is and never one that waited behind another: the place
//!   holds one seal, a delivery replaces it, and the writer keeps one seal, the newest it took that no commit
//!   carried. It keeps no queue. A write whose outcome it does not know, unknown or throttled, is settled by
//!   a read of the record ahead of the next write, and so is its start, when it knows no version.
//! - LATE-WRITE-LOSES: a write commits only on the version its writer last knew, so the late write of a
//!   writer that ended, conditioned on a version that the running writer's commit has passed, takes the place
//!   of no newer seal. Where the store refuses the condition, the writer reads the record. A record of its
//!   own boot with the held seal's sequence or a higher one is done. A record of another boot, or one with no
//!   header of this host, is replaced on its version with the newest seal, and the change of boot is counted.
//!   A record of another boot behind this writer's own commit was put by a writer that read or wrote behind
//!   that commit, so a second writer runs at once for the host's number: the writer names it, once for each
//!   change of boot, and neither writer stops.
//! - BESIDE-THE-LOOP: a delivery copies the seal, takes the place's lock for the exchange of one value and
//!   returns; no store request runs under that lock. The writer runs on a thread of its own ([`Writer::run`]),
//!   so a store that is slow or out of reach holds that thread alone, and the agent's caller, the owner
//!   process and the report file stand as they do with no writer. Each failure is counted ([`Counts`]) and
//!   named in words ([`Named`]), a kind once behind the start and once behind each commit; a refused
//!   condition is counted, and what the settling read finds behind it is named.
//! - PACED: behind each attempt the writer rests [`PACE_US`], so a write that failed or was throttled is not
//!   tried again ahead of the next pace, and the table takes at most one write of a report's size for each
//!   host in each pace in which a new seal stands. The pace is the period at which the supervisor's agent
//!   seals, below the floor of a zone's report period, so a zone that validates reads an advance inside each
//!   of its report periods while the writes commit.
//! - WRITER-LAG: a read of the record returns a seal that was the host's newest no longer ago than one pace,
//!   one write's deadline, and one write of unknown outcome with its read: a seal that lands as a write
//!   begins waits for that write, which can end unknown at its deadline, then for the rest, then for the
//!   settling read and the write that carries it. The deadlines are the store class's (`Store::request_us`).
//!   The sum holds between two commits with at most one write of unknown outcome. Behind a longer run of
//!   them, or of failed writes, the record keeps its version and its reader sees no advance, and the next
//!   commit carries the seal that is the newest at its write: no seal waits behind another, so the record is
//!   late unevenly and never evenly.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::agent::ReportSink;
use super::duties::STATUS_US;
use crate::failover::records::Host;
use crate::failover::report::{WriterId, stated};
use crate::failover::zone_loop::config::REPORT_PERIOD_FLOOR_US;
use crate::storage::store::{Item, Key, Outcome, Refusal, Store, Version, Write};

/// The rest between two attempts of a writer (PACED): one status period, at which the supervisor's agent seals.
pub const PACE_US: u64 = STATUS_US;

const _: () = assert!(
    PACE_US < REPORT_PERIOD_FLOOR_US,
    "PACED: every zone configuration that validates has a report period above the floor, so a pace below the \
     floor puts an advance inside each report period of every zone"
);

#[derive(Default)]
struct Slot {
    seal: Option<Vec<u8>>,
    /// The sink is gone: no further seal lands.
    closed: bool,
}

#[derive(Default)]
struct Shared {
    slot: Mutex<Slot>,
    changed: Condvar,
}

impl Shared {
    /// The slot, also behind a holder's panic: the slot holds one whole value at every unlock.
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The end of the place that the agent's caller holds: each delivery puts its seal in the place of the one that
/// waited there (NEWEST-SEAL) and returns without a store request (BESIDE-THE-LOOP). Dropping it ends
/// [`Writer::run`].
pub struct Sink(Arc<Shared>);

/// The writer's end of the place for one seal.
pub struct Place(Arc<Shared>);

/// A place for one seal, as its two ends.
pub fn place() -> (Sink, Place) {
    let shared = Arc::new(Shared::default());
    (Sink(Arc::clone(&shared)), Place(shared))
}

impl ReportSink for Sink {
    fn deliver(&mut self, report: &[u8]) {
        let seal = report.to_vec();
        let waited = self.0.slot().seal.replace(seal);
        self.0.changed.notify_all();
        drop(waited);
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        self.0.slot().closed = true;
        self.0.changed.notify_all();
    }
}

impl Place {
    /// Takes the seal the place holds and leaves the place empty.
    pub fn take(&self) -> Option<Vec<u8>> {
        self.0.slot().seal.take()
    }

    /// Waits until the place holds a seal and returns `true`, leaving the seal there, or returns `false` once the
    /// sink is gone and the place is empty.
    fn stands(&self) -> bool {
        let waiting = |slot: &mut Slot| slot.seal.is_none() && !slot.closed;
        let slot = (self.0.changed.wait_while(self.0.slot(), waiting))
            .unwrap_or_else(PoisonError::into_inner);
        slot.seal.is_some()
    }

    /// Rests `us` microseconds and returns whether the sink still stands; it returns early once the sink is
    /// gone. A seal that lands cuts no rest short.
    fn rest(&self, us: u64) -> bool {
        let pace = Duration::from_micros(us);
        let resting = |slot: &mut Slot| !slot.closed;
        let (slot, _) = (self.0.changed)
            .wait_timeout_while(self.0.slot(), pace, resting)
            .unwrap_or_else(PoisonError::into_inner);
        !slot.closed
    }
}

/// What a writer counted since its start. Each count only rises, saturating.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Writes that the store committed.
    pub written: u64,
    /// Writes that ended with no known outcome and may have committed.
    pub unknown: u64,
    /// Writes that the store answered as over its rate limit and that may have committed.
    pub throttled: u64,
    /// Writes whose condition the store refused: the record was not at the version the writer knew.
    pub moved: u64,
    /// Writes whose call ended ahead of its first request byte.
    pub unsent: u64,
    /// Writes that the store rejected, as a value over its limit.
    pub rejected: u64,
    /// Writes that the store denied to the writer's principal.
    pub denied: u64,
    /// Reads of the record that returned no value.
    pub unread: u64,
    /// Seals that the writer dropped because their header states no writer of this host.
    pub unstated: u64,
    /// Records of another boot, or with no header of this host, that the writer found in the place of its own
    /// or at its start and set out to replace: the changes of boot.
    pub boots: u64,
    /// Of `boots`, those found behind this writer's own commit, which a second running writer put.
    pub rivals: u64,
}

/// A failure of one attempt, by its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unknown,
    Throttled,
    Unsent,
    Rejected,
    Denied,
    Unread,
    Unstated,
}

impl Failure {
    const fn bit(self) -> u8 {
        1 << self as u8
    }

    const fn words(self) -> &'static str {
        match self {
            Self::Unknown => {
                "a write ended with no known outcome and may have committed; a read of the record comes ahead \
                 of the next write"
            }
            Self::Throttled => {
                "the store answered a write as over its rate limit; the write may have committed, and a read \
                 of the record comes ahead of the next write"
            }
            Self::Unsent => "a write's call ended ahead of its first request byte",
            Self::Rejected => "the store rejected a write",
            Self::Denied => "the store denied a write to this host's principal",
            Self::Unread => "a read of the record returned no value",
            Self::Unstated => "a seal whose header states no writer of this host was dropped",
        }
    }
}

/// What a writer says in words, for its caller to print (BESIDE-THE-LOOP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    /// A failure of this kind, the first behind the writer's start or behind its last commit.
    Failed(Host, Failure),
    /// The writer replaced a record that held no report of its boot, ahead of its own first commit: what an
    /// ended writer left. `other` is the boot the record's header states, `None` where it states no writer of
    /// this host, and `changes` the writer's count of such records so far.
    Boot {
        host: Host,
        other: Option<[u8; 16]>,
        changes: u64,
    },
    /// The same behind this writer's own commit: a second writer runs at once for the host's number
    /// (LATE-WRITE-LOSES).
    Rival {
        host: Host,
        other: Option<[u8; 16]>,
        changes: u64,
    },
}

/// A boot nonce in hexadecimal, or the words for a record that states none.
struct Boot(Option<[u8; 16]>);

impl fmt::Display for Boot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(boot) = self.0 else {
            return f.write_str("no report of this host");
        };
        f.write_str("a report of boot ")?;
        boot.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Display for Named {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Failed(host, failure) => {
                write!(
                    f,
                    "report writer of host {}: {}",
                    host.get(),
                    failure.words()
                )
            }
            Self::Boot {
                host,
                other,
                changes,
            } => write!(
                f,
                "report writer of host {}: the record held {} and was replaced on its version; change of boot \
                 {changes}",
                host.get(),
                Boot(other)
            ),
            Self::Rival {
                host,
                other,
                changes,
            } => write!(
                f,
                "report writer of host {}: a second writer runs at once for this host's number: the record held \
                 {} behind this writer's own commit and was replaced on its version, and neither writer stops; \
                 change of boot {changes}",
                host.get(),
                Boot(other)
            ),
        }
    }
}

/// What the writer knows of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Record {
    /// Nothing: at the start, behind a write of unknown outcome and behind a refused condition. The next
    /// attempt reads the record ahead of its write (NEWEST-SEAL).
    Unsettled,
    Absent,
    At(Version),
}

/// A seal with the boot and the sequence its header states.
struct Held {
    seal: Vec<u8>,
    boot: [u8; 16],
    sequence: u64,
}

/// The writer of one host's report record over the store `S`, a value its caller steps ([`Writer::attempt`])
/// or runs on a thread of its own ([`Writer::run`]).
pub struct Writer<S> {
    store: S,
    host: Host,
    record: Record,
    /// The newest seal taken from the place that no commit carried.
    held: Option<Held>,
    /// Whether the record held a report of this writer's boot at one of its commits or reads.
    committed: bool,
    /// Whether the record held no report of this writer's boot when the writer last learned of it, at a read
    /// or at a commit.
    theirs: bool,
    /// The kinds of failure named since the start or the last commit, by [`Failure::bit`].
    said: u8,
    counts: Counts,
}

impl<S: Store> Writer<S> {
    /// A writer of `host`'s report record over `store`. It knows no version of the record, so its first attempt
    /// reads it.
    pub fn new(store: S, host: Host) -> Self {
        Self {
            store,
            host,
            record: Record::Unsettled,
            held: None,
            committed: false,
            theirs: false,
            said: 0,
            counts: Counts::default(),
        }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// One attempt: where the writer holds a seal or `place` gives one, the settling read where the record's
    /// version is not known, and one write of the newest seal on the version known (NEWEST-SEAL). It returns
    /// what the attempt has to say. An attempt with no seal sends nothing.
    pub fn attempt(&mut self, place: &Place) -> Vec<Named> {
        let mut named = Vec::new();
        self.newest(place, &mut named);
        if self.held.is_none() {
            return named;
        }
        if self.record == Record::Unsettled {
            self.settle(&mut named);
            // The settling read took up to the store's deadline, so the write takes the seal the place holds
            // now.
            self.newest(place, &mut named);
        }
        let on = match self.record {
            // The settling read failed: no write goes out on a version the writer does not know.
            Record::Unsettled => return named,
            Record::Absent => None,
            Record::At(version) => Some(version),
        };
        self.write(on, &mut named);
        named
    }

    /// Runs the writer on the calling thread until the sink of `place` is gone: an attempt whenever it holds a
    /// seal that no commit carried or the place holds one, and a rest of [`PACE_US`] behind each (PACED). `say`
    /// takes each [`Named`] of an attempt. It returns the writer's counts.
    pub fn run(mut self, place: &Place, mut say: impl FnMut(Named)) -> Counts {
        loop {
            if self.held.is_none() && !place.stands() {
                return self.counts;
            }
            self.attempt(place).into_iter().for_each(&mut say);
            if !place.rest(PACE_US) {
                return self.counts;
            }
        }
    }

    /// Takes the seal `place` holds in the place of the one the writer held, where its header states a writer of
    /// this host; a seal that states none is dropped and counted.
    fn newest(&mut self, place: &Place, named: &mut Vec<Named>) {
        let Some(seal) = place.take() else {
            return;
        };
        match stated(&seal) {
            Some((WriterId { host, boot }, sequence)) if host == self.host => {
                self.held = Some(Held {
                    seal,
                    boot,
                    sequence,
                });
            }
            _ => {
                count(&mut self.counts.unstated);
                self.fail(Failure::Unstated, named);
            }
        }
    }

    /// Names `failure` where it is the first of its kind behind the start or the last commit.
    fn fail(&mut self, failure: Failure, named: &mut Vec<Named>) {
        if self.said & failure.bit() == 0 {
            self.said |= failure.bit();
            named.push(Named::Failed(self.host, failure));
        }
    }

    /// Reads the record and judges it against the held seal (LATE-WRITE-LOSES). A failed read leaves the
    /// record's version unknown. A record that holds the held seal or a later one of its boot ends the seal's
    /// hold. Every other record, and an absent one, leaves the held seal for the write that follows.
    fn settle(&mut self, named: &mut Vec<Named>) {
        let Some(held) = &self.held else {
            return;
        };
        let item = match self.store.read(&Key::Report(self.host)) {
            Ok(item) => item,
            Err(_) => {
                count(&mut self.counts.unread);
                self.fail(Failure::Unread, named);
                return;
            }
        };
        let Some(Item { version, value }) = item else {
            self.record = Record::Absent;
            return;
        };
        self.record = Record::At(version);
        let own = stated(&value).filter(|(writer, _)| writer.host == self.host);
        match own {
            Some((writer, sequence)) if writer.boot == held.boot => {
                (self.committed, self.theirs) = (true, false);
                if sequence >= held.sequence {
                    // The record holds the held seal, whose write ended unknown, or a later one of this boot.
                    self.held = None;
                    self.said = 0;
                }
            }
            other => {
                // One change of boot is counted and named once, also where this writer reads the other boot's
                // record again ahead of a commit of its own.
                if !std::mem::replace(&mut self.theirs, true) {
                    count(&mut self.counts.boots);
                    let (host, changes) = (self.host, self.counts.boots);
                    let other = other.map(|(writer, _)| writer.boot);
                    named.push(if self.committed {
                        count(&mut self.counts.rivals);
                        Named::Rival {
                            host,
                            other,
                            changes,
                        }
                    } else {
                        Named::Boot {
                            host,
                            other,
                            changes,
                        }
                    });
                }
            }
        }
    }

    /// Sends the held seal as one write: a create where `on` is `None`, the record being absent, and an
    /// exact-version write on the version `on` otherwise. A commit ends the seal's hold; every other outcome
    /// keeps it for the next attempt, which writes it unless the place gives a newer one.
    fn write(&mut self, on: Option<Version>, named: &mut Vec<Named>) {
        let Some(Held {
            seal,
            boot,
            sequence,
        }) = self.held.take()
        else {
            return;
        };
        let write = match on {
            None => Write::Create(seal),
            Some(expect) => Write::Exact {
                expect,
                value: seal,
            },
        };
        let failure = match self.store.write(&Key::Report(self.host), &write) {
            Outcome::Committed(version) => {
                self.record = Record::At(version);
                (self.committed, self.theirs, self.said) = (true, false, 0);
                count(&mut self.counts.written);
                return;
            }
            Outcome::Unknown => {
                self.record = Record::Unsettled;
                count(&mut self.counts.unknown);
                Some(Failure::Unknown)
            }
            Outcome::Throttled => {
                self.record = Record::Unsettled;
                count(&mut self.counts.throttled);
                Some(Failure::Throttled)
            }
            Outcome::NotCommitted(Refusal::Condition) => {
                // The record moved under the writer. The settling read says what stands there, so this
                // outcome is counted here and named by what that read finds.
                self.record = Record::Unsettled;
                count(&mut self.counts.moved);
                None
            }
            Outcome::NotCommitted(Refusal::Unsent) => {
                count(&mut self.counts.unsent);
                Some(Failure::Unsent)
            }
            Outcome::NotCommitted(Refusal::Rejected) => {
                count(&mut self.counts.rejected);
                Some(Failure::Rejected)
            }
            Outcome::NotCommitted(Refusal::Denied) => {
                count(&mut self.counts.denied);
                Some(Failure::Denied)
            }
        };
        self.held = Some(Held {
            seal: seal_of(write),
            boot,
            sequence,
        });
        if let Some(failure) = failure {
            self.fail(failure, named);
        }
    }
}

/// The seal that `write` carries.
fn seal_of(write: Write) -> Vec<u8> {
    let (Write::Create(seal) | Write::Exact { value: seal, .. }) = write;
    seal
}

fn count(count: &mut u64) {
    *count = count.saturating_add(1);
}

#[cfg(test)]
#[path = "report_writer_tests.rs"]
mod tests;
