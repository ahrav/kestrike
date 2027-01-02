//! [`ZoneLoop`] uses a `Reconciler` to observe one zone and act on it. It takes validated bounds ([`config`]) and the
//! zone's fleet directory ([`directory`]), reads evidence from its sources ([`sources`]) to form host and volume
//! verdicts ([`evidence`]), reads the zone's store records each tick ([`observe`]), plans the tick's steps
//! ([`plan`]), and carries them out through gated `Reconciler` steps ([`actuate`]), the replacement of a lost active
//! volume among them ([`replace`]). It reads a named standby whose host's reports show no waiting process as silent
//! (`silent`). The actuation feeds each step's reservation, attach, reclamation, decision and
//! create results and each `Reconciler` step error to the status's events. Each [`ZoneLoop::tick`] surveys
//! the zone ([`plan`]) and builds the tick's part of the reconciler status from the survey's rows and the records and
//! reports it read (`failover::report::status`).
//!
//! REPORTS-CONFER-NO-AUTHORITY: a verdict changes no record. A fresh report the loop accepted makes its host read as
//! live or in conflict on a tick with instance evidence for that host, and vetoes a host-lost verdict from silence.
//! `host_evidence` treats a report as fresh when `silence.advanced` is true and
//! `silence.silent_us <= rule.fresh_us`; a host's first report sets the baseline and leaves `advanced` false.
//! `DirectoryState::Retired` takes precedence over both `silence` and `instance`: `host_evidence` returns `Lost`.
//!
//! In `actuate`, `Lost` verdicts feed the census reservation and release, the survey's silent reading feeds the
//! reservation of a silent standby's successor (SILENT-STANDBY), and an accepted report supplies a candidate's
//! headroom and the era of its attach entry. Store records authorize every write that changes a shard's
//! owner, generation or attempt. In `replace`, the survey's volume judgement starts a replacement receipt, and the
//! flip names the host of the replacement's recorded attach event the shard's owner.
//!
//! Building the status part reads the survey through shared borrows and makes no store request.

use std::collections::BTreeMap;

use crate::failover::reconcile::Reconciler;
use crate::failover::records::{CodecError, Host};
use crate::failover::report::status::{
    Builder, Class, Clock, Memory as StatusMemory, PageReads, ZonePart,
};
use crate::failover::report::{Reader, TAG_LEN};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::directory::{Directory, ReconcilerProjection};
use crate::failover::zone_loop::evidence::{InstanceMemory, ReportMemory, ViewRun, VolumeMemory};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::sources::{
    InstanceSource, ReportSource, Unreachable, VolumeSource,
};
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Relost, Store, Tally, WatermarkLog};

pub mod actuate;
pub mod config;
pub mod deploy;
pub mod directory;
pub mod disks;
pub mod evidence;
#[cfg(kani)]
mod evidence_kani;
pub mod observe;
pub mod plan;
mod reclaim;
pub mod replace;
mod silent;
#[cfg(test)]
pub(crate) use silent::{UNCOUNTED, UNQUIET, UNWAITED, WAITS_US};
mod slot;
#[cfg(test)]
pub(crate) use slot::UNCOUNTED as MOVES_UNCOUNTED;
#[cfg(test)]
pub(crate) use slot::UNSHOWN;
pub mod sources;
pub mod status;
pub(crate) mod succession;
mod unserved;

/// `ZoneLoop` retains one zone's observations across ticks.
pub struct ZoneLoop<S, L> {
    reconciler: Reconciler<S, L>,
    bounds: ZoneBounds,
    /// The last directory snapshot an observation admitted.
    directory: Option<Directory<ReconcilerProjection>>,
    survey: plan::Memory,
    reader: Reader,
    /// The tag of the last report the reader accepted from each zone host since the host's report key last changed.
    tags: BTreeMap<Host, [u8; TAG_LEN]>,
    /// Each entry identifies a zone host whose latest report read returned an authenticated duplicate distinct from
    /// its last accepted report. The value is the duplicate's tag.
    refused: BTreeMap<Host, [u8; TAG_LEN]>,
    reports: ReportMemory,
    instances: InstanceMemory,
    volumes: VolumeMemory,
    /// Per directory shard of the last admitted call, its run of complete views (`VolumeJudgement::streak` and
    /// `VolumeJudgement::confirmed`). A call whose directory admission fails replaces each run by an unjudged run of
    /// its tick.
    runs: BTreeMap<Shard, ViewRun>,
    /// The shards whose replacement receipt this loop last read as `Open` or `Issued`. The loop retains a shard
    /// after the directory stops listing it. A read removes the shard if its receipt is `Created` or absent, or if
    /// the shard record is absent. While the shard's replacement receipt reads `Issued`, a listed volume with no
    /// record has unknown membership (`Lookup::unknown`).
    issuers: std::collections::BTreeSet<Shard>,
    /// The set tracks listed volumes whose last lookup returned a retired record. Each stays while every usable listing
    /// shows the volume as unavailable; a failed listing leaves the set as it stands. Counting unnamed volumes skips
    /// record reads for volumes in `uncounted`.
    uncounted: std::collections::BTreeSet<crate::failover::records::VolumeId>,
    /// `observe` increments `ticks` on each call, before it admits the directory, when `counted_us` is `None` or at
    /// least `tick_us.div_ceil(2)` microseconds before `now_us`, so two calls at one instant share a tick, a call
    /// whose admission fails included.
    ticks: u64,
    counted_us: Option<u64>,
    /// The calls of `observe`, each counted, also where two share a tick.
    surveys: u64,
    /// The shard the next call's shard reads start at while the directory lists it (READ-ROTATION in `observe`).
    /// `None` in a new loop and behind a call whose store reads read each shard behind its start.
    read_from: Option<Shard>,
    resends: u32,
    resent_us: u64,
    relost: Relost,
    observed_us: Option<u64>,
    /// `ended_us` holds the first end timestamp that `ZoneLoop::ended` accepts for the tick of the last `observe`
    /// call. The next `observe` call consumes the timestamp.
    ended_us: Option<u64>,
    latest: Option<observe::ObservationId>,
    /// The tick number of the last survey `actuate` admitted.
    actuated: u64,
    requests: actuate::Requests,
    clean: reclaim::Clean,
    doubts: reclaim::Doubts,
    confirmed: reclaim::Confirmed,
    retried: reclaim::Retried,
    /// The loop's last create of each shard's replacement, which spaces its creates.
    creates: replace::Creates,
    called: replace::Called,
    early: actuate::Early,
    unissued: replace::Unissued,
    hold_barred: replace::HoldBarred,
    last_bars: replace::LastBars,
    /// The volumes each shard's flips displaced, until their retirements settle.
    displaced: replace::Displaced,
    swept: Option<disks::Sweep>,
    omitted: BTreeMap<crate::failover::records::VolumeId, u64>,
    named: std::collections::BTreeSet<crate::failover::records::VolumeId>,
    bound: std::collections::BTreeSet<crate::failover::attachments::InstanceId>,
    barriers: std::collections::BTreeMap<Shard, usize>,
    unread_now: std::collections::BTreeSet<crate::failover::records::VolumeId>,
    undecoded: Vec<(Key, CodecError)>,
    /// The replacement volumes a listing mismatch rejected, until their retirements settle.
    rejected: replace::Rejected,
    /// The abandons this loop decided, from their write spend until their receipt writes land (ABANDON-OWED in
    /// [`replace`]).
    owed: replace::Owed,
    stages: replace::Stages,
    /// `sighted` records when a survey of the current run first found each live, unenrolled entry in a state that
    /// starts its stuck clock in `ZoneLoop::stuck`. A survey that reads the shard and finds the entry waiting for
    /// its first attach request under a listing that omits its instance ends the run, and one that finds it so
    /// under a listing that cannot tell leaves the sighting unjudged: the entry stays out of that survey's stuck
    /// set.
    sighted: actuate::Sighted,
    /// `displacing` records when a survey of the current run first observed each live, unenrolled entry on a census
    /// slot host that displaces a live named standby. A survey that reads the shard and finds the entry outside that
    /// state ends the run.
    displacing: actuate::Sightings,
    /// `attached` records when each live, unenrolled entry's instance first appears in its volume's attachment
    /// listing during the current run. A readable listing that omits the instance ends the run.
    attached: actuate::Sightings,
    detached: reclaim::Detached,
    detach_turns: reclaim::DetachTurns,
    fences: reclaim::Fences,
    unfenced: reclaim::Unfenced,
    abandoned: reclaim::Abandoned,
    attempts: reclaim::Attempts,
    deposing: reclaim::Deposing,
    nominated: reclaim::Nominated,
    tried: actuate::Tried,
    page_zero: PageReads,
    /// What the status builder keeps across ticks.
    telemetry: StatusMemory,
    /// The store client's tally when the loop took it, which the status's outcome counts start from.
    opened: Tally,
    deploy: Option<deploy::Deploy>,
    /// Whether [`ZoneLoop::open_deploy`] has refused an open `Unserved` (SERVED in [`deploy`]). A deploy controller
    /// then reached a loop whose configuration names none, and `ZoneLoop::moving` reads every host as under a move
    /// for the rest of the loop's life.
    unserved: bool,
    late: actuate::LateRun,
}

/// One tick's result: the survey, the tick's part of the reconciler status, and the class that part counted for each
/// row of the survey's status.
#[derive(Debug, Clone)]
pub struct Tick {
    pub survey: Survey,
    pub part: ZonePart,
    /// One class for each row of the survey's status, in the rows' order: the class the status builder counted for
    /// the row's shard into `part.classes` on this tick.
    pub classes: Vec<Class>,
    pub resent: u32,
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// An observation admits the loop's first directory snapshot of the bounds' zone.
    pub fn new(reconciler: Reconciler<S, L>, bounds: ZoneBounds) -> Self {
        let volumes = VolumeMemory::new(&bounds);
        let instances = InstanceMemory::new(&bounds);
        let opened = reconciler.store_state().1;
        Self {
            reconciler,
            bounds,
            directory: None,
            survey: plan::Memory::default(),
            reader: Reader::default(),
            tags: BTreeMap::new(),
            refused: BTreeMap::new(),
            reports: ReportMemory::default(),
            instances,
            ticks: 0,
            surveys: 0,
            counted_us: None,
            read_from: None,
            resends: observe::RESENDS_A_TICK,
            resent_us: 0,
            relost: Relost::default(),
            observed_us: None,
            ended_us: None,
            latest: None,
            volumes,
            runs: BTreeMap::new(),
            issuers: std::collections::BTreeSet::new(),
            uncounted: std::collections::BTreeSet::new(),
            actuated: 0,
            requests: actuate::Requests::new(),
            clean: reclaim::Clean::new(),
            doubts: reclaim::Doubts::default(),
            confirmed: reclaim::Confirmed::new(),
            retried: reclaim::Retried::new(),
            creates: replace::Creates::new(),
            called: replace::Called::new(),
            early: actuate::Early::default(),
            unissued: replace::Unissued::new(),
            hold_barred: replace::HoldBarred::new(),
            last_bars: replace::LastBars::new(),
            displaced: replace::Displaced::new(),
            swept: None,
            omitted: BTreeMap::new(),
            named: std::collections::BTreeSet::new(),
            bound: std::collections::BTreeSet::new(),
            barriers: std::collections::BTreeMap::new(),
            unread_now: std::collections::BTreeSet::new(),
            undecoded: Vec::new(),
            rejected: replace::Rejected::new(),
            owed: replace::Owed::new(),
            stages: replace::Stages::new(),
            sighted: actuate::Sighted::new(),
            displacing: actuate::Sightings::new(),
            attached: actuate::Sightings::new(),
            detached: reclaim::Detached::new(),
            detach_turns: reclaim::DetachTurns::new(),
            fences: reclaim::Fences::new(),
            unfenced: reclaim::Unfenced::new(),
            abandoned: reclaim::Abandoned::new(),
            attempts: reclaim::Attempts::new(),
            deposing: reclaim::Deposing::new(),
            nominated: reclaim::Nominated::new(),
            tried: actuate::Tried::new(),
            page_zero: PageReads::default(),
            telemetry: StatusMemory::default(),
            opened,
            deploy: None,
            unserved: false,
            late: actuate::LateRun::default(),
        }
    }

    /// Surveys the zone and builds the tick's status part from the survey's rows, the records and reports the
    /// survey read and the store client's alarm and outcomes, and keeps the class the builder counted for each row;
    /// the tick makes the survey's reads only.
    pub fn tick(
        &mut self,
        directory: Result<Directory<ReconcilerProjection>, Unreachable>,
        sources: &mut (impl ReportSource + InstanceSource + VolumeSource),
        now_us: u64,
    ) -> Tick {
        let survey = self.survey(directory, sources, now_us);
        let tick_us = self.bounds.config().tick_us;
        let spent_us = VolumeSource::spent_us(sources);
        (self.late).surveyed(survey.status().tick, spent_us, tick_us);
        let page_zero = std::mem::take(&mut self.page_zero);
        let (alarm, tally) = self.reconciler.store_state();
        let tally = tally.since(&self.opened);
        let zone = self.bounds.config().zone;
        let clock = Clock {
            now_us,
            fresh_us: self.bounds.fresh_us(),
            stuck_us: self.bounds.config().attach_stuck_us,
        };
        let view = survey.observation().zone.as_ref().ok();
        let reports = &self.reports;
        let hosts = view.into_iter().flat_map(|view| &view.hosts).map(|host| {
            let silence = reports.silence(host.entry.host, now_us);
            (
                host,
                !silence.advanced || silence.silent_us > clock.fresh_us,
            )
        });
        let mut builder = Builder::new(
            (zone, survey.status()),
            hosts,
            &mut self.telemetry,
            self.bounds.bounds(),
            (alarm, &tally),
            clock,
        );
        builder.errored(self.volumes.errored(self.ticks));
        builder.page_zero(page_zero);
        builder.attempts_max(self.bounds.config().create_attempts_max);
        let shards = view.map_or(&[][..], |view| &view.shards[..]);
        let reserved: std::collections::BTreeSet<_> = (survey.plan().steps.iter())
            .filter_map(|step| match step {
                Step::Reserve { shard, .. } => Some(*shard),
                _ => None,
            })
            .collect();
        let mut classes = Vec::with_capacity(survey.status().shards.len());
        for row in &survey.status().shards {
            let records = (shards
                .binary_search_by_key(&row.shard, |shard| shard.shard)
                .ok())
            .and_then(|at| shards[at].records.as_ref().ok()?.as_ref());
            classes.push(builder.shard(row, records, reserved.contains(&row.shard)));
        }
        let mut part = builder.finish();
        part.surveys_late = self.late.run();
        Tick {
            survey,
            part,
            classes,
            resent: self.resent(),
        }
    }
}

#[cfg(test)]
#[path = "../zone_loop_tests/mod.rs"]
pub(crate) mod tests;
