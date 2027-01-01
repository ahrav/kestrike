use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::failover::evidence::{Pair, RESERVATION_CONFLICT};
use crate::failover::record::LocalRecord;
use crate::failover::records::{Ancestry, ENTRY_BYTES, Host, NamedCheckpoint, Record, ShardRecord};
use crate::failover::restart::Restarted;
use crate::failover::restart::tests as restart_tests;
use crate::failover::retire::Target;
use crate::failover::takeover::Refused;
use crate::failover::takeover::tests::{
    CONDITION, Card, Reservation, a_holds_c_registered, b_host, b_pair, c_host, c_pair, d_host,
    designate_fresh_host, fence_page_zero, hooked, rewrite, stored_b, stored_c, takeover_of,
};
use crate::oracle::ownership::{self, Step};
use crate::oracle::{
    Acceptance, BoundaryEvent, ClientId, CutId, DurableFact, Failure, Hypothesis, Inconclusive,
    KeyId, Label, LoadCause, MAX_KEYS, NoInformation, Obligation, Outcome, Preserved, Recorder,
    Script, Tenure, Verdict, check_clients, preserved,
};
use crate::storage::device::sim::{Fault, ScriptReason, ScriptRefusal, SimControl, Stage};
use crate::storage::gate_fixture::{
    Control, OwnerClock, Reserving, Strategy, bounds_of, bounds_with, limits,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::page_coverage::{Entry as CoverageEntry, Interval, page_of};
use crate::storage::record::{Crc32c, RecordConfig, claim_header};
use crate::storage::store::sim::Shared;
use crate::storage::store::{Client as StoreClient, Store, WatermarkLog};
use crate::storage::store_tests::{client as store_client, shard};
use crate::storage::warm_sim::{
    Appended, TenureA, acknowledged_invalidation, attach_successor_with, checkpoint_entries,
    object_key, payload_unit, row_unit, shard_store, storage, tenure_a_with,
};
use crate::storage::write_guard::{self, Guarded};
use crate::storage::{
    CacheVersion, CommandToken, DELTA_REPLAY_PLANT, DeltaReplayPlant, DeviceStatus, EngineBudget,
    IO_UNIT, LoadRefusal, MetadataOutcome, Operation, Readiness, ServingAuthority, Storage,
    WorkBudget,
};

use super::ShardRoutes;
use super::client::{Client, PollReport, SessionState};
use super::fetch::{Decider, Outcome as Fetched, Releases};
use super::frame::Status;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner};
use super::owner_tests::{Mux, OWNER, PRINCIPALS, collect, composed_owner, entries};
use super::requests::RequestId;

mod alarm_histories;
#[cfg(test)]
test_module! { mod cleared_start; }
mod closed_end;
pub(crate) mod cycles;
mod deposed_commands;
mod failed_tail;
#[warn(clippy::disallowed_methods, clippy::disallowed_types)]
pub(crate) mod fleet;
mod gameday_export;
pub(crate) mod held_write;
mod hold_order;
mod interval_rows;
mod live_only;
#[cfg(test)]
test_module! { mod pair_histories; }
mod preserve_replay;
#[cfg(test)]
test_module! { mod purge_above; }
mod readmitted;
mod report_match;
mod second_load;
mod stale_owner;
mod store_fault;

/// The hypothesis the recovery rows are recorded under.
const EVIDENCE: Hypothesis = Hypothesis("warm-takeover");
/// The retained cut: the capturing tenure's capture 9 and the suffixes the record names.
const CUT: CutId = CutId(9);
const CLIENT: ClientId = ClientId(1);
const STALE_CLIENT: ClientId = ClientId(2);
const METADATA: u32 = 4;
const BODY: u64 = 40;
const ACK: Outcome = Outcome::Acknowledged;
/// The object number of the event that shows a tenure's acknowledgment and names no object
/// ([`World::note_acknowledged`]). Objects are numbered from 1, so no key group's history holds the event's row;
/// [`World::used_drops`] and the client judgment read it in the whole history. The number is kept free for that row:
/// a fill of object 0 is refused at its publication (`Serving::stream`), and a history of a world that lists object
/// 0 is refused ([`World::history`]).
const NO_OBJECT: u8 = 0;
/// The microseconds one round of a tenure lasts: each round advances the tenure's true-time cell by this much, and
/// the tenure's client and owner poll at its round number times this.
const ROUND_US: u64 = 100;
/// The most entries that a coverage page of [`PAGE_BYTES`] encoded bytes holds: 19 bytes of the page and 48 of each
/// entry make 4,051 bytes at 84 entries and 4,099 at 85.
const PAGE_ENTRIES: usize = 84;
/// The page cap of the seeded shard record.
const PAGE_BYTES: u32 = 4096;
/// The device log of a takeover by a host that registers its key first.
const REGISTERING: [&str; 7] = [
    "start", "ready", "host", "report", "register", "preempt", "report",
];

/// The bytes of object `n` under `label`, from the oracle's generator.
fn content(n: u8, label: Label) -> Vec<u8> {
    Recorder::content(KeyId(n), label, METADATA, BODY)
}

/// The label the capturing tenure published object `n` under.
fn first(n: u8) -> Label {
    Label(u64::from(n))
}

/// `fence_ahead` models the owner fence that precedes `standby`'s takeover of `shard`. Its guard reads the store's
/// current items directly, preserving the scheduled arm queue when `fence_ahead` returns `false`.
pub(crate) fn fence_ahead(
    records: &Shared,
    shard: crate::net::ownership::Shard,
    standby: Host,
) -> bool {
    use crate::failover::records::{Reach, VolumeRecord, VolumeState};
    use crate::storage::store::Key;
    let current = |key: Key| (records.0.borrow().current(&key)).map(|item| item.value.clone());
    let Some(record) =
        current(Key::Shard(shard)).and_then(|bytes| ShardRecord::decode(&bytes).ok())
    else {
        return false;
    };
    let named = record.standby == Some(standby) && record.owner != standby;
    if !named || record.attempts == 0 || record.reach != Reach::Shared {
        return false;
    }
    let volume = current(Key::Volume(record.active));
    let Some(volume) = volume.and_then(|bytes| VolumeRecord::decode(&bytes).ok()) else {
        return false;
    };
    let enrolled = (volume.live(standby)).and_then(|seq| volume.pinned(standby, seq));
    let fenced = volume.fenced_beside(standby).is_ok();
    if enrolled.is_none() || fenced || volume.state >= VolumeState::Retired {
        return false;
    }
    crate::failover::takeover::tests::fence_of(records, shard);
    true
}

fn high_water(routes: &ShardRoutes, shard: crate::net::ownership::Shard) -> Option<Tenure> {
    routes.route(shard).map(|route| Tenure {
        g: route.generation().get(),
        a: u64::from(route.epoch().get()),
    })
}

/// The tenure of session `session`.
fn tenure_of(session: u64) -> Tenure {
    Tenure {
        g: session >> 32,
        a: session & 0xFFFF_FFFF,
    }
}

/// One object the history knows: its number, when the cut's checkpoint captured its first label, that label's
/// slot row's and payload's device units, and a later label with its payload's device unit.
struct Object {
    n: u8,
    units: Option<(u32, u32)>,
    later: Option<(Label, u32)>,
}

impl Object {
    /// The label of the object's slot that starts on device unit `unit`: its later label when that label's payload
    /// unit is `unit`, else its first.
    fn label_on(&self, unit: u64) -> Label {
        match self.later {
            Some((label, at)) if u64::from(at) == unit => label,
            _ => first(self.n),
        }
    }

    /// The labels a GET of the object may return, the latest first.
    fn labels(&self) -> Vec<Label> {
        (self.later.iter().map(|(label, _)| *label))
            .chain([first(self.n)])
            .collect()
    }
}

/// What a client GET returned.
enum Answer {
    /// A complete read of a label's bytes.
    Hit(Label, Vec<u8>),
    /// The owner found the label's record and its header failed the read's checks; no byte was surfaced.
    Unreadable(Label),
    /// When an interruption ends a GET, `Cut` pairs the bytes the client surfaced with the label the recorder
    /// matched them to.
    Cut(Label, Vec<u8>),
    /// `Failed` holds the bytes the client surfaced before an `Incomplete` status outside `CUT_ENDS`, and
    /// [`Event::record`] delivers them as `lost`. `Fetched::Failed` is a GET that handed out no byte.
    Failed(Label, Vec<u8>),
    Missing,
    /// The owner's ERROR ended the GET before the client admitted a START or DATA.
    Refused,
    /// The client ended the GET before it admitted a START or DATA.
    /// [`Event::record`] maps `Decider::Wait`, `Decider::Cancel` and `Decider::Session` to
    /// `NoInformation::TimedOut`, `NoInformation::Cancelled` and `NoInformation::Dropped`, respectively.
    Unanswered(Decider),
    Receipt,
}

/// What an INVALIDATE that its owner never acknowledged left of an entry, read from the store's page behind the
/// successor's fence and from the media of the lost owner's suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// No committed coverage write and no whole removal record names the entry.
    Neither,
    /// The fenced coverage page covers the entry.
    Covered,
    /// A whole record of the entry's removal, which the successor's load applies, stands in the lost owner's suffix and
    /// names its allocation, `frozen`.
    Removed { frozen: u64 },
}

/// One fill that a tenure published while its suffix log's admission was open, as its publication left it.
#[derive(Debug, Clone, Copy)]
struct Journaled {
    tenure: Tenure,
    n: u8,
    /// The label and the version that the fill published.
    label: Label,
    version: u64,
    /// The first LSN of the tenure's suffix, and the LSN of the block that holds the last byte of the fill's record
    /// (`SuffixLog::recorded` and `SuffixLog::last_block`, read behind the publication).
    start: u64,
    lsn: u64,
    /// The payload unit of the fill's slot, read behind the publication.
    unit: u32,
    /// Whether the tenure holds the fill resident: at its publication it does, and the tenure's end reads it again
    /// ([`World::journaled_fills`]).
    held: bool,
}

/// One recorded event of a shard's history.
enum Event {
    /// An acknowledged publication of an object's label, before the host loss or in a successor's tenure.
    Publish {
        n: u8,
        label: Label,
        tenure: Option<Tenure>,
    },
    /// Cut `cut`'s capture of an object's label on its row and payload units.
    Captured {
        n: u8,
        label: Label,
        units: (u32, u32),
        cut: CutId,
        version: u64,
    },
    /// The existence of cut `cut`: the history recorded its capture, whatever entries the cut holds.
    Cut { cut: CutId },
    /// An acknowledged INVALIDATE of every label of an object, before the host loss or in a successor's tenure. Under
    /// [`NO_OBJECT`] it is a tenure's acknowledgment alone, whatever its key.
    Invalidate { n: u8, tenure: Option<Tenure> },
    /// An acknowledged INVALIDATE of an object over `interval`, before the host loss or in a successor's tenure, with
    /// the object's `label` at `version`. A scripted history states the interval; a live one records the interval
    /// that the acknowledging tenure's coverage holds, which can be wider than the wire's ([`held_row`]). The product
    /// judges version 0 by its key, so there the event writes the rows of [`Event::Invalidate`]. At another version
    /// its row covers the interval, and the publication of each label of the key carries the version that its own
    /// fill recorded, which `version` must equal ([`World::record_event`]). An INVALIDATE removes an entry up to the
    /// interval's high end, so where the interval lies above the version an eviction row of the label follows,
    /// `durable` when the removal's record reached the media. An interval below the version leaves the entry in
    /// place.
    InvalidateInterval {
        n: u8,
        label: Label,
        tenure: Option<Tenure>,
        interval: Interval,
        version: u64,
        durable: bool,
    },
    /// `tenure` stored the coverage page of an object saturated, and the history put more entries on that page than it
    /// holds ([`World::note_saturated`]): the next load omits the object at every version, whether or not an INVALIDATE
    /// named it.
    PageSaturated { n: u8, tenure: Tenure },
    /// An INVALIDATE of every label of an object that `tenure`'s owner never acknowledged, with what the store's page
    /// and the media hold of it for the object's `label`; `None` records no evidence.
    Unanswered {
        n: u8,
        label: Label,
        tenure: Tenure,
        left: Option<Left>,
    },
    /// An eviction of an object's label before the host loss; `durable` when its removal record reached the media.
    Evict { n: u8, label: Label, durable: bool },
    /// A fault the test injected on a device unit.
    Damaged { unit: u32 },
    /// The loss of the whole volume.
    VolumeLost,
    /// A successor's activation, from the cut or from none.
    Activate { tenure: Tenure, cut: Option<CutId> },
    /// After a load refusal for `cause`, `tenure`'s write cleared the checkpoint for `cut` from the shard record.
    Dropped {
        tenure: Tenure,
        cut: CutId,
        cause: LoadCause,
    },
    /// `tenure`'s load of cut `cut` refused whole on a damaged journal history: device unit `unit` holds a journal
    /// block that the load read and that a damage row of the load names ([`report_match::Load::refused_on`]).
    LoadRefused {
        tenure: Tenure,
        cut: CutId,
        unit: u32,
    },
    Unread {
        tenure: Tenure,
        cut: CutId,
        units: Vec<u32>,
    },
    /// An object's label the successor's index holds from cut `cut`.
    Restore {
        n: u8,
        label: Label,
        tenure: Tenure,
        cut: CutId,
    },
    Read {
        n: u8,
        tenure: Tenure,
        high_water: Option<Tenure>,
        answer: Answer,
    },
    /// The history's witness that the clock provider the test gave the publishing tenure read untrusted at the
    /// publication of an object's label: the object's next `Publish` in the list carries it. Building the history
    /// of a list that holds no such `Publish` behind the witness panics, and so does a second witness ahead of
    /// the first one's `Publish`. The test records it from the reading it queued for that tenure; no report,
    /// counter or stored pair of the product feeds it.
    Untrusted { n: u8 },
    /// The placeholder preserves the reserved event's position in the history when [`Surfaced::take`] fills the row.
    Surfaced,
}

/// `Surfaced` captures the route's `high_water` in the turn that reserved the row at `place`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Surfaced {
    high_water: Option<Tenure>,
    place: usize,
}

impl Surfaced {
    fn reserve(events: &mut Vec<Event>, high_water: Option<Tenure>) -> Self {
        let place = events.len();
        events.push(Event::Surfaced);
        Self { high_water, place }
    }

    fn take(self, events: &mut [Event], read: Event) {
        let reserved = events.get_mut(self.place);
        let Some(row @ Event::Surfaced) = reserved else {
            panic!("row {} of the history is no reserved row", self.place);
        };
        *row = read;
    }
}

/// A whole record (`METADATA + BODY` bytes) yields `Outcome::Complete` when its `Incomplete` status belongs to
/// `CUT_ENDS`; any other `Incomplete` status yields `lost`. `read_status` in `net/owner.rs` maps
/// `ReadStatus::Quiesced` to `Closed` and `ReadStatus::Lost` to `OwnerUnavailable`.
const CUT_ENDS: [Status; 5] = [
    Status::OwnerUnavailable,
    Status::TimedOut,
    Status::Cancelled,
    Status::Closed,
    Status::SessionMismatch,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GetEnd {
    outcome: Fetched,
    decided_by: Decider,
    sent: bool,
}

struct GetRecord {
    id: RequestId,
    n: u8,
    labels: Vec<Label>,
    tenure: Tenure,
    bytes: Vec<u8>,
    admitted: u32,
    polls: u64,
    surfaced: Option<Surfaced>,
    ended: Option<GetEnd>,
}

impl GetRecord {
    fn new(id: RequestId, (n, labels): (u8, &[Label]), serving: &Serving<'_>) -> Self {
        Self {
            id,
            n,
            labels: labels.to_vec(),
            tenure: serving.tenure,
            bytes: Vec::new(),
            admitted: 0,
            polls: serving.polls,
            surfaced: None,
            ended: None,
        }
    }

    fn take(&mut self, events: &mut Vec<Event>, high_water: Option<Tenure>) {
        let deposed = high_water > Some(self.tenure);
        match self.surfaced {
            Some(kept) if !deposed || kept.high_water == high_water => {}
            _ => self.surfaced = Some(Surfaced::reserve(events, high_water)),
        }
    }

    fn label(&self) -> Label {
        let begun = |&&label: &&Label| content(self.n, label).starts_with(&self.bytes);
        *self.labels.iter().find(begun).unwrap_or(&self.labels[0])
    }

    fn row(&self, high_water: Option<Tenure>, answer: Answer) -> Event {
        Event::Read {
            n: self.n,
            tenure: self.tenure,
            high_water,
            answer,
        }
    }

    /// # Panics
    ///
    /// When `bytes` is non-empty under an outcome other than `Complete` or `Incomplete`, when `bytes` is empty
    /// under `Incomplete`, and when `bytes` is non-empty while `surfaced` is `None`.
    fn end(&mut self, events: &mut Vec<Event>, high_water: Option<Tenure>, ended: GetEnd) {
        let GetEnd {
            outcome,
            decided_by,
            ..
        } = ended;
        let n = self.n;
        let complete = outcome == Fetched::Complete;
        let incomplete = matches!(outcome, Fetched::Incomplete(_));
        assert!(
            complete || incomplete || self.bytes.is_empty(),
            "object {n}: {outcome:?} surfaced bytes"
        );
        assert!(
            !incomplete || !self.bytes.is_empty(),
            "object {n}: {outcome:?} surfaced no byte"
        );
        assert!(
            self.bytes.is_empty() || self.surfaced.is_some(),
            "object {n}: bytes surfaced with no admitted frame recorded"
        );
        let owner = decided_by == Decider::Owner;
        let answer = match outcome {
            Fetched::Complete => {
                let whole = |&&label: &&Label| content(n, label) == self.bytes;
                let returned = self.labels.iter().find(whole).unwrap_or(&self.labels[0]);
                Answer::Hit(*returned, self.bytes.clone())
            }
            Fetched::Incomplete(status) if !CUT_ENDS.contains(&status) => {
                Answer::Failed(self.label(), self.bytes.clone())
            }
            Fetched::Incomplete(_) => Answer::Cut(self.label(), self.bytes.clone()),
            _ if self.surfaced.is_some() => Answer::Cut(self.label(), Vec::new()),
            Fetched::Failed(Status::IntegrityError) if owner => Answer::Unreadable(self.labels[0]),
            Fetched::Missing if owner => Answer::Missing,
            _ if owner => Answer::Refused,
            _ => Answer::Unanswered(decided_by),
        };
        let cut = matches!(answer, Answer::Cut(..) | Answer::Failed(..));
        match self.surfaced.filter(|_| cut) {
            Some(kept) => {
                kept.take(events, self.row(kept.high_water, answer));
                if owner {
                    let behind = match outcome {
                        Fetched::Missing => Answer::Missing,
                        _ => Answer::Receipt,
                    };
                    events.push(self.row(high_water, behind));
                }
            }
            None => events.push(self.row(high_water, answer)),
        }
        self.ended = Some(ended);
    }

    fn settle(
        mut self,
        world: &mut World,
        (outcome, bytes, decided_by): (Fetched, Vec<u8>, Decider),
        surfaced: Option<Surfaced>,
    ) -> bool {
        let high_water = world.high_water();
        self.surfaced = surfaced;
        if surfaced.is_none() && !bytes.is_empty() {
            self.take(&mut world.events, high_water);
        }
        self.bytes = bytes;
        let ended = GetEnd {
            outcome,
            decided_by,
            sent: true,
        };
        self.end(&mut world.events, high_water, ended);
        outcome == Fetched::Complete
    }

    fn dropped(&self, events: &mut [Event]) {
        if let Some(kept) = self.surfaced {
            let cut = Answer::Cut(self.label(), self.bytes.clone());
            kept.take(events, self.row(kept.high_water, cut));
        }
    }
}

impl Event {
    fn answered(&self) -> Option<(Tenure, u8)> {
        let Self::Read {
            n, tenure, answer, ..
        } = self
        else {
            return None;
        };
        match answer {
            Answer::Hit(..)
            | Answer::Unreadable(_)
            | Answer::Cut(..)
            | Answer::Failed(..)
            | Answer::Missing
            | Answer::Refused => Some((*tenure, *n)),
            Answer::Unanswered(_) | Answer::Receipt => None,
        }
    }

    /// The object the event is about; `None` for an event every group's history holds.
    fn object(&self) -> Option<u8> {
        match self {
            Self::Publish { n, .. }
            | Self::Captured { n, .. }
            | Self::Invalidate { n, .. }
            | Self::InvalidateInterval { n, .. }
            | Self::PageSaturated { n, .. }
            | Self::Unanswered { n, .. }
            | Self::Evict { n, .. }
            | Self::Restore { n, .. }
            | Self::Read { n, .. } => Some(*n),
            // The witness stays in the group of its object's publication.
            Self::Untrusted { n } => Some(*n),
            Self::Cut { .. }
            | Self::Damaged { .. }
            | Self::VolumeLost
            | Self::Activate { .. }
            | Self::Dropped { .. }
            | Self::LoadRefused { .. }
            | Self::Unread { .. }
            | Self::Surfaced => None,
        }
    }

    fn record(&self, script: &mut Script) {
        self.record_by(CLIENT, script);
    }

    fn record_by(&self, client: ClientId, script: &mut Script) {
        match self {
            Self::Publish { n, label, tenure } => {
                script.in_tenure(*tenure);
                script.publish_sized(KeyId(*n), *label, METADATA, BODY);
            }
            Self::Captured {
                n,
                label,
                units,
                cut,
                ..
            } => {
                script.captured(EVIDENCE, (KeyId(*n), *label), *cut, *units);
            }
            Self::Cut { cut } => script.cut_recorded(EVIDENCE, *cut),
            Self::Invalidate { n, tenure } => {
                script.in_tenure(*tenure);
                script.invalidate(KeyId(*n), ACK);
            }
            Self::InvalidateInterval {
                n,
                label,
                tenure,
                interval,
                version,
                durable,
            } => {
                let (n, label, tenure) = (*n, *label, *tenure);
                let (low, high) = (interval.low().0, interval.high().0);
                if *version == 0 {
                    return Self::Invalidate { n, tenure }.record_by(client, script);
                }
                script.in_tenure(tenure);
                script.invalidate_range(KeyId(n), (low, high));
                if *version < low {
                    let durable = *durable;
                    Self::Evict { n, label, durable }.record_by(client, script);
                }
            }
            Self::PageSaturated { n, tenure } => {
                script.page_saturated(EVIDENCE, *tenure, KeyId(*n));
            }
            Self::Unanswered {
                n,
                label,
                tenure,
                left,
            } => {
                let key = KeyId(*n);
                script.in_tenure(Some(*tenure));
                script.invalidate(key, Outcome::NoInformation(NoInformation::TimedOut));
                script.in_tenure(None);
                match left {
                    None => {}
                    Some(Left::Neither) => {
                        script.fact(EVIDENCE, key, *label, DurableFact::Binding);
                    }
                    Some(Left::Covered) => {
                        script.fact(EVIDENCE, key, *label, DurableFact::RecoveryExclusion);
                    }
                    Some(Left::Removed { frozen }) => {
                        script.exclusion(EVIDENCE, key, *label, *frozen);
                    }
                }
            }
            Self::Evict { n, label, durable } => {
                if !durable {
                    script.without_information_next();
                }
                script.evict(KeyId(*n), *label);
            }
            Self::Damaged { unit } => script.damaged(EVIDENCE, Some(*unit)),
            Self::VolumeLost => script.damaged(EVIDENCE, None),
            Self::Activate { tenure, cut } => {
                script.activate(EVIDENCE, Some(*tenure), *cut);
            }
            Self::Dropped { tenure, cut, cause } => {
                script.dropped(EVIDENCE, (*tenure, *cut), *cause);
            }
            Self::LoadRefused { tenure, cut, unit } => {
                script.load_refused(EVIDENCE, (*tenure, *cut), *unit);
            }
            Self::Unread { .. } => {}
            Self::Restore {
                n,
                label,
                tenure,
                cut,
            } => {
                script.in_tenure(Some(*tenure));
                script.restore(KeyId(*n), *label, *cut);
            }
            Self::Read {
                n,
                tenure,
                high_water,
                answer,
            } => {
                script.in_tenure(Some(*tenure));
                script.by_client(Some(client));
                let (key, lengths) = (KeyId(*n), (METADATA, BODY));
                let observed = Acceptance {
                    high_water: *high_water,
                    accepted: true,
                };
                let lookup = |script: &mut Script, outcome: Outcome, label| {
                    if outcome.is_answer() {
                        script.observe_next(observed);
                    }
                    script.lookup(key, outcome, label)
                };
                let lost = Outcome::Damaged(Failure::Lost);
                let delivered: Option<(Label, Outcome, &[u8])> = match answer {
                    Answer::Hit(label, bytes) => Some((*label, Outcome::Complete, bytes)),
                    Answer::Unreadable(label) => {
                        Some((*label, Outcome::Damaged(Failure::HeaderMismatch), &[]))
                    }
                    Answer::Cut(label, bytes) => {
                        let whole = bytes.len() as u64 == u64::from(METADATA) + BODY;
                        Some((*label, if whole { Outcome::Complete } else { lost }, bytes))
                    }
                    Answer::Failed(label, bytes) => Some((*label, lost, bytes)),
                    Answer::Missing => {
                        lookup(script, Outcome::Missing, None);
                        None
                    }
                    Answer::Refused | Answer::Receipt => {
                        let refused = Outcome::NoInformation(NoInformation::Refused);
                        lookup(script, refused, None);
                        None
                    }
                    Answer::Unanswered(decider) => {
                        let ended = match decider {
                            Decider::Wait => NoInformation::TimedOut,
                            Decider::Cancel => NoInformation::Cancelled,
                            Decider::Session => NoInformation::Dropped,
                            Decider::Owner => {
                                panic!("object {n}: an owner's reply recorded as none")
                            }
                        };
                        lookup(script, Outcome::NoInformation(ended), None);
                        None
                    }
                };
                if let Some((label, outcome, bytes)) = delivered {
                    let op = lookup(script, Outcome::Hit, Some(label));
                    script.deliver_sized(op, key, label, lengths, outcome, bytes.to_vec());
                }
                script.by_client(None);
            }
            Self::Untrusted { n } => script.untrusted_next(KeyId(*n)),
            Self::Surfaced => {}
        }
        script.in_tenure(None);
    }
}

/// One shard: the capturing tenure's media and write attempts, the store, the reservation every host's card and
/// device share, the client's routes, the fresh host's local record once the reconciler enrolled it, the history so
/// far, and the one ownership-step list every tenure of the volume emits into.
struct World {
    shard: crate::net::ownership::Shard,
    /// Whether the world holds the single-shard fixture's shard, hosts and pairs. The methods that name those
    /// hosts or that shard's keys assert it before any store request.
    fixture: bool,
    a: TenureA,
    records: Shared,
    reservation: Rc<RefCell<Reservation>>,
    routes: Arc<ShardRoutes>,
    events: Vec<Event>,
    /// The distinct entries that the history put on each coverage page: the ones a tenure acknowledged
    /// ([`World::note_acknowledged`]) and the ones a fixture wrote ([`World::invalidate`]).
    page_entries: BTreeMap<u16, BTreeSet<CoverageEntry>>,
    /// Each tenure whose acknowledged entries the history counted ([`World::note_acknowledged`]), once a tenure. It
    /// stands beside the events as the second witness of a tenure's use of its cut: a history whose events hold no
    /// row of use for such a tenure, or two, is refused ([`World::uses_stand`]).
    acknowledged: Vec<Tenure>,
    stale_reads: Vec<usize>,
    objects: Vec<Object>,
    /// Each fill a tenure published while its suffix log's admission was open, in publication order ([`Journaled`]).
    journaled: Vec<Journaled>,
    /// The version of each label's publication, from outside the rows that name it: a seeded object's from its
    /// checkpoint entry ([`World::assemble`]) and a tenure's from the fill that it published (`Serving::stream`).
    /// `None` stands for a label that two publications gave two versions. A label that a scripted history publishes
    /// has the version that the script sets here.
    versions: BTreeMap<(u8, u64), Option<u64>>,
    fresh: Option<LocalRecord>,
    /// `World::host` uses the first matching `generated` record in preference to the host's fixture record.
    generated: Vec<(Host, LocalRecord)>,
    /// The successors served so far, which numbers each one's boot nonces.
    served: u8,
    steps: Rc<RefCell<Steps>>,
    /// What the write guard saw over every tenure served.
    guarded: Guarded,
    /// The serving clock strategy and the bounds the next tenure starts under: `Frozen` and the fixture bounds
    /// unless a history sets a moving clock with a finite window.
    strategy: Strategy,
    bounds: crate::failover::bounds::Bounds,
    /// Each checkpoint the history recorded a capture of, with its oracle cut: the seeded checkpoint as [`CUT`], then
    /// each checkpoint a tenure's serving duties published, in publication order ([`World::note_capture`]). The
    /// history holds one cut record for each ([`World::record_cut`]).
    cuts: Vec<(NamedCheckpoint, CutId)>,
    /// Each checkpoint the history named, with its oracle cut, in the order it first named them: the seeded
    /// checkpoint as [`CUT`], then each checkpoint a fence read from the shard record, a tenure's warm source carried
    /// or a capture observation found ([`World::cut_of`]). A checkpoint keeps the cut of its first naming, so a
    /// capture the history observes after a fence named its checkpoint records its rows under the cut that fence
    /// named.
    named: RefCell<Vec<(NamedCheckpoint, CutId)>>,
    /// A planted control's cut, which every restore names in place of the cut its tenure activated.
    restore_from: Option<CutId>,
    /// The entries of each tenure's index as the history's operations leave them, which every tenure of the
    /// volume changes and a published cut is judged against ([`World::note_capture`]).
    members: Rc<RefCell<Members>>,
    /// Each published cut whose entries are the publishing tenure's live entries at no point its pass can have
    /// walked, in observation order ([`World::note_capture`]).
    off_walk: Vec<CutId>,
    /// When each checkpoint slot of the media last took new bytes, which every tenure of the volume samples after
    /// each turn of its serving duties ([`sample_units`]).
    landed: Rc<RefCell<Landed>>,
    /// Each cut the history recorded with its capture's time: the store version the shard record stood at when the
    /// units of the cut's slot last took new bytes, read when the history recorded the cut ([`World::record_cut`]),
    /// and zero for the seeded cut, whose units were on the media before the record's first version.
    landings: Vec<(CutId, u64)>,
    /// The device units that [`World::arm_lies`] arms a fault on, each with its [`Lie`].
    lies: Vec<(u32, Lie)>,
    /// Each lie armed in the bootstrap that runs: its unit, the acceptance ordinal of its read on the tenure's
    /// device, and the bytes its arming kept ([`Kept`]), which [`World::lies_spent`] holds to the media.
    lied: Vec<((u32, Lie), u64, Kept)>,
    /// The unit and the acceptance ordinal of each lied read that [`World::lies_spent`] found delivered.
    spent: Vec<(u32, u64)>,
    /// The tenure whose bootstrap took a listed lie.
    lie_taken: Option<Tenure>,
    /// Each load [`activate`] recorded, in activation order, noted with its report for the legs of
    /// [`report_match`].
    loads: Vec<report_match::Load>,
    /// Each repair the harness made: a unit that a landing of [`World::land_again`], or a flip of
    /// [`World::corrupt`] that put the first bytes back, left with the bytes of the world's image
    /// ([`World::image`]), and the number of
    /// damage rows of that unit the history held then, so the repair stands behind that many of the unit's damage
    /// rows wherever a history sets a row later. The image holds the seeded checkpoint and A's
    /// payloads, so a repair counts for a load whose warm source carried that checkpoint and for no other,
    /// whatever number the history gave the checkpoint's cut. A tenure takes a copy of the repairs where its
    /// bootstrap starts ([`Serving::started`]), and [`activate`] notes the tenure's load with that copy and stops a
    /// tenure whose world gained a repair since.
    repairs: Vec<(u32, usize)>,
    /// The media as the world's build found them ([`World::assemble`]): one copy of every byte, taken once, behind
    /// every write of A's volume and ahead of every flip, tear, lie and landing the world makes. A unit is
    /// repaired where its bytes on the media equal the image's whole ([`World::as_written`]), so an attempt that
    /// a history adds to A's list is no reference for its own bytes. A block that a suffix history lands behind
    /// the build stands on a delta unit and is not in the image.
    image: Vec<u8>,
    /// The bound a history lowers the device capture of each later successor that [`open`] starts to, ahead of
    /// the successor's bootstrap; `None` leaves each such device its own bound. The bound reaches the tenures
    /// [`open`] starts and no other: a tenure started beside it, as a fleet's is ([`Serving::started`]), keeps
    /// its device's own bound.
    capture_bound: Option<usize>,
    untrusted: bool,
}

/// How the device answers a successor's bootstrap read of a listed unit: with success and other bytes than the
/// unit's, which stay on the media. Both kinds are lying faults of the simulated device: its report claims success
/// over bytes other than the ones a write stored. The read that takes a lie covers the listed unit alone
/// ([`World::arm_lies`]), so the lie is no wider than the unit of its damage row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lie {
    /// `Fault::CorruptSuccess`: every byte of the read is changed.
    Corrupt,
    /// `Fault::MisdirectedRead`: the read returns the bytes of device unit `from`, where the history landed a copy
    /// of the listed unit that differs from it. The copy is as long as the read, so it covers the read's whole
    /// range.
    Misdirected { from: u32 },
}

/// The bytes that stood on the media where a lie was armed, each with its device unit: the lied unit's and, for a
/// misdirected read, those of the copy's unit, which the read delivers ([`World::arm_lies`]).
type Kept = Vec<(u32, Vec<u8>)>;

/// When each checkpoint slot of a volume's media last took new bytes, on the clock of the shard record's store
/// versions: the measure of a capture's time. A sample compares the slots' bytes with the bytes of the sample before
/// it and gives each slot whose bytes differ the store version the shard record stands at then. A capture pass writes
/// and reads back every unit of its slot, each command in a turn of its own, before it submits its Publish, so the
/// slot of a checkpoint whose Publish followed its capture was last sampled changed at a version below the one
/// that Publish committed. A slot no sample found changed reads zero, below every version of the record: its
/// bytes are the ones the media held when the world took it.
struct Landed {
    media: crate::storage::device::sim::Media,
    /// The slots' bytes at the last sample.
    seen: Vec<u8>,
    /// For each slot, the shard record's store version at the last sample that found the slot's bytes changed.
    at: Vec<u64>,
}

impl Landed {
    /// The slots of `media` as they stand, each read as landed at zero.
    fn over(media: &crate::storage::device::sim::Media) -> Self {
        let slots = crate::storage::warm_sim::layout().slots as usize;
        let seen = media.borrow()[Self::slots()].to_vec();
        Self {
            media: Rc::clone(media),
            seen,
            at: vec![0; slots],
        }
    }

    /// The media bytes of the layout's checkpoint slots.
    fn slots() -> std::ops::Range<usize> {
        let layout = crate::storage::warm_sim::layout();
        let first = crate::failover::records::FIRST_SLOT_UNIT as usize * IO_UNIT;
        first..first + (layout.slots * layout.slot_units) as usize * IO_UNIT
    }

    /// Samples the slots with the shard record at store version `version`.
    fn sample(&mut self, version: u64) {
        let media = self.media.borrow();
        let now = &media[Self::slots()];
        if now == &self.seen[..] {
            return;
        }
        let slot = self.seen.len() / self.at.len();
        for (index, at) in self.at.iter_mut().enumerate() {
            let bytes = index * slot..(index + 1) * slot;
            if now[bytes.clone()] != self.seen[bytes] {
                *at = version;
            }
        }
        self.seen.copy_from_slice(now);
    }
}

/// The entries of each tenure's index as the history's own operations leave them: the measure of a published cut.
/// A tenure's entries start as the objects its activation found resident ([`activate`]). A FILL the tenure
/// publishes adds its object ([`Serving::stream`]), and an INVALIDATE's hold that removes an entry takes its
/// object out ([`hold`]), each at the call that changes the index, whether or not the INVALIDATE is acknowledged
/// later. An entry that leaves the index in any other way stays one of the tenure's entries here, so a cut
/// that leaves it out differs from them.
///
/// A capture pass walks the index as it stands when the pass starts, a time the history does not record. Two
/// facts bound it. A pass starts after its tenure's activation and after the Publish of every earlier checkpoint
/// of the tenure; and a checkpoint the shard record names at one look of the World and did not name at the look
/// before was published between the two. So a cut is compared with the tenure's entries from the look before the
/// observation of the tenure's previous observed cut, or from its activation, up to the cut's own observation,
/// and it passes when it is the tenure's entries at one of those points ([`Members::walked`]).
#[derive(Default)]
struct Members(Vec<Resident>);

/// One tenure's entries over its serving time.
struct Resident {
    tenure: Tenure,
    /// The tenure's entries after its activation and after each change since, oldest first.
    sets: Vec<BTreeSet<u8>>,
    /// The index in `sets` of the earliest entries that a pass whose cut the World has yet to observe can have
    /// walked.
    from: usize,
    /// The index in `sets` of the tenure's entries at the World's last look at the shard record.
    looked: usize,
}

impl Members {
    /// `tenure` activated with the objects `entries` resident.
    fn activated(&mut self, tenure: Tenure, entries: BTreeSet<u8>) {
        self.0.push(Resident {
            tenure,
            sets: vec![entries],
            from: 0,
            looked: 0,
        });
    }

    fn of(&mut self, tenure: Tenure) -> Option<&mut Resident> {
        self.0.iter_mut().rev().find(|of| of.tenure == tenure)
    }

    /// `tenure`'s entries gain object `n` when `live`, and lose it otherwise. A tenure whose load never opened
    /// holds no entry to change.
    fn set(&mut self, tenure: Tenure, n: u8, live: bool) {
        let Some(resident) = self.of(tenure) else {
            return;
        };
        let mut entries = resident.sets.last().cloned().unwrap_or_default();
        let changed = match live {
            true => entries.insert(n),
            false => entries.remove(&n),
        };
        if changed {
            resident.sets.push(entries);
        }
    }

    /// The World looked at the shard record through `tenure`: a checkpoint the record names from now on and did
    /// not name at this look was published after it.
    fn looked(&mut self, tenure: Tenure) {
        if let Some(resident) = self.of(tenure) {
            resident.looked = resident.sets.len() - 1;
        }
    }

    /// Whether `rows`, the entries of a cut of `tenure` the World observes now, are the tenure's entries at a
    /// point the cut's pass can have walked: from the look before the observation of the tenure's previous
    /// observed cut, or from its activation, up to now. The call also moves that bound for the tenure's next cut
    /// to its last look, the latest one that did not find this cut named. A cut of a tenure that never activated
    /// in this history is the entries of none.
    fn walked(&mut self, tenure: Tenure, rows: &BTreeSet<u8>) -> bool {
        let Some(resident) = self.of(tenure) else {
            return false;
        };
        let walked = resident.sets[resident.from..].contains(rows);
        resident.from = resident.looked;
        walked
    }
}

/// The volume's ownership steps in emission order, and whether a tenure's device capture passed its bound.
#[derive(Default)]
struct Steps {
    list: Vec<Step>,
    /// Set when [`activate`] notes a tenure's load, in each deposed turn, whose success list reads the capture,
    /// when each tenure's `serve` call returns and when a torn-down tenure's drain ends.
    /// A judgment inside a tenure sees that tenure's overflow from its activation and from a deposed turn it
    /// follows; no later tenure clears the flag.
    overflowed: bool,
    /// The length of `World::events` at the previous `Fenced` step, zero before the first, which bounds the events
    /// a fence scans for a recorded whole-volume loss.
    events_at_fence: usize,
}

impl World {
    /// Tenure A published and captured objects `1..=count`; the record names C as standby and, when `with_b`, the
    /// volume record also enrolls B, attached and registered.
    fn new(count: u8, with_b: bool) -> Self {
        let a = tenure_a_with(count, |n| content(n, first(n)));
        let records = shard_store(a.named, with_b);
        Self::over(a, records, with_b, |_| None)
    }

    /// The shard of `a`'s media and `records`: a publication and a capture of each object of `a`'s checkpoint
    /// under the object's first label, the later label and payload unit `later` gives an object, A's activation
    /// evidence on coverage page 0, and A holding the reservation with C registered and, when `with_b`, B.
    fn over(
        a: TenureA,
        records: Shared,
        with_b: bool,
        later: impl Fn(u8) -> Option<(Label, u32)>,
    ) -> Self {
        fence_page_zero(&records);
        let reservation = a_holds_c_registered();
        if with_b {
            let b = crate::failover::fresh::tests::registrant(b_pair(), 3, false);
            reservation.borrow_mut().entries.push(b);
        }
        let held = (shard(), records, reservation);
        let mut world = Self::assemble(a, held, super::client_tests::routes(), later);
        world.fixture = true;
        world
    }

    /// Panics unless the world holds the single-shard fixture: `what` acts on that fixture's shard and hosts.
    fn fixture_only(&self, what: &str) {
        assert!(
            self.fixture,
            "{what} acts on the single-shard fixture, and this world holds shard {}",
            self.shard.get()
        );
    }

    /// The world uses `a`'s media, `records`, and the volume reservation table `reservation` for `shard`, and its
    /// clients share `routes`. Its history starts with a publication of each object of `a`'s checkpoint under the
    /// object's first label, the cut record of the seeded cut and that cut's capture of each object; `later` gives
    /// an object its later label and that label's payload
    /// unit. The world takes its image of the media here ([`World::image`]). The caller seeds the records and
    /// fences the shard's coverage. `invalidate`, `designate_fresh`, `host`,
    /// `takeover`, `restart_of_a` and `evidence` serve only a world `over` built.
    fn assemble(
        a: TenureA,
        (shard, records, reservation): (
            crate::net::ownership::Shard,
            Shared,
            Rc<RefCell<Reservation>>,
        ),
        routes: Arc<ShardRoutes>,
        later: impl Fn(u8) -> Option<(Label, u32)>,
    ) -> Self {
        let number = |key: &[u8; 32]| {
            let n = (1..=u8::MAX).find(|&n| object_key(n) == *key);
            n.expect("a published key")
        };
        let mut objects = Vec::new();
        for (index, entry) in a.entries.iter().enumerate() {
            let n = number(&entry.key);
            objects.push(Object {
                n,
                units: Some((row_unit(a.named, index), payload_unit(entry))),
                later: later(n),
            });
        }
        let published = objects.iter().map(|o| Event::Publish {
            n: o.n,
            label: first(o.n),
            tenure: None,
        });
        let captured = (objects.iter().zip(&a.entries)).map(|(o, entry)| Event::Captured {
            n: o.n,
            label: first(o.n),
            units: o.units.expect("a captured object"),
            cut: CUT,
            version: entry.version,
        });
        let events = (published.chain([Event::Cut { cut: CUT }]))
            .chain(captured)
            .collect();
        let cuts = vec![(a.named, CUT)];
        let seeded = objects.iter().zip(&a.entries);
        let versions = seeded.map(|(o, entry)| ((o.n, first(o.n).0), Some(entry.version)));
        let versions = versions.collect();
        let named = RefCell::new(cuts.clone());
        let landed = Rc::new(RefCell::new(Landed::over(&a.media)));
        let image = a.media.borrow().clone();
        Self {
            shard,
            fixture: false,
            a,
            records,
            reservation,
            routes,
            events,
            page_entries: BTreeMap::new(),
            acknowledged: Vec::new(),
            stale_reads: Vec::new(),
            objects,
            journaled: Vec::new(),
            versions,
            fresh: None,
            generated: Vec::new(),
            served: 0,
            steps: Rc::default(),
            guarded: Guarded::default(),
            strategy: Strategy::Frozen,
            bounds: bounds_of(limits()),
            cuts,
            named,
            restore_from: None,
            members: Rc::default(),
            off_walk: Vec::new(),
            landed,
            landings: vec![(CUT, 0)],
            lies: Vec::new(),
            lied: Vec::new(),
            spent: Vec::new(),
            lie_taken: None,
            loads: Vec::new(),
            repairs: Vec::new(),
            image,
            capture_bound: None,
            untrusted: false,
        }
    }

    /// The store version of the shard record as it stands, read without a store request; zero where the store holds
    /// no shard record.
    fn record_version(&self) -> u64 {
        let store = self.records.0.borrow();
        let item = store.current(&crate::storage::store::Key::Shard(self.shard));
        item.map_or(0, |item| item.version.get())
    }

    /// Gives the world the media `media` in place of its own, as a replacement volume: no slot of it has landed.
    /// The world's image stays that of the first volume.
    fn replace_media(&mut self, media: crate::storage::device::sim::Media) {
        self.landed = Rc::new(RefCell::new(Landed::over(&media)));
        self.a.media = media;
    }

    /// The oracle cut of the checkpoint the shard record names, read without a store request, and `None` when the
    /// record names none ([`World::cut_of`]).
    fn cut_named(&self) -> Option<CutId> {
        self.checkpoint_named().map(|named| self.cut_of(named))
    }

    /// The oracle cut of `named`: [`CUT`] for the seeded checkpoint, and for any other the cut its first naming gave
    /// it, the next one after the cuts the history holds. The first naming is this call when the history has not
    /// named the checkpoint, so a checkpoint whose capture the history has yet to observe has its cut from the first
    /// fence or activation that names it, and no `Captured` row names that cut before the observation.
    fn cut_of(&self, named: NamedCheckpoint) -> CutId {
        let mut cuts = self.named.borrow_mut();
        if let Some(&(_, cut)) = cuts.iter().find(|(of, _)| *of == named) {
            return cut;
        }
        let cut = CutId(CUT.0 + cuts.len() as u64);
        cuts.push((named, cut));
        cut
    }

    /// The checkpoint the shard record names, read without a store request.
    fn checkpoint_named(&self) -> Option<NamedCheckpoint> {
        self.stored_record().checkpoint
    }

    /// The shard record as it stands, read without a store request.
    fn stored_record(&self) -> ShardRecord {
        let store = self.records.0.borrow();
        let item = (store.current(&crate::storage::store::Key::Shard(self.shard)))
            .expect("a stored shard record");
        ShardRecord::decode(&item.value).expect("a shard record that decodes")
    }

    /// Records the capture of a checkpoint `serving`'s serving duties published, once, when the shard record names a
    /// checkpoint the history holds no capture of: the checkpoint takes its oracle cut ([`World::cut_of`]), the next
    /// one unless a fence or an activation named the checkpoint first, the history gains that cut's record
    /// ([`World::record_cut`]), and each entry the checkpoint's units hold on
    /// the media ([`checkpoint_entries`]) becomes one `Captured` row of that cut. A capture
    /// pass encodes one row per one-extent entry in capture order, so the `i`th entry's row lies on the published
    /// slot's `i`th entry row, and its payload unit is the unit its extent names. An object's label is its later
    /// label when the entry starts on that label's payload unit, else its first.
    ///
    /// The members are the pass's walk as the checkpoint encodes it, whatever FILL or INVALIDATE the tenure ran
    /// between the walk and this observation.
    ///
    /// The observation judges the cut against the entries live at its walk: the checkpoint's entries are the
    /// entries of the tenure that published it, the tenure of the checkpoint's session, at a point its pass can
    /// have walked ([`Members::walked`]). A cut that leaves out an entry live at every such point, or holds one
    /// that was live at none, joins [`World::off_walk`]; a cut of no entry stays out of it only where the tenure
    /// held no entry at one of those points. Every call is one look at the shard record through `serving`'s
    /// tenure, whether or not it observes a checkpoint.
    fn note_capture(&mut self, serving: &Serving<'_>) {
        let unobserved =
            (self.checkpoint_named()).filter(|named| self.cuts.iter().all(|(of, _)| of != named));
        if let Some(named) = unobserved {
            let cut = self.cut_of(named);
            self.record_cut(named, cut);
            let entries = checkpoint_entries(serving.storage, &self.a.media, (self.shard, named));
            let mut rows = BTreeSet::new();
            for (index, entry) in entries.iter().enumerate() {
                let captured = |o: &&Object| object_key(o.n) == entry.key;
                let object = (self.objects.iter().find(captured))
                    .expect("an entry of a key the history knows");
                let unit = payload_unit(entry);
                let (n, label) = (object.n, object.label_on(u64::from(unit)));
                let units = (row_unit(named, index), unit);
                rows.insert(n);
                self.events.push(Event::Captured {
                    n,
                    label,
                    units,
                    cut,
                    version: entry.version,
                });
            }
            let publisher = tenure_of(named.session);
            if !self.members.borrow_mut().walked(publisher, &rows) {
                self.off_walk.push(cut);
            }
        }
        self.members.borrow_mut().looked(serving.tenure);
    }

    /// Records that the history holds the capture of checkpoint `named` as cut `cut`: the cut joins
    /// [`World::cuts`] and the history gains its cut record, ahead of the cut's `Captured` rows. The record states
    /// that the cut exists whatever entries it holds, so an activation of it is judged against the cut in a group
    /// that holds none of its keys, and in the whole history when the cut holds no entry. The record vouches for
    /// no recovery: the ownership monitor fails an activation of any cut but the durable cut of its tenure's fence,
    /// whatever the history records of it. The cut takes its capture's time here ([`World::landings`]): the slots
    /// are sampled once more, so bytes the cut's slot took since the last serving turn's sample land at the record's
    /// version of this call, and a checkpoint of a slot the layout does not hold lands at that version too.
    fn record_cut(&mut self, named: NamedCheckpoint, cut: CutId) {
        self.cuts.push((named, cut));
        self.events.push(Event::Cut { cut });
        let version = self.record_version();
        let mut landed = self.landed.borrow_mut();
        landed.sample(version);
        let at = landed.at.get(named.slot as usize).copied();
        self.landings.push((cut, at.unwrap_or(version)));
    }

    /// After a load refusal for `cause`, `tenure`'s write cleared checkpoint `named` from the shard record.
    fn record_drop(&mut self, tenure: Tenure, named: NamedCheckpoint, cause: LoadCause) {
        let cut = self.cut_of(named);
        self.events.push(Event::Dropped { tenure, cut, cause });
        let mut steps = self.steps.borrow_mut();
        steps.list.push(Step::Dropped { tenure, cut, cause });
    }

    /// The object whose key routes to the resident slot of `fingerprint` in `serving`'s storage.
    fn resident_object(&self, serving: &Serving<'_>, fingerprint: u64) -> &Object {
        let routed = |o: &&Object| {
            let route = serving.storage.fingerprint_of(&object_key(o.n));
            route.expect("a route").2 == fingerprint
        };
        (self.objects.iter().find(routed)).expect("a resident slot of a key the history knows")
    }

    fn units(&self, n: u8) -> (u32, u32) {
        let object = self.objects.iter().find(|object| object.n == n);
        object
            .and_then(|object| object.units)
            .expect("a captured object")
    }

    /// The index of device unit `unit` in the named checkpoint's slot, whose first data unit is unit 1.
    fn slot_unit(&self, unit: u32) -> u32 {
        unit + 1 - row_unit(self.a.named, 0)
    }

    /// The objects with a row on device unit `unit` or their payload on it.
    fn on_unit(&self, unit: u32) -> Vec<u8> {
        (self.objects.iter())
            .filter(|o| {
                o.units
                    .is_some_and(|(row, payload)| row == unit || payload == unit)
            })
            .map(|o| o.n)
            .collect()
    }

    /// Flips every byte of device unit `unit` and records the damage. A flip that leaves the unit with the bytes
    /// of the world's image, as the second of two flips of a unit that held them does, leaves the unit whole
    /// behind its damage row, and the
    /// world records that as a repair ([`World::repairs`]).
    fn corrupt(&mut self, unit: u32) {
        self.flip(unit);
        self.events.push(Event::Damaged { unit });
        if self.as_written(u64::from(unit)) {
            self.repairs.push((unit, self.damage_rows(unit)));
        }
    }

    /// The number of damage rows of device unit `unit` the history holds.
    fn damage_rows(&self, unit: u32) -> usize {
        self.damaged().filter(|named| *named == unit).count()
    }

    /// The units the history's damage rows name, in row order.
    fn damaged(&self) -> impl Iterator<Item = u32> + '_ {
        self.events.iter().filter_map(|event| match event {
            Event::Damaged { unit } => Some(*unit),
            _ => None,
        })
    }

    /// Tears checkpoint row unit `unit` at rest and records the damage. In the one counted row whose key field holds
    /// object `n`'s key, the tear flips bit 0 at row offset 48, the low byte of the cache version. Every other byte
    /// stays, so the unit's header still passes its checks and its payload fails the header's chunk checksum.
    ///
    /// # Panics
    ///
    /// Before the flip, when `claim_header` rejects the unit's header, the payload fails the header's chunk checksum,
    /// the unit's row count differs from the number of captured objects with a row on it, or the key fields of zero
    /// or several counted rows hold object `n`'s key ([`row_openings`]). After the flip, when `claim_header` rejects
    /// the reread header or the reread payload matches the header's chunk checksum.
    fn tear(&mut self, unit: u32, n: u8) {
        const VERSION_AT: usize = 48;
        let captured = (self.a.entries.iter()).find(|entry| entry.key == object_key(n));
        let version = captured.expect("a captured entry").version;
        let intact = self.unit(unit);
        let (header, chunk_crc) = checked_unit(unit, &intact);
        assert_eq!(
            Crc32c::detect().checksum(&intact[header..]),
            chunk_crc,
            "row unit {unit}'s payload fails its chunk checksum before the tear"
        );
        let filled = u32::from_le_bytes(intact[header..header + 4].try_into().unwrap());
        assert_eq!(
            filled as usize,
            self.rows_on(unit).count(),
            "row unit {unit}'s row count against the captured objects with a row on it"
        );
        let opens = row_openings(&intact[header..], filled as usize, &object_key(n));
        let [row] = opens[..] else {
            panic!(
                "{} counted rows of row unit {unit} open with object {n}'s key",
                opens.len()
            );
        };
        let at = header + row + VERSION_AT;
        let found = u64::from_le_bytes(intact[at..at + 8].try_into().expect("eight bytes"));
        assert_eq!(
            found,
            version,
            "row unit {unit} at payload byte {} against object {n}'s captured cache version",
            row + VERSION_AT
        );
        let mut bytes = intact;
        bytes[at] ^= 1;
        self.land(unit, &bytes);
        self.events.push(Event::Damaged { unit });
        let torn = self.unit(unit);
        let (header, chunk_crc) = checked_unit(unit, &torn);
        assert_ne!(
            Crc32c::detect().checksum(&torn[header..]),
            chunk_crc,
            "the torn unit {unit}'s payload matches its header's chunk checksum"
        );
    }

    /// `rows_on` yields captured objects whose checkpoint row lies on device unit `unit`.
    fn rows_on(&self, unit: u32) -> impl Iterator<Item = &Object> {
        (self.objects.iter()).filter(move |o| o.units.is_some_and(|(row, _)| row == unit))
    }

    /// Flips every byte of device unit `unit`, with no damage row.
    fn flip(&self, unit: u32) {
        let at = unit as usize * IO_UNIT;
        for byte in &mut self.a.media.borrow_mut()[at..at + IO_UNIT] {
            *byte ^= 0xA5;
        }
    }

    /// Writes `bytes` over device unit `unit`.
    fn land(&self, unit: u32, bytes: &[u8]) {
        let at = unit as usize * IO_UNIT;
        self.a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
    }

    /// The bytes of device unit `unit`.
    fn unit(&self, unit: u32) -> Vec<u8> {
        let at = unit as usize * IO_UNIT;
        self.a.media.borrow()[at..at + IO_UNIT].to_vec()
    }

    /// Lists a misdirected read of checkpoint data unit `unit` and lands the copy that the read returns on the
    /// media's last unit, whose number it returns. That unit lies past the volume, so no command of a tenure names
    /// it, and it holds one copy, so a world lists one such lie. The copy differs from `unit` in byte `byte` of its
    /// counted rows alone: its header is the unit's own and passes its checks, and its payload fails the header's
    /// chunk checksum.
    ///
    /// # Panics
    ///
    /// When the world already lists a misdirected read, `claim_header` rejects the unit's header, the unit's
    /// payload fails the header's chunk checksum before the change or passes it behind, or `byte` lies past the
    /// unit's counted rows.
    fn lie_about_unit(&mut self, unit: u32, byte: usize) -> u32 {
        let misdirected = |(_, lie): &(u32, Lie)| matches!(lie, Lie::Misdirected { .. });
        assert!(
            !self.lies.iter().any(misdirected),
            "one misdirected read a world"
        );
        let from = (self.a.media.borrow().len() / IO_UNIT) as u32 - 1;
        let mut copy = self.unit(unit);
        let (header, chunk_crc) = checked_unit(unit, &copy);
        let checksum = |copy: &[u8]| Crc32c::detect().checksum(&copy[header..]);
        assert_eq!(checksum(&copy), chunk_crc, "unit {unit} before its copy");
        let filled = u32::from_le_bytes(copy[header..header + 4].try_into().unwrap());
        let rows = filled as usize * ENTRY_BYTES;
        assert!(
            byte < rows,
            "byte {byte} of the {filled} rows of unit {unit}"
        );
        copy[header + ROWS_AT + byte] ^= 0xFF;
        assert_ne!(checksum(&copy), chunk_crc, "the copy of unit {unit}");
        self.land(from, &copy);
        self.lies.push((unit, Lie::Misdirected { from }));
        from
    }

    /// Arms each listed lie whose unit a read that waits on `serving`'s device covers, and keeps the arming's
    /// witness for [`World::lies_spent`]: the bytes of the lied unit and, for a misdirected read, the bytes of the
    /// copy's unit, which are the ones the read delivers. Those must fail the lied unit's chunk checksum: the
    /// history counts the lied unit as failed whatever else its rows show, and a read that delivered whole bytes
    /// would fail no unit. The lie's damage row is [`activate`]'s to record, once the lie is checked
    /// spent, behind the activation of the tenure that took it.
    /// [`serve`] calls it ahead of each round of a bootstrap, when the reads the owner submitted in the round before
    /// wait unexecuted.
    ///
    /// # Panics
    ///
    /// When a read that meets a listed unit does not start at that unit or is not one unit long, when a tenure other
    /// than the one that took a lie takes another, when `claim_header` rejects the lied unit's header or the bytes on a
    /// misdirected read's copy unit pass the lied unit's chunk checksum, as the unit's own bytes put there behind
    /// the copy's preparation do, and when the device refuses the fault.
    fn arm_lies(&mut self, serving: &Serving<'_>) {
        if self.lies.is_empty() {
            return;
        }
        let ready = serving.control.ready(Stage::Execute);
        let candidates = serving.control.candidates(Stage::Execute);
        for (token, candidate) in ready.into_iter().zip(candidates) {
            // A disk candidate holds its acceptance ordinal in bytes 2 to 9.
            let ordinal = u64::from_be_bytes(candidate.0[2..10].try_into().expect("eight bytes"));
            let listed = |(unit, _): &(u32, Lie)| reads_unit(&candidate, *unit);
            let Some(&(unit, lie)) = self.lies.iter().find(|lie| listed(lie)) else {
                continue;
            };
            if self.lied.iter().any(|&(_, armed, _)| armed == ordinal) {
                continue;
            }
            assert!(
                self.lie_taken.is_none_or(|taken| taken == serving.tenure),
                "a lie is listed for a history's last successor alone"
            );
            self.lie_taken = Some(serving.tenure);
            let mut kept = vec![(unit, self.unit(unit))];
            let fault = match lie {
                Lie::Corrupt => Fault::CorruptSuccess,
                Lie::Misdirected { from } => {
                    let copy = self.unit(from);
                    let (header, chunk_crc) = checked_unit(unit, &kept[0].1);
                    let fails = Crc32c::detect().checksum(&copy[header..]) != chunk_crc;
                    assert!(
                        fails,
                        "the copy of unit {unit} on unit {from} fails the unit's chunk checksum"
                    );
                    kept.push((from, copy));
                    let source = u64::from(from) * IO_UNIT as u64;
                    Fault::MisdirectedRead { source }
                }
            };
            serving.control.fault(token, fault);
            self.lied.push(((unit, lie), ordinal, kept));
        }
    }

    fn lies_spent(&mut self, serving: &Serving<'_>) -> Vec<u32> {
        let armed = |listed: &(u32, Lie)| self.lied.iter().any(|(lie, ..)| lie == listed);
        let unread: Vec<(u32, Lie)> = (self.lies.iter().copied())
            .filter(|lie| !armed(lie))
            .collect();
        assert!(
            unread.is_empty(),
            "the bootstrap read no unit of {unread:?} with its lie armed"
        );
        self.lies.clear();
        if self.lied.is_empty() {
            return Vec::new();
        }
        let capture = serving.control.capture();
        let delivered = successes(&capture);
        for ((unit, _), ordinal, kept) in &self.lied {
            // A capture that passed its bound shows no delivery behind the bound, so it is no witness of the
            // lie's read. `activate` sampled the overflow ahead of this check, and the world's verdict reads
            // `Truncated`.
            let succeeded = capture.overflow || delivered.contains(ordinal);
            assert!(
                succeeded,
                "the lied read of unit {unit} was delivered with success"
            );
            for (of, bytes) in kept {
                assert!(
                    self.unit(*of) == *bytes,
                    "unit {of} keeps its bytes on the media"
                );
            }
        }
        let mut units: Vec<u32> = Vec::new();
        for ((unit, _), ordinal, _) in std::mem::take(&mut self.lied) {
            self.spent.push((unit, ordinal));
            if !units.contains(&unit) {
                units.push(unit);
            }
        }
        units
    }

    /// Lands again every write attempt of A that wrote device unit `unit`, in A's order, and returns their number.
    /// An attempt lands whole, on each unit it covers. The world records a repair, with the number of the unit's
    /// damage rows the history holds, for each unit the landing covered that holds the bytes of the world's image
    /// whole ([`World::as_written`], [`World::repairs`]). The attempts are what lands and no reference: a unit
    /// that an attempt a history added to A's list leaves with other bytes than the image's is not repaired. A
    /// covered unit that held the image's bytes ahead of the landing and
    /// holds other bytes behind it, as a unit does whose own later write the landing left out, is left stale: the
    /// world records a damage row for it, which also stands behind each earlier repair of the unit.
    ///
    /// # Panics
    ///
    /// When a unit that the landing repaired or left stale has a number no `u32` holds, with that number: a
    /// repair and a damage row name their unit in a `u32`, and a narrowed number would name another unit.
    fn land_again(&mut self, unit: u32) -> usize {
        let size = IO_UNIT as u64;
        let landing =
            |attempt: &&crate::storage::device::sim::Attempt| attempt.covers(u64::from(unit));
        let mut covered = BTreeSet::new();
        for attempt in self.a.attempts.iter().filter(landing) {
            let end = attempt.start + attempt.bytes.len() as u64;
            covered.extend(attempt.start / size..end.div_ceil(size));
        }
        let whole = covered.iter().filter(|of| self.as_written(**of));
        let whole: Vec<u64> = whole.copied().collect();
        let mut landed = 0;
        for attempt in self.a.attempts.iter().filter(landing) {
            attempt.land(&self.a.media);
            landed += 1;
        }
        for of in covered {
            // A repair and a damage row name their unit in a `u32`.
            let named = || match u32::try_from(of) {
                Ok(unit) => unit,
                Err(_) => panic!("the landing covered unit {of}, which no u32 names"),
            };
            if self.as_written(of) {
                let unit = named();
                self.repairs.push((unit, self.damage_rows(unit)));
            } else if whole.contains(&of) {
                self.events.push(Event::Damaged { unit: named() });
            }
        }
        landed
    }

    /// Whether device unit `unit` holds the bytes A's tenure left: its bytes on the media equal the unit's bytes
    /// of the world's image whole ([`World::image`]). The unit is read by a bounded read, and a unit that the
    /// media or the image do not hold whole holds none of them.
    fn as_written(&self, unit: u64) -> bool {
        let first = usize::try_from(unit).ok();
        let first = first.and_then(|unit| unit.checked_mul(IO_UNIT));
        let bytes = first.and_then(|first| Some(first..first.checked_add(IO_UNIT)?));
        let media = self.a.media.borrow();
        let held =
            bytes.and_then(|bytes| Some((media.get(bytes.clone())?, self.image.get(bytes)?)));
        held.is_some_and(|(now, left)| now == left)
    }

    /// A's acknowledged INVALIDATE of object `n`: its coverage page write and its row.
    fn invalidate(&mut self, n: u8) {
        self.fixture_only("invalidate");
        acknowledged_invalidation(&self.records, object_key(n));
        self.count_entry((object_key(n), interval()));
        self.events.push(Event::Invalidate { n, tenure: None });
    }

    /// Adds `entry` to the entries that the history put on its coverage page, which this returns.
    fn count_entry(&mut self, entry: CoverageEntry) -> u16 {
        let page = page_of(&entry.0, self.stored_record().pages);
        self.page_entries.entry(page).or_default().insert(entry);
        page
    }

    /// Counts `entries`, which `tenure` acknowledged, and records each of their pages that they saturate
    /// ([`World::note_saturated`]). An acknowledged INVALIDATE shows that its tenure served, whatever its key. So the
    /// first one of a tenure also leaves the event of an INVALIDATE of [`NO_OBJECT`], by which [`World::used_drops`]
    /// reads the tenure's cut as used where no other event of the tenure shows a use: for a key that no object has,
    /// and for an object's entry that the caller records no event for. The tenure is also kept apart from the events
    /// ([`World::acknowledged`]).
    fn note_acknowledged(&mut self, tenure: Tenure, entries: &[CoverageEntry]) {
        if !entries.is_empty() && !self.acknowledged.contains(&tenure) {
            self.acknowledged.push(tenure);
            let tenure = Some(tenure);
            let n = NO_OBJECT;
            self.events.push(Event::Invalidate { n, tenure });
        }
        let pages: BTreeSet<u16> = entries
            .iter()
            .map(|entry| self.count_entry(*entry))
            .collect();
        for page in pages {
            self.note_saturated(tenure, page);
        }
    }

    /// Records [`Event::PageSaturated`] for each object that the world lists on coverage page `page`, once an object
    /// and tenure, where the last version of the page under `tenure`'s fence reads saturated, with no entry beside the
    /// flag and in the format whose placement the world reads, and the history put more than [`PAGE_ENTRIES`] distinct
    /// entries on it. The next fence refuses a page that reads saturated beside entries, one of the earlier format
    /// where the shard has several pages, and a version that does not decode, so no load omits an object for one. The
    /// history's own count keeps the row independent of the product: where the product stores a page saturated and the
    /// count still stands at the cap or below when the next load omits a retained member on it, the history gets no row
    /// to excuse the loss. Intervals of one key that join leave that count above what the page holds. A version stored
    /// behind this call takes no row back. The page is read without a store request.
    fn note_saturated(&mut self, tenure: Tenure, page: u16) {
        use crate::failover::records::{CoveragePage, PageFormat};
        use crate::storage::store::Key;
        let entries = self.page_entries.get(&page).map_or(0, BTreeSet::len);
        if entries <= PAGE_ENTRIES {
            return;
        }
        let record = self.stored_record();
        assert_eq!(
            record.page_cap.get(),
            PAGE_BYTES,
            "PAGE_ENTRIES is the count of this cap"
        );
        let saturated = {
            let store = self.records.0.borrow();
            let versions = store.versions(&Key::Page(self.shard, page)).iter().rev();
            let mut pages = versions.map(|item| CoveragePage::decode(&item.value).ok());
            let fence = fleet::degraded::fence_of(tenure);
            let own = |value: &Option<CoveragePage>| {
                value.as_ref().is_none_or(|value| value.fence == fence)
            };
            let last = pages.find(own).flatten();
            last.is_some_and(|value| {
                value.saturated && value.entries.is_empty() && value.format == PageFormat::Hashed
            })
        };
        if !saturated {
            return;
        }
        for object in &self.objects {
            let n = object.n;
            let noted = |event: &Event| match event {
                Event::PageSaturated { n: of, tenure: by } => (*of, *by) == (n, tenure),
                _ => false,
            };
            if page_of(&object_key(n), record.pages) == page && !self.events.iter().any(noted) {
                self.events.push(Event::PageSaturated { n, tenure });
            }
        }
    }

    /// The coverage page key of object `n`.
    fn page_key(&self, n: u8) -> crate::storage::store::Key {
        let pages = restart_tests::shard_now_of(&self.records, self.shard).pages;
        let page = crate::storage::page_coverage::page_of(&object_key(n), pages);
        crate::storage::store::Key::Page(self.shard, page)
    }

    /// The reconciler's fresh-host steps for D over the record as it stands: a census slot, D's recorded attach, its
    /// enrolled pair, and the designation that names D standby.
    fn designate_fresh(&mut self) {
        self.fixture_only("designate_fresh");
        self.fresh = Some(designate_fresh_host(&self.records));
        let record = restart_tests::shard_now(&self.records);
        assert_eq!(record.standby, Some(d_host()));
    }

    /// `host`'s card on the shared reservation, its pair and its local record.
    fn host(&self, host: Host) -> (Card, restart_tests::Stored) {
        self.fixture_only("host");
        let (pair, local) =
            if let Some((_, record)) = self.generated.iter().find(|(known, _)| *known == host) {
                (record.pair(), restart_tests::Stored(Ok(record.clone())))
            } else if host == restart_tests::host() {
                (restart_tests::own(), restart_tests::sample())
            } else if host == c_host() {
                (c_pair(), stored_c())
            } else if host == b_host() {
                (b_pair(), stored_b())
            } else {
                assert_eq!(host, d_host(), "a host the world knows");
                let record = self.fresh.clone().expect("the reconciler enrolled D");
                (record.pair(), restart_tests::Stored(Ok(record)))
            };
        (Card::new(pair, &self.reservation), local)
    }

    /// `host`'s takeover of the record as it stands, over the store and its card, with the card's device log. A
    /// takeover that returns `Restarted` emits its tenure's `Fenced` step and starts the next loss window; a refusal
    /// emits nothing.
    fn takeover(&self, host: Host) -> (Result<Restarted, Refused>, Vec<&'static str>) {
        let (mut card, local) = self.host(host);
        fence_ahead(&self.records, self.shard, host);
        let path = takeover_of(&self.records, host);
        let taken = path.run(&mut store_client(&self.records), &local, &mut card);
        if let Ok(taken) = &taken {
            self.fence(taken);
        }
        (taken, card.log)
    }

    /// Emits `taken`'s `Fenced` step, as [`World::fence_tenure`] states for its tenure.
    fn fence(&self, taken: &Restarted) {
        self.fence_tenure(tenure_of(taken.session().get()));
    }

    /// Emits `tenure`'s `Fenced` step. Its durable cut is the cut of the checkpoint the shard record names
    /// ([`World::cut_named`]) when the history recorded no whole-volume loss since the previous fence.
    fn fence_tenure(&self, tenure: Tenure) {
        let mut steps = self.steps.borrow_mut();
        let since = std::mem::replace(&mut steps.events_at_fence, self.events.len());
        let lost = (self.events[since..].iter()).any(|event| matches!(event, Event::VolumeLost));
        let durable = (!lost).then(|| self.cut_named()).flatten();
        steps.list.push(Step::Fenced { tenure, durable });
    }

    /// The ownership monitor's verdict over the volume's steps; `Truncated` when a device capture passed its bound, as
    /// sampled at an activation, at a deposed turn or at a tenure's end.
    fn ownership(&self) -> Result<(), Verdict> {
        let steps = self.steps.borrow();
        if steps.overflowed {
            return Err(Verdict::Inconclusive(Inconclusive::Truncated));
        }
        ownership::judge(&steps.list)
    }

    /// A's restart, with the registrants the shared reservation shows.
    fn restart_of_a(&self) -> crate::failover::restart::Refused {
        self.fixture_only("restart_of_a");
        let mut card = restart_tests::Card::new();
        card.entries = self.reservation.borrow().entries.clone();
        restart_tests::restart()
            .run(
                &mut store_client(&self.records),
                &restart_tests::sample(),
                &mut card,
            )
            .unwrap_err()
    }

    /// The shard record's generation, volume, checkpoint, cut and ancestry, and the media's metadata prefix.
    fn evidence(&self) -> (crate::storage::warm_sim::Manifest, Vec<u8>) {
        self.fixture_only("evidence");
        let prefix = crate::storage::warm_sim::prefix() as usize * IO_UNIT;
        let manifest = crate::storage::warm_sim::manifest(&self.records);
        (manifest, self.a.media.borrow()[..prefix].to_vec())
    }

    /// The client's high-water for the shard, as its routes hold it.
    fn high_water(&self) -> Option<Tenure> {
        high_water(&self.routes, self.shard)
    }

    fn raise_route(&self, kind: crate::failover::route::FrameKind) {
        use crate::failover::route::{FrameKind, HighWater, HolderFrame};
        use crate::net::ownership::ActivatedEpoch;
        let Some(HighWater::Bound(bound)) = self.routes.route(self.shard) else {
            panic!("premise: the route binds a tenure");
        };
        let tenure = crate::net::ownership::Tenure {
            epoch: ActivatedEpoch::new(bound.epoch.get() + 2).expect("a later epoch"),
            ..bound
        };
        let raised = (self.routes).observe(self.shard, HolderFrame { tenure, kind });
        let expected = match kind {
            FrameKind::Ready => HighWater::Bound(tenure),
            FrameKind::Candidate | FrameKind::Invalid => HighWater::Candidate(tenure),
            FrameKind::Retired => HighWater::Dark {
                generation: tenure.generation,
                epoch: tenure.epoch,
            },
        };
        assert_eq!(raised, Some(expected));
    }

    fn outrank(&mut self) -> Tenure {
        self.raise_route(crate::failover::route::FrameKind::Ready);
        let later = self.high_water().expect("the raised route");
        self.events.push(Event::Activate {
            tenure: later,
            cut: None,
        });
        later
    }

    /// Whether a recorded GET of object `n` returned `label`'s bytes.
    fn served_label(&self, n: u8, label: Label) -> bool {
        self.events.iter().any(|event| {
            matches!(event, Event::Read { n: of, answer: Answer::Hit(hit, _), .. } if *of == n && *hit == label)
        })
    }

    fn missed(&self, n: u8) -> bool {
        self.events.iter().any(
            |event| matches!(event, Event::Read { n: of, answer: Answer::Missing, .. } if *of == n),
        )
    }

    fn restored(&self) -> Vec<u8> {
        let mut restored: Vec<u8> = (self.events.iter())
            .filter_map(|event| match event {
                Event::Restore { n, .. } => Some(*n),
                _ => None,
            })
            .collect();
        restored.sort_unstable();
        restored
    }

    /// Records a restore from `cut` for each slot `serving`'s storage holds resident: the object whose key routes to
    /// the slot's fingerprint, under its later label when the slot starts on that label's payload unit. A planted
    /// control's `restore_from` names its own cut in place of `cut`.
    fn record_restores(&mut self, serving: &Serving<'_>, cut: CutId) {
        let cut = self.restore_from.unwrap_or(cut);
        for (fingerprint, unit) in serving.resident() {
            let object = self.resident_object(serving, fingerprint);
            let (n, label, tenure) = (object.n, object.label_on(unit), serving.tenure);
            self.events.push(Event::Restore {
                n,
                label,
                tenure,
                cut,
            });
        }
    }

    /// Joins the fill of object `n` that `serving`'s tenure published to the retained set on its payload unit: a
    /// fill of a tenure that reached its boundary has its suffix record on the media, which a later load replays.
    /// Returns `false`, and joins nothing, for a fill the tenure no longer holds resident, which has a removal
    /// record after it.
    fn join_fill(&mut self, serving: &Serving<'_>, n: u8) -> bool {
        let unit = Self::fill_unit(serving, n);
        if let Some(unit) = unit {
            self.join_unit(n, unit, CUT);
        }
        unit.is_some()
    }

    fn fill_unit(serving: &Serving<'_>, n: u8) -> Option<u32> {
        let fingerprint = (serving.storage.fingerprint_of(&object_key(n)))
            .expect("premise: the fill's key routes")
            .2;
        let resident = serving.resident();
        let slot = resident.iter().find(|(of, _)| *of == fingerprint);
        slot.map(|&(_, unit)| unit as u32)
    }

    fn join_unit(&mut self, n: u8, unit: u32, cut: CutId) {
        self.join_label((n, first(n), 0), unit, cut);
    }

    /// Joins `label` of object `n`, published at `version`, to the retained set of `cut` on payload unit `unit`: the
    /// object's first label on that unit as its row and payload, a later label as the object's later one.
    fn join_label(&mut self, (n, label, version): (u8, Label, u64), unit: u32, cut: CutId) {
        let object = self.objects.iter_mut().find(|object| object.n == n);
        let object = object.expect("premise: the published fill");
        match label == first(n) {
            true => object.units = Some((unit, unit)),
            false => object.later = Some((label, unit)),
        }
        self.events.push(Event::Captured {
            n,
            label,
            units: (unit, unit),
            cut,
            version,
        });
    }

    /// Each fill that `serving`'s tenure published through its suffix log ([`World::journaled`]), with whether the
    /// tenure still holds it resident, and then on the payload unit that the tenure holds it on.
    fn journaled_fills(&self, serving: &Serving<'_>) -> Vec<Journaled> {
        let own = (self.journaled.iter()).filter(|fill| fill.tenure == serving.tenure);
        own.map(|&fill| {
            let unit = Self::fill_unit(serving, fill.n);
            Journaled {
                unit: unit.unwrap_or(fill.unit),
                held: unit.is_some(),
                ..fill
            }
        })
        .collect()
    }

    /// Whether `fill`'s tenure acknowledged, behind the fill's publication, an INVALIDATE that covers the fill: one
    /// by key, or one by an interval that holds the fill's version. The rows of that INVALIDATE then judge the fill.
    fn acknowledged_over(&self, fill: &Journaled) -> bool {
        let tenure = Some(fill.tenure);
        let own = |event: &Event| matches!(event, Event::Publish { n, label, tenure: by } if (*n, *label, *by) == (fill.n, fill.label, tenure));
        let Some(published) = self.events.iter().rposition(own) else {
            return false;
        };
        self.events[published..].iter().any(|event| match event {
            Event::Invalidate { n, tenure: by } => (*n, *by) == (fill.n, tenure),
            Event::InvalidateInterval {
                n,
                tenure: by,
                interval,
                ..
            } => {
                let holds = fill.version == 0 || interval.contains(CacheVersion(fill.version));
                (*n, *by) == (fill.n, tenure) && holds
            }
            _ => false,
        })
    }

    /// Joins each fill of `fills` ([`World::journaled_fills`]) whose record lies below `durable`, the durable
    /// prefix of the publishing tenure's suffix log, to the retained set of the cut whose checkpoint the shard
    /// record names: loading that checkpoint replays the fill's block. The fill joins under the label and the
    /// version of its own publication. It is left out only where the cut already holds that label on the fill's
    /// payload unit, as where the checkpoint captured the fill or a boundary joined it: another capture of the
    /// object, of an earlier label or on another unit, does not stand for this fill.
    ///
    /// A damage row behind the cut's last cut record or restore holds the joins back only where it can keep the
    /// replay from a fill: as the loss of the whole volume, or on a block of the journal, behind whose hole a load
    /// installs no insert. A damage row on any other unit holds nothing back. The fill's own payload unit is the unit
    /// of its capture, so the oracle's damage sets excuse a fill whose payload was damaged.
    ///
    /// A fill that its tenure no longer holds resident joins as well, since the journal still holds its insert,
    /// unless the tenure acknowledged an INVALIDATE over it ([`World::acknowledged_over`]) or the media hold the
    /// record of its removal whole below `durable` ([`World::removal_landed`]).
    ///
    /// Of several fills of one object by one tenure below `durable` only the last joins: a later fill of a key
    /// replaces the entry of the one before it, and the journal's replay leaves the replaced entry out.
    fn join_durable(&mut self, fills: &[Journaled], durable: u64) {
        use crate::storage::warm_sim::{block_unit, region};
        let named = self.checkpoint_named();
        let recorded = named.and_then(|named| self.cuts.iter().find(|(of, _)| *of == named));
        let Some(&(_, cut)) = recorded else {
            return;
        };
        let of_cut = |event: &Event| matches!(event, Event::Cut { cut: of } | Event::Restore { cut: of, .. } if *of == cut);
        let from = self.events.iter().rposition(of_cut).unwrap_or(0);
        let journal = u64::from(block_unit(0))..u64::from(block_unit(0)) + region();
        let kept_from_replay = |event: &Event| match event {
            Event::Damaged { unit } => journal.contains(&u64::from(*unit)),
            Event::VolumeLost => true,
            _ => false,
        };
        if self.events[from..].iter().any(kept_from_replay) {
            return;
        }
        for (at, fill) in fills.iter().enumerate() {
            let replaces = |later: &Journaled| {
                later.lsn < durable && (later.tenure, later.n) == (fill.tenure, fill.n)
            };
            if fill.lsn >= durable || fills[at + 1..].iter().any(replaces) {
                continue;
            }
            let held = |event: &Event| match event {
                Event::Captured {
                    n,
                    label,
                    units,
                    cut: under,
                    ..
                } => (*n, *label, units.1, *under) == (fill.n, fill.label, fill.unit, cut),
                _ => false,
            };
            if self.events.iter().any(held) {
                continue;
            }
            // A fill that left its tenure's index is still replayed unless the INVALIDATE that took it out was
            // acknowledged over it, or the media hold the record of its removal below the same durable prefix.
            let session = (fill.tenure.g << 32) | fill.tenure.a;
            let gone = || {
                self.acknowledged_over(fill)
                    || self.removal_landed(session, fill.start..durable, fill.n)
            };
            if fill.held || !gone() {
                self.join_label((fill.n, fill.label, fill.version), fill.unit, cut);
            }
        }
    }

    /// The history of the objects of `group`, or of every object when `group` is `None`, beside the rows that name
    /// no object ([`World::key_groups`]).
    ///
    /// # Panics
    ///
    /// When the world still lists a lie, which no bootstrap armed, so that the history would read as an honest run,
    /// and when it holds an armed lie that no activation checked spent, whose damage row the history lacks. When a row
    /// contradicts a removal that an INVALIDATE by interval states ([`World::removals_stand`]), when the rows of use
    /// and the tenures whose acknowledgments the world counted disagree ([`World::uses_stand`]), when the world lists
    /// object 0 ([`NO_OBJECT`]), and when a row by
    /// interval and its label's publication state two versions ([`World::record_event`]).
    fn history(&self, group: Option<&[u8]>) -> crate::oracle::History {
        assert!(
            self.lies.is_empty(),
            "a history is judged with a lie listed and unarmed: {:?}",
            self.lies
        );
        let armed = (self.lied.iter()).map(|((unit, _), ordinal, _)| (*unit, *ordinal));
        let armed: Vec<(u32, u64)> = armed.collect();
        assert!(
            armed.is_empty(),
            "a history is judged with a lie armed and unchecked, by unit and read ordinal: {armed:?}"
        );
        self.removals_stand();
        self.uses_stand();
        assert!(
            self.objects.iter().all(|object| object.n != NO_OBJECT),
            "the world lists object {NO_OBJECT}, whose number is the row's of a tenure's acknowledgment and names no \
             object"
        );
        let mut used = self.used_drops().into_iter();
        let mut script = Script::new();
        for (at, event) in self.events.iter().enumerate() {
            let row = matches!(event, Event::Dropped { .. } | Event::LoadRefused { .. });
            let used = row && used.next() == Some(true);
            if event
                .object()
                .is_none_or(|n| group.is_none_or(|group| group.contains(&n)))
            {
                if used {
                    script.without_information_next();
                }
                let stale = self.stale_reads.contains(&at);
                let client = if stale { STALE_CLIENT } else { CLIENT };
                self.record_event(event, client, &mut script);
            }
        }
        script.finish()
    }

    /// Holds the rows of use ([`NO_OBJECT`]) to the tenures whose acknowledged entries the world counted
    /// ([`World::acknowledged`]). The oracle asks only whether some row shows a tenure's use of its cut, so a history
    /// that lost the row releases a tenure that served from its whole cut, and a row under no tenure charges the use
    /// to whichever tenure is active.
    ///
    /// # Panics
    ///
    /// When a tenure whose entries the world counted has no row of use or more than one, and when a row of use
    /// stands under no tenure or under a tenure whose acknowledgment the world did not count. The two witnesses
    /// then contradict each other, and the history is refused.
    fn uses_stand(&self) {
        let row = |event: &Event| match event {
            Event::Invalidate {
                n: NO_OBJECT,
                tenure,
            } => Some(*tenure),
            _ => None,
        };
        let rows: Vec<Option<Tenure>> = self.events.iter().filter_map(row).collect();
        for tenure in &self.acknowledged {
            let own = rows.iter().filter(|by| **by == Some(*tenure)).count();
            assert_eq!(
                own, 1,
                "the world counted an acknowledged INVALIDATE of {tenure:?}, and the history holds {own} rows of its use"
            );
        }
        let counted = |by: &Option<Tenure>| by.is_some_and(|by| self.acknowledged.contains(&by));
        let stray = rows.iter().find(|by| !counted(by));
        assert!(
            stray.is_none(),
            "the history holds a row of use under {stray:?}, whose acknowledgment the world did not count"
        );
    }

    /// Holds each removal that an [`Event::InvalidateInterval`] states, of an entry at a version below its interval, to
    /// the rows behind it, up to the label's next publication. The oracle reads an eviction row without a durable
    /// record as no information, and a durable one as the end of what a successor owes, so by its rules alone a
    /// history passes in which the removing tenure goes on serving the label, or in which a later tenure restores an
    /// entry whose removal every load applies.
    ///
    /// # Panics
    ///
    /// When a read of the removing tenure found the removed label, and when a tenure restored a label whose removal
    /// the row states durable. Either row contradicts the removal, and the history is refused.
    fn removals_stand(&self) {
        for (at, event) in self.events.iter().enumerate() {
            let Event::InvalidateInterval {
                n,
                label,
                tenure,
                interval,
                version,
                durable,
            } = event
            else {
                continue;
            };
            if *version == 0 || *version >= interval.low().0 {
                continue;
            }
            let again = |event: &&Event| matches!(event, Event::Publish { n: of, label: under, .. } if (of, under) == (n, label));
            let behind = self.events[at + 1..].iter();
            for later in behind.take_while(|event| !again(event)) {
                match later {
                    Event::Read {
                        n: of,
                        tenure: by,
                        answer,
                        ..
                    } if of == n && Some(*by) == *tenure => {
                        let found = match answer {
                            Answer::Hit(found, _) | Answer::Unreadable(found) => Some(found),
                            Answer::Cut(found, bytes) | Answer::Failed(found, bytes) => {
                                (!bytes.is_empty()).then_some(found)
                            }
                            _ => None,
                        };
                        assert_ne!(
                            found,
                            Some(label),
                            "object {n}: tenure {by:?} served the label that its own INVALIDATE removed"
                        );
                    }
                    Event::Restore {
                        n: of,
                        label: under,
                        tenure: by,
                        ..
                    } if (of, under) == (n, label) && *durable => panic!(
                        "object {n}: tenure {by:?} restored the label whose removal the history states on the media"
                    ),
                    _ => {}
                }
            }
        }
    }

    /// Writes the rows of `event`, one of the world's, as [`Event::record_by`] does. Where an
    /// [`Event::InvalidateInterval`] of the history names a key at another version than 0, the publication of each label
    /// of that key carries the version that the publication itself recorded ([`World::versions`]), whichever row names
    /// the label: the oracle admits no publication without one on a key that an interval row names.
    ///
    /// # Panics
    ///
    /// When an [`Event::InvalidateInterval`] states another version of its label than the label's publication
    /// recorded, or names a label whose publication recorded no one version, and when a publication on a key under an
    /// interval row recorded none. The row and the publication would contradict each other, or the row would stand
    /// alone, and the history is refused.
    fn record_event(&self, event: &Event, client: ClientId, script: &mut Script) {
        let recorded = |n: u8, label: Label| self.versions.get(&(n, label.0)).copied().flatten();
        if let Event::InvalidateInterval {
            n, label, version, ..
        } = event
        {
            assert_eq!(
                recorded(*n, *label),
                Some(*version),
                "object {n}: an INVALIDATE's row states a version of {label:?} that its publication did not record"
            );
        }
        let Event::Publish { n, label, tenure } = event else {
            return event.record_by(client, script);
        };
        let ranged = |event: &Event| matches!(event, Event::InvalidateInterval { n: of, version, .. } if of == n && *version != 0);
        if !self.events.iter().any(ranged) {
            return event.record_by(client, script);
        }
        let version = recorded(*n, *label).unwrap_or_else(|| {
            panic!("object {n}: an interval row names the key, and the publication of {label:?} recorded no one version")
        });
        script.in_tenure(*tenure);
        script.publish_sized_at(
            (KeyId(*n), *label),
            (METADATA, BODY),
            Some(version).filter(|&version| version != 0),
        );
        script.in_tenure(None);
    }

    /// Whether the media hold, whole, a record by which the suffix of `session` removed the entry of object `n` that
    /// the shard holds ahead of it: the entry that the same suffix inserted last, or the seeded checkpoint's where the
    /// suffix inserted none. The blocks `lsns` of the suffix are read from the first to the first one that does not
    /// decode as a block of the session holding whole records, so a removal behind a hole, and one whose record
    /// crosses into a block that never landed, reads as not on the media. A later load applies a removal that this
    /// finds, whatever the owner that wrote it went on to do.
    fn removal_landed(&self, session: u64, lsns: std::ops::Range<u64>, n: u8) -> bool {
        use crate::storage::warm_sim::{SuffixRecord, block_unit, whole_block_records};
        let key = object_key(n);
        let seeded = self.a.entries.iter().find(|entry| entry.key == key);
        let mut held = seeded.map(|entry| (entry.allocation, entry.session));
        let mut removed = false;
        for lsn in lsns {
            let block = self.unit(block_unit(lsn));
            let Some(records) = whole_block_records(&block, session, lsn) else {
                break;
            };
            for record in records {
                let (old, new) = match record {
                    SuffixRecord::Insert(new) => (None, Some(new)),
                    SuffixRecord::Remove { identity, .. } => {
                        (Some((identity.allocation, identity.session)), None)
                    }
                    SuffixRecord::Replace { old, new, .. } => {
                        (Some((old.allocation, old.session)), Some(new))
                    }
                    SuffixRecord::Short { old, new, .. } => {
                        let name = (old.allocation, old.session.unwrap_or(session));
                        (Some(name), new)
                    }
                    SuffixRecord::Move(_) => (None, None),
                };
                removed |= old.is_some() && old == held;
                if let Some(new) = new.filter(|new| new.key == key) {
                    (held, removed) = (Some((new.allocation, new.session)), false);
                }
            }
        }
        held.is_some() && removed
    }

    /// Records `version` as the version that a publication of object `n` under `label` wrote. A label that two
    /// publications gave two versions keeps none ([`World::versions`]).
    fn note_version(&mut self, n: u8, label: Label, version: u64) {
        let known = self.versions.entry((n, label.0)).or_insert(Some(version));
        if *known != Some(version) {
            *known = None;
        }
    }

    /// A qualifying event counts as use across key groups when its tenure matches the row's tenure. An untagged
    /// publication or invalidation counts as use in the most recently activated tenure, or in `Tenure::INITIAL`
    /// before the first activation.
    /// A durable eviction counts as use in the active tenure.
    /// `used_drops` reads the whole history because a qualifying event in any key group counts as use when its tenure
    /// matches the drop's tenure.
    fn used_drops(&self) -> Vec<bool> {
        let row =
            |event: &Event| matches!(event, Event::Dropped { .. } | Event::LoadRefused { .. });
        if !self.events.iter().any(row) {
            return Vec::new();
        }
        let mut script = Script::new();
        for event in &self.events {
            self.record_event(event, CLIENT, &mut script);
        }
        crate::oracle::used_drops(&script.finish())
    }

    fn unread_ahead(&self, at: usize) -> Option<(Tenure, u8)> {
        let ahead = &self.events[..at];
        let reads: Vec<(Tenure, u8)> = ahead.iter().filter_map(Event::answered).collect();
        let named = |event: &Event| match event {
            Event::Read {
                answer: Answer::Unanswered(_),
                ..
            } => None,
            // The row of a tenure's acknowledgment names no object, so no tenure owes a read of it.
            Event::Invalidate { n: NO_OBJECT, .. } => None,
            event => event.object(),
        };
        reads.iter().find_map(|&(tenure, _)| {
            let mut known = ahead.iter().filter_map(named);
            let unread = known.find(|&n| !reads.contains(&(tenure, n)))?;
            Some((tenure, unread))
        })
    }

    fn damage_outside_reads(&self) {
        let reads: Vec<(usize, Tenure, u8)> = (self.events.iter().enumerate())
            .filter_map(|(at, event)| event.answered().map(|(tenure, n)| (at, tenure, n)))
            .collect();
        for (at, event) in self.events.iter().enumerate() {
            let row = match event {
                Event::Damaged { unit } => format!("unit {unit}"),
                Event::VolumeLost => "the whole volume".to_owned(),
                _ => continue,
            };
            for &(_, tenure, _) in reads.iter().filter(|&&(before, ..)| before < at) {
                let split = reads.iter().any(|&(after, t, _)| t == tenure && after > at);
                assert!(
                    !split,
                    "damage on {row} lies between two reads of one tenure"
                );
            }
            if let Some((tenure, unread)) = self.unread_ahead(at) {
                panic!(
                    "tenure {tenure:?} read before the damage on {row} and never read object {unread}"
                );
            }
        }
    }

    /// Asserts the premise under which the key groups hold every row the judgment reads for an object: an event
    /// names an object the world does not list only as a read that missed or was refused. The groups are cut from
    /// the listed objects, so no group's history holds a row of an unlisted object: the summed accounts would lack
    /// each entry a cut captured of it, and no group would hold a hit of it to a publication. The premise
    /// therefore refuses a publication, a capture, an invalidation, an eviction or a restore of such an object,
    /// and a read of it that found a label, which the history records as a hit whether the read was served bytes
    /// or none. A read of it that missed or was refused passes. No group's history holds that read's row, and two
    /// readers outside the groups still read it: the client judgment over the whole history, and
    /// [`World::used_drops`], which takes a miss as a use by its tenure in every group. The event of an
    /// acknowledgment that names no object ([`NO_OBJECT`]) passes too, and the same two read its row.
    fn only_missed_or_refused_reads_name_unlisted_objects(&self) {
        let listed = |n: u8| self.objects.iter().any(|object| object.n == n);
        let mut unlisted: Vec<String> = Vec::new();
        for event in &self.events {
            let (n, kind) = match event {
                Event::Publish { n, .. } => (*n, "a publication"),
                Event::Captured { n, .. } => (*n, "a capture"),
                Event::Invalidate { n: NO_OBJECT, .. } => continue,
                Event::Invalidate { n, .. } => (*n, "an invalidation"),
                Event::InvalidateInterval { n, .. } => (*n, "an invalidation by interval"),
                Event::PageSaturated { n, .. } => (*n, "a saturated page"),
                Event::Unanswered { n, .. } => (*n, "an unanswered invalidation"),
                Event::Evict { n, .. } => (*n, "an eviction"),
                Event::Restore { n, .. } => (*n, "a restore"),
                Event::Read { n, answer, .. } => match answer {
                    Answer::Hit(_, bytes) | Answer::Cut(_, bytes) | Answer::Failed(_, bytes)
                        if !bytes.is_empty() =>
                    {
                        (*n, "a read that was served bytes")
                    }
                    Answer::Hit(..)
                    | Answer::Unreadable(_)
                    | Answer::Cut(..)
                    | Answer::Failed(..) => (*n, "a hit that was served no byte"),
                    Answer::Missing | Answer::Refused | Answer::Unanswered(_) | Answer::Receipt => {
                        continue;
                    }
                },
                // A witness names the object of its next `Publish`, and that row is refused above where the
                // world does not list the object.
                Event::Untrusted { .. } => continue,
                Event::Cut { .. }
                | Event::Damaged { .. }
                | Event::VolumeLost
                | Event::Activate { .. }
                | Event::Dropped { .. }
                | Event::LoadRefused { .. }
                | Event::Unread { .. }
                | Event::Surfaced => continue,
            };
            if listed(n) {
                continue;
            }
            let named = format!("{kind} of object {n}");
            if !unlisted.contains(&named) {
                unlisted.push(named);
            }
        }
        assert!(
            unlisted.is_empty(),
            "the history names objects the world does not list, which no key group holds: {}",
            unlisted.join(", ")
        );
    }

    /// The verdict of the history of `group` beside the rows that name no object ([`World::key_groups`]). It holds for
    /// the whole history where [`World::damage_outside_reads`] does, which [`World::judged_history`] asserts: a group
    /// lacks a reply to a GET of another group's object that closed the window of a later damage row.
    fn judged_group(&self, group: &[u8]) -> Result<Vec<Preserved>, Verdict> {
        preserved(&self.history(Some(group)))
    }

    /// The history's verdict: [`World::judged_history`], then, when it passes, the ownership monitor's verdict over
    /// the volume's steps: a violation under `Restart`, `Inconclusive::Malformed`, or `Inconclusive::Truncated` when a
    /// device capture passed its bound. An ownership verdict's op indexes the volume's step list, not a history row;
    /// for an empty step list the monitor returns `Malformed` at op 0.
    /// When the monitor passes, the two legs of [`report_match`] judge each load [`activate`] noted against the
    /// history's rows; a broken leg is a violation under `Restart` whose rule is the leg's text and whose op indexes
    /// the load's `Activate` row in the world's events.
    /// A pass returns the summed accounts.
    /// Call `judged` after all tenures end so `world` holds their guard records.
    ///
    /// # Panics
    ///
    /// In the order the checks run:
    ///
    /// - Ahead of every verdict and of every other check of this list, when an event other than a read names an
    ///   object the world does not list, or a read of such an object found a label
    ///   ([`World::only_missed_or_refused_reads_name_unlisted_objects`], which [`World::judged_history`] runs
    ///   first).
    /// - Ahead of every verdict, as [`World::judged_history`] panics while it builds the history. Its
    ///   checks include a damage row between two reads of one tenure, or one behind a tenure's read where that
    ///   tenure never read an object an earlier event names ([`World::damage_outside_reads`]); a lie the world
    ///   still lists, or an armed lie that no activation checked spent ([`World::history`]); and, behind the
    ///   lies, a witness ([`Event::Untrusted`]) with no `Publish` of its object behind it, or with a second
    ///   witness ahead of that `Publish`.
    /// - Behind the client judgment and every group's verdict, each of which returns first where it fails: when
    ///   two groups' accounts of one activation name different tenures, as [`World::judged_history`] sums the
    ///   groups' accounts.
    /// - Behind the verdicts of the oracle and of the ownership monitor, when a noted load lacks what the legs
    ///   judge it by, with the sentence that names the lack ([`report_match::judge`]).
    /// - Once every verdict passes, and no earlier: when a tenure's guard is still armed, and when the guard
    ///   record holds a conflict or a skipped slot, which panics whether or not a guard is armed.
    fn judged(&self) -> Result<Vec<Preserved>, Verdict> {
        let total = self.judged_history()?;
        self.ownership()?;
        report_match::judge(&self.events, &self.loads)?;
        assert!(
            !write_guard::armed(),
            "a history is judged after its tenures end, when their guard records are in the world"
        );
        assert!(
            self.guarded.clean(),
            "a passing history records no write-guard conflict and skips no slot: {:?}",
            self.guarded
        );
        Ok(total)
    }

    /// The key groups of the whole-history judgment: the objects the world lists, in listed order, at most
    /// `MAX_KEYS` objects a group, and one group of no key for a world that lists no object.
    /// [`World::judged_history`] judges one history for each. The group of no key gives a world of no object its
    /// one history, of the rows that name no key: the activations, the drop rows, the refusal rows, the damage rows
    /// and the cut records. The retention rules that need no key are judged there.
    fn key_groups(&self) -> Vec<Vec<u8>> {
        let numbers: Vec<u8> = self.objects.iter().map(|object| object.n).collect();
        if numbers.is_empty() {
            return vec![Vec::new()];
        }
        numbers.chunks(MAX_KEYS).map(<[u8]>::to_vec).collect()
    }

    /// The history rows' verdict: the client acceptances over the whole history, then for each key group
    /// ([`World::key_groups`]) the verdict of [`preserved`] on the group's history. The checker judges every
    /// activation of that history, one that names no cut included. The positive-preservation judgment returns
    /// one account for each activation that names a cut, in activation order, and none for an activation that
    /// names no cut. A pass returns those accounts, each summed over the groups. A failing client judgment gives
    /// the verdict, then the first group's violation, then the first group's other failure.
    ///
    /// # Panics
    ///
    /// In the order the checks run. When an event other than a read names an object the world does not list, or a
    /// read of such an object found a label ([`World::only_missed_or_refused_reads_name_unlisted_objects`]); a
    /// read of an unlisted object that missed or was refused passes, and no key group's history holds its row.
    /// When a damage row breaks the premise of the grouped judgment ([`World::damage_outside_reads`]). When the
    /// world still lists a lie, or holds an armed lie that no activation checked spent ([`World::history`]). When
    /// two groups' accounts of one activation name different tenures ([`add_account`]).
    fn judged_history(&self) -> Result<Vec<Preserved>, Verdict> {
        self.only_missed_or_refused_reads_name_unlisted_objects();
        self.damage_outside_reads();
        check_clients(&self.history(None))?;
        let judged: Vec<_> = (self.key_groups().iter())
            .map(|group| self.judged_group(group))
            .collect();
        let violation = judged
            .iter()
            .find(|judged| matches!(judged, Err(Verdict::Violation(_))));
        if let Some(Err(verdict)) = violation.or_else(|| judged.iter().find(|j| j.is_err())) {
            return Err(*verdict);
        }
        let mut total: Vec<Preserved> = Vec::new();
        for accounts in judged.into_iter().flatten() {
            for (at, account) in accounts.into_iter().enumerate() {
                match total.get_mut(at) {
                    Some(sum) => add_account(sum, account),
                    None => total.push(account),
                }
            }
        }
        Ok(total)
    }
}

/// Adds `account`, one group's account of an activation, to `sum`, the account of the same activation over the
/// groups judged before it.
fn add_account(sum: &mut Preserved, account: Preserved) {
    let Preserved {
        tenure,
        members,
        served,
        served_bytes,
        excused,
        omitted,
        dropped,
    } = account;
    assert_eq!(sum.tenure, tenure, "one activation's accounts");
    sum.members += members;
    sum.served += served;
    sum.served_bytes += served_bytes;
    sum.excused.extend(excused);
    sum.omitted.extend(omitted);
    sum.dropped += dropped;
}

/// Whether disk candidate `candidate` is a read that meets device unit `unit`: the read of that one unit whole gives
/// true, and a write or a read that meets no byte of the unit gives false. The candidate of a pending command, one of
/// `Stage::Execute` or of `Stage::Post`, ends in its operation, 0 for a read, its length in 512-byte sectors and its
/// first unit. That of a posted completion, of `Stage::Admit`, holds no range and gives false.
///
/// # Panics
///
/// When a read meets `unit` and is other than the read of that one unit whole: it starts at an earlier unit, or it is
/// shorter or longer than one unit. A history faults the read of one whole unit.
fn reads_unit(candidate: &crate::sim::choice::Candidate, unit: u32) -> bool {
    let [.., op, long, short, high, mid, low] = candidate.0;
    let first = u32::from_be_bytes([0, high, mid, low]);
    let sectors = u32::from(u16::from_be_bytes([long, short]));
    let per_unit = (IO_UNIT / 512) as u32;
    let meets = op == 0 && (first..first + sectors.div_ceil(per_unit)).contains(&unit);
    assert!(
        !meets || (first, sectors) == (unit, per_unit),
        "the faulted read of unit {unit} starts at the unit and is one unit long: it starts at unit {first} and \
         is {sectors} sectors long"
    );
    meets
}

/// `checked_unit` returns the payload offset and the CRC32C of chunk 0 that the header records, using a one-unit chunk
/// length.
///
/// # Panics
///
/// When `claim_header` rejects the header.
fn checked_unit(unit: u32, bytes: &[u8]) -> (usize, u32) {
    let config = RecordConfig {
        chunk_len: IO_UNIT as u32,
    }
    .validate()
    .expect("one unit is a valid chunk length");
    let claimed = claim_header(Crc32c::detect(), &config, bytes)
        .unwrap_or_else(|mismatch| panic!("unit {unit}'s header fails: {mismatch:?}"));
    (claimed.layout.header_bytes(), claimed.verified.chunk_crc(0))
}

/// The payload byte at which the counted rows of a checkpoint data unit start, behind the unit's row count.
const ROWS_AT: usize = 8;

/// `row_openings` returns the payload offsets of the counted rows whose key field holds `key`. The first `filled`
/// rows of a checkpoint data unit are counted; they start at payload byte [`ROWS_AT`], each `ENTRY_BYTES` long with
/// its key field in its first 32 bytes, and a row counts only when its key field lies inside `payload`.
fn row_openings(payload: &[u8], filled: usize, key: &[u8; 32]) -> Vec<usize> {
    (0..filled)
        .map(|row| ROWS_AT + row * ENTRY_BYTES)
        .filter(|&at| payload.get(at..at + key.len()) == Some(&key[..]))
        .collect()
}
/// `hold_replies` treats each client-bound datagram as one frame. It returns every frame's kind and wire request
/// id in queue order, and the bytes of the datagrams `held` selects, which it removes from the link.
fn hold_replies(
    serving: &Serving<'_>,
    mut held: impl FnMut(super::frame::Kind, u64) -> bool,
) -> (Vec<(super::frame::Kind, u64)>, Vec<Vec<u8>>) {
    let crc = crate::storage::Crc32c::detect();
    let (mut queued, mut taken) = (Vec::new(), Vec::new());
    serving.net.borrow_mut().retain(0, |datagram| {
        let frame = super::frame::parse(crc, datagram, false).expect("one frame a datagram");
        let header = frame.header();
        queued.push((header.kind, header.request));
        let hold = held(header.kind, header.request);
        if hold {
            taken.push(datagram.to_vec());
        }
        !hold
    });
    (queued, taken)
}

/// A read of object `n` by `tenure` that missed.
fn missed(n: u8, tenure: Tenure) -> Event {
    Event::Read {
        n,
        tenure,
        high_water: Some(tenure),
        answer: Answer::Missing,
    }
}

/// The grouped judgment's premise passes a tenure that read every object before a damage row.
#[test]
fn a_tenure_that_read_every_object_before_a_damage_row_passes_the_premise() {
    let mut world = World::new(4, false);
    let tenure = Tenure { g: 3, a: 10 };
    (world.events).extend((1..=4).map(|n| missed(n, tenure)));
    world.events.push(Event::Damaged { unit: 7 });
    world.damage_outside_reads();
}

/// The row of a tenure's acknowledgment ([`NO_OBJECT`]) is evidence that the tenure served and no member of a sweep:
/// a tenure that acknowledged an INVALIDATE and read every object passes the premise at a later damage row. A premise
/// that takes the row's number for an object refuses this history, since the tenure never read object 0.
#[test]
fn the_row_of_an_acknowledgment_is_no_object_that_a_tenure_must_read_before_a_damage_row() {
    let mut world = World::new(4, false);
    let tenure = Tenure { g: 3, a: 10 };
    world.note_acknowledged(tenure, &[([0xEE; 32], interval())]);
    (world.events).extend((1..=4).map(|n| missed(n, tenure)));
    world.events.push(Event::Damaged { unit: 7 });
    world.damage_outside_reads();
}

/// The crash's join takes a fill's label and version from the fill's own publication, and an earlier capture of the
/// object does not stand for the fill. Object 1 is seeded and captured at version 0. C acknowledges an INVALIDATE of
/// its key, publishes a later label of it at version 1 through its journal, and crashes under the seeded cut. The
/// join captures the later label, so D owes it: D's restore and hit of it pass with one member, and D's miss fails
/// as a loss. A join that asks only whether the cut holds a capture of the object finds the seeded one and writes
/// nothing, and D's loss of the later label passes with no member.
#[test]
fn a_crash_joins_a_fill_of_a_later_label_beside_the_seeded_capture_of_its_object() {
    let (c, d) = (Tenure { g: 3, a: 10 }, Tenure { g: 3, a: 12 });
    let (later, unit) = (Label(101), 777);
    let judged = |restored: bool| {
        let mut world = World::new(4, false);
        let cut = Some(CUT);
        world.events.push(Event::Activate { tenure: c, cut });
        let tenure = Some(c);
        world.events.push(Event::Invalidate { n: 1, tenure });
        let label = later;
        world.events.push(Event::Publish {
            n: 1,
            label,
            tenure,
        });
        let fill = Journaled {
            tenure: c,
            n: 1,
            label,
            version: 1,
            start: 0,
            lsn: 0,
            unit,
            held: true,
        };
        world.join_durable(&[fill], 1);
        world.events.push(Event::Activate { tenure: d, cut });
        if !restored {
            world.events.push(missed(1, d));
            return world.judged_group(&[1]);
        }
        world.events.push(Event::Restore {
            n: 1,
            label,
            tenure: d,
            cut: CUT,
        });
        world.events.push(Event::Read {
            n: 1,
            tenure: d,
            high_water: Some(d),
            answer: Answer::Hit(label, content(1, label)),
        });
        world.judged_group(&[1])
    };
    let accounts = judged(true).unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [_, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    assert_eq!((successor.members, successor.served), (1, 1));
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(judged(false)), (Obligation::Restart, lost));
}

/// Of two fills of one object by one tenure the crash joins the last. C publishes object 9 under its first label and
/// then under a later label, both through its journal, and crashes. With both records below the durable prefix the
/// later fill replaced the entry of the first, the replay leaves the first out, and the join writes one capture, of
/// the later label: D's restore and hit of it pass with one member served. A join that captures both fills leaves D
/// owing the first label, which no replay restores, and that history fails as a loss. With the later record above
/// the prefix it replaces nothing that a load sees, and the first label joins.
#[test]
fn a_crash_joins_the_last_of_two_fills_of_one_object_below_the_durable_prefix() {
    let (c, d) = (Tenure { g: 3, a: 10 }, Tenure { g: 3, a: 12 });
    let (n, later) = (9, Label(109));
    let unit = crate::storage::warm_sim::block_unit(0) - 1;
    let crashed = |durable: u64| {
        let mut world = World::new(4, false);
        world.objects.push(Object {
            n,
            units: None,
            later: None,
        });
        let (cut, tenure) = (Some(CUT), Some(c));
        world.events.push(Event::Activate { tenure: c, cut });
        let fills = [(first(n), 0), (later, 1)].map(|(label, lsn)| {
            world.events.push(Event::Publish { n, label, tenure });
            Journaled {
                tenure: c,
                n,
                label,
                version: lsn,
                start: 0,
                lsn,
                unit,
                held: true,
            }
        });
        let before = world.events.len();
        world.join_durable(&fills, durable);
        let captured = |event: &Event| match event {
            Event::Captured { label, .. } => Some(*label),
            _ => None,
        };
        let joined: Vec<Label> = world.events[before..].iter().filter_map(captured).collect();
        (world, joined)
    };
    let (mut world, joined) = crashed(2);
    assert_eq!(joined, [later]);
    let cut = Some(CUT);
    world.events.push(Event::Activate { tenure: d, cut });
    world.events.push(Event::Restore {
        n,
        label: later,
        tenure: d,
        cut: CUT,
    });
    world.events.push(Event::Read {
        n,
        tenure: d,
        high_water: Some(d),
        answer: Answer::Hit(later, content(n, later)),
    });
    let accounts = world.judged_group(&[n]);
    let accounts = accounts.unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let [_, successor] = accounts.as_slice() else {
        panic!("one account for C and one for D: {accounts:?}");
    };
    assert_eq!((successor.members, successor.served), (1, 1));
    assert_eq!(crashed(1).1, [first(n)]);
}

/// A damage row holds the crash's join back only where it can keep the replay from the fill. C publishes object 9
/// through its journal and crashes with the fill below the durable prefix, behind one damage row. Behind damage on a
/// unit of no journal block the fill joins, so D's miss of it fails as a loss. Behind damage on a journal block, and
/// behind the loss of the whole volume, it does not join. A join that any damage row holds back writes nothing in
/// the first history, and D's loss of the fill passes with no member.
#[test]
fn a_crash_joins_a_fill_behind_damage_that_its_replay_does_not_meet() {
    use crate::storage::warm_sim::block_unit;
    let (c, d) = (Tenure { g: 3, a: 10 }, Tenure { g: 3, a: 12 });
    let journal = block_unit(0);
    let (n, unit, elsewhere) = (9, journal - 1, journal - 2);
    let crashed = |damage: Event| {
        let mut world = World::new(4, false);
        let seeded = |at: u32| {
            let on = |(row, payload): (u32, u32)| row == at || payload == at;
            world
                .objects
                .iter()
                .any(|object| object.units.is_some_and(on))
        };
        assert!(
            !seeded(unit) && !seeded(elsewhere),
            "premise: the two units below the journal hold no seeded entry"
        );
        world.objects.push(Object {
            n,
            units: None,
            later: None,
        });
        let (cut, label) = (Some(CUT), first(n));
        world.events.push(Event::Activate { tenure: c, cut });
        world.events.push(Event::Publish {
            n,
            label,
            tenure: Some(c),
        });
        world.events.push(damage);
        let fill = Journaled {
            tenure: c,
            n,
            label,
            version: 0,
            start: 0,
            lsn: 0,
            unit,
            held: true,
        };
        let before = world.events.len();
        world.join_durable(&[fill], 1);
        let joined = world.events.len() - before;
        world.events.push(Event::Activate { tenure: d, cut });
        world.events.push(missed(n, d));
        (joined, world.judged_group(&[n]))
    };
    let (joined, judged) = crashed(Event::Damaged { unit: elsewhere });
    let lost = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(joined, 1);
    assert_eq!(violated(judged), (Obligation::Restart, lost));
    let on_the_journal = Event::Damaged { unit: journal };
    for damage in [on_the_journal, Event::VolumeLost] {
        assert_eq!(crashed(damage).0, 0);
    }
}

/// Object 0 names no object: its number is the row's of a tenure's acknowledgment ([`NO_OBJECT`]), which the oracle
/// reads as an INVALIDATE of key 0. C publishes an object 0, the cut captures it, and C acknowledges an INVALIDATE of
/// some other key. The row of that acknowledgment then stands as an INVALIDATE of object 0's own key, and D's loss
/// of object 0 passes as the omission of an invalidated member. A world that lists object 0 is refused.
#[test]
#[should_panic(expected = "the world lists object 0")]
fn a_history_of_a_world_that_lists_object_0_is_refused() {
    let (c, d) = (Tenure { g: 3, a: 10 }, Tenure { g: 3, a: 12 });
    let mut world = World::new(4, false);
    let (n, cut) = (NO_OBJECT, Some(CUT));
    world.objects.push(Object {
        n,
        units: None,
        later: None,
    });
    world.events.push(Event::Activate { tenure: c, cut });
    world.events.push(Event::Publish {
        n,
        label: first(n),
        tenure: Some(c),
    });
    world.join_unit(n, crate::storage::warm_sim::block_unit(0) - 1, CUT);
    world.note_acknowledged(c, &[([0xEE; 32], interval())]);
    world.events.push(Event::Activate { tenure: d, cut });
    world.events.push(missed(n, d));
    let _ = world.judged_group(&[n]);
}

/// The publication boundary refuses object 0 as well: a tenure's fill of it stops the history where it is published.
#[test]
#[should_panic(expected = "object 0 names no object")]
fn a_fill_of_object_0_is_refused_at_its_publication() {
    let mut world = World::new(4, false);
    serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        assert!(
            serving.open_suffix(&world.records),
            "premise: C's suffix opens"
        );
        serving.fill(world, NO_OBJECT);
    });
}

/// The grouped judgment's premise refuses a tenure that reads one object and then meets a damage row: the objects it
/// never read take their damage bound from that read in the whole history and from no read in their own group.
#[test]
#[should_panic(expected = "read before the damage on unit 7 and never read object")]
fn a_tenure_that_reads_before_a_damage_row_has_read_every_object() {
    let mut world = World::new(4, false);
    world.events.push(missed(1, Tenure { g: 3, a: 10 }));
    world.events.push(Event::Damaged { unit: 7 });
    world.damage_outside_reads();
}

/// The premise holds a whole-volume damage row to the same rule: a tenure that read one object before the row
/// and never read the others is refused.
#[test]
#[should_panic(expected = "read before the damage on the whole volume and never read object")]
fn a_tenure_that_reads_before_a_volume_loss_row_has_read_every_object() {
    let mut world = World::new(4, false);
    world.events.push(missed(1, Tenure { g: 3, a: 10 }));
    world.events.push(Event::VolumeLost);
    world.damage_outside_reads();
}

/// A whole-volume damage row between two reads of one tenure is refused.
#[test]
#[should_panic(expected = "damage on the whole volume lies between two reads of one tenure")]
fn a_volume_loss_row_between_two_reads_of_one_tenure_is_refused() {
    let mut world = World::new(4, false);
    let tenure = Tenure { g: 3, a: 10 };
    (world.events).extend((1..=4).map(|n| missed(n, tenure)));
    world.events.push(Event::VolumeLost);
    world.events.push(missed(1, tenure));
    world.damage_outside_reads();
}

#[test]
#[should_panic(expected = "read before the damage on unit 7 and never read object 1")]
fn a_get_its_client_ended_with_no_reply_is_no_read_before_a_damage_row() {
    let mut world = World::new(4, false);
    let tenure = Tenure { g: 3, a: 10 };
    (world.events).extend((2..=4).map(|n| missed(n, tenure)));
    world.events.push(Event::Read {
        n: 1,
        tenure,
        high_water: Some(tenure),
        answer: Answer::Unanswered(Decider::Wait),
    });
    world.events.push(Event::Damaged { unit: 7 });
    world.damage_outside_reads();
}

fn answers_behind_damage() -> [(Answer, bool); 8] {
    let (label, whole) = (first(1), content(1, first(1)));
    [
        (Answer::Hit(label, whole.clone()), true),
        (Answer::Unreadable(label), true),
        (Answer::Cut(label, Vec::new()), true),
        (Answer::Failed(label, whole), true),
        (Answer::Missing, true),
        (Answer::Refused, true),
        (Answer::Receipt, false),
        (Answer::Unanswered(Decider::Wait), false),
    ]
}

#[test]
fn a_receipt_or_an_unanswered_get_behind_a_damage_row_is_no_second_read_and_an_answer_is() {
    let tenure = Tenure { g: 3, a: 10 };
    let between = "damage on unit 7 lies between two reads of one tenure";
    for (kind, (answer, reads)) in answers_behind_damage().into_iter().enumerate() {
        let mut world = World::new(4, false);
        (world.events).extend((1..=4).map(|n| missed(n, tenure)));
        world.events.push(Event::Damaged { unit: 7 });
        world.events.push(Event::Read {
            n: 1,
            tenure,
            high_water: Some(tenure),
            answer,
        });
        let premise = std::panic::AssertUnwindSafe(|| world.damage_outside_reads());
        let judged = std::panic::catch_unwind(premise);
        match reads {
            true => {
                let refusal = judged.expect_err("an answer behind the damage row is a second read");
                let said = refusal.downcast_ref::<String>().map(String::as_str);
                assert_eq!(said, Some(between), "answer {kind}");
            }
            false => assert!(judged.is_ok(), "answer {kind}: the premise passes"),
        }
    }
}

fn record_of(n: u8, tenure: Tenure, bytes: Vec<u8>) -> GetRecord {
    GetRecord {
        id: RequestId::from_wire(1),
        n,
        labels: vec![first(n)],
        tenure,
        bytes,
        admitted: 0,
        polls: 0,
        surfaced: None,
        ended: None,
    }
}

#[test]
fn an_unanswered_get_of_an_unlisted_object_asks_no_read_ahead_of_a_damage_row() {
    let mut world = World::new(4, false);
    let tenure = Tenure { g: 3, a: 10 };
    (world.events).extend((1..=4).map(|n| missed(n, tenure)));
    let timed_out = GetEnd {
        outcome: Fetched::Failed(Status::TimedOut),
        decided_by: Decider::Wait,
        sent: true,
    };
    record_of(200, tenure, Vec::new()).end(&mut world.events, Some(tenure), timed_out);
    let unanswered = matches!(
        world.events.last(),
        Some(Event::Read {
            n: 200,
            answer: Answer::Unanswered(Decider::Wait),
            ..
        })
    );
    assert!(unanswered, "premise: the GET joins as no reply");
    world.events.push(Event::Damaged { unit: 7 });
    world.damage_outside_reads();
    world.events.push(Event::Publish {
        n: 200,
        label: first(200),
        tenure: Some(Tenure { g: 3, a: 12 }),
    });
    world.objects.push(Object {
        n: 200,
        units: None,
        later: None,
    });
    world.damage_outside_reads();
}

#[test]
fn a_get_that_ended_with_no_byte_behind_an_admitted_frame_keeps_that_its_owner_found_the_object() {
    let tenure = Tenure { g: 3, a: 10 };
    let cancelled = GetEnd {
        outcome: Fetched::Failed(Status::Cancelled),
        decided_by: Decider::Cancel,
        sent: true,
    };
    for admitted in [false, true] {
        let mut world = World::new(1, false);
        let cut = Some(CUT);
        world.events.push(Event::Activate { tenure, cut });
        for n in [1, 200] {
            let mut get = record_of(n, tenure, Vec::new());
            if admitted {
                get.take(&mut world.events, Some(tenure));
            }
            get.end(&mut world.events, Some(tenure), cancelled);
        }
        world.events.push(Event::Dropped {
            tenure,
            cut: CUT,
            cause: LoadCause::Saved,
        });
        assert_eq!(
            world.used_drops(),
            [admitted],
            "admitted {admitted}: the tenure used its cut where an owner of it found an object"
        );
        match admitted {
            true => assert_eq!(
                unlisted_rows(&world),
                "a hit that was served no byte of object 200"
            ),
            false => world.only_missed_or_refused_reads_name_unlisted_objects(),
        }
    }
}

/// `tenure` activates the seeded cut of `world` and drops it behind a refused read of object `refused`.
fn drop_behind_a_refused_read(world: &mut World, tenure: Tenure, refused: u8) {
    let cut = Some(CUT);
    world.events.push(Event::Activate { tenure, cut });
    world.events.push(Event::Read {
        n: refused,
        tenure,
        high_water: Some(tenure),
        answer: Answer::Refused,
    });
    world.events.push(Event::Dropped {
        tenure,
        cut: CUT,
        cause: LoadCause::Saved,
    });
}

/// The rows of unlisted objects that the whole-history judgment refuses `world` for, as its refusal lists them.
///
/// # Panics
///
/// When the judgment returns, and when it panics with another message than that refusal.
fn unlisted_rows(world: &World) -> String {
    let message = refusal(|| {
        let _ = world.judged_history();
    });
    let opening = "the history names objects the world does not list, which no key group holds: ";
    let rows = message.strip_prefix(opening);
    rows.unwrap_or_else(|| panic!("another refusal: {message}"))
        .to_owned()
}

/// The whole-history judgment refuses a history in which an event other than a read names an object the world does
/// not list. The world lists object 1 alone; the history publishes object 200, the seeded cut captures it ahead of
/// the activation, and the activating tenure drops the cut behind a refused read of object 1. The whole history
/// holds two keys, so [`preserved`] judges it as it stands and reads both entries dropped, where the one key group
/// reads one: a sum over the key groups would leave the entry of object 200 out. The refusal names the
/// publication and the capture, and the panic the case takes as the refusal is that of the judgment's one call.
#[test]
fn a_whole_history_that_names_an_unlisted_object_is_refused() {
    let mut world = World::new(1, false);
    let (n, label) = (200, first(200));
    world.events.push(Event::Publish {
        n,
        label,
        tenure: None,
    });
    let (row, payload) = world.units(1);
    let units = (row + 64, payload + 64);
    world.events.push(Event::Captured {
        n,
        label,
        units,
        cut: CUT,
        version: 0,
    });
    drop_behind_a_refused_read(&mut world, Tenure { g: 3, a: 10 }, 1);
    assert_eq!(world.key_groups(), [[1]]);
    let whole = account(preserved(&world.history(None)));
    let listed = account(world.judged_group(&[1]));
    assert_eq!((whole.dropped, listed.dropped), (2, 1));
    assert_eq!(
        unlisted_rows(&world),
        "a publication of object 200, a capture of object 200"
    );
}

/// The rule the oracle fails a hit of a label by that no publication of the judged history names.
const UNPUBLISHED_HIT: &str = "a hit of a version no linearized fill published";

/// The whole-history judgment refuses a history in which a read that was served bytes names an object the world
/// does not list: no key group judges the bytes. The world lists object 1 alone. Its first tenure drops the seeded
/// cut behind a refused read of object 1, and a second tenure starts cold and reads object 200 whole. [`preserved`]
/// fails the whole history by the hit, whose label no publication names, and passes the one key group, whose
/// history lacks the read.
#[test]
fn a_whole_history_with_a_served_read_of_an_unlisted_object_is_refused() {
    let mut world = World::new(1, false);
    drop_behind_a_refused_read(&mut world, Tenure { g: 3, a: 10 }, 1);
    let (n, label) = (200, first(200));
    read_cold(&mut world, n, Answer::Hit(label, content(n, label)));
    let whole = violated(preserved(&world.history(None)));
    assert_eq!(whole, (Obligation::History, UNPUBLISHED_HIT));
    assert_eq!(account(world.judged_group(&[1])).dropped, 1);
    assert_eq!(
        unlisted_rows(&world),
        "a read that was served bytes of object 200"
    );
}

/// A tenure behind the seeded cut's tenures activates from no cut in `world` and reads object `n` with `answer`.
fn read_cold(world: &mut World, n: u8, answer: Answer) {
    let tenure = Tenure { g: 3, a: 12 };
    world.events.push(Event::Activate { tenure, cut: None });
    world.events.push(Event::Read {
        n,
        tenure,
        high_water: Some(tenure),
        answer,
    });
}

/// The whole-history judgment refuses a read of an unlisted object that found a label and was served no byte: a
/// read whose header check failed, a complete read of no byte and a read cut short before its first byte. The
/// history records each as a hit of the label, so [`preserved`] fails the whole history by the hit, whose label
/// no publication names, while the one key group, whose history lacks the read, passes with its dropped entry.
#[test]
fn a_whole_history_with_a_hit_of_an_unlisted_object_that_was_served_no_byte_is_refused() {
    let (n, label) = (200, first(200));
    let answers = [
        Answer::Unreadable(label),
        Answer::Hit(label, Vec::new()),
        Answer::Cut(label, Vec::new()),
    ];
    for (at, answer) in answers.into_iter().enumerate() {
        let mut world = World::new(1, false);
        drop_behind_a_refused_read(&mut world, Tenure { g: 3, a: 10 }, 1);
        read_cold(&mut world, n, answer);
        let whole = violated(preserved(&world.history(None)));
        assert_eq!(whole, (Obligation::History, UNPUBLISHED_HIT), "answer {at}");
        assert_eq!(account(world.judged_group(&[1])).dropped, 1, "answer {at}");
        assert_eq!(
            unlisted_rows(&world),
            "a hit that was served no byte of object 200",
            "answer {at}"
        );
    }
}

/// The whole-history judgment refuses each kind of row that names an unlisted object, and its refusal names the
/// row's kind and the object's number: a publication, an invalidation, an unanswered one, an eviction, a restore,
/// and a read cut short behind a prefix of the content. Each row stands alone in a world of its own that lists
/// object 1.
#[test]
fn a_whole_history_is_refused_for_each_kind_of_row_that_names_an_unlisted_object() {
    let tenure = Tenure { g: 3, a: 10 };
    let prefix = content(205, first(205))[..8].to_vec();
    let rows = [
        (
            Event::Publish {
                n: 201,
                label: first(201),
                tenure: None,
            },
            "a publication of object 201",
        ),
        (
            Event::Invalidate {
                n: 202,
                tenure: None,
            },
            "an invalidation of object 202",
        ),
        (
            Event::Unanswered {
                n: 206,
                label: first(206),
                tenure,
                left: None,
            },
            "an unanswered invalidation of object 206",
        ),
        (
            Event::Evict {
                n: 203,
                label: first(203),
                durable: true,
            },
            "an eviction of object 203",
        ),
        (
            Event::Restore {
                n: 204,
                label: first(204),
                tenure,
                cut: CUT,
            },
            "a restore of object 204",
        ),
        (
            Event::Read {
                n: 205,
                tenure,
                high_water: Some(tenure),
                answer: Answer::Cut(first(205), prefix),
            },
            "a read that was served bytes of object 205",
        ),
    ];
    for (row, named) in rows {
        let mut world = World::new(1, false);
        world.events.push(row);
        assert_eq!(unlisted_rows(&world), named);
    }
}

/// A refused read of an unlisted object passes the premise of the whole-history judgment. No key group's history
/// holds its row, and the client judgment over the whole history reads it. The world lists objects 1 and 2, one
/// key group, and the activating tenure drops the seeded cut behind a refused read of object 200. The whole
/// history holds the read's row and with it three keys, one more than the oracle judges in a history, so
/// [`preserved`] refuses it for its keys; the group's history lacks the row and passes with 0 members and 2
/// dropped, which the judgment returns. A second refused read of object 200, which records no high-water where
/// the first recorded its tenure, leaves the group's account as it was and fails the whole-history judgment by
/// the client's high-water rule.
#[test]
fn a_read_of_an_unlisted_object_that_was_served_nothing_is_judged_by_no_key_group() {
    let mut world = World::new(2, false);
    let tenure = Tenure { g: 3, a: 10 };
    drop_behind_a_refused_read(&mut world, tenure, 200);
    assert_eq!(world.key_groups(), [[1, 2]]);
    let rows_of_the_read = |history: crate::oracle::History| {
        let rows = history.rows().iter();
        rows.filter(|row| row.key() == Some(KeyId(200))).count()
    };
    assert_eq!(rows_of_the_read(world.history(None)), 1);
    assert_eq!(rows_of_the_read(world.history(Some(&[1, 2]))), 0);
    let keys = Inconclusive::DomainBound {
        dimension: "keys",
        limit: MAX_KEYS,
        observed: 3,
    };
    assert_eq!(
        preserved(&world.history(None)),
        Err(Verdict::Inconclusive(keys))
    );
    let figures = |account: Preserved| (account.members, account.served, account.dropped);
    let summed = figures(account(world.judged_history()));
    assert_eq!(summed, (0, 0, 2));
    assert_eq!(summed, figures(account(world.judged_group(&[1, 2]))));
    world.events.push(Event::Read {
        n: 200,
        tenure,
        high_water: None,
        answer: Answer::Refused,
    });
    assert_eq!(summed, figures(account(world.judged_group(&[1, 2]))));
    let fell = "a client's recorded high-water fell";
    assert_eq!(
        violated(world.judged_history()),
        (Obligation::History, fell)
    );
}

/// The whole-history judgment judges the keys of a key group together, in one history, and not one key at a time.
/// The world lists objects 1 and 2, one key group. The seeded cut captures each object 64 times, and the
/// activating tenure drops the cut behind a refused read of object 1. The history of either object alone fits the
/// oracle's bound on the rows of a history and reads 1 dropped, the object's one entry however many capture rows
/// name it. The history of the two together passes that bound, so [`preserved`] refuses it for its rows, and the
/// whole-history judgment returns that refusal. A judgment of one key at a time would return the two accounts
/// summed, 2 dropped.
#[test]
fn the_whole_history_judgment_judges_the_keys_of_a_group_in_one_history() {
    let mut world = World::new(2, false);
    for n in [1, 2] {
        let units = world.units(n);
        for _ in 1..64 {
            world.events.push(Event::Captured {
                n,
                label: first(n),
                units,
                cut: CUT,
                version: 0,
            });
        }
    }
    drop_behind_a_refused_read(&mut world, Tenure { g: 3, a: 10 }, 1);
    assert_eq!(world.key_groups(), [[1, 2]]);
    let together = world.judged_group(&[1, 2]);
    let Err(Verdict::Inconclusive(Inconclusive::HistoryBound { limit, rows })) = together else {
        panic!("the two keys together: {together:?}");
    };
    assert_eq!(rows, world.history(Some(&[1, 2])).rows().len());
    for n in [1, 2] {
        let alone = world.history(Some(&[n])).rows().len();
        assert!(alone <= limit && limit < rows, "object {n}: {alone} rows");
        let single = account(world.judged_group(&[n]));
        assert_eq!((single.members, single.dropped), (0, 1), "object {n}");
    }
    assert_eq!(world.judged_history(), together);
}

/// A world that lists no object is judged in one key group of no key, whose history holds the rows that name no
/// key, so a retention rule that needs no key is judged. The world's seeded cut is recorded and captured nothing.
/// Its first tenure activates the cut and drops it. Where the second tenure starts cold, the history passes and
/// the first activation's account reads no member and no dropped entry. Where the second tenure activates the
/// dropped cut again, the oracle fails the whole history by the activation of a cut no capture recorded, and the
/// whole-history judgment returns that failure.
#[test]
fn a_world_of_no_object_is_judged_in_one_key_group_of_no_key() {
    let retired = "host loss activated a cut no capture recorded";
    let dropping = Tenure { g: 3, a: 10 };
    for again in [Some(CUT), None] {
        let mut world = World::new(1, false);
        world.objects.clear();
        world.events.retain(|event| event.object().is_none());
        let cut = Some(CUT);
        let tenure = dropping;
        world.events.push(Event::Activate { tenure, cut });
        world.events.push(Event::Dropped {
            tenure,
            cut: CUT,
            cause: LoadCause::Saved,
        });
        let (tenure, cut) = (Tenure { g: 3, a: 12 }, again);
        world.events.push(Event::Activate { tenure, cut });
        let whole = preserved(&world.history(None));
        let judged = world.judged_history();
        if again.is_some() {
            assert_eq!(violated(whole), (Obligation::Restart, retired));
            assert_eq!(violated(judged), (Obligation::Restart, retired));
        } else {
            let kept = account(judged);
            assert_eq!((kept.tenure, kept.members, kept.dropped), (dropping, 0, 0));
            assert_eq!(kept, account(whole));
        }
        assert_eq!(world.key_groups(), vec![Vec::<u8>::new()]);
    }
}

/// A published cut is judged against its tenure's entries at each point its pass can have walked
/// ([`Members::walked`]), on a tenure that activates with objects 1 and 2 and publishes a FILL of object 3. A cut
/// observed before any look after the FILL can have walked on either side of it, so a cut of the two objects and
/// a cut of the three both pass. Once the World has looked after the FILL and observed a cut, the next cut's
/// pass walked the three objects: a cut that leaves object 3 out fails, and so does a cut that holds an object
/// the tenure never held. A cut of no entry fails while the tenure holds an entry at every such point and
/// passes once holds have removed them all. A cut of a tenure that never activated fails.
#[test]
fn a_published_cut_is_judged_against_its_tenures_entries_at_each_point_its_pass_can_have_walked() {
    let tenure = Tenure { g: 3, a: 10 };
    let cut = |entries: &[u8]| entries.iter().copied().collect::<BTreeSet<u8>>();
    let filled = || {
        let mut members = Members::default();
        members.activated(tenure, cut(&[1, 2]));
        members.set(tenure, 3, true);
        members
    };
    for either_side in [cut(&[1, 2]), cut(&[1, 2, 3])] {
        assert!(filled().walked(tenure, &either_side), "{either_side:?}");
    }
    let observed = || {
        let mut members = filled();
        members.looked(tenure);
        assert!(members.walked(tenure, &cut(&[1, 2, 3])), "the first cut");
        members.looked(tenure);
        members
    };
    assert!(observed().walked(tenure, &cut(&[1, 2, 3])));
    assert!(
        !observed().walked(tenure, &cut(&[1, 2])),
        "a live entry left out"
    );
    assert!(
        !observed().walked(tenure, &cut(&[1, 2, 3, 4])),
        "an entry never held"
    );
    assert!(
        !observed().walked(tenure, &cut(&[])),
        "no entry, with three live"
    );
    let mut emptied = observed();
    for n in 1..=3 {
        emptied.set(tenure, n, false);
    }
    assert!(
        emptied.walked(tenure, &cut(&[])),
        "no entry, with none live"
    );
    let other = Tenure { g: 3, a: 12 };
    assert!(
        !observed().walked(other, &cut(&[])),
        "a tenure that never activated"
    );
}

/// How a successor's attach finds its entries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The warm source the takeover named.
    Named,
    /// No source: the attach starts cold.
    Cold,
}

/// The production serving duties a fleet tenure runs after each owner poll of a fleet round, over an inline store
/// lane whose client reaches the store through its own fault actor, inside its holder host's outages.
type FleetDuties<'w> = crate::host::Duties<
    'w,
    fleet::HostOut<crate::storage::store::sim::Faulted<fleet::DutyCounted>>,
    crate::storage::store::sim::MemLog,
    TestPlatform,
>;

const SUFFIX_STEP: u64 = 6;

/// The suffix bounds of a tenure's suffix open: the World's own (`Serving::open_suffix`) and a fleet tenure's serving
/// duties take the same bounds.
fn suffix_bounds() -> crate::storage::checkpoint::SuffixBounds {
    crate::storage::checkpoint::SuffixBounds {
        limits: crate::storage::checkpoint::SuffixLimits {
            flush_ns: 1,
            queue_blocks: 8,
            oldest_ns: 1 << 40,
            uncertified: 16,
            rest_ns: 50_000_000,
        },
        step: SUFFIX_STEP,
        margin: 5,
    }
}

/// The production serving duties of `host`'s single-shard tenure `serving`: an inline store lane over `client` and
/// the tenure's storage, no attachment listing, the world's suffix bounds ([`suffix_bounds`]), `periods`, and the
/// capture `policy` under an unlimited capture budget.
///
/// # Panics
///
/// When the duties refuse the capture policy.
fn capturing_duties<'w, S: Store>(
    serving: &Serving<'w>,
    host: Host,
    client: StoreClient<S, crate::storage::store::sim::MemLog>,
    (periods, policy): (crate::host::duties::Periods, crate::storage::CapturePolicy),
) -> crate::host::Duties<'w, S, crate::storage::store::sim::MemLog, TestPlatform> {
    let duties = crate::host::Duties::new(
        (
            &crate::host::HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        crate::host::Lane::inline(client, serving.storage),
        crate::host::duties::tests::records_for(host),
        None,
        suffix_bounds(),
        periods,
    );
    let budget = crate::storage::EngineBudget::unlimited();
    let Ok(mut duties) = duties.capturing(policy, budget) else {
        panic!("the duties take the capture policy");
    };
    duties.margin_only = true;
    duties
}

type ExitSeen = (
    (u64, u64),
    bool,
    u64,
    Option<u64>,
    Option<crate::failover::serving::Cause>,
    bool,
);

/// One tenure serving: the owner over the taken volume, a client on one link to it, the device, and the shared
/// reservation with the tenure's pair.
struct Serving<'w> {
    owner: Owner<'w, 'w, 'w, TestPlatform, Reserving, Mux<'w>>,
    /// The tenure's serving duties, which a fleet tenure runs once `Live`; `None` in the single-shard histories.
    /// A single-shard history that runs duties builds them beside this value ([`capturing_duties`]) and turns them
    /// from its test.
    duties: Option<Box<FleetDuties<'w>>>,
    /// The exit the duties named. The duties then take no further turn, and their last observations stay for the
    /// owner's status.
    duty_exit: Option<crate::host::Exit>,
    /// What the shard's records showed in the turn whose duties named `duty_exit`: the `(g, 2 * attempts)` of the
    /// stored shard record, whether a pair other than the tenure's own held the shared reservation, and the stored
    /// shard record's store version. `None` for an exit no duties turn named.
    exit_seen: Option<ExitSeen>,
    flips: Vec<(Target, (u64, u64))>,
    /// Whether the duties named an exit of their own in the tenure's last serving turn, as they do for a
    /// store error that withdraws the client.
    duties_named: bool,
    /// The world's shard records, which `exit_seen` reads with no store request.
    records: Shared,
    client: Client<'w, LinkEnd<'w>>,
    net: Rc<RefCell<Net<'w>>>,
    control: SimControl,
    storage: &'w Storage<TestPlatform>,
    reservation: Rc<RefCell<Reservation>>,
    own: Pair,
    host: Host,
    volume: crate::failover::records::VolumeId,
    detaches: bool,
    shard: crate::net::ownership::Shard,
    turn: u64,
    tenure: Tenure,
    /// The response frames the client's shard route refused at receive, summed over the client's polls.
    /// `unrouted` is client-wide, so a refused frame of another GET or session also raises it.
    unrouted: u32,
    polls: u64,
    /// The commands the deposed tenure's device completes with Reservation Conflict.
    conflicted: Vec<CommandToken>,
    /// Whether a deposed tenure's waiting commands complete with Reservation Conflict; the no-fence control, the
    /// control of `deposed_commands`, the fleet world's stale-device-effect plant and its unfenced window step
    /// clear it.
    scripts_conflict: bool,
    /// The world's ownership-step list.
    steps: Rc<RefCell<Steps>>,
    /// Whether this tenure's `Withdrawn` step was emitted; the owner's authority report holds its current state.
    withdrawn: bool,
    /// The tenure's Report table, from which its device answers a Report.
    registry: Control,
    /// The Reports `registry` had logged when the tenure started serving.
    reports_from: usize,
    /// The true elapsed microseconds the tenure's serving clock reads through its strategy.
    now: Rc<Cell<u64>>,
    /// While the production bring-up (`host::serve::turn_up`) drives the owner, the tenure's `(g, owner, E)`; each
    /// owner turn is one `turn_up`, and the first turn that ends the bring-up sets `risen` and clears this.
    rising: Option<Target>,
    /// How the production bring-up ended: `Live` or its exit short of `Live`.
    risen: Option<crate::host::serve::Rising>,
    /// The checkpoint of the warm source the tenure's authority carried into its attach
    /// ([`Restarted::warm`](crate::failover::restart::Restarted::warm)): the checkpoint a warm load restores, read once
    /// before the attach takes the source. `None` for a tenure whose record named no checkpoint when its restart or
    /// takeover read it last, and for a tenure attached cold.
    restores: Option<NamedCheckpoint>,
    /// The journal that warm source carried beside the checkpoint: the cut and the suffixes of the shard record that
    /// the tenure's restart or takeover returned, from which it built the source. A cold attach reads no block of it.
    journal: (u64, Ancestry),
    /// The tenure's recovery line, once its first-safe-hit span has closed.
    recovery_line: Option<String>,
    /// The world's record of each tenure's entries, which an INVALIDATE's hold changes ([`hold`]).
    members: Rc<RefCell<Members>>,
    /// The world's record of when each checkpoint slot of the media last took new bytes ([`sample_units`]).
    landed: Rc<RefCell<Landed>>,
    /// The world's repairs as they stood when the tenure's bootstrap started ([`World::repairs`]), each ahead of
    /// every read of the tenure's load. [`activate`] notes the load with these and stops a tenure whose world
    /// gained a repair since: a landing made while the bootstrap is open, or behind its end and ahead of the
    /// activation, is not ordered against the load's read of the unit by any row.
    repairs: Vec<(u32, usize)>,
    /// The number of unit damage rows the world's history held when the tenure's bootstrap started. [`activate`]
    /// stops a tenure whose history gained one since.
    damaged: usize,
    /// The highest count of medium commands the tenure has read its device to have accepted over its life
    /// ([`accepted_by`]): the count where the tenure started and the count of each `Commands` step a turn of the
    /// tenure emitted since.
    accepted: u64,
    /// Whether a turn's `Commands` step read a lower count than `accepted` held then, as it does behind a rebase
    /// of the device ([`Serving::rebased`]).
    fell: bool,
    readings: Option<crate::storage::portable::scripted::ClockScript>,
    renewal: Option<crate::host::Renewal<'static>>,
}

fn format_fill(target: Target) -> [u8; 16] {
    let mut fill = [0; 16];
    fill[..8].copy_from_slice(&target.owner.get().to_le_bytes());
    fill[8..12].copy_from_slice(&(target.generation.get() as u32).to_le_bytes());
    fill[12..].copy_from_slice(&target.attempts.to_le_bytes());
    fill
}

impl<'w> Serving<'w> {
    /// The shard's records as they stand now, for `exit_seen`: the stored shard record's `(g, 2 * attempts)`, read with
    /// no store request, whether a pair other than the tenure's own holds the shared reservation, and the stored
    /// shard record's store version.
    fn records_seen(&self) -> ExitSeen {
        let store = self.records.0.borrow();
        let item = store.current(&crate::storage::store::Key::Shard(self.shard));
        let item = item.expect("the shard's record");
        let record = ShardRecord::decode(&item.value).expect("a stored shard record");
        let named = (record.generation.get(), u64::from(record.attempts) * 2);
        let reservation = self.reservation.borrow();
        let entries = reservation.entries.iter();
        let other = entries
            .into_iter()
            .any(|entry| entry.holder && entry.pair != self.own);
        let withdrawal = self.owner.authority_withdrawal();
        let conflict = withdrawal
            == Some(crate::failover::serving::Cause::Status(
                crate::failover::serving::Deposing::Conflict,
            ));
        let fenced = fenced_at(
            &self.records,
            self.tenure,
            &record,
            conflict.then_some(self.host),
        );
        let lapse = self.owner.lapse_verified() && !self.duties_named;
        (named, other, item.version.get(), fenced, withdrawal, lapse)
    }

    /// Whether a takeover's preempt removed the tenure's registration.
    fn deposed(&self) -> bool {
        deposed_in(&self.reservation, self.own)
    }

    /// The device's round ([`device_round`]), fenced once the tenure is `deposed` while `scripts_conflict` holds.
    fn device_round(&mut self, deposed: bool) {
        let fenced = self.fenced(deposed);
        device_round(&self.control, &mut self.conflicted, fenced);
    }

    fn fenced(&self, deposed: bool) -> bool {
        (deposed && self.scripts_conflict) || (self.detaches && self.detached())
    }

    fn detached(&self) -> bool {
        use crate::failover::records::VolumeRecord;
        let store = self.records.0.borrow();
        let item = store.current(&crate::storage::store::Key::Volume(self.volume));
        let held = item.and_then(|item| VolumeRecord::decode(&item.value).ok());
        held.is_some_and(|held| detached_in(&held, self.host))
    }

    fn fence(&mut self, fenced: bool) {
        (self.scripts_conflict, self.detaches) = (fenced, fenced);
    }

    /// The device's part of the owner's turn at the current time: once the tenure is deposed, its Report table
    /// first takes the shared reservation's registrants, so a Report the device answers from then on shows the
    /// successor holding; then the device's round. Returns whether the tenure is deposed.
    fn round_device(&mut self) -> bool {
        let deposed = self.deposed();
        // A tenure whose device answers Reports from the volume's shared table already reads its registrants.
        if deposed && !Rc::ptr_eq(&self.registry, &self.reservation) {
            let reservation = self.reservation.borrow();
            (self.registry.borrow_mut().entries).clone_from(&reservation.entries);
        }
        self.device_round(deposed);
        deposed
    }

    /// The owner's turn at the current time, behind the device's part of it ([`Serving::round_device`]).
    fn turn_owner(&mut self) {
        let deposed = self.round_device();
        match self.rising {
            Some(_) => {
                let gate = crate::host::HostGate::qualified();
                let now = self.time();
                let records = self.renewal.as_mut();
                let fill = format_fill(self.owner.tenure().target());
                let turn = || crate::host::serve::turn_up(&gate, &mut self.owner, records, || now);
                let (risen, _) = crate::entropy::syscall_tests::counted(fill, turn);
                if risen != crate::host::serve::Rising::Initializing {
                    (self.rising, self.risen, self.renewal) = (None, Some(risen), None);
                }
            }
            None => self.owner.poll(self.time()),
        }
        self.record_turn(deposed);
    }

    /// The link, the device's medium commands, the round counter and the true-time cell advance for `rounds` rounds
    /// between owner polls.
    fn pause(&mut self, rounds: u64) {
        for _ in 0..rounds {
            self.begin_round();
            self.device_round(self.deposed());
            self.turn += 1;
        }
    }

    /// The current round's time in microseconds.
    fn time(&self) -> u64 {
        self.turn * ROUND_US
    }

    /// The client's poll at the current round's time, which puts a started GET on the link.
    fn poll_client(&mut self) -> PollReport {
        let polled = self.client.poll(self.time());
        self.unrouted += polled.unrouted;
        self.polls += 1;
        polled
    }

    /// Starts a round: the true-time cell takes the round's time and the link advances. Returns the round's time in
    /// microseconds.
    fn begin_round(&mut self) -> u64 {
        let now = self.time();
        self.now.set(now);
        self.net.borrow_mut().advance(self.turn);
        now
    }

    /// Emits the turn's `Commands` step ([`commands_step`]) and holds its accepted count against the highest the
    /// tenure has read ([`Serving::rebased`]), then `Withdrawn` in the first turn whose authority report
    /// reads `Withdrawn`, unless a history emitted it already.
    fn record_turn(&mut self, deposed: bool) {
        let accepted = commands_step(&self.steps, &self.control, self.tenure, deposed);
        self.fell |= accepted < self.accepted;
        self.accepted = self.accepted.max(accepted);
        self.note_withdrawal();
        self.note_flip(self.owner.authority_report().flip);
    }

    fn note_flip(&mut self, flip: Option<Target>) {
        let named = self.flips.last().map(|(target, _)| *target);
        if let Some(target) = flip.filter(|of| named != Some(*of)) {
            self.flips.push((target, self.records_seen().0));
        }
    }

    /// Whether the device's count of accepted commands fell below a count the tenure read of it: in a turn's
    /// `Commands` step, or as the device reads now against the highest count the tenure has read. The count
    /// falls where the device was rebased (`SimControl::rebase`), which sets it to zero and empties the capture
    /// with it: the emptied capture then agrees with the device's own counts, and the tenure's count is the one
    /// the rebase does not reset. [`report_match::Load::noted`] takes the capture of such a device as not whole.
    /// A rebase behind which the device accepts, ahead of the tenure's next read of the count, as many commands
    /// as the tenure had read of it leaves no lower count to read.
    fn rebased(&self) -> bool {
        self.fell || accepted_by(&self.control) < self.accepted
    }

    /// Emits the tenure's `Withdrawn` step, once, when its authority report reads `Withdrawn`. Each owner turn calls
    /// it after the turn's `Commands` step, and a history calls it after a coverage call that withdrew the tenure
    /// between turns.
    fn note_withdrawal(&mut self) {
        let state = self.owner.authority_report().state;
        withdrawal_step(&self.steps, &mut self.withdrawn, self.tenure, state);
    }

    /// Emits a `Commands` step and then the tenure's `Withdrawn` step when its authority reads `Withdrawn` and no
    /// `Withdrawn` step was emitted yet: a withdrawal after the turn's `Commands` step, such as one the serving duties
    /// made. The ownership monitor then holds the accepted count at the withdrawal, before the device's next round.
    fn note_late_withdrawal(&mut self) {
        let state = self.owner.authority_report().state;
        if !self.withdrawn && state == crate::failover::serving::State::Withdrawn {
            self.record_turn(self.deposed());
        }
    }

    /// One round without the client: the link, the device, the owner.
    fn step_without_client(&mut self) {
        self.begin_round();
        self.turn_owner();
        self.turn += 1;
    }

    /// One round: the link, the client, the device, the owner. Returns the round's time in microseconds.
    fn step(&mut self) -> u64 {
        let now = self.begin_round();
        self.poll_client();
        self.turn_owner();
        self.turn += 1;
        now
    }

    /// One serving turn of the tenure's owner and duties at `now` through `host::incarnation::turn`, the body of
    /// the serving loop: the owner's poll, the duties' turn, the tenure's one attempt at its recovery line, which
    /// `recovery_line` keeps, and the exit the owner's state names ahead of the duties' own. `rounded` holds
    /// whether the tenure is deposed where the poll is the owner's turn of a device round: the turn then emits
    /// that round's `Commands` step and the tenure's `Withdrawn` step behind its poll and ahead of its duties, as
    /// [`Serving::turn_owner`] does behind its own poll. With `None` the turn stands between two rounds and emits
    /// neither. Behind its duties the turn samples the checkpoint slots ([`sample_units`]) and, where the
    /// duties withdrew the authority, emits the tenure's `Commands` and `Withdrawn` steps at once
    /// ([`Serving::note_late_withdrawal`]). The turn reads no stop request. Returns the turn's exit.
    ///
    /// # Panics
    ///
    /// When the tenure holds no serving duties or its bring-up still rises: a serving turn advances no bring-up.
    fn serve_turn(&mut self, now: u64, rounded: Option<bool>) -> Option<crate::host::Exit> {
        assert!(self.rising.is_none(), "a serving turn of a rising tenure");
        let gate = crate::host::HostGate::qualified();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let mut recorded = self.recovery_line.is_some();
        let mut line = Vec::new();
        let (steps, control, tenure) = (&*self.steps, &self.control, self.tenure);
        let (records, shard, landed) = (&self.records, self.shard, &*self.landed);
        let (reservation, own) = (&*self.reservation, self.own);
        let withdrawn = &mut self.withdrawn;
        let by_duties = &mut self.duties_named;
        let duties = self.duties.as_mut().expect("the tenure's serving duties");
        let mut duty = |owner: &mut Owner<'w, 'w, 'w, TestPlatform, Reserving, Mux<'w>>, at| {
            if let Some(deposed) = rounded {
                commands_step(steps, control, tenure, deposed);
                withdrawal_step(steps, withdrawn, tenure, owner.authority_report().state);
            }
            owe_when_due(duties, at);
            let named = duties.turn(owner, at);
            *by_duties = named.is_some();
            sample_units(records, shard, landed);
            let state = owner.authority_report().state;
            if !*withdrawn && state == crate::failover::serving::State::Withdrawn {
                commands_step(steps, control, tenure, deposed_in(reservation, own));
                withdrawal_step(steps, withdrawn, tenure, state);
            }
            named
        };
        let writing = (&mut recorded, &mut line as &mut dyn std::io::Write);
        let exit =
            crate::host::incarnation::turn(&gate, &mut self.owner, &stop, now, &mut duty, writing);
        if let Ok(mut line) = String::from_utf8(line)
            && line.ends_with('\n')
        {
            line.pop();
            self.recovery_line = Some(line);
        }
        self.note_flip(self.owner.authority_report().flip);
        exit
    }

    /// Ends the tenure as `serve` ends it: `serve::teardown` closes the owner and drains it for at most `rounds`
    /// rounds past the close, on the tenure's release clock ([`release_clock`]), whose device round is fenced as
    /// in a serving turn. Once the drain ends, the tenure's last `Commands` step and
    /// the overflow of its capture are sampled, so the ownership monitor judges the commands the device accepted
    /// while the owner closed. Returns whether the owner shut down with its parts returned.
    fn tear_down(self, rounds: u64) -> bool {
        let deposed = self.deposed();
        let fenced = self.fenced(deposed);
        let Serving {
            owner,
            control,
            mut conflicted,
            steps,
            now,
            tenure,
            turn,
            ..
        } = self;
        let clock = release_clock((&now, &control), &mut conflicted, turn, fenced);
        let gate = crate::host::HostGate::qualified();
        let shut = crate::host::serve::teardown(&gate, owner, clock, rounds * ROUND_US).is_ok();
        commands_step(&steps, &control, tenure, deposed);
        sample_overflow(&steps, &control);
        shut
    }

    /// Invalidates object `n` in the owner's RAM. Returns whether the invalidation removed an entry.
    fn drop_entry(&mut self, n: u8) -> bool {
        let mut budget = crate::storage::WorkBudget::new(1 << 20);
        let removed = self.owner.invalidate(&object_key(n), 4, &mut budget);
        removed.is_ok_and(|invalidation| invalidation.removed.is_some())
    }

    /// Asserts that the device holds no command accepted and not yet posted, so a preempt now ends no waiting
    /// command.
    fn idle_device(&self) {
        assert_eq!(self.control.pending(), 0, "a command waits on the device");
    }

    /// Holds the first write in the device's execute-ready set whose first device unit lies in `units`, with the
    /// simulated device's `hold`: no tick moves its bytes or posts its completion until a release. The ready set
    /// leaves out a write that is delayed or already held and every write of a halted device. Returns the command
    /// and its first device unit, or `None` when no such write is ready; a caller that waits for one steps the
    /// tenure between its calls.
    fn hold_write(&self, units: std::ops::Range<u32>) -> Option<(CommandToken, u32)> {
        let ready = self.control.ready(Stage::Execute);
        let candidates = self.control.candidates(Stage::Execute);
        let waiting = ready
            .into_iter()
            .zip(candidates)
            .find_map(|(token, candidate)| {
                // A candidate ends with the operation, the length in sectors and the first unit, big-endian.
                let [.., operation, _, _, high, mid, low] = candidate.0;
                let unit = u32::from_be_bytes([0, high, mid, low]);
                (operation == 1 && units.contains(&unit)).then_some((token, unit))
            });
        let (token, unit) = waiting?;
        self.control.hold(token);
        Some((token, unit))
    }

    /// A whole capture pass with no checkpoint staged: its start seals the tenure's suffix records.
    fn capture_pass(&mut self) {
        let counter = (self.storage.start_capture(1024, true, 1024))
            .expect("premise: the tenure starts a capture pass");
        while (self.storage.capture_visit(counter, 64, |_| {})).expect("premise: a capture batch")
            > 0
        {}
        crate::storage::finish_test_capture(self.storage, counter)
            .expect("premise: the pass finishes");
    }

    /// Serves 400 rounds and asserts that the simulated medium then holds no command of the tenure's and no
    /// completion it has not delivered. The count is the medium's alone: a reservation command waits in the queue
    /// of the reservation driver over the medium, which no handle of the harness reads, so the assertion says
    /// nothing of one. It runs no close and no quiesce of the volume.
    fn run_until_quiet(&mut self) {
        for _ in 0..400 {
            self.step();
        }
        assert_eq!(
            self.control.outstanding(),
            0,
            "premise: the tenure's medium holds no command and no undelivered completion"
        );
    }

    /// Starts a client GET of `key` with a deadline of 30 s.
    fn send(&mut self, key: [u8; 32]) -> RequestId {
        self.send_within(key, 30_000_000)
    }

    /// Starts a client GET of `key` with a deadline of `wait_us` microseconds, after one round.
    fn send_within(&mut self, key: [u8; 32], wait_us: u64) -> RequestId {
        let now = self.step();
        (self.client)
            .get(key, 1 << 16, 1 << 20, now, wait_us)
            .expect("an admitted GET")
    }

    fn ask(&mut self, n: u8, labels: &[Label]) -> GetRecord {
        let id = self.send(object_key(n));
        GetRecord::new(id, (n, labels), self)
    }

    fn observe(&mut self, world: &mut World, get: &mut GetRecord) -> Option<GetEnd> {
        if get.ended.is_some() {
            return get.ended;
        }
        assert_eq!(
            self.tenure, get.tenure,
            "object {}: a GET is read through the client of the tenure it was sent to",
            get.n
        );
        assert!(
            self.polls <= get.polls + 1,
            "object {}: a client poll passed with no reading of its GET",
            get.n
        );
        get.polls = self.polls;
        collect(&mut self.client, get.id, &mut get.bytes);
        let high_water = world.high_water();
        let admitted = self.client.admitted(get.id);
        if admitted > get.admitted {
            get.admitted = admitted;
            get.take(&mut world.events, high_water);
        }
        let terminal = self.client.terminal(get.id)?;
        let ended = GetEnd {
            outcome: terminal.outcome,
            decided_by: terminal.decided_by,
            sent: self.client.first_taken(get.id) == Some(true),
        };
        let _ = self.client.retire(get.id);
        get.end(&mut world.events, high_water, ended);
        Some(ended)
    }

    fn finish(&mut self, world: &mut World, get: &mut GetRecord) -> GetEnd {
        for _ in 0..8_000 {
            self.step();
            if let Some(ended) = self.observe(world, get) {
                return ended;
            }
        }
        panic!("the GET reached no outcome");
    }

    fn record(
        &self,
        world: &mut World,
        n: u8,
        labels: &[Label],
        (outcome, bytes, decided_by): (Fetched, Vec<u8>, Decider),
        surfaced: Option<Surfaced>,
    ) -> bool {
        let get = GetRecord::new(RequestId::from_wire(1), (n, labels), self);
        get.settle(world, (outcome, bytes, decided_by), surfaced)
    }

    /// The fingerprint and the first device unit of each slot the storage holds resident.
    fn resident(&self) -> Vec<(u64, u64)> {
        let mut facts = Vec::new();
        (self.storage.slot_facts_into(&mut facts)).expect("a live pool");
        (facts.iter().filter(|fact| fact.resident))
            .map(|fact| (fact.fingerprint, fact.device_unit))
            .collect()
    }

    /// A client GET of object `n`, recorded; returns whether it completed.
    fn read(&mut self, world: &mut World, n: u8, labels: &[Label]) -> bool {
        let mut get = self.ask(n, labels);
        self.finish(world, &mut get).outcome == Fetched::Complete
    }

    /// Reads every object the history knows; returns the objects that completed, ascending.
    fn read_all(&mut self, world: &mut World) -> Vec<u8> {
        let objects: Vec<(u8, Vec<Label>)> = (world.objects.iter())
            .map(|object| (object.n, object.labels()))
            .collect();
        let mut served = Vec::new();
        for (n, labels) in objects {
            if self.read(world, n, &labels) {
                served.push(n);
            }
        }
        served.sort_unstable();
        served
    }

    /// The tenure records its suffix and opens its log through `checkpoint::open_suffix` over the store double, once
    /// per tenure. A warm load requires the log, so a membership change of the tenure publishes only once the log is
    /// open.
    ///
    /// # Panics
    ///
    /// On any other refusal, and when the store recorded the suffix and the log stayed closed.
    fn open_suffix(&self, records: &Shared) -> bool {
        self.open_suffix_under(records, suffix_bounds())
    }

    /// [`Serving::open_suffix`] under `bounds` in the place of the world's ([`suffix_bounds`]). `bounds.step` is the
    /// width in blocks that the opener asks of a new reservation, which it cuts at the last LSN; a recorded suffix
    /// of the tenure's session is reused at its recorded width, and `bounds.step` is not applied to it.
    fn open_suffix_under(
        &self,
        records: &Shared,
        bounds: crate::storage::checkpoint::SuffixBounds,
    ) -> bool {
        let opened = self.open_suffix_refusal(records, bounds);
        opened.unwrap_or_else(|refused| panic!("the suffix reservation: {refused:?}"))
    }

    fn open_suffix_refusal(
        &self,
        records: &Shared,
        bounds: crate::storage::checkpoint::SuffixBounds,
    ) -> Result<bool, crate::storage::checkpoint::WriteRefused> {
        let ends = (self.owner.certified()).expect("premise: the owner's attach committed");
        self.open_certifying(records, bounds, &ends)
    }

    fn open_certifying(
        &self,
        records: &Shared,
        bounds: crate::storage::checkpoint::SuffixBounds,
        ends: &crate::storage::LoadedEnds,
    ) -> Result<bool, crate::storage::checkpoint::WriteRefused> {
        self.opened(records, bounds, ends, true)
    }

    /// The ends of a warm load that raised none, for a history that plants a cold start over a record that names a
    /// checkpoint. The opening refuses that start on the ends of its own attach, and the history judges what follows.
    fn planted_ends(&self, records: &Shared) -> crate::storage::LoadedEnds {
        let own = self.owner.certified();
        let own = own.expect("premise: the owner's attach committed");
        assert!(!own.of_warm_load(), "premise: the start is cold");
        let record = restart_tests::shard_now(records);
        let session =
            crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
        crate::storage::LoadedEnds::assumed((self.shard, session), record.active, &[])
    }

    /// [`Serving::open_suffix`] of a planted cold start, on [`Serving::planted_ends`].
    fn open_suffix_of_a_planted_cold_start(&self, records: &Shared) -> bool {
        let ends = self.planted_ends(records);
        let opened = self.open_certifying(records, suffix_bounds(), &ends);
        opened.unwrap_or_else(|refused| panic!("the suffix reservation: {refused:?}"))
    }

    fn open_suffix_under_refused_bounds(
        &self,
        records: &Shared,
        bounds: crate::storage::checkpoint::SuffixBounds,
    ) -> bool {
        let ends = (self.owner.certified()).expect("premise: the owner's attach committed");
        let opened = self.opened(records, bounds, &ends, false);
        opened.unwrap_or_else(|refused| panic!("the suffix reservation: {refused:?}"))
    }

    fn opened(
        &self,
        records: &Shared,
        bounds: crate::storage::checkpoint::SuffixBounds,
        ends: &crate::storage::LoadedEnds,
        ruled: bool,
    ) -> Result<bool, crate::storage::checkpoint::WriteRefused> {
        use crate::storage::checkpoint::tests::{open_loaded, open_loaded_under_refused_bounds};
        use crate::storage::checkpoint::{PossiblyNamed, WriteRefused};
        let mut host = store_client(records);
        let key = crate::storage::store::Key::Shard(self.shard);
        let read = (host.read::<crate::failover::records::ShardRecord>(key)).unwrap();
        let record = *read.value();
        let session =
            crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
        let layout = crate::storage::warm_sim::layout();
        let mut possible = PossiblyNamed::new((self.shard, session), layout, record.checkpoint);
        let own = crate::failover::retire::Target::of(&record);
        let (tenure, storing) = ((read, own), (self.storage, ends));
        let opened = match ruled {
            true => open_loaded(&mut host, &mut possible, tenure, storing, bounds),
            false => {
                open_loaded_under_refused_bounds(&mut host, &mut possible, tenure, storing, bounds)
            }
        }
        .0;
        match opened {
            Ok((_, opened)) => {
                assert!(opened, "a recorded suffix opens the tenure's log");
                Ok(true)
            }
            Err(WriteRefused::Chain) => Ok(false),
            Err(refused) => Err(refused),
        }
    }

    fn raised(&self) -> Vec<(u64, u64)> {
        let ends = self.owner.certified();
        ends.map_or(Vec::new(), |ends| ends.as_slice().to_vec())
    }

    fn fill(&mut self, world: &mut World, n: u8) -> bool {
        self.fill_at(world, n, crate::storage::CacheVersion(0))
    }

    /// A local fill of object `n` under its first label, streamed through the owner and published when every write
    /// completed, which records the tenure's publication. Returns whether it published.
    fn fill_at(&mut self, world: &mut World, n: u8, version: crate::storage::CacheVersion) -> bool {
        self.fill_stepped(world, n, version, |serving, _| {
            serving.step();
        })
    }

    /// [`Serving::fill_at`] with `step` as the round the fill runs between its writes. `step` polls the owner once.
    fn fill_stepped(
        &mut self,
        world: &mut World,
        n: u8,
        version: crate::storage::CacheVersion,
        step: impl FnMut(&mut Self, &mut World),
    ) -> bool {
        let (metadata, body) = (METADATA as usize, BODY as usize);
        let key = object_key(n);
        let reserved =
            crate::storage::owner_fixture::reserve_at(self.storage, &key, version, metadata, body);
        let Ok(fill) = reserved else {
            return false;
        };
        self.stream(world, (n, first(n)), (fill, u64::MAX), step)
    }

    fn fill_ending(
        &mut self,
        world: &mut World,
        n: u8,
        expires_at_ticks: u64,
        step: impl FnMut(&mut Self, &mut World),
    ) -> bool {
        let (metadata, body) = (METADATA as usize, BODY as usize);
        let (key, version) = (object_key(n), crate::storage::CacheVersion(0));
        let reserved =
            crate::storage::owner_fixture::reserve_at(self.storage, &key, version, metadata, body);
        reserved.is_ok_and(|fill| self.stream(world, (n, first(n)), (fill, expires_at_ticks), step))
    }

    /// [`Serving::fill`] that publishes nothing and returns `false` when the storage refuses the fill's begin, such
    /// as on a shard with no free fill record.
    fn try_fill(
        &mut self,
        world: &mut World,
        n: u8,
        step: impl FnMut(&mut Self, &mut World),
    ) -> bool {
        let (metadata, body) = (METADATA as usize, BODY as usize);
        let key = object_key(n);
        let reserved =
            crate::storage::owner_fixture::try_reserve_at(self.storage, &key, metadata, body);
        reserved.is_some_and(|fill| self.stream(world, (n, first(n)), (fill, u64::MAX), step))
    }

    /// Streams the reserved `fill` of object `n` under `label` through the owner, with `step` as the round
    /// between its writes, and publishes it when every write completed, which records the tenure's publication.
    /// `step` polls the owner once. Returns whether it published.
    fn stream(
        &mut self,
        world: &mut World,
        (n, label): (u8, Label),
        (mut fill, expires_at_ticks): (
            crate::storage::WritableFill<'w, 'w, crate::storage::owner_fixture::TestPlatform>,
            u64,
        ),
        mut step: impl FnMut(&mut Self, &mut World),
    ) -> bool {
        assert_ne!(
            n, NO_OBJECT,
            "object {NO_OBJECT} names no object: its number is the row's of a tenure's acknowledgment"
        );
        let payload = content(n, label);
        let mut taken = 0;
        for _ in 0..400 {
            if self.owner.fill_progress(&fill).is_ready() {
                break;
            }
            let mut budget = crate::storage::WorkBudget::with_io(0, usize::MAX, usize::MAX);
            let rest = &payload[taken..];
            if !rest.is_empty()
                && let Ok(n) = self.owner.receive_fill(&mut fill, rest, &mut budget)
            {
                taken += n;
            }
            step(self, world);
        }
        if !self.owner.fill_progress(&fill).is_ready() {
            return false;
        }
        let mut budget = crate::storage::WorkBudget::new(1024);
        let version = fill.version().0;
        let published = self
            .owner
            .publish_fill(fill, expires_at_ticks, 2, &mut budget);
        if published.is_err() {
            return false;
        }
        world.note_version(n, label, version);
        let tenure = Some(self.tenure);
        let journal = (self.storage).with_suffix(|log| {
            log.is_open()
                .then(|| (log.recorded().start, log.last_block()))
        });
        if let Ok(Some((start, lsn))) = journal {
            let unit = World::fill_unit(self, n);
            let unit = unit.expect("premise: a published fill is resident behind its publication");
            world.journaled.push(Journaled {
                tenure: self.tenure,
                n,
                label,
                version,
                start,
                lsn,
                unit,
                held: true,
            });
        }
        world.events.push(Event::Publish { n, label, tenure });
        world.members.borrow_mut().set(self.tenure, n, true);
        if label != first(n) {
            return true;
        }
        world.objects.push(Object {
            n,
            units: None,
            later: None,
        });
        true
    }
}

/// Samples the checkpoint slots of a tenure's media at the store version the shard record of `shard` stands at in
/// `records`, read with no store request ([`Landed::sample`]). A serving turn of the fleet calls it behind the
/// tenure's duties (`Serving::serve_turn`), so a unit the device wrote in a turn's round lands at the record's
/// version as that turn left it: at or past a Publish the same turn committed.
fn sample_units(records: &Shared, shard: crate::net::ownership::Shard, landed: &RefCell<Landed>) {
    let version = {
        let store = records.0.borrow();
        let item = store.current(&crate::storage::store::Key::Shard(shard));
        item.map_or(0, |item| item.version.get())
    };
    landed.borrow_mut().sample(version);
}

fn fenced_at(
    records: &Shared,
    tenure: Tenure,
    record: &ShardRecord,
    conflicted: Option<Host>,
) -> Option<u64> {
    use crate::failover::records::{EventKind, VolumeRecord};
    let named = (record.generation.get(), u64::from(record.attempts) * 2);
    let own = named == (tenure.g, tenure.a);
    let succeeded = conflicted.filter(|&host| named > (tenure.g, tenure.a) && record.owner != host);
    let owner = succeeded.unwrap_or(record.owner);
    let store = records.0.borrow();
    let item = store.current(&crate::storage::store::Key::Volume(record.active))?;
    let volume = VolumeRecord::decode(&item.value).ok()?;
    let (_, entry) = volume.latest_entry(owner)?;
    ((own || succeeded.is_some()) && entry.kind == EventKind::Ended).then(|| item.version.get())
}

fn detached_in(held: &crate::failover::records::VolumeRecord, host: Host) -> bool {
    use crate::failover::records::EventKind;
    let gone = held
        .latest_entry(host)
        .is_some_and(|(_, entry)| entry.kind == EventKind::Gone && entry.instance.is_some());
    gone || held.marked(host).is_some()
}

/// Whether no entry of `reservation` is `own`'s: a takeover's preempt removed the tenure's registration.
fn deposed_in(reservation: &RefCell<Reservation>, own: Pair) -> bool {
    let reservation = reservation.borrow();
    !reservation.entries.iter().any(|entry| entry.pair == own)
}

/// Emits `tenure`'s `Withdrawn` step, once, when its authority's `state` reads `Withdrawn`: `withdrawn` holds
/// whether the step was emitted.
fn withdrawal_step(
    steps: &RefCell<Steps>,
    withdrawn: &mut bool,
    tenure: Tenure,
    state: crate::failover::serving::State,
) {
    if !*withdrawn && state == crate::failover::serving::State::Withdrawn {
        *withdrawn = true;
        steps.borrow_mut().list.push(Step::Withdrawn { tenure });
    }
}

/// One round of a tenure's device. While `fenced`, each medium command the device has not executed completes with
/// Reservation Conflict; a command an earlier round already gave that conflict keeps it, and any other refusal of
/// the fault, a command carrying another fault included, fails the test. Then the device ticks.
fn device_round(device: &SimControl, conflicted: &mut Vec<CommandToken>, fenced: bool) {
    if fenced {
        let conflict = Fault::Status(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
        for token in device.ready(Stage::Execute) {
            match device.try_fault(token, conflict) {
                Ok(()) => conflicted.push(token),
                Err(ScriptRefusal {
                    reason: ScriptReason::Faulted(faulted),
                    ..
                }) if conflicted.contains(&faulted) => {}
                Err(refusal) => panic!("the conflict is refused: {refusal:?}"),
            }
        }
    }
    device.tick(64);
}

/// The clock a tenure's release reads, from the tenure's round `turn` on. Each read is one further round of the
/// tenure's true-time cell and device alone: the cell `now` takes the round's time and the device runs its round
/// ([`device_round`]), ahead of the close or the poll that the read gates.
fn release_clock<'t>(
    (now, device): (&'t Cell<u64>, &'t SimControl),
    conflicted: &'t mut Vec<CommandToken>,
    mut turn: u64,
    fenced: bool,
) -> impl FnMut() -> u64 + 't {
    move || {
        let at = turn * ROUND_US;
        now.set(at);
        device_round(device, conflicted, fenced);
        turn += 1;
        at
    }
}

/// The medium commands `device` has accepted over its life, reads and writes.
fn accepted_by(device: &SimControl) -> u64 {
    (device.accepted(Operation::Read) + device.accepted(Operation::Write)) as u64
}

/// Emits `tenure`'s `Commands` step from `device`: the medium commands it accepted over its life and, only while
/// the tenure is `deposed`, the successes its capture lists, whose overflow then marks `steps`. Returns the
/// accepted count it emitted.
fn commands_step(
    steps: &RefCell<Steps>,
    device: &SimControl,
    tenure: Tenure,
    deposed: bool,
) -> u64 {
    let accepted = accepted_by(device);
    let mut steps = steps.borrow_mut();
    let mut succeeded = Vec::new();
    if deposed {
        let capture = device.capture();
        steps.overflowed |= capture.overflow;
        succeeded = successes(&capture);
    }
    steps.list.push(Step::Commands {
        tenure,
        accepted,
        succeeded,
    });
    accepted
}

/// Marks `steps` overflowed when `device`'s capture passed its bound.
fn sample_overflow(steps: &RefCell<Steps>, device: &SimControl) {
    if device.capture().overflow {
        steps.borrow_mut().overflowed = true;
    }
}

/// The acceptance ordinals of the commands `capture` delivered with success.
fn successes(capture: &crate::storage::device::sim::Capture) -> Vec<u64> {
    let mut ordinals: Vec<(u64, u64)> = Vec::new();
    let mut succeeded = Vec::new();
    for event in super::adapters::boundary(capture) {
        match event {
            BoundaryEvent::Submitted { token, ordinal, .. } => ordinals.push((token, ordinal)),
            BoundaryEvent::Delivered {
                token,
                success: true,
            } => {
                let submitted = ordinals.iter().rev().find(|(of, _)| *of == token);
                succeeded.extend(submitted.map(|&(_, ordinal)| ordinal));
            }
            BoundaryEvent::Delivered { .. } => {}
        }
    }
    succeeded
}

/// Sets the thread's inline-recovery flag and restores its prior value on drop, a drop by unwinding included.
struct Inline(bool);

impl Inline {
    fn set() -> Self {
        Self(crate::storage::INLINE_RECOVERY.with(|inline| inline.replace(true)))
    }
}

impl Drop for Inline {
    fn drop(&mut self) {
        crate::storage::INLINE_RECOVERY.with(|inline| inline.set(self.0));
    }
}

/// Clears the thread's write-guard flag and restores its prior value on drop, a drop by unwinding included.
struct Unarmed(bool);

impl Unarmed {
    fn set() -> Self {
        Self(write_guard::arm(false))
    }
}

impl Drop for Unarmed {
    fn drop(&mut self) {
        write_guard::arm(self.0);
    }
}

thread_local! {
    static OWING: Cell<bool> = const { Cell::new(false) };
}

/// While `OWING` is set, a serving turn owes publication when `duties.capture_due(at)` returns `Some(true)`.
struct Owing(bool);

impl Owing {
    fn set() -> Self {
        Self(OWING.with(|owing| owing.replace(true)))
    }
}

impl Drop for Owing {
    fn drop(&mut self) {
        OWING.with(|owing| owing.set(self.0));
    }
}

fn owe_when_due<S: Store, L: WatermarkLog>(
    duties: &mut crate::host::Duties<'_, S, L, TestPlatform>,
    at: u64,
) {
    if OWING.with(Cell::get) && duties.capture_due(at) == Some(true) {
        duties.owe_publication();
    }
}

/// Each serving tenure borrows its storage, device buffers, two packet arenas, and release table for its lifetime,
/// so several tenures serve at once only over grounds that outlive them all.
struct Grounds {
    storage: Storage<TestPlatform>,
    buffers: crate::storage::BufferArena<TestPlatform>,
    packets: [crate::storage::BufferArena<TestPlatform>; 2],
    releases: Releases,
    /// The clock a fleet tenure's recovery fencer times its device steps on, which outlives the tenure as its arena
    /// does.
    fencer: fleet::owners::FencerClock,
}

thread_local! {
    /// The maintenance buffers of each [`Grounds`] built on this thread: one, or the count a case set for its runs.
    static MAINTENANCE: Cell<u32> = const { Cell::new(1) };
    /// The most warm reads outstanding at once that a seeded cycle's recovery reported on this thread.
    static WARM_READS_PEAK: Cell<u32> = const { Cell::new(0) };
}

impl Grounds {
    fn over(storage: Storage<TestPlatform>) -> Self {
        let read_len = crate::storage::volume_fixture::MAINTENANCE_LEN.get();
        Self::reading(storage, read_len.max(IO_UNIT as u32))
    }

    fn reading(storage: Storage<TestPlatform>, read_len: u32) -> Self {
        use crate::storage::volume_fixture::{BUFFER, pools_maintained};
        let maintenance = (MAINTENANCE.get(), read_len);
        Self {
            storage,
            buffers: pools_maintained(
                TestPlatform::heap(4096),
                (16, BUFFER),
                (9, BUFFER),
                maintenance,
                2,
            ),
            packets: [
                super::packet::test_arena(32, 16384),
                super::packet::test_arena(32, 16384),
            ],
            releases: Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap(),
            fencer: fleet::owners::FencerClock::default(),
        }
    }

    fn shared(share: crate::storage::HostShare) -> Self {
        let read = u64::from(FLEET_READ_BLOCKS) * IO_UNIT as u64;
        let roles = u64::from(share.owners.max(fleet::ROLES_MAX));
        let admitted = share.bytes / roles >= read + IO_UNIT as u64;
        let read_len = if admitted { read } else { IO_UNIT as u64 };
        Self::reading(
            crate::storage::warm_sim::storage_shared(1, share),
            read_len as u32,
        )
    }
}

const FLEET_READ_BLOCKS: u32 = 4;

const _: () = assert!(SUFFIX_STEP.div_ceil(FLEET_READ_BLOCKS as u64) == 2);

struct Pools<'g> {
    receive: super::packet::PacketPool<'g>,
    client: super::packet::PacketPool<'g>,
}

impl<'g> Pools<'g> {
    fn new(grounds: &'g Grounds) -> Self {
        let view = |arena| {
            super::packet::PacketPool::new(arena, crate::storage::PoolKind::PacketReceive, 8)
                .expect("a packet pool")
        };
        Self {
            receive: view(&grounds.packets[0]),
            client: view(&grounds.packets[1]),
        }
    }
}

/// The interval every held INVALIDATE covers: the one version the capturing tenure published.
fn interval() -> Interval {
    Interval::new(CacheVersion(0), CacheVersion(0)).expect("an ordered interval")
}

/// Holds an INVALIDATE of object `n` in the tenure's coverage. Returns the owner's refusal, rendered, or whether
/// the INVALIDATE removed a resident entry. A removed entry leaves the tenure's entries in the world's record
/// ([`Members`]) with this call: the index no longer holds it, whatever becomes of the INVALIDATE's
/// acknowledgement.
fn hold(serving: &mut Serving<'_>, n: u8) -> Result<bool, String> {
    hold_over(serving, n, interval())
}

/// [`hold`] over `interval`.
fn hold_over(serving: &mut Serving<'_>, n: u8, interval: Interval) -> Result<bool, String> {
    let mut budget = WorkBudget::new(1 << 20);
    let held = (serving.owner).invalidate_interval(&object_key(n), interval, 4, &mut budget);
    let held = held.map_err(|refused| format!("{refused:?}"))?;
    let removed = held.is_some_and(|invalidation| invalidation.removed.is_some());
    if removed {
        (serving.members.borrow_mut()).set(serving.tenure, n, false);
    }
    Ok(removed)
}

/// Runs the held INVALIDATE of object `n` through its coverage page write, at most 64 rounds, and records it once
/// the owner acknowledges an entry of `n`'s key. Returns whether it was acknowledged. An INVALIDATE whose page write
/// is still unresolved after the rounds stays held. A coverage call that withdraws the owner, or one on an owner
/// already withdrawn, drops the held entries unacknowledged. Each coverage write goes through `client`. Every entry
/// the owner acknowledges on the way counts on its page ([`World::note_acknowledged`]).
fn publish<S: Store, L: WatermarkLog>(
    world: &mut World,
    serving: &mut Serving<'_>,
    n: u8,
    client: &mut StoreClient<S, L>,
) -> bool {
    let tenure = Some(serving.tenure);
    publish_as(world, serving, (n, Event::Invalidate { n, tenure }), client)
}

/// [`publish`] with `row` as the event of the acknowledged INVALIDATE. A row by interval is recorded over the interval
/// that the tenure's own coverage holds behind the acknowledgment ([`held_row`]).
fn publish_as<S: Store, L: WatermarkLog>(
    world: &mut World,
    serving: &mut Serving<'_>,
    (n, row): (u8, Event),
    client: &mut StoreClient<S, L>,
) -> bool {
    let key = object_key(n);
    let mut acknowledged = Vec::new();
    for _ in 0..64 {
        let now = serving.step();
        let from = acknowledged.len();
        let covered = (serving.owner).cover_pending(client, &mut acknowledged, now);
        world.note_acknowledged(serving.tenure, &acknowledged[from..]);
        if covered.is_err() {
            return false;
        }
        let own = acknowledged.iter().filter(|(of, _)| *of == key);
        let own: Vec<Interval> = own.map(|(_, interval)| *interval).collect();
        if !own.is_empty() {
            world.events.push(held_row(serving, &key, row, &own));
            return true;
        }
    }
    false
}

/// `row`, the event of an INVALIDATE of `key` that `serving`'s owner acknowledged with the intervals `acknowledged`,
/// as the tenure's coverage holds it. A row by key is returned as it is. A row by interval takes the one interval of
/// the key's held ones that holds the row's own and every acknowledged one: the owner joins a key's intervals into
/// their hull past its bound, so the held interval can be wider than the one that the wire named, and the held one is
/// what the page write stored and what the next load applies.
///
/// # Panics
///
/// When the tenure's coverage cannot be read; when no one held interval of the key holds the row's interval and each
/// acknowledged one, as where one run of the page writes acknowledged two INVALIDATEs of the key that stay apart; and
/// when the coverage excludes the entry's version while the recorded interval leaves it out, or the other way round.
/// The row would then tell the oracle something else than the owner stored, and the history is refused.
fn held_row(
    serving: &mut Serving<'_>,
    key: &[u8; 32],
    row: Event,
    acknowledged: &[Interval],
) -> Event {
    let Event::InvalidateInterval {
        n,
        label,
        tenure,
        interval,
        version,
        durable,
    } = row
    else {
        return row;
    };
    let fencing = serving.owner.coverage_mut();
    let coverage = fencing.and_then(|fencing| fencing.coverage());
    let coverage = coverage.expect("the acknowledging tenure's coverage");
    let held = coverage.intervals_of(key);
    let holds = |outer: &Interval, inner: &Interval| {
        outer.low() <= inner.low() && inner.high() <= outer.high()
    };
    let named = || acknowledged.iter().chain([&interval]);
    let over = held
        .iter()
        .find(|outer| named().all(|inner| holds(outer, inner)));
    let Some(&over) = over else {
        panic!(
            "object {n}: no one interval of {held:?}, which the tenure's coverage holds of the key, holds the \
             acknowledged {acknowledged:?} beside the row's {interval:?}"
        );
    };
    let entry = CacheVersion(version);
    assert_eq!(
        coverage.excludes(key, entry),
        version == 0 || over.contains(entry),
        "object {n}: the tenure's coverage and the recorded interval {over:?} disagree on version {version}"
    );
    Event::InvalidateInterval {
        n,
        label,
        tenure,
        interval: over,
        version,
        durable,
    }
}

/// The successor that reached `taken` attaches the media from `source` behind the shared reservation, runs its
/// bootstrap under an owner, with each lie the world lists armed on the bootstrap's read of its unit, and is
/// recorded as the activation of its session ([`activate`], which requires each lie spent and records its damage
/// row behind the activation): from the cut when the attach wrote no device unit, with a restore for every resident
/// slot of an opened load, and from no cut when it wrote. A load
/// that opened is brought to `Live` and a client session opened before `body` runs; `body` sees the bootstrap's
/// outcome. Beside the activation it emits the tenure's `Recovered` step, for a refused load as for an opened one,
/// and after `body` it sets the world's overflow flag when the tenure's capture overflowed. The guard's record moves
/// into `world` when the tenure ends, so a caller that nests a tenure must pass the same `world` as the enclosing
/// tenure.
fn serve<R>(
    world: &mut World,
    taken: Restarted,
    source: Source,
    body: impl for<'w> FnOnce(&mut World, &mut Serving<'w>, MetadataOutcome) -> R,
) -> R {
    serve_rounds(world, taken, source, |_, serving| _ = serving.step(), body)
}

fn serve_rounds<R>(
    world: &mut World,
    taken: Restarted,
    source: Source,
    mut round: impl for<'w> FnMut(&mut World, &mut Serving<'w>),
    body: impl for<'w> FnOnce(&mut World, &mut Serving<'w>, MetadataOutcome) -> R,
) -> R {
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = open(world, (&grounds, &pools), taken, source, 0);
    // Every tenure's bootstrap, a nested one's included, runs unarmed; the guard is armed once the loop ends, and
    // the flag the tenure found is restored when the tenure ends, by a panic as by its body's return.
    let outer = Unarmed::set();
    // The recovery helpers the bootstrap starts run inline, so its ticks do not depend on thread timing.
    let inline = Inline::set();
    for _ in 0..2_000 {
        if !serving.owner.readiness().initializing() {
            break;
        }
        world.arm_lies(&serving);
        round(world, &mut serving);
    }
    drop(inline);
    assert!(
        !serving.owner.readiness().initializing(),
        "the bootstrap finished"
    );
    // Every slot-word change from here on happens on this thread, the guard's premise.
    write_guard::arm(true);
    let outcome = activate(world, &mut serving, source);
    if outcome == MetadataOutcome::Open {
        let now = serving.step();
        serving.client.session(now);
        for _ in 0..2_000 {
            if serving.client.state() == SessionState::Active {
                break;
            }
            serving.step();
        }
        assert_eq!(serving.client.state(), SessionState::Active);
        assert_eq!(
            world.high_water(),
            Some(serving.tenure),
            "the READY bound the route"
        );
    }
    let result = body(world, &mut serving, outcome);
    closed(world, &serving);
    drop(outer);
    world.guarded.merge(write_guard::take());
    result
}

/// `open` attaches the world's media using `taken`'s authority and `grounds`, and starts the tenure's owner and one
/// client on a link to the owner. The tenure's round counter and true-time cell start at round `turn`, before the
/// authority's first clock reading. The caller runs the bootstrap.
fn open<'w>(
    world: &mut World,
    (grounds, pools): (&'w Grounds, &'w Pools<'w>),
    taken: Restarted,
    source: Source,
    turn: u64,
) -> Serving<'w> {
    let own = taken.fenced().own();
    let tenure = tenure_of(taken.session().get());
    let now = Rc::new(Cell::new(turn * ROUND_US));
    let clock = OwnerClock {
        strategy: world.strategy,
        now: Rc::clone(&now),
    };
    let restores = taken.warm().map(crate::storage::WarmSource::named);
    let record = taken.read().value();
    let journal = (record.cut, record.ancestry);
    let (mut authority, fencing) =
        ServingAuthority::restarted(world.bounds, Box::new(clock), taken);
    if source == Source::Cold {
        drop(authority.take_warm());
    }
    let storage = &grounds.storage;
    use crate::storage::portable::scripted::{ScriptedClock, TEST_EARLIEST};
    let (clock, readings) = ScriptedClock::with_script();
    if !world.untrusted {
        readings.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    }
    let attached = (authority, own);
    let clock = (clock, crate::storage::volume_fixture::TICK);
    let (volume, control, registry) =
        attach_successor_with(storage, &grounds.buffers, &world.a.media, attached, clock);
    if let Some(bound) = world.capture_bound {
        control.set_capture_bound(bound);
    }
    let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    // Each successor's owner and client take their boot nonces from the count of successors served.
    world.served += 1;
    let served = world.served;
    let transport = Mux::new(vec![owner_end]);
    let mut budget = EngineBudget::new(1 << 26);
    let started = Owner::start_with_nonce(
        composed_owner(),
        bundle,
        keys,
        transport,
        &pools.receive,
        &mut budget,
        boot_nonce(served, 1),
    );
    let mut owner = started
        .map_err(|refused| refused.error)
        .expect("the owner starts");
    (owner.install_coverage(fencing)).expect("the tenure's fencing");
    let mut serving = Serving::started(
        world,
        (grounds, pools),
        (owner, control, registry, own),
        (tenure, now, turn),
        (client_end, net),
    );
    serving.restores = restores.filter(|_| source == Source::Named);
    serving.journal = journal;
    serving.readings = Some(readings);
    serving
}

/// The boot nonce of the `served`-th successor's owner (`side` 1) or client (`side` 2).
fn boot_nonce(
    served: u8,
    side: u8,
) -> impl FnMut(&mut [u8; 16]) -> Result<(), super::auth::EntropyError> {
    let mut nonce = [0; 16];
    nonce[..2].copy_from_slice(&[served, side]);
    crate::entropy::fixed_draws(nonce)
}

impl<'w> Serving<'w> {
    /// The tenure of `owner`, started over `grounds` with its coverage installed, with one client on the link whose
    /// other end the owner serves. Its round counter and true-time cell start at round `turn`. The client takes its
    /// boot nonce from the world's count of successors served, which the caller has counted. The tenure's bootstrap
    /// starts here: the tenure takes its copy of the world's repairs, its count of the history's unit damage
    /// rows and its first count of the commands its device accepted, as they stand.
    ///
    /// # Panics
    ///
    /// When `owner`'s boot nonce is other than the one scripted for that count: every tenure's nonces are a function
    /// of the run.
    fn started(
        world: &World,
        (grounds, pools): (&'w Grounds, &'w Pools<'w>),
        (owner, control, registry, own): (
            Owner<'w, 'w, 'w, TestPlatform, Reserving, Mux<'w>>,
            SimControl,
            Control,
            Pair,
        ),
        (tenure, now, turn): (Tenure, Rc<Cell<u64>>, u64),
        (client_end, net): (LinkEnd<'w>, Rc<RefCell<Net<'w>>>),
    ) -> Self {
        let reports_from = registry.borrow().reports();
        let (host, volume) = (owner.tenure().target().owner, owner.tenure().active());
        let mut scripted = [0; 16];
        boot_nonce(world.served, 1)(&mut scripted).expect("a scripted fill");
        assert_eq!(
            owner.boot_nonce(),
            scripted,
            "the owner's boot nonce is the one scripted for the world's count of successors served"
        );
        let client = super::owner_tests::configured_client(
            0,
            super::owner_tests::client_config(0),
            &pools.client,
            &grounds.releases,
            client_end,
            Box::default(),
            boot_nonce(world.served, 2),
            Arc::clone(&world.routes),
        );
        let accepted = accepted_by(&control);
        Serving {
            owner,
            duties: None,
            duty_exit: None,
            exit_seen: None,
            flips: Vec::new(),
            duties_named: false,
            records: world.records.clone(),
            client,
            net,
            control,
            storage: &grounds.storage,
            reservation: Rc::clone(&world.reservation),
            own,
            host,
            volume,
            detaches: true,
            shard: world.shard,
            turn,
            tenure,
            unrouted: 0,
            polls: 0,
            conflicted: Vec::new(),
            scripts_conflict: true,
            steps: Rc::clone(&world.steps),
            withdrawn: false,
            reports_from,
            registry,
            now,
            rising: None,
            risen: None,
            restores: None,
            journal: Default::default(),
            recovery_line: None,
            members: Rc::clone(&world.members),
            landed: Rc::clone(&world.landed),
            repairs: world.repairs.clone(),
            damaged: world.damaged().count(),
            accepted,
            fell: false,
            readings: None,
            renewal: None,
        }
    }
}

/// `activate` records `serving`'s `Activate` event and `Recovered` step in `world`. When the attach's device write
/// count is zero, both name the cut of the checkpoint the tenure's warm source carried into the attach
/// ([`Serving::restores`], [`World::cut_of`]). That source is the value the product loads from: a restart or takeover
/// builds it from its last read of the shard record, so a write to the record after that read changes neither the
/// checkpoint the load restores nor the cut it activates from. A tenure with no warm source names no cut: a cold
/// attach that refused before its first device write restored nothing. An opened load that names a cut also records
/// a restore from that cut for every resident slot, and the objects of those slots are the entries the tenure
/// starts with in the world's record ([`Members`]); an opened load that names no cut starts with none.
/// Every load, a refused one included, is noted with a copy of the owner's recovery report and with the repairs
/// the world had made when the tenure's bootstrap started ([`Serving::repairs`]), for the legs of
/// [`report_match`], which `World::judged` runs; the note judges nothing here. The overflow of the tenure's
/// capture is sampled as the load is noted, so the world's ownership verdict reads `Truncated` from the
/// activation on.
/// `activate` brings an opened load to `Live`. The caller completes the bootstrap first.
///
/// A lie that the bootstrap took is checked spent ahead of the activation ([`World::lies_spent`]), and its damage
/// row is recorded directly behind the `Activate` event, ahead of the tenure's restores and reads. The oracle tags
/// an untagged row with the latest activation at or before it, so it reads the row as damage found from the tenure
/// that took the lie on: the row accounts for that tenure's loss on the unit, and an earlier tenure's account stays
/// as it was. The same check stops a tenure whose bootstrap left a listed lie unarmed, whichever driver ran the bootstrap,
/// so a listed lie waits for no later successor.
///
/// Behind those rows stands one [`Event::LoadRefused`] for each journal block that a load which refused the whole cut
/// on a damaged journal history read and that a recorded fault names ([`report_match::Load::refused_on`]). Beside the
/// block's damage row it excuses the cut's members in the oracle while the tenure makes no use of the cut
/// ([`World::unused`]).
///
/// `source` is how the attach found its entries: [`Source::Named`] when the tenure's authority carried a warm source
/// into the attach and [`Source::Cold`] when it carried none. `serve` passes the source its history names, which
/// `open` applied to the authority, and the fleet passes the one its tenure carries (`Fleet::opened`).
///
/// # Panics
///
/// When a tenure activates behind another whose bootstrap took a lie, when the history gained a unit damage row
/// or the world a repair while the tenure's bootstrap was open, when the bootstrap left a listed lie unarmed or an
/// armed lie unspent, and when the device's write count contradicts `source`. A damage row written between the
/// bootstrap's start and this call stands ahead of the `Activate` row, where the legs read it as damage the load
/// found, and the rows do not tell whether the load read the unit ahead of it. A repair recorded in that time
/// is not ordered against the load's reads either: the load read the unit whole where the landing came ahead
/// of its read and as it stood before where the landing came behind, and the rows do not tell which, so the
/// tenure is stopped and no load is noted. An armed lie is unspent where the
/// device's capture held every event and shows no delivery of the lied read with success, or where the bytes on
/// the media of the lied unit or of a misdirected read's copy changed. The overflow of the capture is sampled
/// ahead of that check: under a capture that
/// passed its bound the delivery is not asked for, nothing panics for want of it, and the world's verdict reads
/// `Truncated`. A warm bootstrap commits with
/// no root write, so an attach
/// from a named source that wrote is the attach of a tenure with no warm source, one whose shard record names no
/// checkpoint: it attached cold under a named source. A cold bootstrap persists both RESET roots before it opens,
/// so a cold attach that opened with no write served roots it did not write; one that refused at its root probes
/// wrote nothing and did not open.
fn activate(world: &mut World, serving: &mut Serving<'_>, source: Source) -> MetadataOutcome {
    let tenure = serving.tenure;
    assert!(
        world.lie_taken.is_none_or(|taken| taken == tenure),
        "tenure {tenure:?} activates behind a lie its predecessor's bootstrap took"
    );
    let late: Vec<u32> = world.damaged().skip(serving.damaged).collect();
    assert!(
        late.is_empty(),
        "the history gained damage rows of the units {late:?} while the bootstrap of tenure {tenure:?} was open"
    );
    let landed = world.repairs.iter().skip(serving.repairs.len());
    let landed: Vec<(u32, usize)> = landed.copied().collect();
    assert!(
        landed.is_empty(),
        "the world gained the repairs {landed:?} while the bootstrap of tenure {tenure:?} was open"
    );
    // A capture that passed its bound shows no delivery behind the bound. The world's flag takes the overflow
    // here, ahead of the check of the lies, which reads their deliveries from the capture: a judgment made while
    // the tenure is live reads `Truncated` ahead of the legs, and the note holds that its capture is not whole.
    sample_overflow(&world.steps, &serving.control);
    let lied = world.lies_spent(serving);
    let outcome = serving.owner.volume_metadata_outcome();
    let warm = serving.control.accepted(Operation::Write) == 0;
    match source {
        Source::Named => assert!(
            warm,
            "an attach from a named warm source wrote: a tenure with no warm source attaches cold"
        ),
        Source::Cold => assert!(
            !warm || outcome != MetadataOutcome::Open,
            "an attach with no warm source opened before it wrote its roots"
        ),
    }
    let held = matches!(
        serving.risen,
        Some(crate::host::serve::Rising::Short(
            crate::host::Exit::Held { .. }
        ))
    );
    let inactive = match outcome {
        MetadataOutcome::OtherDevice | MetadataOutcome::BlankDevice => true,
        MetadataOutcome::Unformatted => held,
        _ => false,
    };
    let cut = (serving.restores.filter(|_| warm && !inactive)).map(|named| world.cut_of(named));
    // No slot the load installed is retired ahead of the look at the resident slots below. An INVALIDATE reaches
    // the owner through a client's session, which the tenure's client asks for only behind this call, or by a
    // history's own call of the owner, and between a tenure's open and this call a history gives it turns alone.
    let retired = 0;
    let rows = (world.events.len(), lied.as_slice());
    // A repair lands A's writes again, so it counts for a load of the checkpoint A wrote and for no other.
    let seeded = serving.restores == Some(world.a.named);
    let note = report_match::Load::noted(serving, cut, rows, retired, seeded);
    if let Some(cut) = cut
        && lied.is_empty()
        && let Some(units) = note.unread_on(outcome)
    {
        world.events.push(Event::Unread { tenure, cut, units });
        let recovered = Step::Recovered {
            tenure,
            cut: Some(cut),
        };
        world.steps.borrow_mut().list.push(recovered);
        world.loads.push(note);
        return outcome;
    }
    if !inactive {
        world.events.push(Event::Activate { tenure, cut });
    }
    (world.events).extend(lied.into_iter().map(|unit| Event::Damaged { unit }));
    if let Some(cut) = cut {
        let refused = note.refused_on(&world.events, outcome).into_iter();
        (world.events).extend(refused.map(|unit| Event::LoadRefused { tenure, cut, unit }));
    }
    world.loads.push(note);
    if !inactive {
        (world.steps.borrow_mut().list).push(Step::Recovered { tenure, cut });
    }
    if outcome == MetadataOutcome::Open {
        let mut entries = BTreeSet::new();
        if let Some(cut) = cut {
            world.record_restores(serving, cut);
            let resident = serving.resident().into_iter();
            entries.extend(resident.map(|(slot, _)| world.resident_object(serving, slot).n));
        }
        world.members.borrow_mut().activated(tenure, entries);
        // The production bring-up replayed the load in the turn that ended it.
        if serving.risen.is_none() {
            assert_eq!(serving.owner.readiness(), Readiness::Loaded);
            let feed = serving.storage.feed_contract();
            if serving.owner.begin_replay(feed, 0) == Ok(Readiness::Replaying) {
                assert_eq!(serving.owner.complete_replay(), Ok(Readiness::Live));
            }
            assert_eq!(serving.owner.readiness(), Readiness::Live);
        }
    }
    outcome
}

/// Samples `serving`'s device capture when its tenure ends: a capture past its bound makes the world's ownership
/// verdict `Truncated`. Call it before the tenure drops and before `World::judged`.
fn closed(world: &World, serving: &Serving<'_>) {
    sample_overflow(&world.steps, &serving.control);
}

/// `host`'s takeover, which must succeed, served warm.
fn serve_taken<R>(
    world: &mut World,
    host: Host,
    body: impl for<'w> FnOnce(&mut World, &mut Serving<'w>, MetadataOutcome) -> R,
) -> R {
    let (taken, _) = world.takeover(host);
    serve(world, taken.expect("the takeover"), Source::Named, body)
}

/// The one account of a history with one cut-naming activation.
fn account(judged: Result<Vec<Preserved>, Verdict>) -> Preserved {
    let mut accounts = judged.unwrap_or_else(|verdict| panic!("{verdict:?}"));
    assert_eq!(accounts.len(), 1, "one activation names the cut");
    accounts.remove(0)
}

/// The rule a history's violation names.
fn violated<T: std::fmt::Debug>(judged: Result<T, Verdict>) -> (Obligation, &'static str) {
    match judged {
        Err(verdict) => verdict.violated().unwrap_or_else(|| panic!("{verdict:?}")),
        Ok(accounts) => panic!("the history passed: {accounts:?}"),
    }
}

/// The bytes a set of `served` whole objects delivers.
fn bytes_of(served: usize) -> u64 {
    served as u64 * (u64::from(METADATA) + BODY)
}

/// After host loss the named standby takes the same volume over, loads warm and serves every object of the cut its
/// exact bytes at its own tenure, which the client's route binds; the object A invalidated before the loss misses
/// and is no member of the retained set. No object is excused and the device accepted no write.
/// In the control history the takeover alone retains and serves object 5, which isolates the INVALIDATE's effect.
#[test]
fn a_warm_takeover_serves_the_retained_set_to_a_client_at_the_successors_tenure() {
    for invalidated in [Some(5), None] {
        let name = format!("invalidated {invalidated:?}");
        let mut world = World::new(12, false);
        if let Some(n) = invalidated {
            world.invalidate(n);
        }
        let retained: Vec<u8> = (1..=12).filter(|&n| Some(n) != invalidated).collect();
        let before = world.evidence();
        let (taken, log) = world.takeover(c_host());
        assert_eq!(log, restart_tests::FULL, "{name}");
        let taken = taken.expect("the takeover");
        let record = restart_tests::shard_now(&world.records);
        assert_eq!(
            (record.owner, record.standby, record.attempts),
            (c_host(), None, 5),
            "{name}: the record names C"
        );
        serve(
            &mut world,
            taken,
            Source::Named,
            |world, serving, outcome| {
                assert_eq!(outcome, MetadataOutcome::Open, "{name}");
                assert_eq!(serving.tenure, Tenure { g: 3, a: 10 }, "{name}");
                assert_eq!(
                    world.restored(),
                    retained,
                    "{name}: the restored entries are the retained set"
                );
                let served = serving.read_all(world);
                assert_eq!(served, retained, "{name}: each retained object completes");
                if let Some(n) = invalidated {
                    assert!(world.missed(n), "{name}: the covered object misses");
                }
                assert_eq!(serving.control.accepted(Operation::Write), 0, "{name}");
            },
        );
        assert_eq!(
            world.evidence(),
            before,
            "{name}: the manifest and the prefix are kept"
        );
        let account = account(world.judged());
        let members = retained.len();
        assert_eq!(
            (account.members as usize, account.served as usize),
            (members, members),
            "{name}"
        );
        assert_eq!(account.served_bytes, bytes_of(members), "{name}");
        assert!(account.excused.is_empty(), "{name}");
        assert_eq!(account.tenure, Tenure { g: 3, a: 10 }, "{name}");
    }
}

/// A warm load activates the cut of the checkpoint its warm source carries, whatever the shard record names when the
/// load activates. C's takeover reads a record that names the seeded checkpoint and builds its warm source from that
/// read. A writer outside the hosts then leaves the record as it is, clears its checkpoint, or makes it name a second
/// recorded checkpoint whose capture holds objects 1 and 2 alone. In each history C's load opens from the seeded
/// checkpoint's source with no device write and serves every object. Its `Recovered` step and each `Restore` row
/// name the seeded cut, as its `Fenced` step does, so the ownership monitor passes and the history accounts the four
/// retained members served.
#[test]
fn a_warm_load_activates_the_cut_of_its_warm_source_whatever_the_record_names_later() {
    for later in ["kept", "cleared", "renamed"] {
        let mut world = World::new(4, false);
        let (taken, _) = world.takeover(c_host());
        let taken = taken.expect("the takeover");
        let seeded = world.checkpoint_named().expect("the seeded checkpoint");
        let other = NamedCheckpoint {
            capture: seeded.capture + 1,
            ..seeded
        };
        if later == "renamed" {
            let cut = world.cut_of(other);
            assert_ne!(cut, CUT, "the second checkpoint has a cut of its own");
            world.record_cut(other, cut);
            for n in [1, 2] {
                let (label, units) = (first(n), world.units(n));
                world.events.push(Event::Captured {
                    n,
                    label,
                    units,
                    cut,
                    version: 0,
                });
            }
        }
        if later != "kept" {
            let checkpoint = (later == "renamed").then_some(other);
            rewrite(&world.records, |record| ShardRecord {
                checkpoint,
                ..record
            });
        }
        let tenure = serve(
            &mut world,
            taken,
            Source::Named,
            |world, serving, outcome| {
                assert_eq!(outcome, MetadataOutcome::Open, "{later}");
                assert_eq!(serving.read_all(world), [1, 2, 3, 4], "{later}");
                assert_eq!(serving.control.accepted(Operation::Write), 0, "{later}");
                serving.tenure
            },
        );
        let cut = Some(CUT);
        assert_eq!(
            recovered(&world),
            [Step::Recovered { tenure, cut }],
            "{later}"
        );
        let restored = world.events.iter().filter_map(|event| match event {
            Event::Restore { cut, .. } => Some(*cut),
            _ => None,
        });
        assert_eq!(restored.collect::<Vec<CutId>>(), [CUT; 4], "{later}");
        assert_eq!(world.ownership(), Ok(()), "{later}");
        let account = account(world.judged());
        assert_eq!((account.members, account.served), (4, 4), "{later}");
    }
}

/// A fence that names a checkpoint ahead of its capture gives it the cut its tenure's activation names. The history
/// has named one other checkpoint, and holds no capture and no cut record, when C's takeover fences, so the fence's
/// read gives the seeded checkpoint the second cut. The case then places the seeded capture's cut record and rows
/// under that cut, where an observation of the capture after the fence records them
/// (`fleet::driven::a_published_capture_records_its_checkpoints_entries_after_the_resident_set_changed` runs that
/// observation). C's load opens with no device write and serves every object; its `Recovered` step and each
/// `Restore` row name the second cut, as its `Fenced` step does; the ownership monitor passes and the history
/// accounts the four retained members served.
///
/// The seeded slot's first unit is flipped and landed again behind the cut's record. The load reads the unit whole
/// and counts no failed unit, and the history passes the legs of [`report_match`]: the world's repair counts for
/// the load of the seeded checkpoint under the second cut's number.
#[test]
fn a_fence_that_names_a_checkpoint_first_gives_the_cut_its_activation_names() {
    let mut world = World::new(4, false);
    let seeded = world.checkpoint_named().expect("the seeded checkpoint");
    let other = NamedCheckpoint {
        capture: seeded.capture + 1,
        ..seeded
    };
    world.cuts.clear();
    world.named.borrow_mut().clear();
    assert_eq!(world.cut_of(other), CUT, "the first checkpoint named");
    let second = CutId(CUT.0 + 1);
    let (mut captures, earlier): (Vec<Event>, Vec<Event>) = (std::mem::take(&mut world.events)
        .into_iter())
    .partition(|event| matches!(event, Event::Captured { .. } | Event::Cut { .. }));
    world.events = earlier;
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    let tenure = tenure_of(taken.session().get());
    let durable = Some(second);
    assert_eq!(
        *world.steps.borrow().list,
        [Step::Fenced { tenure, durable }]
    );
    captures.retain(|event| matches!(event, Event::Captured { .. }));
    for capture in &mut captures {
        if let Event::Captured { cut, .. } = capture {
            *cut = second;
        }
    }
    world.record_cut(seeded, second);
    world.events.extend(captures);
    let first_unit = row_unit(world.a.named, 0) - 1;
    world.corrupt(first_unit);
    assert!(
        world.land_again(first_unit) > 0,
        "A wrote unit {first_unit}"
    );
    assert_eq!(world.repairs, [(first_unit, 1)], "the landing's repair");
    serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open);
            assert_eq!(serving.read_all(world), [1, 2, 3, 4]);
            assert_eq!(serving.control.accepted(Operation::Write), 0);
            let failed_units = serving.owner.recovery_report().warm.failed_units;
            assert_eq!(failed_units, 0, "the landed unit reads whole");
        },
    );
    let cut = Some(second);
    assert_eq!(recovered(&world), [Step::Recovered { tenure, cut }]);
    let restored = world.events.iter().filter_map(|event| match event {
        Event::Restore { cut, .. } => Some(*cut),
        _ => None,
    });
    assert_eq!(restored.collect::<Vec<CutId>>(), [second; 4]);
    assert_eq!(world.ownership(), Ok(()));
    let account = account(world.judged());
    assert_eq!((account.members, account.served), (4, 4));
}

/// A warm load's activation names the checkpoint its warm source carries and not the one the shard record names at
/// the fence. C's takeover returns with a warm source built from a record that names the seeded checkpoint. Before
/// the history fences C's tenure, a writer outside the hosts makes the record name a second recorded checkpoint, so
/// the fence's read gives the `Fenced` step that checkpoint's cut. C's load opens from the seeded checkpoint's
/// source, and its `Recovered` step and each `Restore` row name the seeded cut. The case reads the rows alone and
/// judges no history: the record no product step wrote lies between the takeover's read and the fence.
#[test]
fn a_warm_load_names_the_checkpoint_of_its_warm_source_not_the_one_the_fence_read() {
    let mut world = World::new(4, false);
    let (mut card, local) = world.host(c_host());
    fence_ahead(&world.records, world.shard, c_host());
    let path = takeover_of(&world.records, c_host());
    let taken = path.run(&mut store_client(&world.records), &local, &mut card);
    let taken = taken.expect("the takeover");
    let seeded = world.checkpoint_named().expect("the seeded checkpoint");
    let other = NamedCheckpoint {
        capture: seeded.capture + 1,
        ..seeded
    };
    let cut = world.cut_of(other);
    world.record_cut(other, cut);
    rewrite(&world.records, |record| ShardRecord {
        checkpoint: Some(other),
        ..record
    });
    world.fence(&taken);
    let tenure = tenure_of(taken.session().get());
    let durable = Some(cut);
    assert_eq!(
        *world.steps.borrow().list,
        [Step::Fenced { tenure, durable }]
    );
    serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open);
            assert_eq!(serving.read_all(world), [1, 2, 3, 4]);
            assert_eq!(serving.control.accepted(Operation::Write), 0);
        },
    );
    let cut = Some(CUT);
    assert_eq!(recovered(&world), [Step::Recovered { tenure, cut }]);
    let restored = world.events.iter().filter_map(|event| match event {
        Event::Restore { cut, .. } => Some(*cut),
        _ => None,
    });
    assert_eq!(restored.collect::<Vec<CutId>>(), [CUT; 4]);
}

/// The `Recovered` steps of `world`'s volume, in emission order.
fn recovered(world: &World) -> Vec<Step> {
    let steps = world.steps.borrow();
    let recovered = (steps.list.iter()).filter(|step| matches!(step, Step::Recovered { .. }));
    recovered.cloned().collect()
}

/// A cold attach that refuses before its first device write activates from no cut. The record names no checkpoint
/// when C's takeover reads it, so C carries no warm source, and the volume holds an earlier build's format, which C's
/// attach refuses at its root probes. C's `Recovered` step names no cut, as its `Fenced` step does, so the ownership
/// monitor passes, and the history oracle judges a cold start after the seeded capture: "host loss replaced a
/// retained cut with a cold start".
#[test]
fn a_cold_attach_that_refuses_before_its_first_write_activates_from_no_cut() {
    let mut world = World::new(4, false);
    rewrite(&world.records, |record| ShardRecord {
        checkpoint: None,
        ..record
    });
    fleet::earlier_format(&world.a.media, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    assert!(taken.warm().is_none(), "the takeover names no warm source");
    let tenure = serve(&mut world, taken, Source::Named, |_, serving, outcome| {
        let refused = matches!(outcome, MetadataOutcome::ForeignFormat { .. });
        assert!(refused, "{outcome:?}");
        assert_eq!(serving.control.accepted(Operation::Write), 0);
        serving.tenure
    });
    assert_eq!(recovered(&world), [Step::Recovered { tenure, cut: None }]);
    assert_eq!(world.ownership(), Ok(()));
    let rule = "host loss replaced a retained cut with a cold start";
    assert_eq!(violated(world.judged()), (Obligation::Restart, rule));
}

/// A fault injected on a payload unit, on a row unit of the named slot, or on both loses exactly the objects with a
/// row or their payload on those units, and every other object of the cut serves its exact bytes; the successor's
/// loss report counts the injected row unit and no other. A payload unit damaged after the successor reached `Live`
/// loses its object the same way, with no byte surfaced. A repeated landing of A's own write of the damaged unit,
/// applied after A's completion and its host loss, repairs it, and the whole cut serves. Under the control, a reader
/// that refuses the whole slot on any damaged unit, the same row-unit fault loses objects outside its damage set
/// and the history fails "a retained entry outside every damage set was lost on host loss".
#[test]
fn injected_damage_loses_exactly_its_damage_set_and_a_repeated_landing_repairs_it() {
    use crate::storage::checkpoint::{PLANT, Plant};
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Arm {
        Lost,
        /// The payload unit is damaged after `Live`.
        Late,
        Repaired,
        /// The all-or-nothing reader.
        Control,
    }
    let count = 50;
    for (payload, row, arm) in [
        (true, false, Arm::Lost),
        (false, true, Arm::Lost),
        (true, true, Arm::Lost),
        (true, false, Arm::Late),
        (true, false, Arm::Repaired),
        (false, true, Arm::Repaired),
        (false, true, Arm::Control),
    ] {
        let name = format!("payload {payload}, row {row}, {arm:?}");
        let mut world = World::new(count, false);
        let last = world.objects.last().expect("an object").n;
        let (row_unit, payload_unit) = world.units(last);
        let units: Vec<u32> = [(payload, payload_unit), (row, row_unit)]
            .into_iter()
            .filter_map(|(injected, unit)| injected.then_some(unit))
            .collect();
        let mut lost: Vec<u8> = units.iter().flat_map(|&unit| world.on_unit(unit)).collect();
        lost.sort_unstable();
        lost.dedup();
        assert!(
            !lost.is_empty() && lost.len() < usize::from(count),
            "{name}"
        );
        if arm != Arm::Late {
            for &unit in &units {
                world.corrupt(unit);
                if arm == Arm::Repaired {
                    assert!(world.land_again(unit) > 0, "{name}: A wrote unit {unit}");
                }
            }
        }
        let before = world.evidence();
        let (taken, _) = world.takeover(c_host());
        let taken = taken.expect("the takeover");
        PLANT.with(|plant| plant.set((arm == Arm::Control).then_some(Plant::AllOrNothing)));
        let (outcome, served, failed) = serve(
            &mut world,
            taken,
            Source::Named,
            |world, serving, outcome| {
                PLANT.with(|plant| plant.set(None));
                let failed = serving.owner.recovery_report().warm.failed_units;
                if outcome != MetadataOutcome::Open {
                    return (outcome, Vec::new(), failed);
                }
                if arm == Arm::Late {
                    let resident = serving.resident().len();
                    assert_eq!(resident, usize::from(count), "{name}: the whole cut loaded");
                    for &unit in &units {
                        world.corrupt(unit);
                    }
                }
                (outcome, serving.read_all(world), failed)
            },
        );
        assert_eq!(
            world.evidence(),
            before,
            "{name}: the manifest and the prefix are kept"
        );
        if arm == Arm::Control {
            assert_eq!(
                outcome,
                MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
                "{name}: the control refused the load"
            );
            let rule = "a retained entry outside every damage set was lost on host loss";
            assert_eq!(
                violated(world.judged()),
                (Obligation::Restart, rule),
                "{name}"
            );
            continue;
        }
        assert_eq!(outcome, MetadataOutcome::Open, "{name}");
        let expected: Vec<u8> = if arm == Arm::Repaired {
            Vec::new()
        } else {
            lost
        };
        let reported = u32::from(row && arm != Arm::Repaired);
        assert_eq!(
            failed, reported,
            "{name}: the report counts the injected row unit"
        );
        let mut missed: Vec<u8> = (world.objects.iter().map(|object| object.n))
            .filter(|n| !served.contains(n))
            .collect();
        missed.sort_unstable();
        assert_eq!(missed, expected, "{name}: the loss is the damage set");
        let account = account(world.judged());
        let mut excused: Vec<u8> = account.excused.iter().map(|(key, _)| key.0).collect();
        excused.sort_unstable();
        assert_eq!(excused, expected, "{name}");
        let kept = usize::from(count) - expected.len();
        assert_eq!(
            (account.members, account.served as usize),
            (u32::from(count), kept),
            "{name}"
        );
        assert_eq!(
            account.served_bytes,
            bytes_of(kept),
            "{name}: every other object's bytes"
        );
    }
}

/// The fresh-host path. After the owner and the standby are lost, the record, the prefix and the payload are as A
/// left them; the reconciler attaches, enrolls and designates D, which registers, preempts A and serves the whole
/// cut. A successor that stops after its takeover write and before its preempt leaves the record naming it owner
/// with no standby and A's registration holding, and A's restart refuses with no flip; D, designated over the
/// stopped successor's tenure, preempts A, whose tenure D's write superseded through the stopped successor's. A
/// successor that stops after its preempt, before it attaches, holds the reservation, and D preempts it. In both
/// D serves the whole cut at the next tenure, the stopped successor's tenure is never activated, and no arm writes
/// the device or changes the manifest.
#[test]
fn owner_and_standby_loss_and_a_successor_lost_around_its_preempt_recover_by_the_fresh_host_path() {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Lost {
        OwnerAndStandby,
        SuccessorBeforePreempt,
        SuccessorAfterPreempt,
    }
    for lost in [
        Lost::OwnerAndStandby,
        Lost::SuccessorBeforePreempt,
        Lost::SuccessorAfterPreempt,
    ] {
        let mut world = World::new(6, false);
        let before = world.evidence();
        if lost == Lost::SuccessorBeforePreempt {
            let (mut card, local) = world.host(c_host());
            card.stop_at = Some(3);
            fence_ahead(&world.records, world.shard, c_host());
            let refused = takeover_of(&world.records, c_host())
                .run(&mut store_client(&world.records), &local, &mut card)
                .unwrap_err();
            let check = refused.check;
            let at_report = matches!(check, crate::failover::takeover::Check::FirstReport(_));
            assert!(at_report, "{check:?}");
            let refused = world.restart_of_a();
            let deposed = crate::failover::restart::Check::Deposed;
            assert_eq!(
                (refused.check, refused.flip),
                (deposed, None),
                "A requests no flip"
            );
        }
        if lost == Lost::SuccessorAfterPreempt {
            let (taken, log) = world.takeover(c_host());
            assert!(
                taken.is_ok() && log == restart_tests::FULL,
                "C fenced and was lost"
            );
        }
        if lost != Lost::OwnerAndStandby {
            let record = restart_tests::shard_now(&world.records);
            assert_eq!(
                (record.owner, record.standby, record.attempts),
                (c_host(), None, 5)
            );
        }
        world.designate_fresh();
        assert_eq!(
            world.evidence(),
            before,
            "{lost:?}: host loss changed nothing on the volume"
        );
        let (taken, log) = world.takeover(d_host());
        assert_eq!(
            log, REGISTERING,
            "{lost:?}: D registers and preempts the holder"
        );
        let a = if lost == Lost::OwnerAndStandby {
            10
        } else {
            12
        };
        let tenure = Tenure { g: 3, a };
        let taken = taken.expect("D's takeover");
        serve(
            &mut world,
            taken,
            Source::Named,
            |world, serving, outcome| {
                assert_eq!(outcome, MetadataOutcome::Open);
                assert_eq!(serving.tenure, tenure);
                assert_eq!(serving.read_all(world).len(), 6);
                assert_eq!(serving.control.accepted(Operation::Write), 0);
            },
        );
        assert_eq!(world.evidence(), before, "{lost:?}");
        let account = account(world.judged());
        assert_eq!(
            (account.tenure, account.members, account.served),
            (tenure, 6, 6)
        );
    }
}

/// A standby designation the reconciler replaced after C formed its takeover refuses C before any write and any
/// device command: replaced before C's record reads, the reread refuses `Stale` before any write; replaced
/// between those reads and C's compare-and-swap, the write fails its version condition. Of two attached hosts the
/// record names C: B, attached, enrolled and registered, refuses `Stale` at its record read before any write, and
/// the store client refuses B's compare-and-swap before any request. A takeover write whose reply is lost issues no device
/// command; C continues only by the same-host restart, which bumps C's tenure, preempts the owner's recorded holder
/// through its lineage arm and serves. In each case no session is minted for the refused attempt, one host takes the
/// volume over, and the history holds one activation, whose tenure answers every hit.
#[test]
fn a_stale_designation_an_unnamed_host_and_an_unknown_takeover_write_mint_no_session() {
    use crate::failover::takeover::{Check, Next};
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Key, StoreError};
    let commits = |world: &World| world.records.0.borrow().commit_count(&Key::Shard(shard()));
    let all_served = |world: &mut World, host: Host, tenure: Tenure| {
        serve_taken(world, host, |world, serving, _| {
            assert_eq!(serving.read_all(world).len(), 4);
        });
        let account = account(world.judged());
        assert_eq!((account.tenure, account.served), (tenure, 4));
    };

    // A stale standby designation.
    let mut world = World::new(4, false);
    let (mut card, local) = world.host(c_host());
    let stale = takeover_of(&world.records, c_host());
    world.designate_fresh();
    let written = commits(&world);
    let refused = stale
        .run(&mut store_client(&world.records), &local, &mut card)
        .unwrap_err();
    assert_eq!((refused.check, refused.recovery), (Check::Stale, None));
    assert!(card.log.is_empty() && commits(&world) == written);
    all_served(&mut world, d_host(), Tenure { g: 3, a: 10 });

    // A standby designation replaced between C's record reads and its compare-and-swap.
    let mut world = World::new(4, false);
    let owner = restart_tests::shard_now(&world.records).owner;
    let mut card = world.host(c_host()).0;
    let (records, fresh) = (world.records.clone(), Rc::new(RefCell::new(None)));
    let designated = Rc::clone(&fresh);
    let local = hooked(stored_c(), move || {
        *designated.borrow_mut() = Some(designate_fresh_host(&records));
    });
    fence_ahead(&world.records, world.shard, c_host());
    let refused = takeover_of(&world.records, c_host())
        .run(&mut store_client(&world.records), &local, &mut card)
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.recovery),
        (Check::TakeOver(CONDITION), None)
    );
    assert!(card.log.is_empty());
    world.fresh = fresh.take();
    let record = restart_tests::shard_now(&world.records);
    assert_eq!((record.owner, record.standby), (owner, Some(d_host())));
    all_served(&mut world, d_host(), Tenure { g: 3, a: 10 });

    // Two attached hosts, one named standby.
    let mut world = World::new(4, true);
    let written = commits(&world);
    let (refused, log) = world.takeover(b_host());
    let refused = refused.unwrap_err();
    assert_eq!((refused.check, refused.recovery), (Check::Stale, None));
    assert!(log.is_empty() && commits(&world) == written);
    let mut b = store_client(&world.records);
    let read = b
        .read::<crate::failover::records::ShardRecord>(Key::Shard(shard()))
        .unwrap();
    let target = crate::failover::retire::Target::of(read.value());
    let taken = b.take_over(&read, target, b_host()).map(drop);
    assert!(matches!(taken, Err(StoreError::Stale(_))), "{taken:?}");
    assert_eq!(commits(&world), written);
    all_served(&mut world, c_host(), Tenure { g: 3, a: 10 });

    // The takeover write's reply is lost after it committed.
    let mut world = World::new(4, false);
    let before = world.evidence();
    let (mut card, local) = world.host(c_host());
    fence_ahead(&world.records, world.shard, c_host());
    let path = takeover_of(&world.records, c_host());
    for arm in [Arm::Pass, Arm::Pass, Arm::Timeout { commit: true }] {
        world.records.schedule(arm);
    }
    let refused = path
        .run(&mut store_client(&world.records), &local, &mut card)
        .unwrap_err();
    assert_eq!(refused.check, Check::TakeOver(StoreError::Unknown));
    assert!(
        card.log.is_empty(),
        "an unknown outcome issues no device command"
    );
    let Next::Restart(restart) = path.next(&refused) else {
        panic!("an unknown outcome continues by the restart alone");
    };
    let (mut restarting, _) = world.host(c_host());
    let restarted = restart
        .run(&mut store_client(&world.records), &local, &mut restarting)
        .unwrap();
    assert!(restarted.lineage());
    world.fence(&restarted);
    serve(&mut world, restarted, Source::Named, |world, serving, _| {
        assert_eq!(serving.read_all(world).len(), 4);
    });
    let account = account(world.judged());
    assert_eq!(
        (account.tenure, account.served),
        (Tenure { g: 3, a: 12 }, 4)
    );
    assert_eq!(world.evidence(), before);
}

/// A read cut short is held to one version of its object. C serves the cut, and a GET of object 1 is recorded as
/// ended `Incomplete(OwnerUnavailable)` behind bytes its client surfaced. The first label's whole record passes the
/// history. Bytes that begin as the first label's content and go on as the object's content under a second label
/// fail it: at the record's length as a complete delivery of other bytes, and short of it as a failed read outside
/// the verified prefix.
#[test]
fn a_read_cut_short_over_bytes_that_splice_two_versions_fails_the_history() {
    let (whole, other) = (content(1, first(1)), content(1, Label(101)));
    let (at, short) = (whole.len() / 2, whole.len() - 4);
    let splice = |len: usize| [&whole[..at], &other[at..len]].concat();
    let bytes_rule = "a complete read returned bytes other than the label's content";
    let prefix_rule = "a failed read exposed bytes outside the verified prefix";
    let boundary_rule = "a failed read exposed bytes past a verified chunk boundary";
    let (one, two) = (vec![first(1)], vec![Label(101), first(1)]);
    let arms = [
        (whole.clone(), &two, None),
        (
            splice(whole.len()),
            &one,
            Some((Obligation::Bytes, bytes_rule)),
        ),
        (
            splice(short),
            &one,
            Some((Obligation::Contain, prefix_rule)),
        ),
        (
            whole[..short].to_vec(),
            &two,
            Some((Obligation::Contain, boundary_rule)),
        ),
    ];
    for (bytes, labels, rule) in arms {
        let spliced = labels.len() == 1;
        assert_eq!(
            whole.starts_with(&bytes),
            !spliced,
            "premise: the two versions differ behind the splice"
        );
        assert!(
            !other.starts_with(&bytes),
            "premise: the bytes begin the first label's content alone"
        );
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            for n in 2..=4 {
                assert!(c.read(world, n, &[first(n)]), "object {n}");
            }
            let events = world.events.len();
            let cut_short = Fetched::Incomplete(Status::OwnerUnavailable);
            let got = (cut_short, bytes.clone(), Decider::Wait);
            let complete = c.record(world, 1, labels, got, None);
            assert!(!complete, "a read cut short is no complete read");
            let [
                Event::Read {
                    answer: Answer::Cut(label, surfaced),
                    ..
                },
            ] = &world.events[events..]
            else {
                panic!("the GET added no single read cut short");
            };
            assert!(
                *label == first(1),
                "the label whose content the bytes begin"
            );
            assert_eq!(surfaced, &bytes);
        });
        match rule {
            Some(rule) => assert_eq!(violated(world.judged()), rule),
            None => {
                let account = account(world.judged());
                assert_eq!(
                    (account.members, account.served),
                    (4, 4),
                    "the cut alone serves object 1's retained member"
                );
            }
        }
    }
}

#[test]
fn a_whole_record_behind_an_owner_s_read_failure_fails_the_history_and_behind_a_cut_passes() {
    let whole = content(1, first(1));
    let boundary_rule = "a failed read exposed bytes past a verified chunk boundary";
    let interrupted = [
        Status::OwnerUnavailable,
        Status::TimedOut,
        Status::Cancelled,
        Status::Closed,
        Status::SessionMismatch,
    ];
    let failed = [Status::IntegrityError, Status::DeviceError, Status::Short];
    let arms = (interrupted.map(|status| (status, true)).into_iter())
        .chain(failed.map(|status| (status, false)));
    for (status, cut) in arms {
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let events = world.events.len();
            let got = (Fetched::Incomplete(status), whole.clone(), Decider::Owner);
            let complete = c.record(world, 1, &[first(1)], got, None);
            assert!(!complete, "{status:?}: the GET did not complete");
            let [
                Event::Read { answer, .. },
                Event::Read {
                    answer: Answer::Receipt,
                    ..
                },
            ] = &world.events[events..]
            else {
                panic!("{status:?}: the GET added no read with the owner's ERROR behind it");
            };
            let recorded = match answer {
                Answer::Cut(label, bytes) => Some((true, *label == first(1), bytes)),
                Answer::Failed(label, bytes) => Some((false, *label == first(1), bytes)),
                _ => None,
            };
            assert_eq!(recorded, Some((cut, true, &whole)), "{status:?}");
        });
        match cut {
            true => drop(account(world.judged())),
            false => assert_eq!(
                violated(world.judged()),
                (Obligation::Contain, boundary_rule),
                "{status:?}"
            ),
        }
    }
}

#[test]
fn a_read_of_a_deposed_tenure_states_its_acceptance_on_its_lookup_and_on_its_delivery() {
    let whole = content(1, first(1));
    let below = "a client accepted a response tagged below its high-water";
    let answers: [fn(Vec<u8>) -> Answer; 4] = [
        |bytes| Answer::Hit(first(1), bytes),
        |_| Answer::Unreadable(first(1)),
        |bytes| Answer::Cut(first(1), bytes),
        |bytes| Answer::Failed(first(1), bytes),
    ];
    for (kind, answer) in answers.into_iter().enumerate() {
        let mut world = World::new(4, false);
        let older = serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            c.tenure
        });
        let newer = Tenure {
            g: older.g,
            a: older.a + 2,
        };
        world.events.push(Event::Activate {
            tenure: newer,
            cut: None,
        });
        world.events.push(Event::Read {
            n: 1,
            tenure: older,
            high_water: Some(newer),
            answer: answer(whole.clone()),
        });
        let history = world.history(None);
        let decided = history.rows().iter().filter_map(|row| row.acceptance);
        let decided: Vec<Acceptance> = decided.collect();
        let observed = Acceptance {
            high_water: Some(newer),
            accepted: true,
        };
        let response = &decided[decided.len() - 2..];
        assert_eq!(response, [observed, observed], "answer {kind}");
        let judged = check_clients(&history);
        assert_eq!(violated(judged), (Obligation::History, below));
    }
}

#[test]
fn a_read_cut_short_is_judged_in_the_row_its_first_admitted_frame_reserved() {
    let covered = "a hit of a version an acknowledged invalidation covered";
    let fell = "a client's recorded high-water fell";
    for (invalidated, reserved) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let high_water = world.high_water();
            let admitted = reserved.then(|| Surfaced::reserve(&mut world.events, high_water));
            let place = world.events.len() - usize::from(reserved);
            let later = Tenure {
                g: c.tenure.g,
                a: c.tenure.a + 2,
            };
            let between = match invalidated {
                true => vec![Event::Invalidate {
                    n: 1,
                    tenure: Some(c.tenure),
                }],
                false => vec![
                    Event::Activate {
                        tenure: later,
                        cut: None,
                    },
                    Event::Read {
                        n: 2,
                        tenure: later,
                        high_water: Some(later),
                        answer: Answer::Missing,
                    },
                ],
            };
            let behind = between.len();
            world.events.extend(between);
            let whole = content(1, first(1));
            let cut_short = Fetched::Incomplete(Status::OwnerUnavailable);
            let got = (cut_short, whole, Decider::Wait);
            c.record(world, 1, &[first(1)], got, admitted);
            let cut = |event: &Event| {
                matches!(
                    event,
                    Event::Read {
                        answer: Answer::Cut(..),
                        ..
                    }
                )
            };
            let at = world.events.iter().position(cut);
            let row = if reserved { place } else { place + behind };
            assert_eq!(at, Some(row), "reserved {reserved}");
        });
        let judged = match invalidated {
            true => world.judged_history().map(drop),
            false => check_clients(&world.history(None)),
        };
        match (reserved, invalidated) {
            (true, _) => judged.unwrap_or_else(|verdict| panic!("{verdict:?}")),
            (false, true) => assert_eq!(violated(judged).1, covered),
            (false, false) => assert_eq!(violated(judged), (Obligation::History, fell)),
        }
    }
}

#[test]
fn an_owner_s_end_with_no_byte_behind_an_admitted_frame_keeps_the_found_object_in_its_row() {
    let covered = "a hit of a version an acknowledged invalidation covered";
    let ends = [
        Fetched::Missing,
        Fetched::Pressure(Status::StoragePressure),
        Fetched::Failed(Status::IntegrityError),
    ];
    let arms = ends.into_iter().flat_map(|end| [(end, false), (end, true)]);
    for (end, invalidated_ahead) in arms {
        let arm = format!("{end:?}, the invalidation ahead of the admission: {invalidated_ahead}");
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let high_water = world.high_water();
            let invalidation = Event::Invalidate {
                n: 1,
                tenure: Some(c.tenure),
            };
            let row = match invalidated_ahead {
                true => {
                    world.events.push(invalidation);
                    Surfaced::reserve(&mut world.events, high_water)
                }
                false => {
                    let row = Surfaced::reserve(&mut world.events, high_water);
                    world.events.push(invalidation);
                    row
                }
            };
            let events = world.events.len();
            assert!(!c.record(
                world,
                1,
                &[first(1)],
                (end, Vec::new(), Decider::Owner),
                Some(row)
            ));
            let found = matches!(
                &world.events[row.place],
                Event::Read {
                    answer: Answer::Cut(label, bytes),
                    ..
                } if *label == first(1) && bytes.is_empty()
            );
            assert!(
                found,
                "{arm}: the row of the admitted START holds the found object"
            );
            let [Event::Read { answer, .. }] = &world.events[events..] else {
                panic!("{arm}: the owner's end added no single row behind the read");
            };
            let behind = match end {
                Fetched::Missing => matches!(answer, Answer::Missing),
                _ => matches!(answer, Answer::Receipt),
            };
            assert!(behind, "{arm}: the owner's answer stands behind the read");
        });
        let judged = world.judged_history().map(drop);
        match invalidated_ahead {
            true => assert_eq!(violated(judged).1, covered, "{arm}"),
            false => judged.unwrap_or_else(|verdict| panic!("{arm}: {verdict:?}")),
        }
    }
}

#[test]
fn a_get_outcome_that_contradicts_its_surfaced_bytes_fails_the_recorder() {
    let byte = vec![content(1, first(1))[0]];
    let arms = [
        (
            Fetched::Missing,
            byte.clone(),
            "object 1: Missing surfaced bytes",
        ),
        (
            Fetched::Pressure(Status::StoragePressure),
            byte.clone(),
            "object 1: Pressure(StoragePressure) surfaced bytes",
        ),
        (
            Fetched::Failed(Status::IntegrityError),
            byte,
            "object 1: Failed(IntegrityError) surfaced bytes",
        ),
        (
            Fetched::Incomplete(Status::OwnerUnavailable),
            Vec::new(),
            "object 1: Incomplete(OwnerUnavailable) surfaced no byte",
        ),
    ];
    for (outcome, bytes, message) in arms {
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let events = world.events.len();
            let recorded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                c.record(
                    world,
                    1,
                    &[first(1)],
                    (outcome, bytes, Decider::Owner),
                    None,
                )
            }));
            let refused = recorded.expect_err("the recorder took the contradiction");
            let said = refused.downcast_ref::<String>().map(String::as_str);
            assert_eq!(said, Some(message));
            let joined = world.events[events..].iter();
            let reads = joined.filter(|event| matches!(event, Event::Read { .. }));
            assert_eq!(reads.count(), 0, "{outcome:?}: no read joined");
        });
    }
}

#[test]
fn a_read_cut_short_carries_the_reading_of_its_cut_and_a_complete_read_the_reading_of_the_call() {
    let mut world = World::new(4, false);
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4);
        let (at_call, at_cut) = (Some(c.tenure), None);
        assert_eq!(
            world.high_water(),
            at_call,
            "premise: the route binds C's tenure"
        );
        let cut_short = Fetched::Incomplete(Status::OwnerUnavailable);
        let arms = [
            (cut_short, true, false, at_cut),
            (cut_short, false, false, at_call),
            (cut_short, false, true, at_call),
            (Fetched::Complete, true, false, at_call),
            (Fetched::Complete, true, true, at_call),
            (Fetched::Complete, false, true, at_call),
        ];
        for (outcome, reserved, refused, reading) in arms {
            let surfaced = reserved.then(|| Surfaced::reserve(&mut world.events, at_cut));
            let decided_by = match outcome {
                Fetched::Complete => Decider::Owner,
                _ => Decider::Wait,
            };
            let get = GetRecord::new(RequestId::from_wire(1), (1, &[first(1)]), c);
            c.unrouted += u32::from(refused);
            let got = (outcome, content(1, first(1)), decided_by);
            get.settle(world, got, surfaced);
            let Some(Event::Read {
                high_water, answer, ..
            }) = world.events.last()
            else {
                panic!("{outcome:?}: the GET added no read to the history");
            };
            assert_eq!(
                *high_water, reading,
                "{outcome:?} under {surfaced:?}, behind a refused frame of the client: {refused}"
            );
            assert_eq!(
                matches!(answer, Answer::Cut(..)),
                outcome == cut_short,
                "{outcome:?}"
            );
        }
    });
}

#[test]
fn a_get_that_ended_with_no_byte_joins_as_no_reply_as_a_found_object_or_as_a_refusal() {
    let below = "a client accepted a response tagged below its high-water";
    let arms = [
        (Decider::Session, Status::SessionMismatch, false),
        (Decider::Wait, Status::TimedOut, false),
        (Decider::Cancel, Status::Cancelled, false),
        (Decider::Session, Status::SessionMismatch, true),
        (Decider::Wait, Status::TimedOut, true),
        (Decider::Cancel, Status::Cancelled, true),
        (Decider::Cancel, Status::TooLarge, true),
        (Decider::Owner, Status::SessionMismatch, false),
    ];
    for (decided_by, status, admitted) in arms {
        let replied = admitted || decided_by == Decider::Owner;
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let mut get = c.ask(1, &[first(1)]);
            world.designate_fresh();
            c.idle_device();
            let (taken, _) = world.takeover(d_host());
            let taken = taken.expect("D's takeover");
            serve(world, taken, Source::Named, |world, d, _| {
                assert_eq!(d.read_all(world).len(), 4);
                assert_eq!(world.high_water(), Some(d.tenure));
            });
            let events = world.events.len();
            let ended = c.finish(world, &mut get);
            let unsent = GetEnd {
                outcome: Fetched::Failed(Status::SessionMismatch),
                decided_by: Decider::Session,
                sent: false,
            };
            assert_eq!(
                (ended, get.admitted, get.bytes.len()),
                (unsent, 0, 0),
                "premise: the client ended the GET it never sent, with no frame of a reply admitted"
            );
            let [Event::Read { answer, .. }] = &world.events[events..] else {
                panic!("the unsent GET added no single read to the history");
            };
            let dropped = matches!(answer, Answer::Unanswered(Decider::Session));
            assert!(dropped, "the unsent GET joins as no reply");
            let events = world.events.len();
            let rows = world.history(None).rows().len();
            let high_water = world.high_water();
            let row = admitted.then(|| Surfaced::reserve(&mut world.events, high_water));
            let get = GetRecord::new(RequestId::from_wire(1), (1, &[first(1)]), c);
            c.unrouted += 1;
            let got = (Fetched::Failed(status), Vec::new(), decided_by);
            assert!(!get.settle(world, got, row));
            let [Event::Read { answer, .. }] = &world.events[events..] else {
                panic!("the GET added no single read to the history");
            };
            let arm = format!("{decided_by:?} {status:?} admitted {admitted}");
            let unanswered = matches!(answer, Answer::Unanswered(by) if *by == decided_by);
            assert_eq!(unanswered, !replied, "{arm}");
            let found = matches!(answer, Answer::Cut(label, bytes) if *label == first(1) && bytes.is_empty());
            assert_eq!(found, admitted, "{arm}");
            assert!(unanswered || found || matches!(answer, Answer::Refused));
            if found {
                return;
            }
            let no_reply = match decided_by {
                Decider::Wait => NoInformation::TimedOut,
                Decider::Cancel => NoInformation::Cancelled,
                Decider::Session => NoInformation::Dropped,
                Decider::Owner => NoInformation::Refused,
            };
            let exported = world.history(None);
            let [lookup] = &exported.rows()[rows..] else {
                panic!("{arm}: the GET left the history as no single lookup");
            };
            let acceptance = replied.then_some(Acceptance {
                high_water,
                accepted: true,
            });
            assert_eq!(
                (lookup.key(), lookup.outcome, lookup.acceptance),
                (
                    Some(KeyId(1)),
                    Some(Outcome::NoInformation(no_reply)),
                    acceptance
                ),
                "{arm}: the exported lookup"
            );
        });
        if replied {
            assert_eq!(violated(world.judged()), (Obligation::History, below));
            continue;
        }
        let accounts = world
            .judged()
            .unwrap_or_else(|verdict| panic!("{verdict:?}"));
        let served: Vec<_> = accounts.iter().map(|a| (a.tenure.a, a.served)).collect();
        assert_eq!(served, [(10, 4), (12, 4)]);
    }
}

#[test]
fn a_get_its_client_never_sent_joins_as_no_reply_behind_a_refused_frame_of_another_get() {
    let mut world = World::new(4, false);
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4);
        let mut other = c.ask(2, &[first(2)]);
        let mut unsent = c.ask(1, &[first(1)]);
        assert_eq!(c.observe(world, &mut other), None);
        for _ in 0..8 {
            c.step_without_client();
        }
        world.outrank();
        world.events.push(Event::Damaged { unit: 7 });
        let events = world.events.len();
        let refused = c.unrouted;
        let ended = c.finish(world, &mut unsent);
        assert!(
            c.unrouted > refused,
            "premise: the route refused the other GET's reply"
        );
        let torn_down = |sent: bool| GetEnd {
            outcome: Fetched::Failed(Status::SessionMismatch),
            decided_by: Decider::Session,
            sent,
        };
        assert_eq!(ended, torn_down(false), "the owner never saw the GET");
        assert_eq!(c.observe(world, &mut other), Some(torn_down(true)));
        let dropped = |event: &Event| {
            matches!(
                event,
                Event::Read {
                    answer: Answer::Unanswered(Decider::Session),
                    ..
                }
            )
        };
        let joined = &world.events[events..];
        assert!(
            joined.len() == 2 && joined.iter().all(dropped),
            "both GETs join as no reply"
        );
        world.damage_outside_reads();
    });
}

#[test]
fn a_read_whose_owner_s_error_stands_behind_a_damage_row_passes_the_premise() {
    let mut world = World::new(4, false);
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4);
        let high_water = world.high_water();
        let admitted = Surfaced::reserve(&mut world.events, high_water);
        world.events.push(Event::Damaged { unit: 7 });
        let failed = Fetched::Incomplete(Status::IntegrityError);
        let got = (failed, content(1, first(1)), Decider::Owner);
        c.record(world, 1, &[first(1)], got, Some(admitted));
        let receipt = matches!(
            world.events.last(),
            Some(Event::Read {
                answer: Answer::Receipt,
                ..
            })
        );
        assert!(receipt, "the owner's ERROR joined behind the damage row");
        world.damage_outside_reads();
    });
}

#[test]
fn an_owner_s_error_behind_surfaced_bytes_joins_the_history_at_its_settle() {
    let below = "a client accepted a response tagged below its high-water";
    let arms = [
        (Decider::Owner, true),
        (Decider::Owner, false),
        (Decider::Wait, true),
        (Decider::Wait, false),
    ];
    for (decided_by, refused) in arms {
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let high_water = world.high_water();
            let admitted = Surfaced::reserve(&mut world.events, high_water);
            world.designate_fresh();
            c.idle_device();
            let (taken, _) = world.takeover(d_host());
            let taken = taken.expect("D's takeover");
            let later = serve(world, taken, Source::Named, |world, d, _| {
                assert_eq!(d.read_all(world).len(), 4);
                d.tenure
            });
            assert_eq!(world.high_water(), Some(later), "premise: the route moved");
            let events = world.events.len();
            let cut_short = Fetched::Incomplete(Status::OwnerUnavailable);
            let get = GetRecord::new(RequestId::from_wire(1), (1, &[first(1)]), c);
            c.unrouted += u32::from(refused);
            let got = (cut_short, content(1, first(1)), decided_by);
            get.settle(world, got, Some(admitted));
            let reserved = matches!(
                &world.events[admitted.place],
                Event::Read {
                    high_water,
                    answer: Answer::Cut(..),
                    ..
                } if *high_water == Some(c.tenure)
            );
            assert!(
                reserved,
                "the read stands in its row with the route of its admission"
            );
            let arrived = world.events[events..].iter().map(|event| match event {
                Event::Read {
                    tenure,
                    high_water,
                    answer: Answer::Receipt,
                    ..
                } => (*tenure, *high_water),
                _ => panic!("{decided_by:?}: another row than the owner's ERROR joined"),
            });
            let arrived: Vec<_> = arrived.collect();
            let refusal = (c.tenure, Some(later));
            match decided_by {
                Decider::Owner => assert_eq!(arrived, [refusal]),
                _ => assert_eq!(arrived, [], "{decided_by:?}"),
            }
        });
        match decided_by {
            Decider::Owner => {
                assert_eq!(violated(world.judged()), (Obligation::History, below));
            }
            _ => drop(
                world
                    .judged()
                    .unwrap_or_else(|verdict| panic!("{decided_by:?} {refused}: {verdict:?}")),
            ),
        }
    }
}

#[test]
fn an_owner_s_error_leaves_the_history_with_the_route_of_the_get_s_end() {
    let below = "a client accepted a response tagged below its high-water";
    let mut world = World::new(4, false);
    let later = serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4);
        let high_water = world.high_water();
        let admitted = Surfaced::reserve(&mut world.events, high_water);
        let later = world.outrank();
        let cut_short = Fetched::Incomplete(Status::OwnerUnavailable);
        let got = (cut_short, content(1, first(1)), Decider::Owner);
        c.record(world, 1, &[first(1)], got, Some(admitted));
        later
    });
    let history = world.history(None);
    let receipt = history.rows().last().expect("the receipt's lookup");
    let observed = Acceptance {
        high_water: Some(later),
        accepted: true,
    };
    assert_eq!(
        (receipt.outcome, receipt.acceptance),
        (
            Some(Outcome::NoInformation(NoInformation::Refused)),
            Some(observed)
        )
    );
    let Err(Verdict::Violation(violation)) = check_clients(&history) else {
        panic!("the history passed the client judgment");
    };
    assert_eq!((violation.rule.text(), violation.op), (below, receipt.op));
}

#[test]
fn control_a_client_that_checks_no_route_accepts_a_deposed_tenures_reply_and_fails() {
    use super::client::NO_ROUTE_CHECK;
    use crate::failover::serving::State;
    let arms = STRATEGIES
        .into_iter()
        .flat_map(|strategy| [(strategy, false), (strategy, true)]);
    for (strategy, planted) in arms {
        let mut world = World::new(4, false);
        world.set_moving_clock(strategy);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let reads = c.control.accepted(Operation::Read);
            let mut get = c.ask(1, &[first(1)]);
            // The client's next poll sends the GET; from then on it polls nothing until D has taken over.
            c.step();
            assert_eq!(c.observe(world, &mut get), None);
            for _ in 0..200 {
                c.step_without_client();
            }
            assert!(
                c.control.accepted(Operation::Read) > reads,
                "C read the reply from the device"
            );
            match strategy {
                Strategy::Frozen => assert_eq!(reports(c), 1, "a frozen clock reports once"),
                _ => assert!(reports(c) > 1, "{strategy:?}: a moving clock reports"),
            }
            world.designate_fresh();
            c.idle_device();
            let (taken, log) = world.takeover(d_host());
            assert_eq!(log, REGISTERING, "D preempts C");
            let taken = taken.expect("D's takeover");
            serve(world, taken, Source::Named, |world, d, _| {
                assert_eq!(d.read_all(world).len(), 4);
                assert_eq!(world.high_water(), Some(d.tenure));
                assert!(c.tenure < d.tenure && c.deposed());
            });
            let refused = c.unrouted;
            NO_ROUTE_CHECK.with(|plant| plant.set(planted));
            let ended = c.finish(world, &mut get);
            NO_ROUTE_CHECK.with(|plant| plant.set(false));
            let complete = ended.outcome == Fetched::Complete;
            let withdrawn = c.owner.authority_report().state == State::Withdrawn;
            if strategy == Strategy::Frozen {
                assert!(!withdrawn, "a frozen C stays serving");
                assert_eq!(complete, planted, "{ended:?}");
            } else if !planted {
                assert!(!complete, "{strategy:?}: {ended:?}");
            }
            assert_eq!(get.bytes.is_empty(), !planted, "the bytes surfaced");
            assert_eq!(
                (c.unrouted > refused, get.admitted > 0),
                (!planted, planted),
                "the route refused the reply's frames at receive"
            );
            if planted {
                assert_eq!(
                    get.bytes,
                    content(1, first(1)),
                    "the reply's bytes surfaced"
                );
                let exposed = complete || matches!(ended.outcome, Fetched::Incomplete(_));
                assert!(exposed, "{strategy:?}: {ended:?}");
            } else {
                let Some(Event::Read { answer, .. }) = world.events.last() else {
                    panic!("{strategy:?}: the GET added no read to the history");
                };
                let dropped = matches!(answer, Answer::Unanswered(Decider::Session));
                assert!(
                    dropped && ended.sent,
                    "{strategy:?}: the GET the client sent joins as no reply, with no frame admitted"
                );
            }
        });
        if planted {
            let rule = "a client accepted a response tagged below its high-water";
            assert_eq!(violated(world.judged()), (Obligation::History, rule));
        } else {
            let accounts = world
                .judged()
                .unwrap_or_else(|verdict| panic!("{verdict:?}"));
            let served: Vec<_> = accounts.iter().map(|a| (a.tenure.a, a.served)).collect();
            assert_eq!(served, [(10, 4), (12, 4)]);
        }
    }
}

/// C serves, D takes the volume over and preempts C, and C, still running, starts a fill, with the harness's
/// Reservation Conflict script as `scripts_conflict` says; D then serves the whole cut. Returns the world, whether
/// the media changed, and C's authority report and readiness after the fill.
fn deposed_fill(
    scripts_conflict: bool,
    detaches: bool,
) -> (World, bool, crate::storage::AuthorityReport, Readiness) {
    let mut world = World::new(4, false);
    let (changed, authority, readiness) = serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4);
        c.owner.replaced();
        world.designate_fresh();
        c.idle_device();
        let (taken, _) = world.takeover(d_host());
        assert!(taken.is_ok() && c.deposed());
        let media = world.a.media.borrow().clone();
        let writes = c.control.accepted(Operation::Write);
        (c.scripts_conflict, c.detaches) = (scripts_conflict, detaches);
        assert!(!c.fill(world, 9), "the deposed fill publishes nothing");
        assert!(
            c.control.accepted(Operation::Write) > writes,
            "the fill reached the device"
        );
        let changed = world.a.media.borrow()[..] != media[..];
        let (authority, readiness) = (c.owner.authority_report(), c.owner.readiness());
        let taken = taken.expect("D's takeover");
        serve(world, taken, Source::Named, |world, d, _| {
            assert_eq!(d.read_all(world), [1, 2, 3, 4]);
        });
        assert!(
            write_guard::arm(true),
            "D's tenure restores C's armed state when it ends"
        );
        (changed, authority, readiness)
    });
    assert!(
        !write_guard::arm(false),
        "C's tenure restores the unarmed state it started from"
    );
    (world, changed, authority, readiness)
}

/// A deposed tenure's write after its successor's fence. C serves, D takes the volume over and preempts C, and C,
/// still running, starts a fill: its write reaches the device and completes with Reservation Conflict, so the fill
/// publishes nothing, the media is as it was, C's authority withdraws on the conflict and its volume stops
/// serving. D serves the whole cut. The ownership steps show C's fence before D's, C's write accepted after D's
/// fence, C's withdrawal right after a `Commands` step of C, a turn of C while withdrawn, and D's recovery from the
/// cut.
#[test]
fn a_deposed_tenures_fill_after_the_successors_fence_writes_nothing_and_withdraws_it() {
    use crate::failover::serving::State;
    use crate::storage::AuthorityRefusal;
    let (world, changed, authority, readiness) = deposed_fill(true, true);
    assert!(!changed, "no deposed write landed");
    assert!(world.guarded.checked > 0, "the guard checked C's write");
    assert_eq!(
        (authority.state, authority.refusal),
        (State::Withdrawn, Some(AuthorityRefusal::Conflict))
    );
    assert_ne!(readiness, Readiness::Live);
    let accounts = world
        .judged()
        .unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let served: Vec<_> = accounts.iter().map(|a| (a.tenure.a, a.served)).collect();
    assert_eq!(served, [(10, 4), (12, 4)]);
    let (c, d) = (Tenure { g: 3, a: 10 }, Tenure { g: 3, a: 12 });
    let steps = world.steps.borrow();
    let at = |wanted: &Step| steps.list.iter().position(|step| step == wanted);
    let fenced = |tenure| Step::Fenced {
        tenure,
        durable: Some(CUT),
    };
    let (c_fence, d_fence) = (at(&fenced(c)), at(&fenced(d)));
    assert!(
        c_fence.is_some() && c_fence < d_fence,
        "C's fence precedes D's"
    );
    let d_fence = d_fence.expect("D's fence");
    let commands_of_c = |step: &Step| match step {
        Step::Commands {
            tenure, accepted, ..
        } if *tenure == c => Some(*accepted),
        _ => None,
    };
    let floor = (steps.list[..d_fence].iter().rev())
        .find_map(commands_of_c)
        .expect("a turn of C before D's fence");
    assert!(
        (steps.list[d_fence..].iter().filter_map(commands_of_c)).any(|accepted| accepted > floor),
        "C's write was accepted after D's fence"
    );
    let withdrawn = at(&Step::Withdrawn { tenure: c }).expect("C's withdrawal");
    let withdrawals = (steps.list.iter()).filter(|step| **step == Step::Withdrawn { tenure: c });
    assert_eq!(
        withdrawals.count(),
        1,
        "C's first withdrawal alone is a step"
    );
    assert!(commands_of_c(&steps.list[withdrawn - 1]).is_some());
    assert!(
        (steps.list[withdrawn + 1..].iter()).any(|step| commands_of_c(step).is_some()),
        "C took a turn while withdrawn"
    );
    assert!(
        at(&Step::Recovered {
            tenure: d,
            cut: Some(CUT)
        })
        .is_some_and(|recovered| recovered > d_fence)
    );
}

/// The device accepts C's write after D's fence, and the write changes the media. The history fails "a deposed
/// tenure's medium command, accepted after its successor's fence, succeeded". In the deposed-fill history, the device
/// completes C's write with Reservation Conflict.
#[test]
fn control_a_deposed_fill_with_no_fence_lands_and_fails_one_owner_at_a_time() {
    let (world, changed, _, _) = deposed_fill(false, false);
    assert!(changed, "the deposed write landed");
    let rule = "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
    assert_eq!(violated(world.judged()), (Obligation::Restart, rule));
}

#[test]
fn a_deposed_tenure_s_fill_fails_behind_its_host_s_mark_with_the_reservation_script_off() {
    let (world, changed, _, _) = deposed_fill(false, true);
    assert!(!changed, "a write of the marked host landed");
    let accounts = world
        .judged()
        .unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let served: Vec<_> = accounts.iter().map(|a| (a.tenure.a, a.served)).collect();
    assert_eq!(served, [(10, 4), (12, 4)]);
}

#[test]
fn a_host_is_detached_behind_a_bound_gone_entry_or_a_marked_ended_one_alone() {
    use crate::failover::records::{AttachmentEvent, EventKind};
    use EventKind::{Attach, Detach, Ended, Force, Gone};
    let host = c_host();
    let rows: [(&[(EventKind, bool)], bool); 9] = [
        (&[(Attach, true)], false),
        (&[(Ended, true)], false),
        (&[(Ended, true), (Detach, false)], true),
        (&[(Ended, false), (Detach, false)], false),
        (&[(Gone, true)], true),
        (&[(Gone, true), (Detach, false)], true),
        (&[(Gone, false)], false),
        (&[(Detach, false)], false),
        (&[(Gone, true), (Force, false)], false),
    ];
    for (kinds, detached) in rows {
        let mut held = restart_tests::volume_record();
        held.events = (0..)
            .zip(kinds)
            .map(|(seq, &(kind, bound))| AttachmentEvent {
                seq,
                kind,
                host,
                era: crate::failover::records::ERA,
                instance: bound.then(|| crate::failover::sim::instance_of_host(host)),
            })
            .collect();
        assert_eq!(detached_in(&held, host), detached, "{kinds:?}");
        assert!(!detached_in(&held, d_host()), "{kinds:?}: another host");
    }
}

#[test]
fn a_registered_holder_s_fill_lands_beside_another_host_s_mark_and_fails_behind_its_own() {
    use crate::failover::records::VolumeRecord;
    use crate::storage::AuthorityRefusal;
    for own_mark in [false, true] {
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            assert!(c.open_suffix(&world.records));
            world.designate_fresh();
            c.idle_device();
            if own_mark {
                crate::failover::takeover::tests::fence_of(&world.records, world.shard);
            }
            let key = crate::storage::store::Key::Volume(c.volume);
            let held = world
                .records
                .0
                .borrow()
                .current(&key)
                .map(|item| item.value.clone());
            let held = VolumeRecord::decode(&held.expect("the volume's record")).unwrap();
            let marked = [restart_tests::host(), c_host()].map(|host| held.fenced(host));
            assert_eq!(marked, [true, own_mark], "the displaced hosts' marks");
            assert!(!c.deposed(), "C holds the reservation");
            let media = world.a.media.borrow().clone();
            let writes = c.control.accepted(Operation::Write);
            (c.scripts_conflict, c.detaches) = (false, true);
            assert_eq!(c.fill(world, 9), !own_mark, "own mark {own_mark}");
            assert!(
                c.control.accepted(Operation::Write) > writes,
                "own mark {own_mark}: the fill reached the device"
            );
            assert!(!c.deposed());
            let changed = world.a.media.borrow()[..] != media[..];
            assert_eq!(changed, !own_mark, "own mark {own_mark}");
            let refusal = c.owner.authority_report().refusal;
            let conflict = own_mark.then_some(AuthorityRefusal::Conflict);
            assert_eq!(refusal, conflict, "own mark {own_mark}");
        });
    }
}

#[test]
fn a_deposed_tenure_s_fill_fails_at_the_reservation_with_the_mark_s_refusal_off() {
    let (world, changed, _, _) = deposed_fill(true, false);
    assert!(!changed, "a write of the preempted host landed");
    let accounts = world
        .judged()
        .unwrap_or_else(|verdict| panic!("{verdict:?}"));
    let served: Vec<_> = accounts.iter().map(|a| (a.tenure.a, a.served)).collect();
    assert_eq!(served, [(10, 4), (12, 4)]);
}

/// The client's high-water spans every key of the shard. When the client's read of the first object of the second
/// group records no high-water, below the successor's tenure the reads of the first group recorded, each group's
/// judgment still passes, since the falling reads lie in different groups, and the whole history's client judgment
/// fails "a client's recorded high-water fell". Unchanged, the history passes.
#[test]
fn a_high_water_that_falls_across_key_groups_fails_the_client_judgment() {
    for fallen in [false, true] {
        let mut world = World::new(4, false);
        serve_taken(&mut world, c_host(), |world, serving, _| {
            assert_eq!(serving.read_all(world).len(), 4);
        });
        let groups = world.key_groups();
        if fallen {
            let second = groups[1][0];
            let read = (world.events.iter_mut())
                .find(|event| matches!(event, Event::Read { n, .. } if *n == second));
            let Some(Event::Read { high_water, .. }) = read else {
                panic!("a read of object {second}");
            };
            *high_water = None;
        }
        for group in &groups {
            let judged = world.judged_group(group);
            assert!(judged.is_ok(), "{fallen}: {group:?}: {judged:?}");
        }
        if fallen {
            let rule = "a client's recorded high-water fell";
            assert_eq!(violated(world.judged()), (Obligation::History, rule));
        } else {
            assert_eq!(account(world.judged()).served, 4);
        }
    }
}

/// The control "count a cold start as success": a successor that attaches the taken volume with no warm source
/// writes its own roots, opens and serves, every GET a miss; the history fails "host loss replaced a retained cut
/// with a cold start" though every answer is a safe miss. The ownership monitor over the world's steps fails "a
/// successor recovered from a cut other than the one its volume last made durable": the fence's durable cut is the
/// cut the record names, and the cold attach recovers from none.
#[test]
fn control_a_cold_start_after_host_loss_fails_though_every_lookup_misses() {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    serve(
        &mut world,
        taken,
        Source::Cold,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "the cold attach opens");
            assert!(
                serving.resident().is_empty(),
                "the cold attach holds nothing"
            );
            assert!(serving.read_all(world).is_empty(), "every lookup misses");
        },
    );
    let rule = "host loss replaced a retained cut with a cold start";
    assert_eq!(violated(world.judged()), (Obligation::Restart, rule));
    let recovered =
        "a successor recovered from a cut other than the one its volume last made durable";
    assert_eq!(
        violated(world.ownership()),
        (Obligation::Restart, recovered)
    );
}

/// A refusal row excuses no key group once its tenure used the cut in another: the group's own history lacks that use,
/// and [`World::unused`] reads it from the whole one. The refused tenure's miss of object 1 keeps the retained set of
/// objects 3 and 4, which no read of the history names.
#[test]
fn a_refused_load_that_answered_a_get_in_another_key_group_excuses_no_group() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let (tenure, cut) = (Tenure { g: 3, a: 10 }, CUT);
    let unit = crate::storage::warm_sim::block_unit(0);
    for answered in [false, true] {
        let mut world = World::new(4, false);
        world.events.push(Event::Damaged { unit });
        let cuts = Some(cut);
        world.events.push(Event::Activate { tenure, cut: cuts });
        world.events.push(Event::LoadRefused { tenure, cut, unit });
        if answered {
            world.events.push(missed(1, tenure));
        }
        let judged = [&[1, 2], &[3, 4]].map(|group| world.judged_group(group));
        if answered {
            for judged in judged.into_iter().chain([world.judged_history()]) {
                assert_eq!(violated(judged), (Obligation::Restart, lost));
            }
        } else {
            for account in judged.map(account) {
                assert_eq!((account.members, account.excused.len()), (2, 2));
            }
            let whole = account(world.judged_history());
            let counts = (whole.members, whole.served, whole.dropped);
            assert_eq!((counts, whole.excused.len()), ((4, 0, 0), 4));
        }
    }
}

#[test]
fn a_drop_behind_a_restore_or_a_read_in_another_key_group_keeps_every_groups_retained_set() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let tenure = Tenure { g: 3, a: 10 };
    let refused = |objects| {
        let mut world = World::new(objects, false);
        let cut = Some(CUT);
        world.events.push(Event::Activate { tenure, cut });
        world
    };
    // The seeded cut holds one entry of each object. Three objects make key groups of two and one, four make two
    // groups of two; the account of the one activation sums the dropped count over the groups. The sizes are
    // those `World::key_groups` returns. That the whole-history judgment judges the keys of a returned group
    // together is held by the case of a group whose keys together pass the oracle's row bound.
    for (objects, groups, entries) in [(3, [2, 1], 3), (4, [2, 2], 4)] {
        let mut unused = refused(objects);
        let sizes: Vec<usize> = unused.key_groups().iter().map(Vec::len).collect();
        assert_eq!(sizes, groups, "the key groups of {objects} objects");
        unused.events.push(Event::Read {
            n: 1,
            tenure,
            high_water: Some(tenure),
            answer: Answer::Refused,
        });
        unused.events.push(Event::Dropped {
            tenure,
            cut: CUT,
            cause: LoadCause::Saved,
        });
        let summed = account(unused.judged_history());
        assert_eq!(
            (summed.members, summed.dropped),
            (0, entries),
            "{objects} objects"
        );
    }
    let restore = Event::Restore {
        n: 1,
        label: first(1),
        tenure,
        cut: CUT,
    };
    let invalidated = Event::Invalidate {
        n: 1,
        tenure: Some(tenure),
    };
    // An untagged invalidation belongs to the tenure active when it runs, here the refusing tenure.
    let untagged = Event::Invalidate { n: 1, tenure: None };
    let published = |tenure| Event::Publish {
        n: 200,
        label: first(200),
        tenure,
    };
    let uses = [
        restore,
        missed(1, tenure),
        invalidated,
        untagged,
        published(Some(tenure)),
        published(None),
    ];
    // Each use keeps the retained set of every group. The pairs `[1, 2]` and `[3, 4]` are projections this case
    // makes on purpose, the second of objects that no use names; the world's own key groups follow its listed
    // order, and the whole-history judgment, which judges those, returns the first violation of a group. A
    // publication by the refusing tenure is of object 200, which the world lists as a fill lists its object:
    // behind the four seeded objects, in a key group of its own, whose history holds no captured entry and
    // passes.
    for (at, used) in uses.into_iter().enumerate() {
        let mut world = refused(4);
        let published = match used {
            Event::Publish { n, .. } => Some(n),
            _ => None,
        };
        world.objects.extend(published.map(|n| Object {
            n,
            units: None,
            later: None,
        }));
        world.events.push(used);
        world.events.push(Event::Dropped {
            tenure,
            cut: CUT,
            cause: LoadCause::Saved,
        });
        for group in [[1, 2], [3, 4]] {
            assert_eq!(
                violated(world.judged_group(&group)),
                (Obligation::Restart, lost),
                "use {at}: {group:?}"
            );
        }
        if let Some(n) = published {
            assert_eq!(world.key_groups().last(), Some(&vec![n]), "use {at}");
            let own = account(world.judged_group(&[n]));
            assert_eq!((own.members, own.dropped), (0, 0), "use {at}");
        }
        assert_eq!(
            violated(world.judged_history()),
            (Obligation::Restart, lost),
            "use {at}"
        );
    }
    // A durable eviction of object 1 by the refusing tenure is a use in every group. A nondurable eviction leaves
    // the drop counted.
    let stale = "a recovery-time stale refusal stood in for a recorded eviction";
    for durable in [true, false] {
        let mut world = refused(4);
        world.events.push(Event::Evict {
            n: 1,
            label: first(1),
            durable,
        });
        world.events.push(Event::Dropped {
            tenure,
            cut: CUT,
            cause: LoadCause::Saved,
        });
        for (group, rule) in [([1, 2], stale), ([3, 4], lost)] {
            let judged = world.judged_group(&group);
            if durable {
                assert_eq!(violated(judged), (Obligation::Restart, rule), "{group:?}");
            } else {
                let counted = account(judged);
                assert_eq!((counted.members, counted.dropped), (0, 2), "{group:?}");
            }
        }
    }
}

#[test]
fn a_drop_behind_a_hit_on_an_uncaptured_key_of_another_group_fails_the_whole_history() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let tenure = Tenure { g: 3, a: 10 };
    let next = Tenure { g: 3, a: 12 };
    for cold in [false, true] {
        let mut world = World::new(4, false);
        let (n, label) = (200, first(200));
        world.events.push(Event::Publish {
            n,
            label,
            tenure: None,
        });
        world.objects.push(Object {
            n,
            units: None,
            later: None,
        });
        assert_eq!(world.key_groups().last(), Some(&vec![n]));
        let cut = Some(CUT);
        world.events.push(Event::Activate { tenure, cut });
        world.events.push(Event::Read {
            n,
            tenure,
            high_water: Some(tenure),
            answer: Answer::Hit(label, content(n, label)),
        });
        world.events.push(Event::Dropped {
            tenure,
            cut: CUT,
            cause: LoadCause::Saved,
        });
        if cold {
            let (tenure, cut) = (next, None);
            world.events.push(Event::Activate { tenure, cut });
        }
        assert_eq!(
            violated(world.judged()),
            (Obligation::Restart, lost),
            "cold successor {cold}"
        );
    }
}

/// The seeded cut's record lets a group that holds none of its keys judge an activation of it. Before the host loss
/// the history gains object 200, which the seeded checkpoint does not hold and which stands alone in its group, and
/// a second recorded cut that captured it. C's takeover reads a record that names the seeded checkpoint, loads it
/// warm and serves the four seeded objects; object 200 misses. Its group's history holds a capture before the
/// activation and no entry of the activated cut, and the history passes with the four retained members served: the
/// seeded cut's retained set in that group is empty. In the control the seeded cut's record is taken out of the
/// events before the takeover, and the same history fails "host loss activated a cut no capture recorded".
#[test]
fn an_activation_of_the_seeded_cut_is_judged_against_it_in_a_group_it_holds_no_key_of() {
    for recorded in [true, false] {
        let mut world = World::new(4, false);
        let (n, label) = (200, first(200));
        let tenure = None;
        world.events.push(Event::Publish { n, label, tenure });
        world.objects.push(Object {
            n,
            units: None,
            later: None,
        });
        assert_eq!(world.key_groups().last(), Some(&vec![n]));
        let seeded = world.checkpoint_named().expect("the seeded checkpoint");
        let other = NamedCheckpoint {
            capture: seeded.capture + 1,
            ..seeded
        };
        let cut = world.cut_of(other);
        assert_ne!(cut, CUT, "the second checkpoint has a cut of its own");
        world.record_cut(other, cut);
        let (row, payload) = world.units(1);
        let units = (row + 64, payload + 64);
        world.events.push(Event::Captured {
            n,
            label,
            units,
            cut,
            version: 0,
        });
        if !recorded {
            let before = world.events.len();
            (world.events).retain(|event| !matches!(event, Event::Cut { cut } if *cut == CUT));
            assert_eq!(world.events.len(), before - 1, "the seeded cut's record");
        }
        let served = serve_taken(&mut world, c_host(), |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "{recorded}");
            serving.read_all(world)
        });
        assert_eq!(served, [1, 2, 3, 4], "{recorded}");
        if recorded {
            let account = account(world.judged());
            assert_eq!((account.members, account.served), (4, 4));
        } else {
            let rule = "host loss activated a cut no capture recorded";
            assert_eq!(violated(world.judged()), (Obligation::Restart, rule));
        }
    }
}

/// The control "a cut record vouches for a recovery": a cut record excuses no recovery from a cut the store did not
/// name. C's takeover fences on a record that names the seeded checkpoint, attaches with no warm source and serves
/// nothing, every GET a miss, as in the cold-start control. The events are then altered to disguise the cold start
/// as a recovery from a cut of no entry: the activation and the `Recovered` step name a second cut, and the history
/// fails "host loss activated a cut no capture recorded" until a cut record of that cut precedes the activation.
/// With the record the history rows pass, since the retained set of a recorded cut of no entry is empty, and the
/// ownership monitor fails "a successor recovered from a cut other than the one its volume last made durable": the
/// fence's durable cut is the seeded one. `World::judged` returns the monitor's verdict.
#[test]
fn control_a_cut_record_of_a_cut_the_store_did_not_name_fails_the_ownership_monitor() {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    let tenure = serve(
        &mut world,
        taken,
        Source::Cold,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "the cold attach opens");
            assert!(serving.read_all(world).is_empty(), "every lookup misses");
            serving.tenure
        },
    );
    let cut = CutId(CUT.0 + 1);
    let unnamed = Some(cut);
    let at = (world.events.iter()).position(|event| matches!(event, Event::Activate { .. }));
    let at = at.expect("the activation");
    let cold = matches!(world.events[at], Event::Activate { cut: None, .. });
    assert!(cold, "the cold attach activated from no cut");
    world.events[at] = Event::Activate {
        tenure,
        cut: unnamed,
    };
    for step in &mut world.steps.borrow_mut().list {
        if let Step::Recovered { cut, .. } = step {
            *cut = unnamed;
        }
    }
    let unrecorded = "host loss activated a cut no capture recorded";
    assert_eq!(
        violated(world.judged_history()),
        (Obligation::Restart, unrecorded)
    );
    world.events.insert(at, Event::Cut { cut });
    let account = account(world.judged_history());
    assert_eq!((account.tenure, account.members), (tenure, 0));
    let recovered =
        "a successor recovered from a cut other than the one its volume last made durable";
    assert_eq!(violated(world.judged()), (Obligation::Restart, recovered));
}

/// The takeover's tenure, attached with its entries found as `attached`, once its bootstrap ended.
fn attached_from<'w>(
    world: &mut World,
    ground: (&'w Grounds, &'w Pools<'w>),
    attached: Source,
) -> Serving<'w> {
    let (taken, _) = world.takeover(c_host());
    let mut serving = open(world, ground, taken.expect("the takeover"), attached, 0);
    let _inline = Inline::set();
    for _ in 0..2_000 {
        if !serving.owner.readiness().initializing() {
            break;
        }
        serving.step();
    }
    assert!(
        !serving.owner.readiness().initializing(),
        "the bootstrap finished"
    );
    serving
}

/// `activate` stops an attach whose device writes contradict a named source. The takeover's tenure attaches with
/// no warm source, as a tenure whose shard record names no checkpoint does, and writes its own roots. Activated
/// from `Source::Named`, it is a cold attach under a named source.
#[test]
#[should_panic(expected = "an attach from a named warm source wrote")]
fn activate_stops_a_cold_attach_under_a_named_source() {
    let mut world = World::new(4, false);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Cold);
    activate(&mut world, &mut serving, Source::Named);
}

/// `activate` stops an attach that opened with no device write under no source. The takeover's tenure loads from
/// its warm source, which commits with no root write, and opens. Activated from `Source::Cold`, it is an attach
/// that serves roots a cold bootstrap would have rewritten.
#[test]
#[should_panic(expected = "an attach with no warm source opened before it wrote its roots")]
fn activate_stops_an_attach_that_opened_with_no_write_under_no_source() {
    let mut world = World::new(4, false);
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
    activate(&mut world, &mut serving, Source::Cold);
}

/// The control "shrink coverage". A acknowledges an INVALIDATE of one object and then of another on the same
/// coverage page, each page value computed by `page_coverage::merged` through `merge`, the rule every coverage
/// write runs, `Fencing::cover_page` included. Both objects miss after the takeover and the history passes. With
/// `merge` keeping the new entry alone, `SHRINKS`, the second write drops the first object's coverage, the successor
/// restores and serves that object, and the history fails "a recorded restore of a covered version".
#[test]
fn control_a_coverage_write_that_drops_an_entry_serves_a_covered_version_and_fails() {
    use crate::storage::page_coverage::SHRINKS;
    for planted in [false, true] {
        let mut world = World::new(6, false);
        let numbers: Vec<u8> = world.objects.iter().map(|object| object.n).collect();
        let shared = numbers.iter().find_map(|&x| {
            let same = |y: &&u8| **y != x && world.page_key(**y) == world.page_key(x);
            numbers.iter().find(same).map(|&y| (x, y))
        });
        let (x, y) = shared.expect("two objects share a coverage page");
        world.invalidate(x);
        SHRINKS.with(|plant| plant.set(planted));
        world.invalidate(y);
        SHRINKS.with(|plant| plant.set(false));
        let served = serve_taken(&mut world, c_host(), |world, serving, _| {
            serving.read_all(world)
        });
        assert_eq!(
            served.contains(&x),
            planted,
            "the fault is reached only under the plant"
        );
        assert!(!served.contains(&y));
        if planted {
            let rule = "a recorded restore of a covered version";
            assert_eq!(violated(world.judged()), (Obligation::History, rule));
        } else {
            assert_eq!(account(world.judged()).served, 4);
        }
    }
}

/// The control "open FILLs before allocator commit". After a warm takeover reaches `Live` and the tenure opens its
/// suffix, a fill through the owner places outside the restored extents, and the cut and the new object both serve.
/// With the warm bootstrap's hold skipping the restore of the restored extents into the allocator,
/// `HOLD_SKIPS_RESTORE`, the allocator holds the state a fill admitted before the allocator's commit would find: the
/// fill places over a restored payload unit, the object there is never served though no fault was injected, and the
/// history fails "a retained entry outside every damage set was never served after host loss". The readiness order
/// is unchanged under the plant.
#[test]
fn control_fills_opened_before_the_allocator_holds_the_cut_overwrite_it_and_fail() {
    use crate::storage::warm_sim::HOLD_SKIPS_RESTORE;
    for planted in [false, true] {
        let mut world = World::new(4, false);
        let (taken, _) = world.takeover(c_host());
        let taken = taken.expect("the takeover");
        HOLD_SKIPS_RESTORE.with(|plant| plant.set(planted));
        let (served, restored, filled) = serve(
            &mut world,
            taken,
            Source::Named,
            |world, serving, outcome| {
                HOLD_SKIPS_RESTORE.with(|plant| plant.set(false));
                assert_eq!(outcome, MetadataOutcome::Open);
                assert!(
                    serving.open_suffix(&world.records),
                    "the tenure's suffix opens"
                );
                let mut restored = Vec::new();
                (serving.storage.held_extents_into(&mut restored)).expect("a live pool");
                let mut facts = Vec::new();
                (serving.storage.slot_facts_into(&mut facts)).expect("a live pool");
                restored.retain(|extent| facts[extent.holder.slot_index()].resident);
                assert_eq!(restored.len(), 4, "the cut's four slots are resident");
                assert!(serving.fill(world, 9));
                let mut after = Vec::new();
                (serving.storage.held_extents_into(&mut after)).expect("a live pool");
                after.retain(|extent| !restored.contains(extent));
                let [filled] = &after[..] else {
                    panic!("the fill holds the one slot outside the cut: {after:?}");
                };
                (serving.read_all(world), restored, filled.holder)
            },
        );
        let Guarded {
            first: conflict,
            skipped,
            checked,
        } = world.guarded;
        assert_eq!(skipped, 0, "the lens skipped no slot");
        assert!(checked > 0, "the guard checked the fill's writes");
        if planted {
            let overwrote = served.contains(&9) && served.len() < 5;
            assert!(overwrote, "the fill overwrote a restored unit: {served:?}");
            let rule = "a retained entry outside every damage set was never served after host loss";
            assert_eq!(violated(world.judged()), (Obligation::Restart, rule));
            let conflict = conflict.expect("the guard recorded the fill's write");
            let w1 = "a payload write overlapped an extent another slot holds";
            assert_eq!(conflict.rule, w1);
            let restored_holder = restored
                .iter()
                .any(|extent| extent.holder == conflict.holder);
            assert!(
                restored_holder,
                "the holder is a slot restored resident before the fill"
            );
            let index = (world.a.entries.iter())
                .position(|entry| entry.allocation == conflict.holder.record_tag())
                .expect("the holder is an allocation tenure A captured");
            let (_, payload) = world.objects[index].units.expect("a captured object");
            let unit = u64::from(payload) * IO_UNIT as u64;
            let range = conflict.range;
            assert!(
                range.start() < unit + IO_UNIT as u64 && unit < range.end(),
                "the write overlaps the holder's captured payload unit"
            );
            let lost = world.objects[index].n;
            assert!(
                !served.contains(&lost),
                "the overwritten object is never served"
            );
            assert_eq!(conflict.writer, filled, "the writer is the fill's own slot");
        } else {
            assert_eq!(conflict, None, "the unplanted fill overlaps no held extent");
            assert_eq!(served, [1, 2, 3, 4, 9]);
            assert_eq!(account(world.judged()).served, 4);
        }
    }
}

/// A delayed landing of an earlier checkpoint's unit, and the control "reuse capture identity". The earlier
/// checkpoint's row for the last object names another key, which the cut never captured. A unit of the tenure's
/// capture 8 landed over the named slot fails the reader's identity check, and its objects are lost to that
/// injected unit alone. A stage of the same entries under the named capture's identity is refused before any unit
/// is encoded, so nothing can land and the whole cut serves. With the reservation admitting a capture identity the
/// set already found named, the stage encodes its units on another slot, since the named slot is unavailable to a
/// reservation. The test lands one of those units over the named slot: a misdirected write, the fault a hostile
/// device profile injects, recorded as a damage row. It passes the reader, the successor restores the uncaptured
/// key, and the history fails "a recovery restored an entry its cut never captured".
#[test]
fn control_a_reused_capture_identity_restores_an_entry_the_cut_never_captured_and_fails() {
    use crate::storage::checkpoint::{PLANT, Plant, ReserveRefusal, StageRefusal};
    use crate::storage::warm_sim::{layout, restaged, stale_landing};
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Arm {
        EarlierCapture,
        ReuseRefused,
        ReusePlanted,
    }
    for arm in [Arm::EarlierCapture, Arm::ReuseRefused, Arm::ReusePlanted] {
        let mut world = World::new(50, false);
        let last = world.a.entries.len() - 1;
        let (row, _) = world.units(world.objects[last].n);
        let mut earlier = world.a.entries.clone();
        earlier[last].key = object_key(200);
        let data_unit = row
            - crate::failover::records::FIRST_SLOT_UNIT as u32
            - world.a.named.slot * layout().slot_units;
        let landed = match arm {
            Arm::EarlierCapture => {
                let (media, named) = (&world.a.media, world.a.named);
                stale_landing(media, named, &earlier, data_unit);
                true
            }
            Arm::ReuseRefused | Arm::ReusePlanted => {
                let planted = (arm == Arm::ReusePlanted).then_some(Plant::CaptureReuse);
                PLANT.with(|plant| plant.set(planted));
                let staged = restaged(world.a.named, &earlier);
                PLANT.with(|plant| plant.set(None));
                match staged {
                    Ok((slot, units)) => {
                        assert_ne!(slot, world.a.named.slot, "the stage takes another slot");
                        world.land(row, &units[data_unit as usize]);
                    }
                    Err(refusal) => {
                        let capture = StageRefusal::Reserve(ReserveRefusal::Capture);
                        assert_eq!(refusal, capture);
                    }
                }
                arm == Arm::ReusePlanted
            }
        };
        if landed {
            world.events.push(Event::Damaged { unit: row });
        }
        world.events.push(Event::Publish {
            n: 200,
            label: first(200),
            tenure: None,
        });
        world.objects.push(Object {
            n: 200,
            units: None,
            later: None,
        });
        let lost = world.on_unit(row);
        let (failed, served) = serve_taken(&mut world, c_host(), |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open);
            let failed = serving.owner.recovery_report().warm.failed_units;
            (failed, serving.read_all(world))
        });
        let rejected = u32::from(arm == Arm::EarlierCapture);
        assert_eq!(
            failed, rejected,
            "{arm:?}: the reader rejects only the earlier capture's unit"
        );
        match arm {
            Arm::ReusePlanted => {
                let rule = "a recovery restored an entry its cut never captured";
                assert_eq!(violated(world.judged()), (Obligation::Restart, rule));
            }
            Arm::ReuseRefused => {
                let account = account(world.judged());
                assert_eq!((account.members, account.served), (50, 50));
            }
            Arm::EarlierCapture => {
                assert!(lost.iter().all(|n| !served.contains(n)));
                let account = account(world.judged());
                assert_eq!((account.members, account.excused.len()), (50, lost.len()));
                assert_eq!(account.served as usize, 50 - lost.len());
            }
        }
    }
}

/// The later label of object 2 in a [`suffixed`] shard.
const SECOND: Label = Label(102);

/// The suffix chain the record of a [`suffixed`] shard names before A's suffix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Chain {
    /// The earlier tenure's suffix alone; A's `E` is 4.
    Short,
    /// That suffix and one unwritten block of each of the three tenures between: the chain at its cap; A's `E` is 5.
    Full,
    /// `Full` created without the earlier tenure's suffix.
    WithoutOldest,
}

/// How A's suffix reaches the media and the record in [`suffixed`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Suffix {
    /// The blocks are on the media and the store certified the suffix to its durable end.
    Certified,
    /// The blocks are on the media and the store holds the suffix uncertified.
    Landed,
    /// The blocks never reached the media and the store holds the suffix uncertified.
    Unwritten,
}

/// A shard whose cut is a checkpoint and a chain of suffixes one lap into the delta region. The tenure before A
/// captured objects `1..=4` and then published a second label of object 2; the test places its suffix's one
/// block, the replacement's record, on the lap's first unit. `chain` says which suffixes the record names. A, the owner the record names,
/// then evicts objects `3..3 + evictions`, one removal record a block, from the lap's last unit on: the store
/// records the suffix by `reserve_unbound`, a `SuffixLog` over the record's floor seals the blocks, and `suffix`
/// says whether they land and are certified. An eviction the store or the log refused happened to no entry and
/// enters no history. Returns the shard and what A's appender did.
fn suffixed(evictions: u8, suffix: Suffix, chain: Chain) -> (World, Appended) {
    suffixed_of(4, evictions, suffix, chain)
}

/// [`suffixed`] over a cut of the objects `1..=count`.
fn suffixed_of(count: u8, evictions: u8, suffix: Suffix, chain: Chain) -> (World, Appended) {
    use crate::failover::records::Suffix as Recorded;
    use crate::storage::warm_sim::{
        append_suffix, block_unit, region, removal_of, replacement_unit, shard_store_with,
        suffix_block, tenure_replacing,
    };
    let session = |attempts: u32| crate::storage::session_at(3, attempts).get();
    let replaced = Some((2, content(2, SECOND)));
    let capturing = crate::storage::session_at(3, 0);
    let before = capturing.get();
    let (a, replace) = tenure_replacing(capturing, count, |n| content(n, first(n)), replaced);
    let replace = replace.expect("the replacement's record");
    let new_unit = replacement_unit(&replace);
    let lap = region();
    // A tenure between reserved one block and wrote none: an uncertified tail.
    let unwritten = |attempts: u32| Recorded {
        session: session(attempts),
        start: lap + u64::from(attempts),
        certified: lap + u64::from(attempts),
        end: lap + u64::from(attempts) + 1,
    };
    let mut recorded = vec![Recorded {
        session: before,
        start: lap,
        certified: lap + 1,
        end: lap + 1,
    }];
    if chain != Chain::Short {
        recorded.extend([unwritten(1), unwritten(2), unwritten(3)]);
    }
    if chain == Chain::WithoutOldest {
        recorded.remove(0);
    }
    let attempts = if chain == Chain::Short { 4 } else { 5 };
    let records = shard_store_with(a.named, false, attempts, (lap, &recorded));
    let removals: Vec<_> = (3..3 + evictions)
        .map(|n| {
            let entry = a.entries.iter().find(|entry| entry.key == object_key(n));
            removal_of(entry.expect("a captured object"))
        })
        .collect();
    let later = |n: u8| (n == 2).then_some((SECOND, new_unit));
    let mut world = World::over(a, records, false, later);
    world.land(block_unit(lap), &suffix_block(before, lap, &[replace]));
    let certify = suffix == Suffix::Certified;
    let appended = append_suffix(&world.records, 2 * lap - 1, &removals, certify);
    world.events.push(Event::Publish {
        n: 2,
        label: SECOND,
        tenure: None,
    });
    world.events.push(Event::Captured {
        n: 2,
        label: SECOND,
        units: (block_unit(lap), new_unit),
        cut: CUT,
        version: 0,
    });
    for (at, (lsn, bytes)) in appended.blocks.iter().enumerate() {
        let durable = suffix != Suffix::Unwritten;
        if durable {
            world.land(block_unit(*lsn), bytes);
        }
        let n = 3 + at as u8;
        world.events.push(Event::Evict {
            n,
            label: first(n),
            durable,
        });
    }
    (world, appended)
}

/// A takeover replays the checkpoint and the suffixes. Object 2 serves the bytes of the label that replaced the
/// captured one, the evicted object 3 misses and is no member of the retained set, and every other object serves
/// under its first label; a removal record on the media excludes its object whether or not the store certified its
/// suffix. When the removal record never reached the media, object 3 stays in the retained set and serves. Over
/// certified suffixes the warm load installs the three entries they leave, and the tenure that opens accepts no
/// device write and leaves the record's manifest and every unit of the media as the takeover found them.
#[test]
fn a_takeover_replays_the_suffixes_and_a_removal_that_never_landed_keeps_its_entry() {
    for suffix in [Suffix::Certified, Suffix::Landed, Suffix::Unwritten] {
        let (mut world, appended) = suffixed(1, suffix, Chain::Short);
        assert!(
            appended.unreserved.is_none() && appended.blocks.len() == 1,
            "{suffix:?}"
        );
        let found = (world.evidence().0, world.a.media.borrow().clone());
        let served = serve_taken(&mut world, c_host(), |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "{suffix:?}");
            if suffix == Suffix::Certified {
                assert_eq!(serving.owner.recovery_report().warm.installed, 3);
                assert_eq!(serving.control.accepted(Operation::Write), 0);
                assert_eq!(world.evidence().0, found.0, "the manifest is kept");
                assert!(
                    *world.a.media.borrow() == found.1,
                    "every unit of the media is as the takeover found it"
                );
            }
            serving.read_all(world)
        });
        assert!(
            world.served_label(2, SECOND),
            "{suffix:?}: object 2 serves its second label"
        );
        for n in [1, 4] {
            assert!(
                world.served_label(n, first(n)),
                "{suffix:?}: object {n} serves its first label"
            );
        }
        let kept = if suffix == Suffix::Unwritten { 4 } else { 3 };
        assert_eq!(served.contains(&3), kept == 4, "{suffix:?}: {served:?}");
        assert_eq!(
            world.missed(3),
            kept == 3,
            "{suffix:?}: the GET of the evicted object answers that it is missing"
        );
        let account = account(world.judged());
        assert_eq!(
            (account.members, account.served),
            (kept, kept),
            "{suffix:?}"
        );
        assert!(account.excused.is_empty(), "{suffix:?}");
    }
}

/// The tenure, the cut and the unit of each refusal row of `world`, in row order.
fn refusal_rows(world: &World) -> Vec<(Tenure, CutId, u32)> {
    let rows = world.events.iter().filter_map(|event| match event {
        Event::LoadRefused { tenure, cut, unit } => Some((*tenure, *cut, *unit)),
        _ => None,
    });
    rows.collect()
}

/// A damaged certified journal block refuses the whole load, the ruled bound of a damaged journal history, and the
/// history passes with every member of the refused cut excused by the block's recorded fault. The block is A's
/// removal of object 3, on which no member depends, or the earlier tenure's replacement of object 2. The members are
/// objects 1 and 4 under their first labels and object 2 under its second. The replacement's block holds the row of
/// object 2's second label, and no damaged unit holds another member: with the refusal row taken out, that row's
/// member alone stays excused. The warm load installs and restores nothing.
/// The record's manifest and every unit of the media, the damaged one with its damaged bytes, stay as the takeover
/// found them.
///
/// The control flips the same block and records no fault. The load refuses with the same report, no refusal row joins
/// the history, and the history fails "a retained entry outside every damage set was lost on host loss".
#[test]
fn a_damaged_certified_suffix_block_refuses_the_whole_load_and_excuses_every_member_of_the_cut() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    use crate::storage::warm_sim::{block_unit, region};
    let mut reported = None;
    for (lsn, recorded) in [
        (2 * region() - 1, true),
        (2 * region() - 1, false),
        (region(), true),
        (region(), false),
    ] {
        let (mut world, appended) = suffixed(1, Suffix::Certified, Chain::Short);
        assert!(
            appended.blocks.len() == 1,
            "block {lsn}: the store recorded A's suffix and its log sealed one removal block"
        );
        let intact = world.a.media.borrow().clone();
        let unit = block_unit(lsn);
        if recorded {
            world.corrupt(unit);
        } else {
            world.flip(unit);
        }
        let before = world.evidence();
        let damaged = world.a.media.borrow().clone();
        assert!(damaged != intact, "block {lsn}: the flip changed the media");
        let (outcome, tenure, report) =
            serve_taken(&mut world, c_host(), |world, serving, outcome| {
                assert!(serving.resident().is_empty(), "nothing was restored");
                let report = serving.owner.recovery_report().warm;
                assert_eq!((report.installed, report.suffix_damage), (0, 1));
                assert_eq!(serving.control.accepted(Operation::Write), 0);
                let recovered = Step::Recovered {
                    tenure: serving.tenure,
                    cut: Some(CUT),
                };
                assert!(
                    world.steps.borrow().list.contains(&recovered),
                    "the refused load's recovery is a step"
                );
                (outcome, serving.tenure, report)
            });
        assert_eq!(
            outcome,
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
            "block {lsn}: the load refuses"
        );
        assert_eq!(
            world.evidence().0,
            before.0,
            "the record keeps its manifest"
        );
        assert!(
            *world.a.media.borrow() == damaged,
            "block {lsn}: every unit of the media is as the takeover found it"
        );
        let rows = refusal_rows(&world);
        if !recorded {
            assert_eq!(
                Some((lsn, report)),
                reported,
                "block {lsn}: the same report"
            );
            assert_eq!(rows, [], "block {lsn}: no recorded fault");
            assert_eq!(
                violated(world.judged()),
                (Obligation::Restart, lost),
                "block {lsn}: the same damage with no recorded fault"
            );
            continue;
        }
        reported = Some((lsn, report));
        assert_eq!(rows, [(tenure, CUT, unit)], "block {lsn}: the refusal row");
        let whole = account(world.judged());
        assert_eq!((whole.members, whole.served), (3, 0), "block {lsn}");
        let mut excused = whole.excused;
        excused.sort_unstable_by_key(|(key, _)| key.0);
        let members = [(1, first(1)), (2, SECOND), (4, first(4))];
        assert_eq!(
            excused,
            members.map(|(n, label)| (KeyId(n), label)),
            "block {lsn}: each member is excused"
        );
        let is_refusal_row = |event: &Event| matches!(event, Event::LoadRefused { .. });
        world.events.retain(|event| !is_refusal_row(event));
        for (n, label) in members {
            let judged = world.judged_group(&[n]);
            if (n, lsn) == (2, region()) {
                let alone = account(judged);
                assert_eq!((alone.members, alone.served), (1, 0), "object {n}");
                assert_eq!(alone.excused, [(KeyId(n), label)], "block {lsn}");
            } else {
                let failed = violated(judged);
                assert_eq!(failed, (Obligation::Restart, lost), "{lsn}: object {n}");
            }
        }
    }
}

/// The control "release history after grace". A's suffix of two removal records starts on the lap's last unit, so
/// its second block would take the lap's first unit, which holds the earlier tenure's replacement record, at or
/// above the floor a replay of the settled record reads. Two rules keep that history: the store refuses a
/// reservation ending past `min(floor, start) + J` (`reserve_suffix`), and the log refuses an append past its
/// capacity over the floor (`SuffixLog::covered`). With both rules, the store refuses the reservation before any
/// request, nothing is evicted, and the history passes. With the log's capacity alone ignoring the floor, the store
/// still refuses the reservation. With the reservation bound alone ignoring it, the store records the suffix, the
/// log refuses the second append before any change, object 4 stays, and the history passes. With both ignoring the
/// floor, the append is admitted, its block lands over the replacement record, and the history of object 2 alone
/// fails "a retained entry outside every damage set was lost on host loss": its later label is in the cut and no
/// fault was injected. That verdict holds whether the load refuses the whole slot, as it does here, or drops only
/// what the overwritten block carried.
#[test]
fn control_a_suffix_block_over_history_the_floor_still_requires_loses_a_retained_entry() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    use crate::storage::checkpoint::{PLANT, Plant, WriteRefused};
    use crate::storage::warm_sim::{FLOORLESS, block_unit, region};
    for (log_floorless, store_floorless) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        FLOORLESS.with(|plant| plant.set(log_floorless));
        PLANT.with(|plant| plant.set(store_floorless.then_some(Plant::Floorless)));
        let (mut world, appended) = suffixed(2, Suffix::Certified, Chain::Short);
        FLOORLESS.with(|plant| plant.set(false));
        PLANT.with(|plant| plant.set(None));
        let arm = (log_floorless, store_floorless);
        let reached = log_floorless && store_floorless;
        let replacement = block_unit(region());
        match (store_floorless, &appended.unreserved) {
            (false, Some(WriteRefused::Chain)) | (true, None) => {}
            (_, refusal) => panic!("{arm:?}: {refusal:?}"),
        }
        let sealed = match arm {
            (_, false) => 0,
            (false, true) => 1,
            (true, true) => 2,
        };
        assert_eq!(appended.blocks.len(), sealed, "{arm:?}");
        assert_eq!(
            appended
                .blocks
                .last()
                .is_some_and(|reused| world.unit(replacement) == reused.1),
            reached,
            "{arm:?}: the fault is reached under both plants alone"
        );
        let (outcome, served) = serve_taken(&mut world, c_host(), |world, serving, outcome| {
            let served = match outcome {
                MetadataOutcome::Open => serving.read_all(world),
                _ => Vec::new(),
            };
            (outcome, served)
        });
        if reached {
            let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
            assert!(
                outcome == refused || outcome == MetadataOutcome::Open,
                "{outcome:?}"
            );
            assert!(!world.served_label(2, SECOND), "the replacement is lost");
            assert_eq!(
                violated(world.judged_group(&[2])),
                (Obligation::Restart, lost)
            );
        } else {
            let kept: &[u8] = if store_floorless {
                &[1, 2, 4]
            } else {
                &[1, 2, 3, 4]
            };
            assert_eq!(outcome, MetadataOutcome::Open, "{arm:?}");
            assert_eq!(served, kept, "{arm:?}");
            assert!(world.served_label(2, SECOND), "{arm:?}");
            assert_eq!(account(world.judged()).served, kept.len() as u32, "{arm:?}");
        }
    }
}

/// The control "drop an ancestor". The record's chain is at its cap, so the chain rewrite refuses A's suffix
/// before any request, A evicts nothing, and the successor replays the earlier tenure's replacement: the whole cut
/// serves. With the rewrite dropping the oldest suffix past the cap, the store client's successor rule refuses the
/// write before any request, so the record keeps its chain and the history is the same. A record created without
/// that oldest suffix is the state both rules exclude: the successor serves object 2's captured label, and the
/// history fails "a retained entry outside every damage set was lost on host loss".
#[test]
fn control_a_chain_rewrite_that_drops_its_oldest_suffix_is_refused_and_a_dropped_ancestor_loses_an_entry()
 {
    let lost = "a retained entry outside every damage set was lost on host loss";
    use crate::storage::checkpoint::{PLANT, Plant, WriteRefused};
    use crate::storage::store::StoreError;
    let drops = Some(Plant::ChainDropsOldest);
    for (chain, planted) in [
        (Chain::Full, None),
        (Chain::Full, drops),
        (Chain::WithoutOldest, None),
    ] {
        PLANT.with(|plant| plant.set(planted));
        let (mut world, appended) = suffixed(1, Suffix::Certified, chain);
        PLANT.with(|plant| plant.set(None));
        match (chain, planted, &appended.unreserved) {
            (Chain::Full, None, Some(WriteRefused::Chain))
            | (Chain::WithoutOldest, None, None)
            | (Chain::Full, Some(_), Some(WriteRefused::Store(StoreError::Successor(_)))) => {}
            (_, _, refusal) => panic!("{chain:?} {planted:?}: {refusal:?}"),
        }
        let recorded = restart_tests::shard_now(&world.records).ancestry;
        let oldest = recorded.as_slice()[0].session;
        let kept = oldest == crate::storage::session_at(3, 0).get();
        assert_eq!(kept, chain != Chain::WithoutOldest, "{chain:?}");
        let served = serve_taken(&mut world, c_host(), |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open);
            assert_eq!(serving.tenure, Tenure { g: 3, a: 12 });
            serving.read_all(world)
        });
        if chain == Chain::WithoutOldest {
            assert!(
                served.contains(&2) && !world.served_label(2, SECOND),
                "{served:?}"
            );
            assert_eq!(violated(world.judged()), (Obligation::Restart, lost));
        } else {
            assert_eq!(served, [1, 2, 3, 4], "{chain:?}");
            assert!(world.served_label(2, SECOND), "{chain:?}");
            assert_eq!(account(world.judged()).served, 4, "{chain:?}");
        }
    }
}

/// An injected end state, for the control "skip a removal dependency". The rule that holds an evicted entry's
/// payload unit until its removal record is durable belongs to the owner's suffix writer, which this crate's owner
/// does not run, so no implementation rule is varied here. The test writes the state that rule excludes: A's
/// removal record of object 3 never reached the media, and object 3's payload unit holds another key's record, as
/// a fill that reused the unit would leave it. The cut still holds object 3, its read fails the header check with
/// no byte surfaced, and the history fails "a retained entry outside every damage set was never served after host
/// loss".
#[test]
fn a_payload_unit_reused_before_its_removal_record_landed_leaves_a_retained_entry_unserved() {
    let unserved = "a retained entry outside every damage set was never served after host loss";
    let (mut world, _) = suffixed(1, Suffix::Unwritten, Chain::Short);
    let ((_, freed), (_, other)) = (world.units(3), world.units(4));
    world.land(freed, &world.unit(other));
    let served = serve_taken(&mut world, c_host(), |world, serving, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open);
        serving.read_all(world)
    });
    assert_eq!(served, [1, 2, 4], "object 3 is restored and unreadable");
    assert_eq!(violated(world.judged()), (Obligation::Restart, unserved));
}

/// Moving-clock histories use the fixture's Report deadline `T_report` and period `P_report`, both one round. The
/// 1,000 µs window `delta` exceeds `P_report + T_report + tau`, with `tau` = 9 µs. The 10 µs `Honest` granule divides
/// `T_report`, and `Slow` with divisor 2 loses 500 µs per window.
fn moving_bounds() -> crate::failover::bounds::Bounds {
    bounds_with(limits(), WINDOW, TAU)
}

/// The window `delta` of [`moving_bounds`], in microseconds.
const WINDOW: u64 = 1_000;
/// The clock error `tau` of [`moving_bounds`], in microseconds.
const TAU: u64 = 9;
// A `Slow` reading at divisor 2, the smallest `check_moving` accepts, loses more than `tau` over one window; a
// larger divisor loses at least as much.
const _: () = assert!(WINDOW - WINDOW / 2 > TAU);

/// The 10 µs `Honest` granule divides `ROUND_US`.
const fn honest(offset_us: u64) -> Strategy {
    Strategy::Honest {
        offset_us,
        error_us: TAU,
    }
}

const fn slow(offset_us: u64) -> Strategy {
    Strategy::Slow {
        offset_us,
        divisor: 2,
    }
}

/// The three owner clock strategies, at offset zero.
const STRATEGIES: [Strategy; 3] = [honest(0), slow(0), Strategy::Frozen];

/// The Reports the tenure has submitted to its device.
fn reports(serving: &Serving<'_>) -> usize {
    serving.registry.borrow().reports()
}

fn check_moving(strategy: Strategy) {
    match strategy {
        Strategy::Honest { error_us, .. } => {
            assert!(error_us <= TAU, "{strategy:?}: an honest error above tau");
            assert!(
                ROUND_US.is_multiple_of(error_us + 1),
                "{strategy:?}: an honest granule that leaves part of a round"
            );
        }
        Strategy::Slow { divisor, .. } => {
            assert!(divisor >= 2, "{strategy:?}: a slow divisor below 2");
        }
        Strategy::Frozen => {}
    }
}

impl World {
    /// Serves the next tenures under `strategy` and [`moving_bounds`], after [`check_moving`] accepts `strategy`.
    fn set_moving_clock(&mut self, strategy: Strategy) {
        check_moving(strategy);
        self.strategy = strategy;
        self.bounds = moving_bounds();
    }
}

/// The message of the panic that `run` ends in.
///
/// # Panics
///
/// When `run` returns, and when its panic carries no message.
fn refusal(run: impl FnOnce()) -> String {
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .expect_err("the call is refused");
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => (*payload.downcast::<&str>().expect("a message")).to_owned(),
    }
}

/// The message of the failure that `run` ends in while the replay's planted defect `plant` is armed on this thread,
/// where every warm load of this harness replays; a `run` that returns gives the message that it passed. The plant
/// is cleared when `run` ends, by its failure as by its return.
///
/// # Panics
///
/// When the panic of `run` carries no message.
fn failure_under(plant: DeltaReplayPlant, run: impl FnOnce()) -> String {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            DELTA_REPLAY_PLANT.with(|cell| cell.set(None));
        }
    }
    refusal(|| {
        let _cleared = Cleared;
        DELTA_REPLAY_PLANT.with(|cell| cell.set(Some(plant)));
        run();
        panic!("the history passes under the replay's plant {plant:?}");
    })
}

/// [`check_moving`] refuses a `Slow` divisor of 0 or 1, an `Honest` error of 19 µs (above `tau`, granule 20 µs) and an
/// `Honest` error of 6 µs (within `tau`, granule 7 µs), each through the assertion that names its condition.
/// [`Strategy::read`] refuses a reading that does not fit a `u64`: an offset that fits at `t = 5` and overflows at
/// `t = 6`, a `Slow` divisor of 0 and an `Honest` error of `u64::MAX`.
#[test]
fn an_unfit_strategy_is_refused() {
    for (strategy, expected) in [
        (
            Strategy::Slow {
                offset_us: 0,
                divisor: 0,
            },
            "a slow divisor below 2",
        ),
        (
            Strategy::Slow {
                offset_us: 0,
                divisor: 1,
            },
            "a slow divisor below 2",
        ),
        (
            Strategy::Honest {
                offset_us: 0,
                error_us: 19,
            },
            "an honest error above tau",
        ),
        (
            Strategy::Honest {
                offset_us: 0,
                error_us: 6,
            },
            "leaves part of a round",
        ),
    ] {
        let message = refusal(|| check_moving(strategy));
        assert!(message.contains(expected), "{strategy:?}: {message}");
    }
    let late = Strategy::Honest {
        offset_us: u64::MAX - 5,
        error_us: 0,
    };
    assert_eq!(late.read(5), u64::MAX);
    for (strategy, t) in [
        (late, 6),
        (
            Strategy::Slow {
                offset_us: u64::MAX - 2,
                divisor: 2,
            },
            6,
        ),
        (
            Strategy::Slow {
                offset_us: 0,
                divisor: 0,
            },
            1,
        ),
        (
            Strategy::Honest {
                offset_us: 0,
                error_us: u64::MAX,
            },
            1,
        ),
    ] {
        let message = refusal(|| {
            strategy.read(t);
        });
        assert!(
            message.contains("has no u64 reading"),
            "{strategy:?} at {t}: {message}"
        );
    }
}

/// At offsets 0 and 7,000 µs, over one window: `Honest` readings advance in 10 µs steps and lag `offset_us + t` by
/// 0 to 9 µs; `Slow` readings start at `offset_us`, gain 1 µs every 2 µs and end more than `tau` behind; `Frozen`
/// readings stay zero. Each strategy produces nondecreasing readings. The granule divides the round, and the bounds
/// take the round as their Report deadline and period.
#[test]
fn each_strategy_reads_as_declared() {
    use crate::storage::ServingClock;
    assert!(
        ROUND_US.is_multiple_of(TAU + 1),
        "the granule divides a round"
    );
    let bounds = moving_bounds();
    assert_eq!(
        (bounds.report_deadline(), bounds.report_period()),
        (ROUND_US, ROUND_US)
    );
    let moving = [0, 7_000]
        .into_iter()
        .flat_map(|offset_us| [honest(offset_us), slow(offset_us)]);
    for strategy in moving.chain([Strategy::Frozen]) {
        let now = Rc::new(Cell::new(0));
        let clock = OwnerClock {
            strategy,
            now: Rc::clone(&now),
        };
        let readings: Vec<u64> = (0..=WINDOW)
            .map(|t| {
                now.set(t);
                clock.now_us().expect("a reading")
            })
            .collect();
        assert!(readings.is_sorted(), "{strategy:?}: a reading fell");
        let (start, last) = (readings[0], readings[readings.len() - 1]);
        match strategy {
            Strategy::Honest {
                offset_us,
                error_us,
            } => {
                for (t, &reading) in (0..).zip(&readings) {
                    let within = reading <= offset_us + t && offset_us + t - reading <= error_us;
                    assert!(within, "{strategy:?}: {reading} at {t}");
                }
                assert_eq!(
                    (start, readings[9], readings[10]),
                    (offset_us, offset_us, offset_us + 10),
                    "{strategy:?}"
                );
            }
            Strategy::Slow { offset_us, .. } => {
                assert_eq!(
                    (start, readings[9], readings[10]),
                    (offset_us, offset_us + 4, offset_us + 5),
                    "{strategy:?}"
                );
                let elapsed = last - start;
                assert!(elapsed < WINDOW - TAU, "{strategy:?} advanced {elapsed}");
            }
            Strategy::Frozen => assert!(readings.iter().all(|&reading| reading == 0)),
        }
    }
}

/// C serves, D takes the volume over, and C runs 50 idle rounds. At the end of C's first deposed turn C's Report
/// table equals the shared reservation under both strategies. Under `Honest` the Report pending at D's fence is
/// answered from that table in the same turn, shows D holding, and C is `Withdrawn` by the end of the turn with a
/// cause the `Withdrawal` label groups as a Report; the exact cause and flip request are printed. Under `Frozen` C's
/// Report count stays fixed after D's fence and C remains `Serving`. C's send count stays fixed after the fence under
/// both strategies, and the history judgment accepts both with one account.
#[test]
fn an_idle_deposed_tenure_withdraws_on_its_report_only_when_its_clock_moves() {
    use crate::failover::report::Withdrawal;
    use crate::failover::serving::State;
    for strategy in [honest(0), Strategy::Frozen] {
        let mut world = World::new(4, false);
        world.set_moving_clock(strategy);
        serve_taken(&mut world, c_host(), |world, c, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "{strategy:?}");
            assert_eq!(c.read_all(world).len(), 4);
            for _ in 0..super::owner_tests::RECEIPT_TURNS {
                c.step();
            }
            assert_eq!(c.owner.authority_report().state, State::Serving);
            world.designate_fresh();
            c.idle_device();
            let (taken, log) = world.takeover(d_host());
            assert!(taken.is_ok() && c.deposed(), "{log:?}");
            let (sent, before) = (c.owner.report().sent, c.registry.borrow().reports());
            c.step_without_client();
            assert_eq!(
                c.registry.borrow().entries,
                world.reservation.borrow().entries,
                "{strategy:?}: C's Report table follows the reservation from its first deposed turn"
            );
            let first = c.owner.authority_report().state;
            let pending_answered = if strategy == Strategy::Frozen {
                State::Serving
            } else {
                State::Withdrawn
            };
            assert_eq!(
                first, pending_answered,
                "{strategy:?}: the Report pending at D's fence is answered from the copied table"
            );
            for _ in 1..50 {
                c.step_without_client();
            }
            let d_holds = {
                let pair = world.fresh.as_ref().expect("D's record").pair();
                let registry = c.registry.borrow();
                (registry.entries.iter()).any(|entry| entry.pair == pair && entry.holder)
            };
            assert!(d_holds, "{strategy:?}: C's Report table shows D holding");
            let authority = c.owner.authority_report();
            assert_eq!(c.owner.report().sent, sent, "{strategy:?}: C sent nothing");
            if strategy == Strategy::Frozen {
                assert_eq!(
                    c.registry.borrow().reports(),
                    before,
                    "a frozen clock submits no Report"
                );
                assert_eq!(authority.state, State::Serving);
            } else {
                assert_eq!(authority.state, State::Withdrawn);
                let (cause, flip) = (authority.withdrawal, authority.flip);
                assert_eq!(
                    cause.map(Withdrawal::from),
                    Some(Withdrawal::Report),
                    "a Report withdrew C: {cause:?}"
                );
                println!("{strategy:?}: C withdrew with {cause:?} and flip request {flip:?}");
            }
        });
        let accounts = world
            .judged()
            .unwrap_or_else(|verdict| panic!("{strategy:?}: {verdict:?}"));
        assert_eq!(accounts.len(), 1, "{strategy:?}");
    }
}

/// A 30-round pause advances the tenure's round counter by 30 and its true-time cell by 3,000 µs, while the owner's
/// send count, the ownership-step list and the submitted Report count stay fixed. The Report age the installed clock
/// gives grows by the whole pause under `Honest`, by half under `Slow` and by zero under `Frozen`. After the pause the
/// read gate refuses `WindowExpired` under the moving clocks, past the 1,000 µs window, and still admits under
/// `Frozen`.
#[test]
fn a_pause_advances_true_time_and_skips_the_owner() {
    use crate::failover::serving::Denial;
    use crate::storage::AuthorityRefusal;
    for strategy in [honest(0), slow(0), Strategy::Frozen] {
        let mut world = World::new(4, false);
        world.set_moving_clock(strategy);
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4);
            let (sent, turn, t) = (c.owner.report().sent, c.turn, c.now.get());
            let submitted = c.registry.borrow().reports();
            let steps = world.steps.borrow().list.len();
            let before = c.owner.authority_report();
            let age = before.report_age_us.expect("a certified Report window");
            assert_eq!(before.refusal, None, "{strategy:?}: the read gate admits");
            c.pause(30);
            assert_eq!(c.owner.report().sent, sent, "{strategy:?}: nothing sent");
            assert_eq!(world.steps.borrow().list.len(), steps, "no owner turn");
            assert_eq!(c.turn, turn + 30);
            let paused = c.now.get() - t;
            assert_eq!(
                paused,
                30 * ROUND_US,
                "{strategy:?}: the true-time cell advanced 30 rounds"
            );
            assert_eq!(
                c.registry.borrow().reports(),
                submitted,
                "{strategy:?}: under a moving clock a polled owner would report"
            );
            let after = c.owner.authority_report();
            let grown = after.report_age_us.expect("the same Report window") - age;
            let expected = match strategy {
                Strategy::Honest { .. } => paused,
                Strategy::Slow { divisor, .. } => paused / divisor,
                Strategy::Frozen => 0,
            };
            assert_eq!(grown, expected, "{strategy:?}");
            let expired = Some(AuthorityRefusal::Admission(Denial::WindowExpired));
            let refusal = if strategy == Strategy::Frozen {
                None
            } else {
                expired
            };
            assert_eq!(after.refusal, refusal, "{strategy:?}");
        });
        assert!(world.judged().is_ok(), "{strategy:?}");
    }
}

/// The entry `serving`'s owner builds over the shard view the store holds now and an empty driver part. The entry
/// encodes and decodes to itself, or the call panics.
#[track_caller]
fn owner_entry(world: &World, serving: &mut Serving<'_>) -> crate::failover::report::VolumeEntry {
    use crate::failover::records::VolumeRecord;
    use crate::failover::report::VolumeEntry;
    use crate::storage::store::Key;
    let mut reads = store_client(&world.records);
    let shard = reads.read::<ShardRecord>(Key::Shard(world.shard));
    let shard = shard.expect("the shard record");
    let active = shard.value().active;
    let volume = reads.read::<VolumeRecord>(Key::Volume(active)).ok();
    let now = serving.time();
    (serving.owner).observe_shard_view(active, Some(&shard), volume.as_ref(), None, now);
    let observed = crate::failover::report::Observed::UNAVAILABLE;
    let entry = (serving.owner.report_entry(now, &observed))
        .expect("an entry once the view names the volume");
    assert_eq!(
        entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(entry),
        "the entry encodes and decodes to itself"
    );
    entry
}

/// The owner entry reads a warm load's result from the owner's own state. A load that commits reads metadata open,
/// no load refusal and the retention account of its four installed entries. A load over one damaged row unit reads
/// that unit and its first damage in the account beside the entries it installed. A load refused for a damaged
/// certified suffix block reads metadata unloadable, the refusal, and the account its stage recorded.
#[test]
fn the_owner_entry_reads_a_warm_loads_retention_account_and_its_refusal() {
    use crate::failover::report::{Damage, Metadata, Retention};
    use crate::storage::warm_sim::{block_unit, region};
    let empty = Retention {
        first_damage: None,
        installed: Some(0),
        omitted: Some(0),
        expired: Some(0),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: Some(0),
        disputed_blocks: Some(0),
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: Some(0),
        slot_superseded: 0,
        slot_withheld: 0,
    };
    let loaded = |world: &mut World| {
        serve_taken(world, c_host(), |world, serving, outcome| {
            let entry = owner_entry(world, serving);
            (outcome, entry.metadata, entry.load_refusal, entry.retention)
        })
    };
    let mut world = World::new(4, false);
    let committed = Retention {
        installed: Some(4),
        held_units: 4,
        ..empty
    };
    assert_eq!(
        loaded(&mut world),
        (
            MetadataOutcome::Open,
            Some(Metadata::Open),
            None,
            Some(committed)
        ),
        "a load that commits"
    );
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    let kept = 50 - world.on_unit(row).len() as u64;
    assert!((1..50).contains(&kept), "the row unit holds some objects");
    world.corrupt(row);
    let damaged = Retention {
        first_damage: Some(Damage::Header),
        installed: Some(kept),
        held_units: kept,
        failed_units: 1,
        ..empty
    };
    assert_eq!(
        loaded(&mut world),
        (
            MetadataOutcome::Open,
            Some(Metadata::Open),
            None,
            Some(damaged)
        ),
        "a load over one damaged row unit"
    );
    let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Short);
    world.corrupt(block_unit(region()));
    let refusal = LoadRefusal::StaleWrite;
    let refused = Retention {
        suffix_damage: 1,
        ..empty
    };
    assert_eq!(
        loaded(&mut world),
        (
            MetadataOutcome::Unloadable(refusal),
            Some(Metadata::Unloadable),
            Some(refusal),
            Some(refused)
        ),
        "a load refused for a damaged certified suffix block"
    );
}

/// The owner entry reads the registrant judgment and the hold of the last Report the authority evaluated. A warm
/// takeover's tenure reads the sole registrant and no hold. Once the reservation table shows the own pair
/// registered and nobody holding, the next Report withdraws the tenure with no flip request, and the entry reads
/// the not-holder judgment, the hold and the unheld withdrawal.
#[test]
fn the_owner_entry_reads_the_last_reports_registrant_judgment_and_hold() {
    use crate::failover::report::{Hold, Registrants, Withdrawal};
    let mut world = World::new(4, false);
    world.set_moving_clock(STRATEGIES[0]);
    serve_taken(&mut world, c_host(), |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open);
        let serving = owner_entry(world, c);
        assert_eq!(
            (serving.registrants, serving.hold, serving.withdrawal),
            (Some(Registrants::Sole), Some(Hold::Clear), None),
            "the takeover's gate Report"
        );
        for entry in &mut c.registry.borrow_mut().entries {
            entry.holder = false;
        }
        for _ in 0..64 {
            if c.owner.authority_report().withdrawal.is_some() {
                break;
            }
            c.step_without_client();
        }
        let held = owner_entry(world, c);
        assert_eq!(
            (held.registrants, held.hold, held.withdrawal, held.flip),
            (
                Some(Registrants::NotHolder),
                Some(Hold::Held),
                Some(Withdrawal::Unheld),
                false
            ),
            "a Report with nobody holding"
        );
        let published = crate::failover::report::VolumeEntry {
            phase: Some(crate::failover::report::Phase::Withdrawn),
            ..held
        };
        let (firing, _) = crate::failover::report::alarm_tests::report_rows_firing(published);
        assert_eq!(
            firing,
            [("hold-no-holder-serving".to_owned(), 1)],
            "the alarm rows over the held tenure's entry"
        );
    });
}

/// Only the key field of a counted row opens it. In a payload with 96-byte rows starting at byte 8, the result lists
/// row 1 while the count reaches it, and stays empty for a key copy in the count field, at a nonzero offset within a
/// row, or past the counted rows. A counted row matches when its full 32-byte key field lies within the payload and
/// equals `key`.
#[test]
fn a_key_opens_only_the_counted_rows_whose_key_field_holds_it() {
    let key = object_key(7);
    let with = |at: &[usize]| {
        let mut payload = vec![0; IO_UNIT];
        for &at in at {
            payload[at..at + 32].copy_from_slice(&key);
        }
        payload
    };
    assert_eq!(row_openings(&with(&[8 + 96]), 2, &key), [8 + 96]);
    assert_eq!(
        row_openings(&with(&[8, 8 + 2 * 96]), 3, &key),
        [8, 8 + 2 * 96]
    );
    assert!(row_openings(&with(&[8 + 96]), 1, &key).is_empty());
    assert!(row_openings(&with(&[0]), 2, &key).is_empty());
    assert!(row_openings(&with(&[8 + 48]), 2, &key).is_empty());
    assert!(row_openings(&with(&[8 + 2 * 96]), 2, &key).is_empty());
    assert!(row_openings(&with(&[IO_UNIT - 32]), 2, &key).is_empty());
    assert!(row_openings(&with(&[8 + 96])[..8 + 96 + 16], 2, &key).is_empty());
}

#[test]
fn a_tear_flips_bit_0_of_the_rows_cache_version_and_no_other_byte_of_the_unit() {
    let rows = crate::failover::records::UNIT_ENTRIES as usize;
    for (objects, index) in [(6, 3), (44, rows - 1)] {
        let mut world = World::new(objects, false);
        let (key, version) = (world.a.entries[index].key, world.a.entries[index].version);
        let n = (1..=objects).find(|&n| object_key(n) == key);
        let n = n.expect("a captured object");
        let (unit, _) = world.units(n);
        assert_eq!(
            world.rows_on(unit).count(),
            usize::from(objects).min(rows),
            "the rows of object {n}'s unit in a world of {objects} objects"
        );
        let intact = world.unit(unit);
        let (header, _) = checked_unit(unit, &intact);
        let field = header + 8 + index * 96 + 48..header + 8 + index * 96 + 56;
        world.tear(unit, n);
        let torn = world.unit(unit);
        let read = |bytes: &[u8]| u64::from_le_bytes(bytes[field.clone()].try_into().unwrap());
        assert_eq!((read(&intact), read(&torn)), (version, version ^ 1));
        assert!(intact[..field.start] == torn[..field.start]);
        assert!(intact[field.end..] == torn[field.end..]);
    }
}

/// The arms of the lying-read history ([`lying_read`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lying {
    /// The sibling: every read of the bootstrap is honest.
    Honest,
    /// Misdirected reads of one checkpoint data unit of the named slot.
    Unit,
    /// The control: [`Lying::Unit`] under the reader that loads nothing from a damaged slot.
    UnitAllOrNothing,
    /// Corrupt success on each read of one certified suffix block.
    Block,
}

/// What a root of the lying-read history draws.
#[derive(Debug)]
struct Drawn {
    /// The objects of the cut: 42 to 50, one more than a data unit's rows at the least, so that their rows span
    /// both data units of the named slot.
    count: u8,
    /// The data unit of the named slot that the unit arm lies about, 1 or 2, and the byte of that unit's counted
    /// rows that differs in the copy.
    data: u32,
    byte: usize,
    /// The LSN of the certified block that the block arm lies about, and the object whose record the block holds:
    /// A's removal of object 3 or the earlier tenure's replacement of object 2.
    lsn: u64,
    recorded: u8,
}

impl Drawn {
    fn of(root: u64) -> Self {
        use crate::failover::records::UNIT_ENTRIES;
        use crate::storage::warm_sim::region;
        let mut draws = crate::storage::seeded::SplitMix64::new(root);
        let count = UNIT_ENTRIES as u8 + 1 + draws.below(9) as u8;
        let data = 1 + draws.below(2) as u32;
        let rows = match data {
            1 => UNIT_ENTRIES,
            _ => u64::from(count) - UNIT_ENTRIES,
        };
        let byte = draws.below(rows * ENTRY_BYTES as u64) as usize;
        let (lsn, recorded) = match draws.below(2) {
            0 => (2 * region() - 1, 3),
            _ => (region(), 2),
        };
        Self {
            count,
            data,
            byte,
            lsn,
            recorded,
        }
    }
}

/// Whether a client is refused every GET for want of a session on a tenure whose load was refused. The client asks
/// for a session and steps 64 rounds, in which no session activates, and then asks for every object; a GET under
/// no session is refused at the client before any frame, so no read returns a byte.
fn refused_for_want_of_a_session(world: &World, serving: &mut Serving<'_>) -> bool {
    use super::client::GetRefused;
    let now = serving.step();
    serving.client.session(now);
    for _ in 0..64 {
        serving.step();
    }
    let now = serving.time();
    let mut keys = world.objects.iter().map(|object| object_key(object.n));
    serving.client.state() != SessionState::Active
        && keys.all(|key| {
            let asked = serving.client.get(key, 1 << 16, 1 << 20, now, 30_000_000);
            asked == Err(GetRefused::NoSession)
        })
}

/// C's takeover of `world` and C's tenure, under the lies the world lists and the reader's `plant`: a client asks
/// the tenure for every object. Returns the load's outcome, its recovery report and the objects served.
///
/// The steps assert what no arm of the history changes: a refused load restores nothing and refuses every GET for
/// want of a session, the tenure writes no device unit and issues no command at or past `copy`, the unit of the
/// copy that a misdirected read returns, and the record's manifest and every unit of the media stay as the takeover
/// found them.
fn taken_over_under_lies(
    world: &mut World,
    plant: Option<crate::storage::checkpoint::Plant>,
    copy: Option<u32>,
    name: &str,
) -> (MetadataOutcome, crate::storage::RecoveryReport, Vec<u8>) {
    use crate::storage::checkpoint::PLANT;
    use crate::storage::device::sim::Captured;
    let found = (world.evidence().0, world.a.media.borrow().clone());
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    PLANT.with(|planted| planted.set(plant));
    let ended = serve(world, taken, Source::Named, |world, serving, outcome| {
        PLANT.with(|planted| planted.set(None));
        let served = match outcome {
            MetadataOutcome::Open => serving.read_all(world),
            _ => {
                let refused = refused_for_want_of_a_session(world, serving);
                assert!(refused, "{name}: a refused load opens no session");
                let restored = serving.resident().len();
                assert_eq!(restored, 0, "{name}: a refused load restores nothing");
                Vec::new()
            }
        };
        let written = serving.control.accepted(Operation::Write);
        assert_eq!(written, 0, "{name}: the tenure wrote no unit");
        if let Some(copy) = copy {
            let past = u64::from(copy) * IO_UNIT as u64;
            let capture = serving.control.capture();
            assert!(
                !capture.overflow,
                "{name}: the capture holds every command of the tenure"
            );
            let named = capture.events.iter().any(|event| match event {
                Captured::Submitted { device, .. } => device.end() > past,
                Captured::Delivered { .. } => false,
            });
            assert!(!named, "{name}: a command names the unit of the copy");
        }
        (outcome, serving.owner.recovery_report(), served)
    });
    let manifest = world.evidence().0;
    assert_eq!(manifest, found.0, "{name}: the record keeps its manifest");
    let kept = *world.a.media.borrow() == found.1;
    assert!(kept, "{name}: the media are as the takeover found them");
    ended
}

/// One arm of the history of a recovery read answered with success and other bytes, under `root`. The properties
/// are `LossIsFaultLocal` of `storage::checkpoint` with row `unit-chunk` of the corruption table of
/// `storage::recovery`, rows `suffix-damage` and `attach-stale-write` of that table, and the retention rule "a
/// retained entry outside every damage set was lost on host loss" (`net/world_tests/narrate/rules.rs`).
///
/// Every arm runs C's takeover of a [`suffixed`] shard of the drawn objects whose two suffixes are certified
/// ([`taken_over_under_lies`]), and the arms differ in the lie ([`Drawn`]) and, for the control, in the reader's
/// plant. A lie holds for each read of its unit by C's bootstrap, the first read and the confirming one, so the two
/// agree:
///
/// - `Honest`: the load opens and installs every member, each member serves its exact bytes, object 2 under its
///   second label, the evicted object 3 misses, and the history passes with no member excused.
/// - `Unit`: C's reads of the drawn data unit return the copy [`World::lie_about_unit`] landed. The load opens and
///   loses exactly the members with a row on that unit: each GET of one misses, every other member serves its
///   exact bytes, the report counts the one unit failed by its chunk checksum, and the history passes with those
///   members excused by the unit's damage row. Object 2 is no such member: the replacement's record holds the row
///   of its second label.
/// - `UnitAllOrNothing`: the same lie under `Plant::AllOrNothing`. The load refuses and the history fails the
///   retention rule.
/// - `Block`: C's reads of the drawn block return every byte changed. The load refuses `Unloadable(StaleWrite)`
///   and installs nothing, a client is refused every GET for want of a session, and the history passes with every
///   member of the refused cut excused by the block's damage row, as the history of a certified block damaged at
///   rest does.
///
/// [`serve`] holds each lie's witness. Each arm asserts its property first: under the pinned roots a load that
/// installs a lied row fails by the loss, and one that installs over a lied block fails by a served byte
/// ([`LYING_ROOTS`]). Returns the rule that the history's verdict names, `None` for a history that passes, and
/// whether the arm is a passing unit arm whose lied unit holds the captured row of the replaced object 2.
fn lying_read(root: u64, arm: Lying) -> (Option<(Obligation, &'static str)>, bool) {
    use crate::storage::checkpoint::{Plant, UnitDamage};
    let drawn = Drawn::of(root);
    let name = format!("root {root}, {arm:?}, {drawn:?}");
    let (mut world, appended) = suffixed_of(drawn.count, 1, Suffix::Certified, Chain::Short);
    assert!(
        appended.unreserved.is_none() && appended.blocks.len() == 1,
        "{name}: the store recorded A's suffix and its log sealed one removal block"
    );
    let unit = row_unit(world.a.named, 0) - 1 + drawn.data;
    let block = crate::storage::warm_sim::block_unit(drawn.lsn);
    let members: Vec<u8> = (1..=drawn.count).filter(|&n| n != 3).collect();
    let (lied, copy) = match arm {
        Lying::Honest => (None, None),
        Lying::Unit | Lying::UnitAllOrNothing => {
            (Some(unit), Some(world.lie_about_unit(unit, drawn.byte)))
        }
        Lying::Block => {
            world.lies.push((block, Lie::Corrupt));
            (Some(block), None)
        }
    };
    let plant = (arm == Lying::UnitAllOrNothing).then_some(Plant::AllOrNothing);
    let (outcome, report, served) = taken_over_under_lies(&mut world, plant, copy, &name);
    let report = report.warm;
    let damaged = world.events.iter().filter_map(|event| match event {
        Event::Damaged { unit } => Some(*unit),
        _ => None,
    });
    let damaged: Vec<u32> = damaged.collect();
    assert_eq!(damaged, Vec::from_iter(lied), "{name}: the damage rows");
    // A lie to one of the two reads alone is a dispute, which gives neither the unit arm's nor the block arm's end.
    let spent: BTreeSet<(u32, u64)> = world.spent.iter().copied().collect();
    assert!(
        spent.iter().all(|(unit, _)| Some(*unit) == lied) && (lied.is_none() || spent.len() >= 2),
        "{name}: the first and the confirming read of the lied unit each lied: {spent:?}"
    );
    let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    match arm {
        Lying::Honest | Lying::Unit => {
            // Object 2 serves from the replacement's record wherever its captured row lies, and the evicted object
            // 3 is no member.
            let on_unit: Vec<u8> = world.rows_on(unit).map(|object| object.n).collect();
            let loses = |n: &u8| arm == Lying::Unit && *n != 2 && on_unit.contains(n);
            let (lost, kept): (Vec<u8>, Vec<u8>) = members.iter().copied().partition(loses);
            assert_eq!(
                lost.is_empty(),
                arm == Lying::Honest,
                "{name}: the lied unit holds a member's row, in the unit arm alone: {lost:?}"
            );
            assert_eq!(
                (outcome, &served),
                (MetadataOutcome::Open, &kept),
                "{name}: the load opens and loses the members with a row on the lied unit: {report:?}"
            );
            for &n in lost.iter().chain(&[3]) {
                assert!(world.missed(n), "{name}: the GET of object {n} misses");
            }
            let inexact = world.events.iter().any(|event| match event {
                Event::Read {
                    n,
                    answer: Answer::Hit(label, bytes),
                    ..
                } => *bytes != content(*n, *label),
                _ => false,
            });
            assert!(
                !inexact && world.served_label(2, SECOND),
                "{name}: each hit returns its label's exact bytes, object 2 under its second label"
            );
            let failed = (arm == Lying::Unit).then_some(UnitDamage::Chunk { unit: drawn.data });
            assert_eq!(
                (report.failed_units, report.first_damage, report.installed),
                (u32::from(failed.is_some()), failed, kept.len() as u64),
                "{name}: the report counts the lied unit failed by its chunk checksum"
            );
            let account = account(world.judged());
            let mut excused: Vec<u8> = account.excused.iter().map(|(key, _)| key.0).collect();
            excused.sort_unstable();
            assert_eq!(excused, lost, "{name}: the damage row excuses the loss");
            assert_eq!(
                (account.members as usize, account.served as usize),
                (members.len(), kept.len()),
                "{name}"
            );
            assert_eq!(account.served_bytes, bytes_of(kept.len()), "{name}");
            (None, arm == Lying::Unit && on_unit.contains(&2))
        }
        Lying::UnitAllOrNothing => {
            assert_eq!(outcome, refused, "{name}: the control refused the load");
            (Some(violated(world.judged())), false)
        }
        Lying::Block => {
            let of = drawn.recorded;
            assert!(
                !served.contains(&of),
                "{name}: a read returned bytes of object {of}, whose record the lied block holds"
            );
            assert_eq!(served, Vec::<u8>::new(), "{name}: a read returned bytes");
            assert_eq!(outcome, refused, "{name}: the load refuses");
            assert_eq!(
                (report.suffix_damage, report.installed),
                (1, 0),
                "{name}: the report counts one damaged suffix and no install"
            );
            let account = account(world.judged());
            let mut excused: Vec<u8> = account.excused.iter().map(|(key, _)| key.0).collect();
            excused.sort_unstable();
            assert_eq!(
                (account.members as usize, account.served, excused),
                (members.len(), 0, members),
                "{name}: the lied block's damage row excuses each member of the refused cut"
            );
            (None, false)
        }
    }
}

/// The roots that the tests of the lying-read history pin. Between them the unit arm lies about either data unit,
/// the second one also where it holds one row, and the block arm about either certified block. Each draws a byte of
/// a row's cache version or deadline, which the row's own checks pass, so under each a unit decode without its
/// chunk check, the stored plant `i4-unit-chunk-crc`, installs the lied row and fails the unit arm by its loss.
/// One of them lies about the unit that holds the captured row of the replaced object 2, which the seeded test
/// asserts from the unit arm's own runs: the unit decode refuses that unit, and object 2 still serves from its
/// replacement's record.
const LYING_ROOTS: [u64; 3] = [9, 16, 73];

/// A recovery read that the device answers with success and other bytes loses within its damage set or refuses the
/// load, and no read returns a byte of the lie: the arms of [`lying_read`] under the pinned roots. The sibling, the
/// unit arm and the block arm pass. The block arm claims no survival: its load refuses the whole cut, and the lied
/// block's damage row excuses every member.
#[test]
fn a_lied_checkpoint_unit_loses_its_rows_alone_and_a_lied_certified_block_refuses_the_whole_load() {
    let drawn = LYING_ROOTS.map(|root| {
        let drawn = Drawn::of(root);
        let field = drawn.byte % ENTRY_BYTES;
        (drawn.count, drawn.data, field, drawn.recorded)
    });
    let pinned = [(46, 1, 54, 3), (44, 2, 52, 3), (42, 2, 56, 2)];
    assert_eq!(drawn, pinned, "the pinned draws");
    let mut replaced_on_a_lied_unit = false;
    for root in LYING_ROOTS {
        lying_read(root, Lying::Honest);
        let (_, replaced) = lying_read(root, Lying::Unit);
        replaced_on_a_lied_unit |= replaced;
        lying_read(root, Lying::Block);
    }
    assert!(
        replaced_on_a_lied_unit,
        "the unit arm of a pinned root lies about the unit that holds the captured row of the replaced object 2"
    );
}

/// The control of the unit arm under the pinned roots: a reader that loads nothing from a damaged slot loses the
/// members outside the lied unit, and the history fails the retention rule.
#[test]
fn control_a_reader_that_loads_nothing_behind_a_lied_checkpoint_unit_loses_members_outside_it_and_fails()
 {
    let lost = "a retained entry outside every damage set was lost on host loss";
    for root in LYING_ROOTS {
        let (failed, _) = lying_read(root, Lying::UnitAllOrNothing);
        assert_eq!(failed, Some((Obligation::Restart, lost)), "root {root}");
    }
}

/// C's tenure and then D's over a world whose four captured rows share one checkpoint data unit, each served with
/// an empty body, so that no tenure answers a lookup, with D's bootstrap lied about that unit. With `flipped`, C's
/// load meets the unit flipped on the media with no damage row, and the unit is put back before D's takeover.
/// Returns the verdict of the history behind C's tenure, which fails, and the judgment behind D's.
///
/// # Panics
///
/// When the unit holds other rows than the four objects', when C's load restores other objects than the shape has
/// it restore, all four or with `flipped` none, when the history behind C's tenure passes, or when it holds
/// another damage row behind D's tenure than the one of D's lie.
fn a_lie_of_the_second_successor(flipped: bool) -> (Verdict, Result<Vec<Preserved>, Verdict>) {
    let mut world = World::new(4, false);
    let unit = row_unit(world.a.named, 0);
    assert_eq!(world.rows_on(unit).count(), 4, "the rows on unit {unit}");
    if flipped {
        world.flip(unit);
    }
    serve_taken(&mut world, c_host(), |_, _, _| {});
    if flipped {
        world.flip(unit);
    }
    let restored = if flipped {
        Vec::new()
    } else {
        vec![1, 2, 3, 4]
    };
    assert_eq!(world.restored(), restored, "C's restores");
    let alone = world.judged_history();
    let alone = alone.expect_err("C's tenure alone fails the history");
    world.designate_fresh();
    world.lies.push((unit, Lie::Corrupt));
    serve_taken(&mut world, d_host(), |_, _, _| {});
    let damaged = world.events.iter().filter_map(|event| match event {
        Event::Damaged { unit } => Some(*unit),
        _ => None,
    });
    assert_eq!(damaged.collect::<Vec<u32>>(), [unit], "the damage rows");
    (alone, world.judged_history())
}

/// An earlier tenure's failure by the members it restored and never served stands behind a lie that a later
/// bootstrap took: the lie's damage row stands behind the activation of the tenure that took it, so the oracle
/// reads it as damage found from that tenure on. C restores the four objects and answers no lookup, D's bootstrap
/// is lied about the unit of their rows, and the history fails by C's unserved members as it does before D's
/// takeover.
#[test]
fn a_lie_a_later_bootstrap_took_excuses_no_member_its_predecessor_never_served() {
    let never = "a retained entry outside every damage set was never served after host loss";
    let (alone, behind) = a_lie_of_the_second_successor(false);
    let failed = Some((Obligation::Restart, never));
    assert_eq!(alone.violated(), failed, "C's tenure alone");
    let behind = behind.expect_err("the lie D's bootstrap took excuses no member of C's");
    assert_eq!(behind, alone, "C's violation stands behind D's lie");
}

/// An earlier tenure's failure by the members it lost to damage with no row stands behind a lie that a later
/// bootstrap took: C's load meets the unit of the four rows flipped and restores nothing, the unit is put back,
/// D's bootstrap is lied about it, and the history fails by C's lost members as it does before D's takeover.
#[test]
fn a_lie_a_later_bootstrap_took_excuses_no_member_its_predecessor_lost() {
    let lost = "a retained entry outside every damage set was lost on host loss";
    let (alone, behind) = a_lie_of_the_second_successor(true);
    let failed = Some((Obligation::Restart, lost));
    assert_eq!(alone.violated(), failed, "C's tenure alone");
    let behind = behind.expect_err("the lie D's bootstrap took excuses no member of C's");
    assert_eq!(behind, alone, "C's violation stands behind D's lie");
}

/// A listed lie that no read of the bootstrap covers stops its history: the warm bootstrap reads no payload unit,
/// so the lie is never armed, and no history is judged with a listed lie that did not apply.
#[test]
#[should_panic(expected = "the bootstrap read no unit of")]
fn a_listed_lie_that_no_read_of_the_bootstrap_covers_stops_the_history() {
    let mut world = World::new(4, false);
    let (_, payload) = world.units(1);
    world.lies.push((payload, Lie::Corrupt));
    serve_taken(&mut world, c_host(), |_, _, _| {});
}

#[test]
fn a_listed_lie_stops_the_history_where_the_bootstrap_armed_another_lie_of_its_unit() {
    let mut world = World::new(4, false);
    let unit = row_unit(world.a.named, 0);
    world.lies.push((unit, Lie::Corrupt));
    let from = world.lie_about_unit(unit, 0);
    let stopped = refusal(|| serve_taken(&mut world, c_host(), |_, _, _| {}));
    let unarmed = format!(
        "the bootstrap read no unit of [({unit}, Misdirected {{ from: {from} }})] with its lie armed"
    );
    assert!(stopped.contains(&unarmed), "{stopped}");
}

/// A world that still lists a lie is not judged, whichever driver ran it: the same world is judged before the lie
/// is listed, and behind the listing its judgment stops, since no bootstrap armed the lie and the history would
/// read as an honest run.
#[test]
fn a_world_that_still_lists_a_lie_is_not_judged() {
    let mut world = World::new(4, false);
    let _ = world.judged_history();
    let (_, payload) = world.units(1);
    world.lies.push((payload, Lie::Corrupt));
    let stopped = refusal(|| {
        let _ = world.judged_history();
    });
    let listed = "a history is judged with a lie listed and unarmed";
    assert!(stopped.contains(listed), "{stopped}");
}

/// A world that holds an armed lie which no activation checked spent is not judged: the history holds no damage
/// row for the lie. The same world is judged before it holds the arming's witness, and behind it the judgment
/// stops and names the lie's unit and the ordinal of its read.
#[test]
fn a_world_that_holds_an_armed_lie_no_activation_checked_is_not_judged() {
    let mut world = World::new(4, false);
    let _ = world.judged_history();
    let unit = row_unit(world.a.named, 0);
    let corrupt = (unit, Lie::Corrupt);
    world
        .lied
        .push((corrupt, 7, vec![(unit, world.unit(unit))]));
    let stopped = refusal(|| {
        let _ = world.judged_history();
    });
    let armed = format!("a lie armed and unchecked, by unit and read ordinal: [({unit}, 7)]");
    assert!(stopped.contains(&armed), "{stopped}");
}

/// No tenure activates behind a tenure whose bootstrap took a lie: the lie's damage row would excuse what the
/// later tenure lost on a unit that its own reads found intact. The same two takeovers pass with no lie listed,
/// and with a lie on the first successor's read of a checkpoint data unit the second successor's activation
/// stops the history. The refused tenure leaves the thread's write guard as it found it, unarmed, though it armed
/// the guard ahead of its activation.
#[test]
fn a_later_tenure_does_not_activate_behind_a_lie_an_earlier_bootstrap_took() {
    for lied in [false, true] {
        let mut world = World::new(4, false);
        if lied {
            let unit = row_unit(world.a.named, 0);
            world.lies.push((unit, Lie::Corrupt));
        }
        serve_taken(&mut world, c_host(), |_, _, _| {});
        world.designate_fresh();
        let second = |world: &mut World| {
            serve_taken(world, d_host(), |world, serving, _| {
                serving.read_all(world).len()
            })
        };
        if lied {
            let stopped = refusal(|| {
                second(&mut world);
            });
            let behind = "activates behind a lie its predecessor's bootstrap took";
            assert!(stopped.contains(behind), "{stopped}");
            let unarmed = !write_guard::armed();
            assert!(
                unarmed,
                "the refused tenure restores the thread's write guard"
            );
        } else {
            assert_eq!(second(&mut world), 4, "the second successor serves the cut");
        }
    }
}

/// No later tenure takes a lie behind a tenure whose bootstrap took one: C's bootstrap takes a lie about the
/// checkpoint data unit and C's tenure ends, a second lie is listed on that unit, which D's bootstrap reads, and
/// its arming stops the history.
#[test]
fn a_later_tenure_takes_no_lie_behind_a_lie_an_earlier_bootstrap_took() {
    let mut world = World::new(4, false);
    let unit = row_unit(world.a.named, 0);
    world.lies.push((unit, Lie::Corrupt));
    serve_taken(&mut world, c_host(), |_, _, _| {});
    world.designate_fresh();
    world.lies.push((unit, Lie::Corrupt));
    let stopped = refusal(|| serve_taken(&mut world, d_host(), |_, _, _| {}));
    let last = "a lie is listed for a history's last successor alone";
    assert!(stopped.contains(last), "{stopped}");
}

/// No tenure activates over a lie that its bootstrap left listed or over an armed lie that is not spent, whichever
/// driver ran the bootstrap: `attached_from` arms no lie and runs C's bootstrap with every read honest. With a lie
/// listed on the checkpoint data unit, which that bootstrap reads, the activation stops, so the lie waits for no
/// later successor. With an arming's witness whose read the device never accepted, it stops at the witness. With
/// a witness whose read the device delivered and whose kept bytes of a copy's unit are not the ones on the media,
/// it stops at the copy's unit.
#[test]
fn a_tenure_does_not_activate_over_a_lie_left_listed_or_an_armed_lie_unspent() {
    for arm in ["listed", "undelivered", "changed"] {
        let mut world = World::new(4, false);
        let unit = row_unit(world.a.named, 0);
        let (corrupt, kept) = ((unit, Lie::Corrupt), (unit, world.unit(unit)));
        match arm {
            "listed" => world.lies.push(corrupt),
            "undelivered" => world.lied.push((corrupt, u64::MAX, vec![kept.clone()])),
            _ => {}
        }
        let grounds = Grounds::over(storage(1));
        let pools = Pools::new(&grounds);
        let mut serving = attached_from(&mut world, (&grounds, &pools), Source::Named);
        let copy = unit + 1;
        if arm == "changed" {
            // The first command the device delivered with success stands for the lie's read, and the kept bytes
            // of the copy's unit differ from the media's in their first byte.
            let delivered = successes(&serving.control.capture())[0];
            let mut other = world.unit(copy);
            other[0] ^= 0xFF;
            world
                .lied
                .push((corrupt, delivered, vec![kept, (copy, other)]));
        }
        let stopped = refusal(|| {
            activate(&mut world, &mut serving, Source::Named);
        });
        let expected = match arm {
            "listed" => {
                format!("the bootstrap read no unit of [({unit}, Corrupt)] with its lie armed")
            }
            "undelivered" => format!("the lied read of unit {unit} was delivered with success"),
            _ => format!("unit {copy} keeps its bytes on the media"),
        };
        assert!(stopped.contains(&expected), "{arm}: {stopped}");
    }
}
