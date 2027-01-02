//! One tick's observation of a zone, with the completeness of each source.
//!
//! - OBSERVE-ORDER: [`ZoneLoop::observe`] reads each zone host's report, the instance listing, the volume listing,
//!   the census `Key::Standbys(zone)`, and then, for one group of shards at a time, the shard records, the records of
//!   their active volumes and named spares, and their receipts `Key::Replacement(shard)`, then the record of the volume a `Shared`
//!   shard's later-generation receipt names when its volume ID differs from the active ID and any spare ID
//!   (CENSUS-COVERS in `failover::standbys`). When a read shard's active volume has an error run on the tick
//!   (`VolumeMemory::erring`), or a read Shared shard holds a receipt of a later generation, the call then reads the
//!   receipt of each shard in `ZoneLoop::issuers` the call's directory does not list. Last it reads the record of each
//!   listed volume whose health is impaired, lost or unvalued and whose ID is absent from the call's shard records,
//!   in ascending volume ID order, one read per volume. `ZoneLoop::judge` continues with the remaining lookups after
//!   a failure. On any other call whose volume listing, census and shard reads all succeeded, `ZoneLoop::count_unnamed`
//!   runs last. For `ZoneView::unnamed`, it reads records for listed impaired or lost volumes missing from both the
//!   records already read and the loop's `uncounted` set.
//!   One tick's reads see the store at different times, so the observation is advisory: every `Reconciler` step rereads the records its
//!   write depends on.
//! - READ-ROTATION: For a nonempty directory, the tick reads each shard once in directory order, wrapping at the
//!   end. It starts at the shard `ZoneLoop::read_from` holds where the directory lists that shard, and at index
//!   `tick.saturating_sub(1) % count` otherwise. `count` is the shard count. Each call that reads shards sets
//!   `read_from` to the first shard behind its own start, in its read order, whose records or page 0 its store
//!   reads left unread, and to `None` where they read each of them. A call therefore read every shard between its
//!   start and the shard it keeps, and a shard whose reads fail at every call is kept only by a call that started
//!   at another shard.
//! - READ-ONLY: [`ZoneLoop::observe`] and `ZoneLoop::omitted`, the restart read of a survey, issue only read
//!   requests to the store.
//! - REPORT-AUTHENTICATED: `report::Reader::accept` verifies each host's report bytes under that host's own report
//!   key from the directory's reconciler projection. A repeat of the host's last accepted report keeps the held
//!   report and its advance stamp. Any other authenticated duplicate counts as an unanswered read, once for each
//!   run of consecutive reads that return its bytes.
//!   [`Observation::dropped`] counts every refusal but a repeat, and the status memory counts a run of equal refused
//!   reports of a host once, by its kind. An accepted report, a repeat of the host's last accepted report and an
//!   admitted change of the host's report key end the run; any other duplicate leaves it standing.
//! - ANSWERED-SILENCE: an unanswered report read, a report that marks a recorded earlier boot as returning, and a
//!   tick that ends at the directory restart the silent window a loss from silence needs ([`tick_evidence`]).
//!   A call more than `LISTING_GAP_TICKS` tick periods of loop time after the previous call restarts every zone
//!   host's window. A call that is also more than that many periods after the previous call's [`gap_origin`] marks
//!   every zone host's read unanswered. `admit` forgets the report stamps of each host `Directory::rekeyed` names,
//!   which restarts that host's window, and the tag of its last accepted report and its refused digests.
//! - DIRECTORY-SUCCESSION: a loop admits its first snapshot of the bounds' zone, then a snapshot that repeats the
//!   last admitted one with its report keys or that `Directory::succeeds` admits over it; any other ends the tick
//!   as [`Source::Succession`]. The succession rule spans the ticks of one `ZoneLoop`. When an admitted snapshot
//!   changes a host's report key, the loop starts tracking that host afresh.
//! - HELD-RESTART-MATCH: [`ShardRecords::held`] reads whether the record owner's report holds its diagnostic entry of a
//!   restart held after a bump whose reply is unknown (`report::VolumeEntry::held_restart`) while the owner reads live,
//!   for the active volume at the record's generation and at the record's tenure or one attempt below it, and
//!   [`ShardRecords::entries`] leaves that entry out. The status builder reads the same entry (`held_entry`) from the
//!   owner's fresh report for the shard's class. The match reads no record beyond the shard's own reads. After a later
//!   incarnation of the owner bumps, the match stands while the live owner's latest report holds the entry at the
//!   record's tenure or one attempt below it.
//! - UNSENT-HOLD: The loop takes [`ShardRecords::unsent`] from the last report it holds for the record owner.
//! - A failed census fails every shard and a failed shard read fails that shard, each as [`Source::Store`]. A store
//!   error that withdraws the reconciler's client (`Regression`, `Namespace`, `Log`) makes every later store read of
//!   the loop return `Withdrawn`.
//! - ANSWERED-STORE: [`Observation::answered`] is set when the census read succeeded and each shard read, volume
//!   lookup and issuer receipt reread returned a record, an absence or bytes that do not decode
//!   (`StoreError::Codec`). A shard read that does not decode, and an absent record of the shard's active volume,
//!   named spare or later-generation replacement, still fail that shard and clear [`Completeness::store`]. The
//!   loop's warm-up waits for a call with `answered` set, so one stored value that never decodes or never appears
//!   leaves the zone's other shards planned; an unanswered read, a withdrawn client and a census that does not
//!   decode hold warm-up.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::failover::attachments::{InstanceId, Unlisted};
use crate::failover::loss::{Cause, Decision, Health, Phase, RECEIPT_CAUSE_LEN, Receipt, unserved};
use crate::failover::reconcile::{PageZero, Reconciler, replaced, unused};
use crate::failover::records::{
    CodecError, CoveragePage, Host, Reach, SINGLE_REACH_LEN, ShardRecord, VOLUME_MAX, VolumeId,
    VolumeRecord, VolumeState,
};
use crate::failover::report::{HostReport, ReportError, TAG_LEN, VolumeEntry};
use crate::failover::standbys::{ActiveVolume, Census};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::directory::{
    Directory, DirectoryState, Follows, HostEntry, ReconcilerProjection, SuccessionRefusal,
};
use crate::failover::zone_loop::disks::DiskRecords;
use crate::failover::zone_loop::evidence::{
    HostEvidence, HostRule, LISTING_GAP_TICKS, ListedVolumeState, ViewRun, VolumeCondition,
    VolumeJudgement, VolumeMemory, answers_no_probe, gap_origin, loss_run, terminated,
    tick_evidence,
};
use crate::failover::zone_loop::sources::{
    InstanceSource, ListedVolume, ReportSource, Unreachable, VolumeSource,
};
use crate::net::ownership::{ActivatedEpoch, Shard};
use crate::storage::store::{
    AT_ONCE, ITEM_LIMIT, Key, Read, Resends, Store, StoreError, Tracked, Version, WatermarkLog,
};

pub const RESENDS_A_TICK: u32 = 16;

/// The failure that kept an observation from using a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The directory snapshot was unreadable or of another zone.
    Directory,
    /// The refusal of the DIRECTORY-SUCCESSION check against the last admitted snapshot.
    Succession(SuccessionRefusal),
    Store(StoreError),
}

/// Each flag measures source completeness for one tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Completeness {
    /// Every zone host's report read answered, as [`HostView::answered`] counts answers.
    pub reports: bool,
    /// The instance listing was whole and named each instance of the zone's hosts in one form.
    pub instances: bool,
    /// The volume listing was whole and named each volume in one form; [`VolumeJudgement::complete`] covers the
    /// volumes a loss decision weighs.
    pub volumes: bool,
    /// The observation read the census, every shard's records, the record of every listed volume
    /// `ZoneLoop::look_up` looked up, every receipt it reread for a shard in `ZoneLoop::issuers` and, on a call that
    /// skips the lookups, every record `ZoneLoop::count_unnamed` read. A failed volume lookup or receipt reread
    /// alone leaves each shard's read status unchanged. A lookup or reread the store answered with bytes that do not
    /// decode counts as read here; [`VolumeJudgement::complete`] carries it. A shard whose own records do not decode,
    /// or whose active, spare or later-generation replacement volume has no record, is unread and clears this flag.
    /// A shard with a census slot and no shard record is unread as well (`ShardView::unread`) and keeps this flag
    /// set: the store answered its read with an absence, and the plan reads the shard `Unobserved`.
    pub store: bool,
}

/// `Reports` classifies the zone's report source from one survey's report reads. A read is told when it returns
/// a report the loop accepts, the host's last accepted bytes again, or no report for a host of which the loop
/// holds none. A host is heard when the loop recorded a report advance for that host at most `fresh_us`
/// microseconds ago. A host is gone when the survey read the instance listing and the host reads `Lost`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reports {
    /// Every read is told, and every host is heard or gone.
    Whole,
    /// Every read is told, and this host alone is neither heard nor gone.
    Beside(Host),
    /// The survey read no directory, a read is not told, or two or more hosts are neither heard nor gone.
    Doubted,
}

impl Reports {
    pub fn of(observation: &Observation, fresh_us: u64) -> Self {
        let Ok(view) = &observation.zone else {
            return Self::Doubted;
        };
        let retired = |host: Host| {
            let at = (view.hosts).binary_search_by_key(&host, |seen| seen.entry.host);
            at.is_ok_and(|at| view.hosts[at].entry.state == DirectoryState::Retired)
        };
        let told = observation.complete.reports
            && (observation.refused.iter()).all(|&(host, _)| retired(host))
            && observation.absent.iter().all(|&host| retired(host));
        if !told {
            return Self::Doubted;
        }
        let listed = observation.complete.instances;
        let heard = |seen: &HostView| seen.advanced_us.is_some() && seen.held_us <= fresh_us;
        let gone = |seen: &HostView| listed && seen.verdict == HostEvidence::Lost;
        let mut unheard = (view.hosts.iter())
            .filter(|seen| seen.entry.state != DirectoryState::Retired)
            .filter(|seen| !heard(seen) && !gone(seen))
            .map(|seen| seen.entry.host);
        match (unheard.next(), unheard.next()) {
            (None, _) => Self::Whole,
            (Some(host), None) => Self::Beside(host),
            (Some(_), Some(_)) => Self::Doubted,
        }
    }

    pub fn whole_beside(self, host: Host) -> bool {
        self == Self::Whole || self == Self::Beside(host)
    }
}

#[derive(Debug, Clone)]
pub struct HostView {
    pub entry: HostEntry,
    pub verdict: HostEvidence,
    /// `answered` measures the host's report-source completeness for one tick.
    pub answered: bool,
    /// `read` is true when the loop holds the host's last accepted report as `report` and this tick's read either
    /// supplied that report or returned `ReportError::Duplicate` for bytes that carry its tag.
    pub read: bool,
    /// The last report this loop holds for the host under the instance the directory names for it.
    pub report: Option<Arc<HostReport>>,
    /// The loop time at which `report` stamped the host's last advance, `None` while the host has stamped none.
    pub advanced_us: Option<u64>,
    /// The loop time of the host's last answered report read before the advance recorded in `advanced_us`.
    pub preceded_us: Option<u64>,
    /// The count of the host's consecutive promoted reports, ending at `report`, whose `health` reads unhealthy
    /// (`ReportMemory::unhealthy`).
    pub unhealthy: u32,
    /// This tick's evidence apart from the directory state shows that the host answers no new probe
    /// (`evidence::answers_no_probe`): its instance is down, or its checks are impaired past their dwell under a
    /// report silent past the silence window with no unanswered report read inside that window. QUORUM-PREMISE in
    /// `plan` reads it for a retired host.
    pub down: bool,
    pub held_us: u64,
    pub gap_us: Option<u64>,
    /// `over_us` records the tick overrun from the advance that recorded `gap_us`.
    pub over_us: u64,
    pub stated: Option<InstanceId>,
    pub last_stated: Option<InstanceId>,
}

#[derive(Debug, Clone)]
pub struct ShardRecords {
    pub record: ShardRecord,
    pub active: VolumeRecord,
    /// The record of the spare the shard record names.
    pub spare: Option<VolumeRecord>,
    pub receipt: Option<Receipt>,
    pub receipt_version: Option<Version>,
    pub replacement: Option<VolumeRecord>,
    pub page_zero: Option<Result<PageZero, StoreError>>,
    /// Zone hosts report entries for this shard. Ordinary entries identify the host's session on the active volume at
    /// the tenure `(g, 2E)` of the shard record read in the same tick.
    pub entries: Vec<(Host, VolumeEntry)>,
    /// HELD-RESTART-MATCH: whether the record owner's report holds the diagnostic entry
    /// ([`VolumeEntry::held_restart`]) of a restart held after a bump whose reply is unknown, when that host reads
    /// live, for the shard's active volume, at
    /// the record's generation and at the record's tenure `(g, 2E)` or one attempt below it, `(g, 2E - 2)`, where a
    /// restart that read `E - 1` leaves the record once its bump commits. The match is diagnostic evidence: the
    /// bump's outcome stays unknown. The plan uses the match to identify a blocker.
    pub held: bool,
    /// With `E = record.attempts`, `unsent` is true when `record.owner` reports an entry matching `record.shard`,
    /// `record.active` and `record.generation` at epoch `2E` or `2E - 2`, and [`VolumeEntry::held_unsent`] returns
    /// true for that entry.
    /// An earlier restart's bump of unknown outcome can commit after the unsent hold, leaving `record.attempts` one
    /// higher than when the hold began.
    pub unsent: bool,
    pub unformatted: bool,
    /// An `Instance` or `Attached` shard also owns each looked-up volume whose record names it.
    /// This shard's own volumes are its active volume and, beside a `Shared` record, the volume its receipt of a later
    /// generation records as created. `others` and `complete` assess every other volume a read record names before retirement, listed or
    /// not, and every other listed volume whose health reads impaired, lost or unvalued and whose own record shows it
    /// short of retired (`ZoneLoop::judge`). A named volume the complete listing omits has no health value and
    /// leaves `complete` false without adding to `others`. [`VolumeJudgement::complete`] states the other inputs
    /// that leave it false, a listed volume with no record beside an `Issued` receipt among them. A call that makes
    /// no lookup (`ZoneLoop::judge`) judges every shard incomplete, and its `others` counts the volumes the read
    /// records name.
    pub judgement: VolumeJudgement,
}

#[derive(Debug, Clone)]
pub struct ShardView {
    pub shard: Shard,
    pub owner: Option<Host>,
    /// `None` when the store holds no shard record for the shard.
    pub records: Result<Option<ShardRecords>, Source>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The survey holds a pending volume-loss receipt, or holds zero pending receipts.
    Outside,
    /// `receipt.cause.names(&self.record)` returns `false`, page 0 reads [`PageZero::Fenced`], or the shard record
    /// names a standby while page 0 reads [`PageZero::Unfenced`].
    Ended,
    /// The page read failed, the store holds zero bytes for page 0, the page reads [`PageZero::Unjudged`], or the
    /// survey skipped the read.
    Unread,
    /// Page 0 reads [`PageZero::Sealed`].
    Sealed,
    /// Page 0 reads [`PageZero::Unfenced`], and the shard record names no standby.
    Unfenced,
}

impl ShardView {
    /// A failed read, or an absent shard record under a census slot of `census`. An absent record with no census
    /// slot is a read shard that has not started.
    pub(crate) fn unread(&self, census: &Census) -> bool {
        match &self.records {
            Ok(Some(_)) => false,
            Ok(None) => census.slot(self.shard).is_some(),
            Err(_) => true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ZoneView {
    pub directory: Directory<ReconcilerProjection>,
    /// The hosts of the directory's zone, ascending.
    pub hosts: Vec<HostView>,
    pub terminated: Vec<InstanceId>,
    pub late_instances: bool,
    pub volumes: Result<Vec<ListedVolume>, Unlisted>,
    /// `VolumeSource::late` of the call that read `volumes`.
    pub late_volumes: bool,
    /// `sighted` preserves attachment entries by volume when `volumes` is `Err(Unlisted)`.
    pub sighted: Vec<(VolumeId, Vec<String>)>,
    /// An absent census reads as the zone's empty census.
    pub census: Result<Census, Source>,
    /// One view per shard of the directory, ascending.
    pub shards: Vec<ShardView>,
    /// `ZoneLoop::judge` counts a listed volume when it reads impaired or lost, its volume record is short of retired,
    /// and the call reads zero shard records naming the volume and zero receipts naming it whose generation exceeds
    /// their shard record's.
    /// `None` when the volume listing, the census, a shard's records, a volume-record lookup or a receipt reread of
    /// a delisted shard of the call did not read. The call reads only the directory's
    /// shards, so the active volume of a shard the directory omits counts here while it reads impaired or lost.
    pub unnamed: Option<u32>,
    pub unjudged: u32,
    pub proved: BTreeMap<Shard, Decision>,
    pub disks: DiskRecords,
    pub dropped: BTreeSet<VolumeId>,
    pub named: BTreeSet<VolumeId>,
}

/// `active_in` returns `ActiveVolume::of(&records.record)` when `shards` holds a successfully read record for
/// `shard`; otherwise it returns `None`. `shards` is ascending by shard: the lookup is a binary search, which can
/// miss a record that a slice in another order holds.
pub(crate) fn active_in(shards: &[&ShardView], shard: Shard) -> Option<ActiveVolume> {
    let at = (shards.binary_search_by_key(&shard, |held| held.shard)).ok()?;
    let records = shards[at].records.as_ref().ok()?.as_ref()?;
    Some(ActiveVolume::of(&records.record))
}

impl ZoneView {
    fn records_foreign(&self) -> bool {
        let read = (self.shards.iter()).filter_map(|shard| shard.records.as_ref().ok()?.as_ref());
        let mut bound = read
            .flat_map(|records| {
                let live = records.active.live_attaches();
                live.filter_map(|(_, host)| records.active.latest(host)?.1.instance)
            })
            .peekable();
        if bound.peek().is_none() {
            return false;
        }
        let hosts = self.directory.zone_hosts();
        let listed: BTreeSet<InstanceId> = hosts.map(|entry| entry.instance).collect();
        !bound.any(|instance| listed.contains(&instance))
    }

    /// Why a write over this view introduces no fence mark in a build that writes one (MARK-WRITER), or `None` where
    /// the zone holds no disk that one host reaches. In this order: the directory lists a disk, and the first one in
    /// volume order is named; a shard's record states a reach other than [`Reach::Shared`]; a shard's records did not
    /// read, since an unread record shows no reach. Of several shards the lowest is named. The view reads the
    /// directory's shards alone, so a record of such a reach that the directory omits is not seen here.
    pub(crate) fn unmarked(&self) -> Option<Unmarked> {
        if let Some(disk) = self.directory.disks().first() {
            return Some(Unmarked::Disk(disk.volume));
        }
        let stated = |shard: &ShardView| match &shard.records {
            Ok(Some(records)) if records.record.reach != Reach::Shared => Some(shard.shard),
            _ => None,
        };
        let unread = |shard: &ShardView| shard.records.is_err().then_some(shard.shard);
        let reach = self.shards.iter().find_map(stated).map(Unmarked::Reach);
        reach.or_else(|| self.shards.iter().find_map(unread).map(Unmarked::Unread))
    }

    /// MARK-WRITER: whether a write over this view may introduce a fence mark. The build writes one
    /// (`loss::marks_written`) and the zone holds no disk that one host reaches ([`Self::unmarked`]). In a zone that
    /// holds one, the loop of a build that writes the mark does what a build that writes none does: its fence's
    /// write carries no mark, its fence has no lapse, and a mark that a receipt already holds stays.
    pub(crate) fn marks_written(&self) -> bool {
        crate::failover::loss::marks_written() && self.unmarked().is_none()
    }

    /// Given an `Ok` volume listing, `listing` returns the first matching row's attachments if all rows matching
    /// `volume` agree up to attachment order, each attachment ID parses as an `InstanceId`, and every matching
    /// `InUse` row lists at least one attachment.
    pub(crate) fn listing(&self, volume: VolumeId) -> Option<&[String]> {
        ListedVolume::attachments_of(self.volumes.as_ref().ok()?, volume)
    }
}

/// An [`ObservationId`] identifies one [`ZoneLoop::observe`] call. A clone carries the same identity.
#[derive(Debug, Clone)]
pub struct ObservationId(Arc<()>);

impl ObservationId {
    pub(super) fn issue() -> Self {
        Self(Arc::new(()))
    }
}

#[derive(Debug, Clone)]
pub struct Observation {
    pub id: ObservationId,
    pub complete: Completeness,
    /// The store answered every read of the call: the census read returned a census or its absence, and each read
    /// of a shard's records, each volume-record lookup and each issuer receipt reread returned a record, an absence
    /// or bytes that do not decode (`StoreError::Codec`). A shard whose records do not decode, or whose active,
    /// spare or later-generation replacement volume has no record, stays unread and clears
    /// [`Completeness::store`]. A census that does not decode, and every other store error, clears this
    /// value too. `ZoneLoop::survey` ends its warm-up on the store source at the first call with this value set.
    /// The record reads of `ZoneLoop::count_unnamed` stay out of this value: the plan reads nothing that count
    /// produces, so a count read the store leaves unanswered clears [`Completeness::store`] alone.
    pub answered: bool,
    pub zone: Result<ZoneView, Source>,
    pub dropped: usize,
    /// `refused` records the host and `ReportError` for each report `dropped` counts.
    pub refused: Vec<(Host, ReportError)>,
    /// Each zone host whose report read returned no report while this loop holds an accepted report of the host.
    pub absent: Vec<Host>,
    /// `undecoded` preserves the read order of replacement receipts and volume records that fail to decode.
    pub undecoded: Vec<(Key, CodecError)>,
}

impl Observation {
    pub fn records_foreign(&self) -> Option<bool> {
        let view = self.zone.as_ref().ok().filter(|_| self.answered)?;
        Some(view.records_foreign())
    }

    /// The source that left the whole zone unobserved: the directory, or the census.
    pub fn unobserved(&self) -> Option<Source> {
        match &self.zone {
            Err(source) => Some(*source),
            Ok(zone) => zone.census.as_ref().err().copied(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedChange {
    Refused(Host, ReportError),
    Ended(Host),
}

impl std::fmt::Display for RefusedChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Refused(host, error) => {
                let verified = matches!(
                    error,
                    ReportError::Flag
                        | ReportError::Field
                        | ReportError::SecondOwner(_)
                        | ReportError::Duplicate
                );
                let host = host.get();
                let key = match verified {
                    true => "verified",
                    false => "not verified",
                };
                write!(
                    f,
                    "report of host {host}: refused ({error:?}), {key} under the report key the directory holds \
                     for that host; the loop keeps the last report it accepted from the host"
                )
            }
            Self::Ended(host) => write!(
                f,
                "report of host {}: this tick's read of it refused none",
                host.get()
            ),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RefusedReports(BTreeMap<Host, ReportError>);

impl RefusedReports {
    pub fn changes(&mut self, observation: &Observation) -> Vec<RefusedChange> {
        let Ok(zone) = &observation.zone else {
            return Vec::new();
        };
        let mut refused = observation.refused.iter().peekable();
        let (mut held, mut changes) = (BTreeMap::new(), Vec::new());
        for view in &zone.hosts {
            let host = view.entry.host;
            let before = self.0.get(&host).copied();
            let now = refused.next_if(|(named, _)| *named == host);
            match (now, before) {
                (Some(&(_, error)), _) => {
                    if before != Some(error) {
                        changes.push(RefusedChange::Refused(host, error));
                    }
                    held.insert(host, error);
                }
                (None, Some(_)) if view.answered => changes.push(RefusedChange::Ended(host)),
                (None, Some(error)) => drop(held.insert(host, error)),
                (None, None) => {}
            }
        }
        self.0 = held;
        changes
    }
}

/// Why a zone goes on without the writer of the fence mark in a build that writes one (MARK-WRITER).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unmarked {
    /// The directory lists a disk that one host reaches: this volume, the first in volume order.
    Disk(VolumeId),
    /// The shard's record states a reach of one host.
    Reach(Shard),
    /// The shard's records did not read.
    Unread(Shard),
}

impl std::fmt::Display for Unmarked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "this build writes the loss fence's mark and this zone's loop writes none: "
        )?;
        match *self {
            Self::Disk(volume) => write!(
                f,
                "the directory lists the disk {}, which one host reaches",
                volume.as_str()
            ),
            Self::Reach(shard) => write!(
                f,
                "the record of shard {} states a reach of one host",
                shard.get()
            ),
            Self::Unread(shard) => {
                write!(f, "the records of shard {} did not read", shard.get())
            }
        }
    }
}

/// What [`MarkHolds::change`] last found to hold the fence mark back in a zone.
#[derive(Debug, Clone, Default)]
pub struct MarkHolds(Option<Unmarked>);

impl MarkHolds {
    /// What holds the fence mark back in `observation`'s zone, in a build that writes one, where it differs from
    /// what the last call with a zone view found. A cause is returned on the first observation that holds it and
    /// not again while it holds, and an observation with no zone view keeps the cause. In a build that writes no
    /// mark every call returns `None`.
    pub fn change(&mut self, observation: &Observation) -> Option<Unmarked> {
        let view = observation.zone.as_ref().ok()?;
        let held = (view.unmarked()).filter(|_| crate::failover::loss::marks_written());
        let changed = std::mem::replace(&mut self.0, held) != held;
        held.filter(|_| changed)
    }
}

/// `UndecodedLookups` retains the `CodecError` from the most recent call to [`UndecodedLookups::changes`] that
/// returned the key among its first `named` entries, until a complete lookup tick omits the key from
/// [`Observation::undecoded`].
#[derive(Debug, Clone, Default)]
pub struct UndecodedLookups(BTreeMap<Key, CodecError>);

impl UndecodedLookups {
    /// `changes` returns, in key order, each entry of `observation.undecoded` whose key is not retained or whose
    /// `CodecError` differs from the retained one, and retains the first `named` of them. With the same
    /// `observation`, the next call returns the remaining entries. When `complete.store` and `complete.volumes`
    /// are both set, `changes` first drops retained keys that `observation.undecoded` omits.
    pub fn changes(&mut self, observation: &Observation, named: usize) -> Vec<(Key, CodecError)> {
        let read = &observation.undecoded;
        if observation.complete.store && observation.complete.volumes {
            self.0
                .retain(|key, _| read.iter().any(|(listed, _)| listed == key));
        }
        let retained = |(key, error): &(Key, CodecError)| self.0.get(key) == Some(error);
        let unnamed: BTreeMap<Key, CodecError> = (read.iter().copied())
            .filter(|entry| !retained(entry))
            .collect();
        self.0.extend(unnamed.iter().take(named));
        unnamed.into_iter().collect()
    }
}

/// A store read for an observation: `Ok(None)` for an absent record, `Err` for any other failure.
pub(super) fn present<R>(read: Result<Read<R>, StoreError>) -> Result<Option<R>, Source> {
    match read {
        Ok(read) => Ok(Some(read.into_value())),
        Err(StoreError::Absent) => Ok(None),
        Err(error) => Err(Source::Store(error)),
    }
}

/// A volume record short of retirement.
fn live(record: &VolumeRecord) -> bool {
    record.state < VolumeState::Retired
}

/// The outcome of [`ZoneLoop::look_up`]: the volumes to judge beside each shard's own, what leaves the membership
/// of a listed volume unknown, and whether the store answered every volume-record lookup and every issuer receipt
/// reread.
struct Lookup {
    named: BTreeSet<VolumeId>,
    /// The looked-up volumes in `named`, by the shard their record names.
    owned: BTreeMap<Shard, BTreeSet<VolumeId>>,
    /// The looked-up volumes that read impaired or lost and whose record reads short of retired.
    unnamed: u32,
    /// A looked-up volume has no record in the store.
    recordless: bool,
    /// The store answered a volume-record lookup or an issuer receipt reread with bytes that do not decode.
    undecoded: bool,
    /// The `Shared` shards whose receipt reads `Issued`, among the call's read shards and the loop's remembered
    /// issuers.
    issuers: BTreeSet<Shard>,
    provisioning: Vec<(Shard, VolumeId)>,
    read: bool,
}

impl Lookup {
    fn named<'r>(
        read: impl Iterator<Item = &'r ShardRecords>,
        listed: impl Fn(VolumeId) -> bool,
    ) -> (BTreeSet<VolumeId>, BTreeSet<VolumeId>) {
        let listed = &listed;
        let roles = |records: &'r ShardRecords| {
            let provider = records.record.reach != Reach::Instance;
            let spares = [records.spare.as_ref(), records.replacement.as_ref()];
            let roles = [Some(&records.active)].into_iter().chain(spares).flatten();
            roles.filter(move |held| provider || listed(held.volume))
        };
        read.flat_map(roles)
            .map(|record| (record.volume, live(record)))
            .fold(
                (BTreeSet::new(), BTreeSet::new()),
                |(mut named, mut settled), (volume, live)| {
                    match live {
                        true => named.insert(volume),
                        false => settled.insert(volume),
                    };
                    (named, settled)
                },
            )
    }

    fn skipped<'r>(
        read: impl Iterator<Item = &'r ShardRecords>,
        listed: impl Fn(VolumeId) -> bool,
    ) -> Self {
        Self {
            named: Self::named(read, listed).0,
            owned: BTreeMap::new(),
            unnamed: 0,
            recordless: false,
            undecoded: false,
            issuers: BTreeSet::new(),
            provisioning: Vec::new(),
            read: true,
        }
    }

    fn unrecorded(&self, records: &ShardRecords) -> Option<VolumeId> {
        let shard = records.record.shard;
        let receipt = records.receipt.as_ref();
        let issued = created_generation(&records.record, receipt)
            && receipt.is_some_and(|receipt| receipt.phase == Phase::Issued);
        let mut own = (self.provisioning.iter()).filter(|(named, _)| issued && *named == shard);
        match (own.next(), own.next()) {
            (Some(&(_, volume)), None) => Some(volume),
            _ => None,
        }
    }

    /// Whether the membership of a listed volume is unknown for `records`' shard: a lookup or reread failed or
    /// returned bytes that do not decode, or a looked-up volume has no record while an unresolved create may have
    /// made it as another shard's volume. That create is any other shard's `Issued` receipt, or this shard's own
    /// `Issued` receipt of a generation the shard record already holds. The shard's own `Issued` receipt of a later
    /// generation leaves it known: the volume is then that create's product, one of the shard's own volumes once
    /// recorded, or another workload's. `issuers` holds `Shared` shards alone, since the create of any other shard
    /// takes a listed disk.
    fn unknown(&self, records: &ShardRecords) -> bool {
        let shard = records.record.shard;
        let pending = created_generation(&records.record, records.receipt.as_ref());
        let other = |issuer: &Shard| *issuer != shard || !pending;
        !self.read || self.undecoded || (self.recordless && self.issuers.iter().any(other))
    }
}

fn created_generation(record: &ShardRecord, receipt: Option<&Receipt>) -> bool {
    receipt.is_some_and(|receipt| receipt.request.generation > record.generation)
}

fn issuable(phase: Phase) -> bool {
    matches!(phase, Phase::Open | Phase::Issued)
}

fn created(record: &ShardRecord, receipt: Option<&Receipt>) -> Option<VolumeId> {
    receipt
        .filter(|_| created_generation(record, receipt))
        .and_then(|receipt| receipt.phase.volume())
}

fn exit_read(
    bounds: &ZoneBounds,
    (record, active): (&ShardRecord, &VolumeRecord),
    receipt: Option<&Receipt>,
    lost: &BTreeSet<Host>,
) -> bool {
    let started = created_generation(record, receipt)
        && receipt.is_some_and(|receipt| receipt.cause != Cause::Loss && !receipt.held);
    let due = unserved(record) && replaced(record, active, receipt) && lost.contains(&record.owner);
    started || (bounds.unfenced_exit().is_some() && due)
}

impl ShardRecords {
    pub(crate) fn page(&self) -> Option<PageZero> {
        self.page_zero.and_then(Result::ok)
    }

    pub(crate) fn exit(&self) -> Exit {
        let pending = self.record.reach == Reach::Shared
            && created_generation(&self.record, self.receipt.as_ref());
        let Some(receipt) =
            (self.receipt.as_ref()).filter(|held| pending && held.cause != Cause::Loss)
        else {
            return Exit::Outside;
        };
        if !receipt.cause.names(&self.record) {
            return Exit::Ended;
        }
        match self.page_zero {
            Some(Ok(PageZero::Fenced)) => Exit::Ended,
            Some(Ok(PageZero::Sealed)) => Exit::Sealed,
            Some(Ok(PageZero::Unfenced)) if self.record.standby.is_some() => Exit::Ended,
            Some(Ok(PageZero::Unfenced)) => Exit::Unfenced,
            Some(Ok(PageZero::Unjudged) | Err(_)) | None => Exit::Unread,
        }
    }
}

fn page_error(shard: &ShardView) -> Option<StoreError> {
    let records = shard.records.as_ref().ok()?.as_ref()?;
    records.page_zero.and_then(Result::err)
}

type Intake = (
    BTreeSet<Host>,
    Vec<(Host, ReportError)>,
    Vec<Host>,
    BTreeSet<Host>,
);

fn tag(bytes: &[u8]) -> Option<[u8; TAG_LEN]> {
    bytes.last_chunk::<TAG_LEN>().copied()
}

fn entries_by_shard(hosts: &[HostView]) -> BTreeMap<Shard, Vec<(Host, &VolumeEntry)>> {
    let mut by_shard: BTreeMap<Shard, Vec<(Host, &VolumeEntry)>> = BTreeMap::new();
    for view in hosts {
        for entry in view.report.iter().flat_map(|report| &report.entries) {
            let held = by_shard.entry(entry.shard).or_default();
            held.push((view.entry.host, entry));
        }
    }
    by_shard
}

#[cfg(test)]
thread_local! {
    /// When true, HELD-RESTART-MATCH takes the record's tenure alone.
    pub(crate) static HELD_AT_RECORD_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The HELD-RESTART-MATCH of `record` among the shard's report entries `held`: whether the record owner's report
/// holds its diagnostic entry ([`held_entry`]) while `live` holds the owner.
fn held_restart(
    record: &ShardRecord,
    held: &[(Host, &VolumeEntry)],
    live: &BTreeSet<Host>,
) -> bool {
    let owners = (held.iter())
        .filter(|(host, _)| *host == record.owner)
        .map(|&(_, entry)| entry);
    live.contains(&record.owner) && held_entry(record, owners).is_some()
}

/// The diagnostic entry of a held restart for `record` among `entries`, the entries of a report of the record's
/// owner: the entry for the shard's active volume at the record's generation whose epoch is the record's `2E` or
/// `2E - 2`. The status builder reads it from the owner's fresh report for the shard's class.
pub(crate) fn held_entry<'e>(
    record: &ShardRecord,
    entries: impl IntoIterator<Item = &'e VolumeEntry>,
) -> Option<&'e VolumeEntry> {
    #[cfg(test)]
    let below = !HELD_AT_RECORD_ONLY.get();
    #[cfg(not(test))]
    let below = true;
    entries.into_iter().find(|entry| {
        entry.shard == record.shard
            && entry.volume == record.active
            && entry.held_restart()
            && at_read(record, entry, below)
    })
}

fn at_read(record: &ShardRecord, entry: &VolumeEntry, below: bool) -> bool {
    let current = u64::from(record.attempts) * 2;
    entry.tenure.is_some_and(|(generation, epoch)| {
        let epoch = u64::from(epoch.get());
        generation == record.generation && (epoch == current || (below && epoch + 2 == current))
    })
}

fn entries(listed: &[ListedVolume]) -> Vec<(VolumeId, Vec<String>)> {
    let entry = |row: &ListedVolume| {
        let unread = row.condition.state == ListedVolumeState::InUse && row.attachments.is_empty();
        match unread {
            true => vec![String::new()],
            false => row.attachments.clone(),
        }
    };
    listed.iter().map(|row| (row.volume, entry(row))).collect()
}

/// Whether `listed` names each volume in one form: every row of a volume holds the condition, the attachment
/// entries in any order, the capacity and the stated layout of the volume's first row. A listing that names a
/// volume in two forms counts as no listing: [`volume_read`] reads it as `Unlisted`. The zone loop's modules
/// alone see this test; a reader of one listing outside the loop applies it through [`volume_read`].
pub(super) fn one_form(listed: &[ListedVolume]) -> bool {
    let mut forms = BTreeMap::new();
    listed.iter().all(|row| {
        let mut attachments: Vec<&str> = row.attachments.iter().map(String::as_str).collect();
        attachments.sort_unstable();
        let form = (row.condition, attachments, row.units, row.layout);
        match forms.get(&row.volume) {
            Some(seen) => *seen == form,
            None => forms.insert(row.volume, form).is_none(),
        }
    })
}

/// One volume read: feeds `memory` the listing `listed` as observation `tick` at loop time `now_us` and returns
/// the rows the memory took. A failed listing and a listing that names a volume in two forms (`one_form`) read
/// `Unlisted`, and `memory` is fed `Unlisted` for both, so it holds no health for the observation.
///
/// Each call of [`ZoneLoop::observe`] that admits its directory makes this read once, also where the numbered
/// tick has not advanced, and [`Completeness::volumes`] is whether it returned rows; a call that refuses its
/// directory makes no read and feeds its memory `Unlisted` itself. A caller that judges one listing outside the
/// loop makes the same read on a memory of its own, so its read is complete exactly where the loop's is on that
/// listing, and a volume's health is what the loop's memory holds behind the same observations.
///
/// # Errors
///
/// `Unlisted` for a failed listing, for a listing that names a volume in two forms, and where
/// `VolumeMemory::observe` refuses the rows.
pub fn volume_read(
    memory: &mut VolumeMemory,
    listed: Result<Vec<ListedVolume>, Unlisted>,
    tick: u64,
    now_us: u64,
) -> Result<Vec<ListedVolume>, Unlisted> {
    rows_read(memory, listed, tick, now_us).map_err(|(unlisted, _)| unlisted)
}

/// [`volume_read`], whose refusal also returns the rows the listing returned: those of a listing that names a
/// volume in two forms or whose conditions `VolumeMemory::observe` refuses, and none for a failed listing. The
/// loop keeps such rows as the survey's sightings ([`ZoneView::sighted`]).
fn rows_read(
    memory: &mut VolumeMemory,
    listed: Result<Vec<ListedVolume>, Unlisted>,
    tick: u64,
    now_us: u64,
) -> Result<Vec<ListedVolume>, (Unlisted, Vec<ListedVolume>)> {
    let (rows, refused) = match listed {
        Ok(rows) if one_form(&rows) => (rows, None),
        Ok(rows) => (rows, Some(Unlisted)),
        Err(unlisted) => (Vec::new(), Some(unlisted)),
    };
    let observed = match refused {
        None => {
            let conditions: Vec<(VolumeId, VolumeCondition)> =
                rows.iter().map(|v| (v.volume, v.condition)).collect();
            memory.observe(Ok(&conditions), tick, now_us)
        }
        Some(unlisted) => memory.observe(Err(unlisted), tick, now_us),
    };
    match (refused, observed) {
        (None, Ok(())) => Ok(rows),
        (Some(unlisted), _) | (None, Err(unlisted)) => Err((unlisted, rows)),
    }
}

fn answer<R>(
    held: &mut [Result<Option<ShardRecords>, Source>],
    asks: &[usize],
    read: Vec<Result<Read<R>, StoreError>>,
    mut take: impl FnMut(&mut ShardRecords, Result<Read<R>, StoreError>) -> Result<(), StoreError>,
) {
    for (&at, read) in asks.iter().zip(read) {
        let taken = match &mut held[at] {
            Ok(Some(records)) => take(records, read),
            _ => Ok(()),
        };
        if let Err(error) = taken {
            held[at] = Err(Source::Store(error));
        }
    }
}

fn first_read(tick: u64, shards: usize) -> usize {
    match u64::try_from(shards) {
        Ok(count) if count > 0 => usize::try_from(tick.saturating_sub(1) % count).unwrap_or(0),
        _ => 0,
    }
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// The caller supplies its fleet directory snapshot for the tick as `directory`.
    ///
    /// TICK-ORDER: `observe` revokes the latest survey identity on entry, even when the tick stays unchanged.
    /// `ZoneLoop::survey` issues the next survey identity after `observe` returns.
    pub fn observe(
        &mut self,
        directory: Result<Directory<ReconcilerProjection>, Unreachable>,
        sources: &mut (impl ReportSource + InstanceSource + VolumeSource),
        now_us: u64,
    ) -> Observation {
        self.survey.revoke();
        let id = ObservationId::issue();
        self.latest = Some(id.clone());
        self.unread_now.clear();
        self.named.clear();
        self.undecoded.clear();
        let floor_us = self.bounds.config().tick_us.div_ceil(2);
        let advanced = (self.counted_us)
            .is_none_or(|counted_us| now_us.saturating_sub(counted_us) >= floor_us);
        if advanced {
            self.ticks = self.ticks.saturating_add(1);
            self.counted_us = Some(now_us);
            self.resends = RESENDS_A_TICK;
            self.resent_us = 0;
            self.relost.turn();
        }
        let tick = self.ticks;
        let tick_us = self.bounds.config().tick_us;
        let gap_us = tick_us.saturating_mul(LISTING_GAP_TICKS);
        let ended_us = self.ended_us.take().filter(|&ended_us| ended_us <= now_us);
        let read_us = self.observed_us.replace(now_us);
        let origin_us =
            read_us.map(|read_us| gap_origin(read_us, ended_us.unwrap_or(read_us), tick_us));
        let past = |from_us: Option<u64>| {
            from_us.is_some_and(|from_us| now_us.saturating_sub(from_us) > gap_us)
        };
        let (gapped, stood) = (past(read_us), past(origin_us));
        let over_us = (origin_us.zip(read_us))
            .map_or(0, |(origin_us, read_us)| origin_us.saturating_sub(read_us));
        let directory = match self.admit(directory) {
            Ok(directory) => directory,
            Err(source) => {
                if let Some(held) = &self.directory {
                    for entry in held.zone_hosts() {
                        self.reports.unanswered(entry.host, now_us);
                    }
                    let cleared = self.instances.observe(held, Err(Unlisted), tick, now_us);
                    debug_assert!(cleared.is_err());
                }
                let cleared = self.volumes.observe(Err(Unlisted), tick, now_us);
                debug_assert!(cleared.is_err());
                self.none_listed();
                for run in self.runs.values_mut() {
                    *run = ViewRun::unjudged(tick);
                }
                return Observation {
                    id,
                    complete: Completeness::default(),
                    answered: false,
                    zone: Err(source),
                    dropped: 0,
                    refused: Vec::new(),
                    absent: Vec::new(),
                    undecoded: Vec::new(),
                };
            }
        };
        self.survey.admit(&directory);
        let named: BTreeSet<_> = directory.shards().iter().map(|entry| entry.shard).collect();
        // A shard the directory omits keeps no fence and no first clean listing of reclaim's: each pair of
        // listings that ends a fence or releases an ended entry starts behind the shard's return.
        self.unnamed(&named);
        let zone = directory.zone();
        self.reports.track(&directory, now_us);
        self.reports.ran_over(over_us);
        for entry in directory.zone_hosts().filter(|_| gapped) {
            match stood {
                true => self.reports.unanswered(entry.host, now_us),
                false => self.reports.restart(entry.host, now_us),
            }
        }
        let (unanswered, refused, absent, read) = self.intake(&directory, sources, now_us);
        let instances = sources.instances(zone);
        let late_instances = InstanceSource::late(sources);
        if late_instances {
            let cleared = (self.instances).observe(&directory, Err(Unlisted), tick, now_us);
            debug_assert!(cleared.is_err());
        }
        let listed = instances.as_deref().map_err(|&unlisted| unlisted);
        let instances = (self.instances)
            .observe(&directory, listed, tick, now_us)
            .is_ok();
        let terminated = match listed {
            Ok(rows) if instances && !late_instances => terminated(rows),
            _ => Vec::new(),
        };
        if late_instances {
            self.instances.late();
        }
        let volumes = sources.volumes(zone);
        let late_volumes = VolumeSource::late(sources);
        if late_volumes {
            let cleared = self.volumes.observe(Err(Unlisted), tick, now_us);
            debug_assert!(cleared.is_err());
        }
        let mut sighted = match &volumes {
            Ok(listed) => {
                self.forget_sighted(listed);
                Vec::new()
            }
            Err(Unlisted) => {
                let sighted = sources.sighted();
                let seen = sighted.iter().map(|(volume, ids)| (*volume, &ids[..]));
                self.forget_seen(seen);
                sighted
            }
        };
        let volumes = match rows_read(&mut self.volumes, volumes, tick, now_us) {
            Ok(listed) => {
                let unavailable: BTreeSet<VolumeId> = self.volumes.unavailable(tick).collect();
                self.uncounted.retain(|volume| unavailable.contains(volume));
                Ok(listed)
            }
            Err((unlisted, refused)) => {
                if !refused.is_empty() {
                    sighted = entries(&refused);
                }
                Err(unlisted)
            }
        };
        if late_volumes {
            self.volumes.late();
        }
        match &volumes {
            Ok(listed) if late_volumes => listed.iter().for_each(|row| self.unread(row.volume)),
            Ok(_) => {}
            Err(_) => self.none_listed(),
        }
        let hosts = self.verdicts(&directory, (&unanswered, &read), tick, now_us);
        let census = present(self.census(zone, sources))
            .map(|held| held.unwrap_or_else(|| Census::empty(zone)));
        let entries = match census {
            Ok(_) => entries_by_shard(&hosts),
            Err(_) => BTreeMap::new(),
        };
        let of = |verdict: HostEvidence| -> BTreeSet<Host> {
            let read = hosts.iter().filter(|view| view.verdict == verdict);
            read.map(|view| view.entry.host).collect()
        };
        let (live, lost) = (of(HostEvidence::Live), of(HostEvidence::Lost));
        let listed = directory.shards();
        let kept = |kept| listed.iter().position(|entry| entry.shard == kept);
        let first =
            (self.read_from.and_then(kept)).unwrap_or_else(|| first_read(tick, listed.len()));
        let (ahead, from) = listed.split_at(first);
        let order: Vec<Shard> = (from.iter().chain(ahead))
            .map(|entry| entry.shard)
            .collect();
        let width = self.reconciler.width(VOLUME_MAX).min(AT_ONCE);
        let mut shards: Vec<ShardView> = Vec::with_capacity(order.len());
        for group in order.chunks(width) {
            shards.extend(match &census {
                Ok(_) => self.shard_records(group, &entries, (&live, &lost), sources),
                Err(source) => {
                    let unread = |&shard: &Shard| ShardView {
                        shard,
                        owner: None,
                        records: Err(*source),
                    };
                    group.iter().map(unread).collect()
                }
            });
        }
        let read = |shard: &ShardView| shard.records.is_ok() && page_error(shard).is_none();
        let mut unread = shards.iter().skip(1).filter(|shard| !read(shard));
        self.read_from = unread.next().map(|shard| shard.shard);
        shards.rotate_right(first);
        let store = census.is_ok() && shards.iter().all(read);
        let answered = |shard: &ShardView| {
            let records = &shard.records;
            let answer =
                |error: &StoreError| matches!(error, StoreError::Codec(_) | StoreError::Absent);
            match records {
                Ok(_) => page_error(shard).is_none_or(|error| answer(&error)),
                Err(Source::Store(error)) => answer(error),
                Err(_) => false,
            }
        };
        let answered = census.is_ok() && shards.iter().all(answered);
        let viewed =
            (census.as_ref()).is_ok_and(|census| shards.iter().all(|shard| !shard.unread(census)));
        let countable = store && volumes.is_ok();
        let (looked_up, unnamed, unjudged) =
            self.judge(&mut shards, (viewed, countable), tick, !advanced, sources);
        let unnamed = unnamed.filter(|_| store && volumes.is_ok());
        let counted = unnamed.is_some() || volumes.is_err();
        let complete = Completeness {
            reports: unanswered.is_empty(),
            instances,
            volumes: volumes.is_ok(),
            store: store && looked_up && counted,
        };
        let zone = ZoneView {
            directory,
            hosts,
            terminated,
            late_instances,
            late_volumes,
            volumes,
            sighted,
            census,
            shards,
            unnamed,
            unjudged,
            proved: BTreeMap::new(),
            disks: DiskRecords::new(),
            dropped: BTreeSet::new(),
            named: std::mem::take(&mut self.named),
        };
        Observation {
            id,
            complete,
            answered: answered && looked_up,
            zone: Ok(zone),
            dropped: refused.len(),
            refused,
            absent,
            undecoded: std::mem::take(&mut self.undecoded),
        }
    }

    pub fn resent(&self) -> u32 {
        RESENDS_A_TICK.saturating_sub(self.resends)
    }

    /// Reports `ended_us` to the listing memories when `id` identifies the loop's latest observation.
    /// `ended` ignores every `ended_us` after the first one it accepts for that observation.
    pub fn ended(&mut self, id: &ObservationId, ended_us: u64) {
        let latest = self.latest.as_ref();
        if latest.is_some_and(|latest| Arc::ptr_eq(&latest.0, &id.0)) && self.ended_us.is_none() {
            self.ended_us = Some(ended_us);
            self.instances.ended(self.ticks, ended_us);
            self.volumes.ended(self.ticks, ended_us);
        }
    }

    fn admit(
        &mut self,
        directory: Result<Directory<ReconcilerProjection>, Unreachable>,
    ) -> Result<Directory<ReconcilerProjection>, Source> {
        let next = directory.map_err(|Unreachable| Source::Directory)?;
        if next.zone() != self.bounds.config().zone {
            return Err(Source::Directory);
        }
        if let Some(held) = &self.directory {
            if next.follows(held).map_err(Source::Succession)? == Follows::Repeats {
                return Ok(next);
            }
            for host in next.rekeyed(held) {
                self.reports.forget(host);
                self.forget_runs(host);
                self.tags.remove(&host);
                self.refused.remove(&host);
                self.telemetry.forget(host);
            }
        }
        self.swept = None;
        self.directory = Some(next.clone());
        Ok(next)
    }

    fn intake(
        &mut self,
        directory: &Directory<ReconcilerProjection>,
        sources: &mut impl ReportSource,
        now_us: u64,
    ) -> Intake {
        let keys = directory.keys();
        let zone: Vec<Host> = directory.zone_hosts().map(|entry| entry.host).collect();
        self.telemetry.track(&zone);
        let mut answers = sources.latest(&zone).into_iter();
        let (mut unanswered, mut refused) = (BTreeSet::new(), Vec::new());
        let mut absent = Vec::new();
        let mut read = BTreeSet::new();
        for entry in directory.zone_hosts() {
            let host = entry.host;
            let standing = self.refused.remove(&host);
            let bytes = match answers.next().unwrap_or(Err(Unreachable)) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    if self.reports.latest(host).is_some() {
                        absent.push(host);
                    }
                    self.reports.answered(host, now_us);
                    self.reports.unmeasured(host);
                    continue;
                }
                Err(Unreachable) => {
                    unanswered.insert(host);
                    continue;
                }
            };
            let own = |writer: Host| keys.report(writer).filter(|_| writer == host);
            let tag = tag(&bytes);
            match self.reader.accept_boot(&bytes, own) {
                Ok((report, admission)) => {
                    if let Some(tag) = tag {
                        self.tags.insert(host, tag);
                    }
                    self.telemetry.forget(host);
                    self.reports.accepted(report, admission, now_us);
                    if self.reports.holds_last(host) {
                        read.insert(host);
                    }
                }
                Err(ReportError::Duplicate) if self.tags.get(&host).copied() == tag => {
                    self.telemetry.forget(host);
                    self.reports.answered(host, now_us);
                    if self.reports.holds_last(host) {
                        read.insert(host);
                    }
                }
                Err(ReportError::Duplicate) => {
                    refused.push((host, ReportError::Duplicate));
                    self.reports.refused(host, now_us);
                    if tag.is_none() || standing != tag {
                        unanswered.insert(host);
                    }
                    if let Some(tag) = tag {
                        self.refused.insert(host, tag);
                    }
                }
                Err(error) => {
                    self.telemetry.refused(host, &bytes, error);
                    refused.push((host, error));
                    self.reports.refused(host, now_us);
                    self.reports.unmeasured(host);
                }
            }
        }
        for &host in &unanswered {
            self.reports.unanswered(host, now_us);
        }
        (unanswered, refused, absent, read)
    }

    fn verdicts(
        &self,
        directory: &Directory<ReconcilerProjection>,
        (unanswered, read): (&BTreeSet<Host>, &BTreeSet<Host>),
        tick: u64,
        now_us: u64,
    ) -> Vec<HostView> {
        let rule = HostRule::of(&self.bounds);
        let view = |entry: &HostEntry| {
            let host = entry.host;
            let silence = self.reports.silence(host, now_us);
            let answered_us = self.reports.answered_us(host, now_us);
            let instance = self.instances.evidence(host, tick);
            HostView {
                entry: *entry,
                verdict: tick_evidence(&rule, entry.state, silence, answered_us, instance),
                answered: !unanswered.contains(&host),
                read: read.contains(&host),
                report: self.reports.latest(host).cloned(),
                advanced_us: (silence.advanced).then(|| now_us.saturating_sub(silence.silent_us)),
                preceded_us: self.reports.preceded_us(host),
                unhealthy: self.reports.unhealthy(host),
                down: answers_no_probe(&rule, silence, answered_us, instance),
                held_us: silence.silent_us,
                gap_us: self.reports.gap_us(host),
                over_us: self.reports.over_us(host),
                stated: (self.reports).stated(host, now_us, self.bounds.fresh_us()),
                last_stated: (self.reports.last_stated(host))
                    .filter(|_| entry.state != DirectoryState::Retired),
            }
        };
        directory.zone_hosts().map(view).collect()
    }

    /// Census and keyed reads share the tick's remaining resend count and a resend time budget of `tick_us / 2`
    /// microseconds.
    fn resending<T>(
        &mut self,
        sources: &mut impl VolumeSource,
        read: impl FnOnce(&mut Reconciler<S, L>, &mut Resends<'_>) -> T,
    ) -> T {
        let mut clock = || sources.spent_us();
        let spent = (self.resent_us, self.bounds.config().tick_us);
        let mut resends = Resends::timed(self.resends, spent, &mut clock).over(&mut self.relost);
        let read = read(&mut self.reconciler, &mut resends);
        (self.resends, self.resent_us) = (resends.left(), resends.took_us());
        read
    }

    fn census(
        &mut self,
        zone: crate::failover::standbys::Zone,
        sources: &mut impl VolumeSource,
    ) -> Result<Read<Census>, StoreError> {
        self.resending(sources, |reconciler, resends| {
            reconciler.read_census_resent(zone, resends)
        })
    }

    pub(super) fn read<R: Tracked>(
        &mut self,
        key: Key,
        sources: &mut impl VolumeSource,
    ) -> Result<Read<R>, StoreError> {
        self.resending(sources, |reconciler, resends| {
            reconciler.read_resent(key, resends)
        })
    }

    pub(super) fn read_all<R: Tracked>(
        &mut self,
        keys: &[Key],
        bytes: usize,
        sources: &mut impl VolumeSource,
    ) -> Vec<Result<Read<R>, StoreError>> {
        let mut read = self.resending(sources, |reconciler, resends| {
            reconciler.read_all_resent(keys, bytes, resends)
        });
        read.resize_with(keys.len(), || Err(StoreError::Unavailable));
        read
    }

    fn shard_records(
        &mut self,
        group: &[Shard],
        entries: &BTreeMap<Shard, Vec<(Host, &VolumeEntry)>>,
        (live, lost): (&BTreeSet<Host>, &BTreeSet<Host>),
        sources: &mut impl VolumeSource,
    ) -> Vec<ShardView> {
        let keys: Vec<Key> = group.iter().map(|&shard| Key::Shard(shard)).collect();
        let records = self.read_all::<ShardRecord>(&keys, SINGLE_REACH_LEN, sources);
        let records: Vec<Result<Option<ShardRecord>, Source>> =
            records.into_iter().map(present).collect();
        let owner =
            |read: &Result<Option<ShardRecord>, Source>| Some(read.as_ref().ok()?.as_ref()?.owner);
        let owners: Vec<Option<Host>> = records.iter().map(owner).collect();
        let read = || (records.iter()).filter_map(|read| read.as_ref().ok()?.as_ref());
        for record in read() {
            self.named.insert(record.active);
            self.named.extend(record.spare.map(|(spare, _)| spare));
        }
        let keys: Vec<Key> = read().map(|record| Key::Volume(record.active)).collect();
        let actives = self.read_all::<VolumeRecord>(&keys, VOLUME_MAX, sources);
        let actives: Vec<Result<VolumeRecord, Source>> = (actives.into_iter())
            .map(|read| read.map(Read::into_value).map_err(Source::Store))
            .collect();
        let keys: Vec<Key> = (read().zip(&actives))
            .filter(|(_, active)| active.is_ok())
            .filter_map(|(record, _)| Some(Key::Volume(record.spare?.0)))
            .collect();
        let spares = self.read_all::<VolumeRecord>(&keys, VOLUME_MAX, sources);
        let unanswered = Source::Store(StoreError::Unavailable);
        let (mut actives, mut spares) = (actives.into_iter(), spares.into_iter());
        let mut held: Vec<Result<Option<ShardRecords>, Source>> = (records.into_iter().zip(group))
            .map(|(record, shard)| {
                let Some(record) = record? else {
                    return Ok(None);
                };
                let active = actives.next().unwrap_or(Err(unanswered))?;
                self.owe_mark(&record, &active);
                let spare = match record.spare {
                    Some(_) => {
                        let read = spares.next().ok_or(unanswered)?;
                        Some(read.map(Read::into_value).map_err(Source::Store)?)
                    }
                    None => None,
                };
                let reported = entries.get(shard).map_or(&[][..], Vec::as_slice);
                Ok(Some(self.reported(record, (active, spare), reported, live)))
            })
            .collect();

        let asks: Vec<usize> = (0..held.len())
            .filter(|&at| matches!(held[at], Ok(Some(_))))
            .collect();
        let keys: Vec<Key> = (asks.iter().map(|&at| Key::Replacement(group[at]))).collect();
        let receipts = self.read_all::<Receipt>(&keys, RECEIPT_CAUSE_LEN, sources);
        answer(&mut held, &asks, receipts, |records, receipt| {
            match receipt {
                Ok(read) => {
                    records.receipt_version = Some(read.version());
                    records.receipt = Some(read.into_value());
                }
                Err(StoreError::Absent) => {}
                Err(error) => return Err(error),
            }
            Ok(())
        });

        let pending = |held: &Result<Option<ShardRecords>, Source>| {
            let records = held.as_ref().ok()?.as_ref()?;
            let record = &records.record;
            let named = |id: &VolumeId| {
                *id == record.active || record.spare.is_some_and(|(spare, _)| spare == *id)
            };
            created(record, records.receipt.as_ref()).filter(|id| !named(id))
        };
        let created: Vec<(usize, VolumeId)> = (held.iter().enumerate())
            .filter_map(|(at, held)| Some((at, pending(held)?)))
            .collect();
        let (asks, keys): (Vec<usize>, Vec<Key>) = (created.into_iter())
            .map(|(at, volume)| (at, Key::Volume(volume)))
            .unzip();
        let replacements = self.read_all::<VolumeRecord>(&keys, VOLUME_MAX, sources);
        answer(&mut held, &asks, replacements, |records, replacement| {
            records.replacement = Some(replacement?.into_value());
            Ok(())
        });

        let exits = |held: &Result<Option<ShardRecords>, Source>| {
            let Ok(Some(records)) = held else {
                return false;
            };
            let receipt = records.receipt.as_ref();
            exit_read(
                &self.bounds,
                (&records.record, &records.active),
                receipt,
                lost,
            )
        };
        let asks: Vec<usize> = (0..held.len()).filter(|&at| exits(&held[at])).collect();
        let keys: Vec<Key> = (asks.iter().map(|&at| Key::Page(group[at], 0))).collect();
        let pages = self.read_all::<CoveragePage>(&keys, ITEM_LIMIT, sources);
        answer(&mut held, &asks, pages, |records, page| {
            records.page_zero = Some(match page {
                Ok(page) => Ok(PageZero::judge(page.value(), &records.record)),
                Err(
                    error @ (StoreError::Unavailable
                    | StoreError::Unknown
                    | StoreError::Codec(_)
                    | StoreError::Absent),
                ) => Err(error),
                Err(error) => return Err(error),
            });
            Ok(())
        });
        let views = group.iter().zip(owners).zip(held);
        views
            .map(|((&shard, owner), records)| ShardView {
                shard,
                owner,
                records,
            })
            .collect()
    }

    fn reported(
        &self,
        record: ShardRecord,
        (active, spare): (VolumeRecord, Option<VolumeRecord>),
        held: &[(Host, &VolumeEntry)],
        live: &BTreeSet<Host>,
    ) -> ShardRecords {
        let tenure = (record.attempts.checked_mul(2))
            .filter(|&epoch| epoch > 0)
            .and_then(ActivatedEpoch::new)
            .map(|epoch| (record.generation, epoch));
        let unsent = (held.iter()).any(|(host, entry)| {
            *host == record.owner
                && entry.volume == record.active
                && entry.held_unsent()
                && at_read(&record, entry, true)
        });
        let entries = (held.iter())
            .filter(|(_, entry)| tenure.is_some() && entry.tenure == tenure)
            .filter(|(_, entry)| entry.volume == record.active)
            .filter(|(_, entry)| !entry.held_restart() && !entry.held_unsent())
            .filter(|(_, entry)| !entry.waiting_takeover())
            .map(|&(host, entry)| (host, *entry))
            .collect();
        let held = held_restart(&record, held, live);
        let kept = self.reports.unformatted(record.owner);
        let unformatted =
            live.contains(&record.owner) && kept.contains(&(record.shard, record.active));
        let judgement = VolumeJudgement {
            health: None,
            others: 0,
            complete: false,
            streak: 0,
            confirmed: false,
        };
        ShardRecords {
            record,
            active,
            spare,
            receipt: None,
            receipt_version: None,
            replacement: None,
            page_zero: None,
            entries,
            held,
            unsent,
            unformatted,
            judgement,
        }
    }

    /// Sets `ShardRecords::judgement` for each read shard. The first return value is `true` when every volume-record
    /// lookup and every issuer receipt reread of [`Self::look_up`] read on this call, a call that skips
    /// [`Self::look_up`] included. The second is the count of unnamed volumes ([`ZoneView::unnamed`]), `None` when a
    /// shard went unread or a record read of [`Self::look_up`] or [`Self::count_unnamed`] failed. The count of other
    /// impaired volumes covers every cache volume of the tick's listing that reads impaired or lost
    /// (CORRELATED-HOLD): the volumes the read records name active, spare or as a later-generation receipt's created
    /// replacement, and the volumes [`Self::look_up`] finds.
    ///
    /// [`Self::look_up`] runs only on a call where a read shard's active volume has an error run on the tick
    /// (`VolumeMemory::erring`), or a read `Shared` shard holds a receipt of a later generation: the calls whose
    /// judgements can reach a loss decision or a replacement step. A call that skips it judges every shard incomplete,
    /// which gives each shard's run no credit for its tick, so a run of complete views counts only calls whose count
    /// covered the unnamed volumes; such a call whose volume listing, census and shard reads all succeeded
    /// (`countable`) obtains the status's count from [`Self::count_unnamed`]. The plan reads nothing that count
    /// produces, so a count read the store leaves unanswered leaves the first return value `true` and the count `None`;
    /// `ZoneLoop::observe` clears [`Completeness::store`] for it and leaves [`Observation::answered`] set. When an
    /// earlier call has the same numbered tick, `repeat` is true; a shard with no run then starts from an unjudged run
    /// of that tick.
    fn judge(
        &mut self,
        shards: &mut [ShardView],
        (viewed, countable): (bool, bool),
        tick: u64,
        repeat: bool,
        sources: &mut impl VolumeSource,
    ) -> (bool, Option<u32>, u32) {
        let mut runs: BTreeMap<Shard, ViewRun> = (shards.iter())
            .filter(|shard| !matches!(shard.records, Ok(Some(_))))
            .map(|shard| (shard.shard, ViewRun::unjudged(tick)))
            .collect();
        self.remember_issuers(shards);
        let read = || (shards.iter()).filter_map(|shard| shard.records.as_ref().ok()?.as_ref());
        let needed = read().any(|records| {
            let record = &records.record;
            self.volumes.erring(record.active, tick)
                || (record.reach == Reach::Attached
                    && self.volumes.error_views(record.active, tick) > Some(0))
                || (record.reach == Reach::Shared
                    && created_generation(record, records.receipt.as_ref()))
                || records.page() == Some(PageZero::Unfenced)
        });
        let (lookup, unnamed) = match needed {
            true => {
                let listed: BTreeSet<Shard> = shards.iter().map(|shard| shard.shard).collect();
                let lookup = self.look_up(read(), &listed, tick, sources);
                let unnamed = lookup.read.then_some(lookup.unnamed);
                (lookup, unnamed)
            }
            false => {
                let unnamed = countable
                    .then(|| self.count_unnamed(read(), tick, sources))
                    .flatten();
                let listed = |volume| self.volumes.listed(volume, tick);
                (Lookup::skipped(read(), listed), unnamed)
            }
        };
        let answered = lookup.read;
        let mut read: Vec<&mut ShardRecords> = (shards.iter_mut())
            .filter_map(|shard| shard.records.as_mut().ok()?.as_mut())
            .collect();
        let subjects: Vec<(VolumeId, BTreeSet<VolumeId>)> = (read.iter())
            .map(|records| {
                let record = &records.record;
                let repair = created(record, records.receipt.as_ref());
                let owned =
                    (lookup.owned.get(&record.shard)).filter(|_| record.reach != Reach::Shared);
                let own = [Some(record.active), repair, lookup.unrecorded(records)];
                let own = own.into_iter().flatten();
                let own = own.chain(owned.into_iter().flatten().copied());
                (record.active, own.collect())
            })
            .collect();
        let judged = self.volumes.judge_each(&subjects, &lookup.named, tick);
        let actives: BTreeSet<VolumeId> = subjects.iter().map(|(active, _)| *active).collect();
        let unjudged = (self.volumes.unjudged(&lookup.named, tick))
            .filter(|volume| !actives.contains(volume))
            .count();
        let unjudged = u32::try_from(unjudged).unwrap_or(u32::MAX);
        let run_length = loss_run(self.bounds.config().loss_ticks);
        for (records, judged) in read.iter_mut().zip(judged) {
            let record = &records.record;
            let complete = judged.complete && viewed && needed && !lookup.unknown(records);
            let lost = judged.health == Some(Health::Lost);
            let prior = (self.runs.get(&record.shard).copied())
                .or_else(|| repeat.then(|| ViewRun::unjudged(tick)));
            let run = ViewRun::next(prior, record.active, tick, complete, lost, run_length);
            runs.insert(record.shard, run);
            records.judgement = VolumeJudgement {
                complete,
                streak: run.views,
                confirmed: run.confirmed,
                ..judged
            };
        }
        self.runs = runs;
        (answered, unnamed, unjudged)
    }

    /// Counts [`ZoneView::unnamed`] when the caller skips [`Self::look_up`]. It skips record reads for
    /// volumes named by previously read records or listed in `uncounted`. Each other listed volume with impaired or
    /// lost status costs one record read, in ascending volume order. A volume whose lookup returns a retired record
    /// joins `uncounted`, which keeps it while the listing shows it unavailable: a retired record stays retired
    /// (RETIRED-IS-FINAL in `failover::reconcile`), so a retired displaced volume costs one read per stay in the
    /// listing. A volume with no record is read on every call, since `Reconciler::provision` can write its record
    /// later. A record the store answers with bytes that do not decode (`StoreError::Codec`) counts as read and
    /// counts nothing, as in [`Self::look_up`], and is read on every call. The method returns `None` if the store
    /// leaves a read unanswered.
    fn count_unnamed<'r>(
        &mut self,
        read: impl Iterator<Item = &'r ShardRecords>,
        tick: u64,
        sources: &mut impl VolumeSource,
    ) -> Option<u32> {
        let (named, settled) = Lookup::named(read, |volume| self.volumes.listed(volume, tick));
        let unavailable: BTreeSet<VolumeId> = self.volumes.unavailable(tick).collect();
        let known = |volume: &VolumeId| named.contains(volume) || settled.contains(volume);
        let asked: Vec<VolumeId> = (unavailable.into_iter())
            .filter(|volume| !known(volume) && !self.uncounted.contains(volume))
            .filter(|&volume| self.unsound(volume, tick))
            .collect();
        let keys: Vec<Key> = asked.iter().map(|&volume| Key::Volume(volume)).collect();
        let read = self.read_all::<VolumeRecord>(&keys, VOLUME_MAX, sources);
        let mut count = Some(0u32);
        for (volume, read) in asked.into_iter().zip(read) {
            match present(read) {
                Ok(Some(record)) if live(&record) => count = count.map(|n| n.saturating_add(1)),
                Ok(Some(_)) => {
                    self.uncounted.insert(volume);
                }
                Ok(None) => {}
                Err(Source::Store(StoreError::Codec(error))) => {
                    self.undecoded.push((Key::Volume(volume), error));
                }
                Err(_) => count = None,
            }
        }
        count
    }

    /// Whether tick `tick`'s listing reads `volume` impaired or lost.
    fn unsound(&self, volume: VolumeId, tick: u64) -> bool {
        let health = self.volumes.health(volume, tick);
        matches!(health, Some(Health::Impaired | Health::Lost))
    }

    /// After a shard read, `issuers` holds the shard exactly when its record states `Reach::Shared` and its receipt
    /// reads `Open` or `Issued`. A shard the call did not read keeps its prior membership.
    fn remember_issuers(&mut self, shards: &[ShardView]) {
        for shard in shards {
            let Ok(records) = &shard.records else {
                continue;
            };
            let receipt = records
                .as_ref()
                .filter(|records| records.record.reach == Reach::Shared)
                .and_then(|records| records.receipt.as_ref());
            match receipt.is_some_and(|receipt| issuable(receipt.phase)) {
                true => self.issuers.insert(shard.shard),
                false => self.issuers.remove(&shard.shard),
            };
        }
    }

    /// Reads the record of each volume of the tick's listing whose health reads impaired, lost or unvalued and that
    /// no read record names, ascending, one read each; a failed read does not stop the later ones. A volume whose
    /// record reads short of retired joins the named volumes, so a looked-up volume with no status value leaves every
    /// judgement incomplete. A volume a read record shows retired, or whose own record reads retired, counts nothing.
    /// A volume the store holds no record of counts as another workload's volume, except while a receipt reads
    /// `Issued`: its create may have made that volume before writing its record, so the volume's membership is
    /// unknown ([`Lookup::unknown`]) for every shard but the issuer of a later-generation receipt, until the receipt
    /// leaves `Issued`. The receipts are those of the call's read `Shared` shards and, by one read each, those of the
    /// shards in `issuers` outside `listed`, the call's directory shards. A listed shard whose own read failed keeps its
    /// membership and costs no read here. A delisted shard stays in `issuers` while its receipt reads `Open` or
    /// `Issued`. A failed read clears `read` and leaves every shard's membership unknown.
    /// A read the store answered with bytes that do not decode (`StoreError::Codec`) leaves every shard's membership
    /// unknown as well and keeps `read`: the store source of the tick is complete, so the loop's warm-up does not
    /// wait for a record that never decodes, and a receipt that does not decode keeps its shard in `issuers`. A
    /// volume whose record does not decode stays out of the named volumes, as after a failed read, so it counts
    /// nothing beside a loss.
    fn look_up<'r>(
        &mut self,
        read: impl Iterator<Item = &'r ShardRecords> + Clone,
        listed: &BTreeSet<Shard>,
        tick: u64,
        sources: &mut impl VolumeSource,
    ) -> Lookup {
        let issuing = |records: &&ShardRecords| {
            records.record.reach == Reach::Shared
                && (records.receipt.as_ref()).is_some_and(|receipt| receipt.phase == Phase::Issued)
        };
        let mut issuers: BTreeSet<Shard> = (read.clone().filter(issuing))
            .map(|records| records.record.shard)
            .collect();
        let (mut named, settled) = Lookup::named(read, |volume| self.volumes.listed(volume, tick));
        let unnamed: Vec<VolumeId> = (self.volumes.unavailable(tick))
            .filter(|volume| !named.contains(volume) && !settled.contains(volume))
            .filter(|volume| !self.uncounted.contains(volume))
            .collect();
        let (mut recordless, mut undecoded, mut answered) = (false, false, true);
        let mut owned: BTreeMap<Shard, BTreeSet<VolumeId>> = BTreeMap::new();
        let mut provisioning = Vec::new();
        let mut orphans = 0u32;
        let unseen: Vec<Shard> = self.issuers.difference(listed).copied().collect();
        for shard in unseen {
            match present(self.read::<Receipt>(Key::Replacement(shard), sources)) {
                Ok(Some(receipt)) if receipt.phase == Phase::Issued => {
                    issuers.insert(shard);
                }
                Ok(Some(receipt)) if issuable(receipt.phase) => {}
                Ok(_) => {
                    self.issuers.remove(&shard);
                }
                Err(Source::Store(StoreError::Codec(error))) => {
                    undecoded = true;
                    self.undecoded.push((Key::Replacement(shard), error));
                }
                Err(_) => answered = false,
            }
        }
        let keys: Vec<Key> = unnamed.iter().map(|&volume| Key::Volume(volume)).collect();
        let read = self.read_all::<VolumeRecord>(&keys, VOLUME_MAX, sources);
        for (volume, read) in unnamed.into_iter().zip(read) {
            match present(read) {
                Ok(Some(record)) if live(&record) => {
                    named.insert(volume);
                    if let Some(shard) = record.shard {
                        owned.entry(shard).or_default().insert(volume);
                    }
                    orphans = orphans.saturating_add(u32::from(self.unsound(volume, tick)));
                    let creator = record
                        .shard
                        .filter(|_| record.state == VolumeState::Provisioning);
                    provisioning.extend(creator.map(|shard| (shard, volume)));
                }
                Ok(Some(_)) => {
                    self.uncounted.insert(volume);
                }
                Ok(None) => recordless = true,
                Err(Source::Store(StoreError::Codec(error))) => {
                    undecoded = true;
                    self.undecoded.push((Key::Volume(volume), error));
                }
                Err(_) => answered = false,
            }
        }
        Lookup {
            named,
            owned,
            unnamed: orphans,
            recordless,
            undecoded,
            issuers,
            provisioning,
            read: answered,
        }
    }

    /// `due` returns `None` when `view.volumes` is `Err`.
    ///
    /// A listed layout or an earlier unread result makes a volume a candidate for `due`.
    pub(super) fn due(&self, view: &ZoneView) -> Option<BTreeSet<VolumeId>> {
        let listed = view.volumes.as_ref().ok()?;
        let read = (view.shards.iter()).filter_map(|shard| shard.records.as_ref().ok()?.as_ref());
        let (named, retired) = Lookup::named(read, |_| true);
        let tagged = (listed.iter())
            .filter(|row| row.layout.is_some())
            .map(|row| row.volume);
        let kept = &self.survey.retired;
        let due = tagged
            .chain(self.survey.unread.iter().copied())
            .filter(|volume| !named.contains(volume) && !retired.contains(volume))
            .filter(|volume| !kept.contains(volume));
        Some(due.collect())
    }

    pub(super) fn omitted(
        &mut self,
        view: &ZoneView,
        due: &BTreeSet<VolumeId>,
        sources: &mut impl VolumeSource,
    ) -> Pass {
        let mut pass = Pass {
            omitted: Vec::new(),
            named: Vec::new(),
            unread: BTreeSet::new(),
            retired: BTreeSet::new(),
        };
        let keys: Vec<Key> = due.iter().map(|&volume| Key::Volume(volume)).collect();
        let read = self.read_all::<VolumeRecord>(&keys, VOLUME_MAX, sources);
        for (&volume, read) in due.iter().zip(read) {
            let held = present(read);
            if matches!(&held, Ok(Some(record)) if !live(record)) {
                pass.retired.insert(volume);
            }
            let selected = held.map(|held| held.and_then(|held| held.shard.zip(debtor(&held))));
            match selected {
                Ok(Some((shard, host)))
                    if !self.surveyed(view, (shard, volume), &mut pass.omitted, sources) =>
                {
                    pass.named.push((volume, (shard, host)));
                }
                Ok(_) => {}
                Err(_) => {
                    pass.unread.insert(volume);
                }
            }
        }
        pass
    }

    /// Returns `true` when the pass accepts the shard survey for the volume that selected `shard`.
    ///
    /// For a listed shard, the pass accepts `Ok(None)` and rejects `Err(_)`. With `Ok(Some(read))`, the pass
    /// checks the shard's receipt against `read.record`. For an omitted shard, the pass reads the records on
    /// its first call for the shard and keeps `omitted` in ascending shard order.
    fn surveyed(
        &mut self,
        view: &ZoneView,
        (shard, volume): (Shard, VolumeId),
        omitted: &mut Vec<ShardView>,
        sources: &mut impl VolumeSource,
    ) -> bool {
        if let Ok(at) = view.shards.binary_search_by_key(&shard, |held| held.shard) {
            return match &view.shards[at].records {
                Ok(Some(read)) if read.record.reach != Reach::Shared => true,
                Ok(Some(read)) => {
                    let receipt = self.read::<Receipt>(Key::Replacement(shard), sources);
                    let receipt = present(receipt);
                    receipt.is_ok_and(|held| created(&read.record, held.as_ref()) != Some(volume))
                }
                Ok(None) => true,
                Err(_) => false,
            };
        }
        let at = omitted.binary_search_by_key(&shard, |held| held.shard);
        let at = at.unwrap_or_else(|at| {
            let none = BTreeSet::new();
            let read = self.shard_records(&[shard], &BTreeMap::new(), (&none, &none), sources);
            let unanswered = ShardView {
                shard,
                owner: None,
                records: Err(Source::Store(StoreError::Unavailable)),
            };
            omitted.insert(at, read.into_iter().next().unwrap_or(unanswered));
            at
        });
        omitted[at].records.is_ok()
    }
}

/// The result of one pass of the restart read (ATTACH-DEBT, Restart in `zone_loop::plan`).
pub(super) struct Pass {
    /// The records the pass read for shards the directory omits.
    pub(super) omitted: Vec<ShardView>,
    /// Each selected volume with its shard and host, where `ZoneLoop::surveyed` returns `false` for the shard
    /// and volume.
    pub(super) named: Vec<(VolumeId, (Shard, Host))>,
    /// The volumes whose record the pass failed to read or decode.
    pub(super) unread: BTreeSet<VolumeId>,
    pub(super) retired: BTreeSet<VolumeId>,
}

/// The host of `held`'s one attach event, where `reconcile::unused` admits the record under that host. The
/// volume's debt is set on this host where a shard's records start a debt (`recorded` in `zone_loop::plan`) and
/// where the restart pass names the volume (`Pass::named`); until then a debt of the loop's own attach record
/// write can stand on another host (ATTACH-DEBT in `zone_loop::plan`).
pub(super) fn debtor(held: &VolumeRecord) -> Option<Host> {
    let host = held.events.first()?.host;
    unused(held, host).then_some(host)
}
