//! The road of a host's sealed reports to the zone's store: a place for one seal, which the caller of the host
//! agent fills through the agent's [`ReportSink`] seam, and the writer that hands the seal it took last on as
//! the host's one report record (`Key::Report`). The module opens no seal and holds no report key. It reads what
//! a sealed report states of itself in its header, the writer and the sequence (`failover::report::stated`), to
//! tell its own boot's seals from another's and a newer one from an older.
//!
//! Invariants:
//!
//! - NEWEST-SEAL: the writer sends one store request at a time and each write on the version it last knew,
//!   a create where it knows the record absent. Ahead of each write it takes the seal the place holds, and that
//!   take is the moment of its choice: a write carries the newest seal there was at its last take and never one
//!   that waited behind another, and a seal that lands behind the take waits for the next attempt. The place
//!   holds one seal, a delivery replaces it, and the writer keeps one seal, the newest it took that no answered
//!   commit carried. It keeps no queue. A write whose outcome it does not know, unknown or throttled, is
//!   settled by a read of the record ahead of the next write, and so is its start, when it knows no version.
//! - LATE-WRITE-LOSES: a write commits only on the version its writer last knew, so the late write of a
//!   writer that ended, conditioned on a version that the running writer's commit has passed, takes the place
//!   of no newer seal. Where the store refuses the condition, the writer reads the record. It keeps, with the
//!   record's version, the boot and the sequence of the seal it last read or wrote there, and compares the seal
//!   it is about to send with them behind its last take: a seal of the record's boot whose sequence is not
//!   above the record's is dropped and counted ([`Counts::passed`]), so no write of this writer puts an older
//!   seal of a boot in the place of a newer one that it read or wrote. A record of another boot, or one with no
//!   header of this host, is one the writer sets out to replace on its version with the seal in its hand, and
//!   each such change of boot is counted and said once, a second one ahead of a commit of the writer's own as
//!   well. Another boot's record where the writer last read or wrote its own boot's was put by a second writer
//!   for the host's number or by another hand; the writer says what it read and does not stop. The header is
//!   read with no key, so a record whose header another hand forged with this boot and a higher sequence ends
//!   the writer's seals up to that sequence.
//! - BESIDE-THE-LOOP: a delivery copies the seal, takes the place's lock for the exchange of one value and
//!   returns; no store request runs under that lock. The writer runs on a thread of its own ([`Writer::run`]),
//!   so a store that is slow or out of reach holds that thread alone, and the agent's caller, the owner
//!   process and the report file stand as they do with no writer. When the sink is gone the run ends, and a
//!   seal in the place or in the writer's hand at that end is dropped: no request goes out for it. A store
//!   call that unwinds ends the run's thread, and the seal in the writer's hand and its counts go with it. Each
//!   failure is counted ([`Counts`]) and said in words ([`Named`]), a kind once behind the start and once
//!   behind each commit that the store answered; a refused condition is counted, and what the settling read
//!   finds behind it is said. A line says what the writer read or was answered and what it sets out to do, and
//!   none says that a write committed.
//! - PACED: behind each attempt [`Writer::run`] rests [`PACE_US`], so one writer tries a write that failed or
//!   was throttled again no sooner than the next pace, and the table takes from one writer at most one write
//!   of a report's size in each pace. The pace is the period at which the supervisor's agent seals, below the
//!   floor of a zone's report period. A caller that steps [`Writer::attempt`] by hand owes that rest itself:
//!   an attempt rests nowhere.
//! - WRITER-LAG: the record is the seal of the writer's last commit, and a read of the record returns it. The
//!   host may have followed that seal by newer ones, for a time that nothing here bounds: a seal waits for the
//!   write that is out, for the rest, for a settling read and for the write that carries it, a write can end
//!   with no answer and commit nothing, and no call, no rest and no scheduling of the writer's thread has a
//!   bound that this module holds. The record can stand that far behind the host's newest seal also while each
//!   read of it shows an advance: where one write in two commits, each commit carries a seal that was the
//!   newest at its take, and every read between two commits returns a seal that the host has since followed
//!   by several. So a read of the record is no read of the host's newest seal, and the module states no age
//!   for what a read returns.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::agent::ReportSink;
use super::duties::STATUS_US;
use crate::failover::records::Host;
use crate::failover::report::{WriterId, stated};
use crate::failover::zone_loop::config::REPORT_PERIOD_FLOOR_US;
use crate::storage::store::{Item, Key, Outcome, Refusal, Store, Version, Write};

/// The rest between two attempts of a writer that runs (PACED): one status period, at which the supervisor's
/// agent seals.
pub const PACE_US: u64 = STATUS_US;

const _: () = assert!(
    PACE_US < REPORT_PERIOD_FLOOR_US,
    "PACED: every zone configuration that validates has a report period above the floor, and the pace stands \
     below the floor"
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
/// waited there (NEWEST-SEAL) and returns without a store request (BESIDE-THE-LOOP). The place orders seals by
/// their delivery, so it asks one producer that delivers each seal once, in the order it sealed them, as
/// `Outputs::deliver` of the agent's turn does. Dropping the sink ends [`Writer::run`].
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
    /// Takes the seal the place holds and leaves the place empty. The writer is the place's one taker.
    fn take(&self) -> Option<Vec<u8>> {
        self.0.slot().seal.take()
    }

    /// Waits until the place holds a seal, or returns at once where the writer holds one (`held`), and returns
    /// whether the sink still stands. Once the sink is gone it returns `false` whatever the place holds
    /// (BESIDE-THE-LOOP).
    fn stands(&self, held: bool) -> bool {
        let waiting = |slot: &mut Slot| !held && slot.seal.is_none() && !slot.closed;
        let slot = (self.0.changed.wait_while(self.0.slot(), waiting))
            .unwrap_or_else(PoisonError::into_inner);
        !slot.closed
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
    /// Answers of the store that a write committed. A write that committed with no answer is not among them:
    /// the settling read finds its seal as the record and the seal counts under `passed`.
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
    /// Seals that the writer dropped ahead of a write because the record, as the writer last read or wrote it,
    /// held a seal of their boot at their sequence or a higher one (LATE-WRITE-LOSES): an older seal handed over
    /// again, a seal behind a record that another hand put, and the seal of a write that committed with no
    /// answer, which the settling read finds as the record. The last of these is the ordinary end of a write
    /// whose reply was lost, so a rise of this count is no fault by itself.
    pub passed: u64,
    /// Records of another boot, or with no header of this host, that the writer read and set out to replace:
    /// the changes of boot.
    pub boots: u64,
    /// Of `boots`, those read where the writer had last read or written a report of its own boot.
    pub displaced: u64,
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
                "a write ended with no known outcome and may have committed; the writer reads the record \
                 ahead of its next write"
            }
            Self::Throttled => {
                "the store answered a write as over its rate limit, and the write may have committed; the \
                 writer reads the record ahead of its next write"
            }
            Self::Unsent => {
                "a write's call ended ahead of its first request byte; the writer keeps the seal for its next \
                 attempt"
            }
            Self::Rejected => {
                "the store rejected a write; the writer keeps the seal for its next attempt"
            }
            Self::Denied => {
                "the store denied a write to this host's principal; the writer keeps the seal for its next \
                 attempt"
            }
            Self::Unread => {
                "a read of the record returned no value; the writer sends no write until a read answers"
            }
            Self::Unstated => {
                "a seal whose header states no writer of this host was handed over; the writer dropped it \
                 and sends nothing for it"
            }
        }
    }
}

/// What a writer says in words, for its caller to print (BESIDE-THE-LOOP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    /// A failure of this kind, the first behind the writer's start or behind its last answered commit.
    Failed(Host, Failure),
    /// A read found a record that holds no report of the writer's boot, where the writer had read or written
    /// none of its own boot before: what an ended writer left. `other` is the boot the record's header states,
    /// `None` where it states no writer of this host, and `changes` the writer's count of such records so far.
    /// The writer sets out to replace the record; whether that write commits, its own answer tells.
    Boot {
        host: Host,
        other: Option<[u8; 16]>,
        changes: u64,
    },
    /// The same where the writer had last read or written a report of its own boot there: a second writer for
    /// the host's number put the record, or another hand (LATE-WRITE-LOSES).
    Displaced {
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
                "report writer of host {}: a read found that the record holds {}; the writer sets out to \
                 replace it on its version; change of boot {changes}",
                host.get(),
                Boot(other)
            ),
            Self::Displaced {
                host,
                other,
                changes,
            } => write!(
                f,
                "report writer of host {}: a read found that the record holds {} where this writer last read or \
                 wrote a report of its own boot, so a second writer for this host's number or another hand put \
                 it; the writer sets out to replace it on its version and does not stop; change of boot \
                 {changes}",
                host.get(),
                Boot(other)
            ),
        }
    }
}

/// The boot and the sequence that a seal's header states.
type Stated = ([u8; 16], u64);

/// What the writer knows of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Record {
    /// Nothing: at the start, behind a write of unknown outcome and behind a refused condition. The next
    /// attempt reads the record ahead of its write (NEWEST-SEAL).
    Unsettled,
    Absent,
    /// At this version, with what the header of the seal there states, `None` for a record with no header of
    /// this host: as the writer last read it, or wrote it with the store's answer (LATE-WRITE-LOSES).
    At(Version, Option<Stated>),
}

/// A seal with the boot and the sequence its header states.
struct Held {
    seal: Vec<u8>,
    stated: Stated,
}

/// The writer of one host's report record over the store `S`, a value its caller steps ([`Writer::attempt`])
/// or runs on a thread of its own ([`Writer::run`]).
pub struct Writer<S> {
    store: S,
    host: Host,
    record: Record,
    /// The newest seal taken from the place that no answered commit carried.
    held: Option<Held>,
    /// Whether the record held a report of the boot of the writer's seals at one of its reads or answered
    /// commits.
    own: bool,
    /// The other boot that the writer last counted, `Some(None)` for a record with no header of this host, until
    /// the record holds the writer's boot again at a read or an answered commit.
    told: Option<Option<[u8; 16]>>,
    /// The kinds of failure said since the start or the last answered commit, by [`Failure::bit`].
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
            own: false,
            told: None,
            said: 0,
            counts: Counts::default(),
        }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// One attempt: where the writer holds a seal or `place` gives one, the settling read where the record's
    /// version is not known, and one write of the seal taken last on the version known (NEWEST-SEAL), unless the
    /// record holds that seal's boot at its sequence or a higher one (LATE-WRITE-LOSES). It returns what the
    /// attempt has to say. An attempt with no seal sends nothing. An attempt rests nowhere: a caller that steps
    /// it owes the rest of [`PACE_US`] between two attempts (PACED).
    pub fn attempt(&mut self, place: &Place) -> Vec<Named> {
        let mut named = Vec::new();
        self.newest(place, &mut named);
        if self.held.is_none() {
            return named;
        }
        if self.record == Record::Unsettled {
            self.settle(&mut named);
            // The settling read took up to the store's deadline, so the write takes the seal the place holds
            // now. This take is the attempt's last.
            self.newest(place, &mut named);
        }
        let on = match self.record {
            // The settling read failed: no write goes out on a version the writer does not know.
            Record::Unsettled => return named,
            Record::Absent => None,
            Record::At(version, holds) => {
                if self.passed(holds) {
                    return named;
                }
                Some(version)
            }
        };
        self.write(on, &mut named);
        named
    }

    /// Runs the writer on the calling thread until the sink of `place` is gone: an attempt whenever it holds a
    /// seal that no answered commit carried or the place holds one, and a rest of [`PACE_US`] behind each
    /// (PACED). `say` takes each [`Named`] of an attempt. It returns the writer's counts. At its end it drops the
    /// seal in the place and the seal in its hand (BESIDE-THE-LOOP).
    pub fn run(self, place: &Place, say: impl FnMut(Named)) -> Counts {
        self.paced(place, Place::rest, say)
    }

    /// [`Writer::run`] with each rest asked of `rest`, which takes the place and the rest's length and returns
    /// whether the sink still stands.
    fn paced(
        mut self,
        place: &Place,
        mut rest: impl FnMut(&Place, u64) -> bool,
        mut say: impl FnMut(Named),
    ) -> Counts {
        while place.stands(self.held.is_some()) {
            self.attempt(place).into_iter().for_each(&mut say);
            if !rest(place, PACE_US) {
                break;
            }
        }
        self.counts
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
                    stated: (boot, sequence),
                });
            }
            _ => {
                count(&mut self.counts.unstated);
                self.fail(Failure::Unstated, named);
            }
        }
    }

    /// Says `failure` where it is the first of its kind behind the start or the last answered commit.
    fn fail(&mut self, failure: Failure, named: &mut Vec<Named>) {
        if self.said & failure.bit() == 0 {
            self.said |= failure.bit();
            named.push(Named::Failed(self.host, failure));
        }
    }

    /// Drops the held seal, and counts it, where the record holds a seal of its boot at its sequence or a higher
    /// one (`holds`), and returns whether it did (LATE-WRITE-LOSES).
    fn passed(&mut self, holds: Option<Stated>) -> bool {
        let (Some(held), Some((boot, sequence))) = (&self.held, holds) else {
            return false;
        };
        if held.stated.0 != boot || held.stated.1 > sequence {
            return false;
        }
        self.held = None;
        count(&mut self.counts.passed);
        true
    }

    /// Reads the record and keeps its version with what its header states (LATE-WRITE-LOSES). A failed read
    /// leaves the record's version unknown. A record of another boot than the held seal's, or with no header of
    /// this host, is counted and said as a change of boot: once for each such boot, so also where a later read
    /// finds yet another one ahead of an answered commit of the writer's own.
    fn settle(&mut self, named: &mut Vec<Named>) {
        let Some(held) = &self.held else {
            return;
        };
        let boot = held.stated.0;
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
        let holds = stated(&value)
            .filter(|(writer, _)| writer.host == self.host)
            .map(|(writer, sequence)| (writer.boot, sequence));
        self.record = Record::At(version, holds);
        let other = holds.map(|(other, _)| other);
        if other == Some(boot) {
            (self.own, self.told) = (true, None);
            return;
        }
        if self.told == Some(other) {
            return;
        }
        self.told = Some(other);
        count(&mut self.counts.boots);
        let (host, changes) = (self.host, self.counts.boots);
        named.push(if self.own {
            count(&mut self.counts.displaced);
            Named::Displaced {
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

    /// Sends the held seal as one write: a create where `on` is `None`, the record being absent, and an
    /// exact-version write on the version `on` otherwise. A commit that the store answers ends the seal's hold;
    /// every other outcome keeps it for the next attempt, which writes it unless the place gives a newer one.
    fn write(&mut self, on: Option<Version>, named: &mut Vec<Named>) {
        let Some(Held { seal, stated }) = self.held.take() else {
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
                self.record = Record::At(version, Some(stated));
                (self.own, self.told, self.said) = (true, None, 0);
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
                // outcome is counted here and said by what that read finds.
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
            stated,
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
