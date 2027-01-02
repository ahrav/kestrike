//! Dependency faults of the fleet world: a zone's control-plane outage and the store faults of one actor or of
//! all, each a window between its firing and its heal. [`DegradedLog`] holds each control-plane window's zone-double
//! requests ([`Plane`]), the store windows' per-actor counts (`faults::Window`) and each reconciler tick's requests
//! ([`Tick`]), and `oracles::degraded` judges each window three ways: the contract the fault keeps, the requests
//! its actors sent while it lasted and after its heal, and the fleet's recovery once it healed. A store window's
//! requests are bounded during the fault and in the first recovery window after the heal; a control-plane window's
//! listings are bounded during the outage, and its first recovery window is recorded to show that it closed. A
//! tick's request bound is its survey's reads and, for each step it logs, that step kind's row of the step table
//! ([`Tick::allowed`]), so the steps a tick logs have a second record: the outcomes its actuation returned, one row
//! each in the reconcilers' log (`ReconLog::outcomes`). `oracles::unplanned` compares the steps of the ticks of one
//! round and actor, each tick's followed by its alarm-only rows, in log order, with that round's and actor's rows:
//! an alarm-only row ([`Tick::refused`]) contributes zero requests to the tick's bound.
//! Before the windows, `oracles::degraded` judges the run's cell when its scenario is a restart, takeover or
//! successive cell (`restarting`, `successive`), and returns that cell's first failed rule. `hosts::expected` reads
//! each scenario's witnesses from the function of its judgment: `oracles::plane_witnesses`,
//! `store_outage_witnesses`, `store_latency_witnesses`, `enroll_outage_witnesses`, `serving_witnesses`,
//! `restart_witnesses`, `takeover_witnesses` and `successive_witnesses`.
//!
//! While a zone's control plane is down its zone double fails every instance, volume and attachment listing, and
//! the loops' attach, detach and create calls fail unknown before they reach the double. The store and the hosts'
//! reports stay up, so a standby the volume record already enrolls takes a lost shard over. The loop, which confirms
//! a host's loss from the instance listing, names `LossUnconfirmed` for the needs a loss leaves and repairs them
//! after the heal.
//!
//! A latency window charges each request of its actor rounds, and the fleet defers a reconciler's next tick by the
//! rounds its last tick was charged. The charge lands between ticks: the tick that sent the requests surveys and
//! actuates in one round, so the loop's own clock sees no slow reply. A host's charge defers nothing.
//!
//! A store window over the serving duties' actors faults every tenure's own store lane while the owners serve the
//! phase [`ServingLog`] records: GETs, a FILL and two held INVALIDATEs a shard. A latency charge on a duty actor
//! defers that tenure's next duty turn, while its owner still polls and serves; an unknown-reply window gives each
//! write of its actors a reply that does not say whether it committed. `oracles::degraded` judges the owners by their
//! contract, by the requests of the fault (one record view, one coverage read and one coverage write a view period,
//! which under latency bounds the coverage requests in total and by one of a kind a round), by one request a record
//! in the first recovery window of one view period, and by the release of the held INVALIDATEs after the heal.
//!
//! In the stuck-enrollment scenario a store outage of one host, the replacement standby the loop attaches, stops each
//! period of that host's enrollment wait at its first request. The attach stays live with no enrolled pair, the loop
//! ends it after `enroll_stuck_us`, requests the detach of the host's instance and plans the release of the entry.
//! `oracles::degraded` bounds the host's requests by the ticks of its outage.
//!
//! Invariant: an attach, detach or create reaches a zone double only while its control plane is up.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::records::{Host, VolumeId};
use crate::failover::retire::Target;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::observe::{ShardRecords, ZoneView};
use crate::failover::zone_loop::plan::{Step, Survey, takes_mark};
use crate::failover::zone_loop::tests::world::Event;
use crate::net::ownership::Shard;
use crate::storage::store::sim::{Counts, Sent};
use crate::storage::store::{Key, Store};

use super::faults::{Action, Close, Episode, RECOVERY_ROUNDS, Trigger, Window};
use super::{Fleet, Plant};

/// The rounds a dependency fault of a fault scenario lasts before its heal.
pub(crate) const FAULT_ROUNDS: u64 = 40;
/// The rounds the control-plane outage of the plane-outage scenario lasts. H0 crashes inside the outage, H3 takes
/// its first two shards over, and the fleet's host loop sweeps those two recoveries, which turns the fleet and
/// steps no episode: on root 1 the outage fires at round 33 and the sweeps end at round 120. The outage lasts past
/// them, so its heal runs in its scripted round and the run's tail, which counts from that round, covers the
/// ticks in which the zone's loop confirms the two losses again and repairs them.
pub(crate) const PLANE_ROUNDS: u64 = 100;
/// The rounds a latency window charges each request.
pub(crate) const LATENCY_ROUNDS: u64 = 3;
/// The extra census reads or listings a request-storm or heal-burst plant adds to each of its actor's turns.
pub(crate) const STORM: u64 = 2;

/// Census slots as shard and host.
pub(crate) type Slots = Vec<(u32, u64)>;

/// What a control-plane window reads at its firing and again when it closes: the takeovers that had returned a
/// session, the zone's census slots, each shard's owner, and the provider's call count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) taken: u32,
    pub(crate) census: Slots,
    pub(crate) owners: Vec<(u32, u64)>,
    pub(crate) creates: usize,
}

/// One control-plane outage of a zone, in rounds since the hosts started. `during` holds the zone double's requests
/// from the firing to the heal, or to the end of the run for an outage that never healed, and `first` those of the
/// [`RECOVERY_ROUNDS`] rounds from the heal, once they passed; `ticks` counts the loop ticks of the zone while the
/// plane was down, `refused` the attach, detach and create calls the outage failed, `enrolls` the host and the
/// volume of each enrollment check the driver counted, `checks` the host and the volume of each attachment listing
/// the zone double logged under a host's enrollment check over the same span as `during`, and `complete` whether
/// each tick's status read its instance and its volume listing complete. `at_close` is the reading at the heal, or
/// at the end of the run for an outage that never healed, and `None` while the plane is down and the run lasts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plane {
    pub(crate) zone: u16,
    pub(crate) fired: u64,
    pub(crate) healed: Option<u64>,
    pub(crate) during: Vec<Event>,
    pub(crate) first: Option<Vec<Event>>,
    pub(crate) ticks: u32,
    pub(crate) refused: u32,
    pub(crate) enrolls: Vec<(Host, VolumeId)>,
    pub(crate) checks: Vec<(Host, VolumeId)>,
    pub(crate) complete: Vec<(bool, bool)>,
    pub(crate) at_fire: Reading,
    pub(crate) at_close: Option<Reading>,
    /// `at_end` stays `None` during the run; the report records the zone's final reading.
    pub(crate) at_end: Option<Reading>,
    from: usize,
    to: Option<usize>,
}

/// The kind of a plan step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Reserve,
    RecordAttach,
    Attach,
    Designate,
    Release,
    End,
    Detach,
    ReleaseAttach,
    Replace,
}

impl Kind {
    pub(crate) fn of(step: &Step) -> Self {
        match step {
            Step::Reserve { .. } => Self::Reserve,
            Step::RecordAttach { .. } => Self::RecordAttach,
            Step::Attach { .. } => Self::Attach,
            Step::Designate { .. } => Self::Designate,
            Step::Release { .. } => Self::Release,
            Step::End { .. } => Self::End,
            Step::Detach { .. } => Self::Detach,
            Step::ReleaseAttach { .. } => Self::ReleaseAttach,
            Step::Replace { .. } => Self::Replace,
        }
    }

    /// Whether the step asks the control plane to change an attachment or the provider to create a volume.
    pub(crate) fn calls(self) -> bool {
        matches!(self, Self::Attach | Self::Detach | Self::Replace)
    }

    /// The reads and writes a step of this kind sends on its zone's census and on its shard's record, volume record,
    /// receipt and coverage page 0 when every request succeeds, each read and write one distinct operation of the
    /// step's `Reconciler` call: `Reserve` and `Release` read the census, the shard record and the volume record and
    /// write the census; `RecordAttach` reads the census for its slot, reads the volume record, the shard record and
    /// the page to find the owner ready, reads all three again and the receipt to record the attach, writes the volume record and
    /// the shard record before a final page read; `Attach` reads the shard record, the census and the volume record before its
    /// request; `Designate` reads the census for its slot, then the volume record, the shard record, the receipt, the census and
    /// the serving tenure, and writes the shard record; `End` reads and writes the shard record and the volume
    /// record; `Detach` reads the volume record for its witness, and [`Tick::unconfirmed`] adds the write-back that
    /// some of them make first; `ReleaseAttach` reads it for its witness and reads and writes it to record the entry
    /// gone, and [`Tick::reread`] adds the shard record's read that some of them make. `None` for `Replace`, whose effects this table does not hold. A release waits for two listings
    /// `detach_settle_us` apart, 21 rounds in a fleet run (`reconcile::zone_config`): a `ReleaseAttach` step sends
    /// none of its row on a tick where it waits for them and all of it on the tick where it runs.
    fn footprint(self) -> Option<[(u64, u64); 5]> {
        // In order: census, shard record, volume record, receipt, page 0.
        Some(match self {
            Self::Reserve | Self::Release => [(1, 1), (1, 0), (1, 0), (0, 0), (0, 0)],
            Self::RecordAttach => [(1, 0), (2, 1), (2, 1), (1, 0), (3, 0)],
            Self::Attach => [(1, 0), (1, 0), (1, 0), (0, 0), (0, 0)],
            Self::Designate => [(2, 0), (1, 1), (2, 0), (1, 0), (1, 0)],
            Self::End => [(0, 0), (1, 1), (1, 1), (0, 0), (0, 0)],
            Self::Detach => [(0, 0), (0, 0), (1, 0), (0, 0), (0, 0)],
            Self::ReleaseAttach => [(0, 0), (0, 0), (2, 1), (0, 0), (0, 0)],
            Self::Replace => return None,
        })
    }

    /// [`Tick::allowed`] uses this row, in the order of [`Kind::footprint`], for an `End`, `Detach` or
    /// `ReleaseAttach` whose host is the surveyed shard record's owner. Each step first reads the shard record and
    /// the volume record for its witness (`Reconciler::deposition`). The `End` then runs
    /// `Reconciler::end_deposed`. The `ReleaseAttach`
    /// then reads the shard record and reads and writes the volume record (`Reconciler::mark_deposed`).
    fn fence_footprint(self) -> Option<[(u64, u64); 5]> {
        Some(match self {
            Self::End => [(0, 0), (2, 1), (2, 1), (0, 0), (0, 0)],
            Self::Detach => [(0, 0), (1, 0), (1, 0), (0, 0), (0, 0)],
            Self::ReleaseAttach => [(0, 0), (2, 0), (2, 1), (0, 0), (0, 0)],
            _ => return None,
        })
    }
}

/// The ended entries whose shard record an incarnation of a loop wrote back behind their end, each as the shard, the
/// volume and the entry's number. The incarnation's own end of an entry that returned did so, whether or not the
/// record named the entry's host by then. An end refused for a host the record named standby did so where the store
/// acknowledged its second write-back, and not by its outcome alone, which also stands for a write a peer refused. An
/// acknowledged confirmation ahead of a detach, or at the opening of a release, did so for every entry its survey
/// shows ended or gone. A confirmation whose reply was lost leaves its entries out, so the loop writes it
/// again. A restarted loop knows of none, so its first detach of an entry writes the record back again (SHARD-BARRIER
/// in `failover::reconcile`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Confirmed(BTreeSet<(Shard, VolumeId, u32)>);

/// The requests a tick's own outcomes add to the rows of its steps: [`Tick::unconfirmed`], [`Tick::reread`] and
/// [`Tick::judged`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Owed {
    pub(crate) unconfirmed: Vec<(u32, bool)>,
    pub(crate) reread: Vec<u32>,
    pub(crate) judged: Vec<u32>,
}

impl Confirmed {
    /// Takes the loop's own `outcomes` of its actuation of `survey` and the `confirmations` it wrote inside it
    /// (`Effected::confirmations`), and returns each `Detach` of the plan, and each `ReleaseAttach` of the record's
    /// own standby, that found its entry's end unconfirmed: its shard and whether it wrote a confirmation. An outcome
    /// behind those of the plan's steps reports a step that did not run, and counts for nothing here. Beside them it
    /// returns the shard of each `ReleaseAttach`, a fence's mark left out, behind which fewer than two other hosts of
    /// the volume record stand open: `Reconciler::release_attach` reads the shard record there and nowhere else. A host
    /// stands open until its latest entry is gone or marked. The record is the surveyed one, with the releases, the
    /// marks and the attach records of the earlier steps in it. Where another loop writes the volume record between the
    /// survey and the release, this count can differ from the one the release makes.
    ///
    /// An unfenced `End` the store refused rereads the shard record for its host's role. Where that names the host
    /// standby it reads the volume record too, and over an ended entry it confirms the end as a detach does.
    ///
    /// The loop forgets, as it actuates a survey, each entry whose shard the survey omits, whose shard's active volume
    /// is another one, or whose volume record holds the entry no more.
    pub(crate) fn owed(
        &mut self,
        survey: &Survey,
        outcomes: &[crate::failover::zone_loop::actuate::Outcome],
        mut confirmations: Vec<(Shard, VolumeId, bool)>,
    ) -> Owed {
        use crate::failover::records::{EventKind, Host};
        use crate::failover::zone_loop::actuate::{Reason, Reclaim, Verdict};
        let mut owed = Owed::default();
        let Ok(view) = &survey.observation().zone else {
            return owed;
        };
        let listed = |shard: Shard| view.shards.iter().find(|held| held.shard == shard);
        let records = |shard: Shard| listed(shard)?.records.as_ref().ok()?.as_ref();
        let read = |shard: Shard| Some(&records(shard)?.active);
        (self.0).retain(|(shard, volume, seq)| match read(*shard) {
            Some(active) => active.volume == *volume && active.event(*seq).is_some(),
            None => listed(*shard).is_some(),
        });
        let mut stepped: Vec<(Shard, Host, bool)> = Vec::new();
        for outcome in &outcomes[..survey.plan().steps.len().min(outcomes.len())] {
            let shard = outcome.step.shard();
            let Some(active) = read(shard) else {
                continue;
            };
            let entry = |host| {
                let (seq, _) = active.latest_entry(host)?;
                Some((shard, active.volume, seq))
            };
            let own = |of: &(Shard, VolumeId, bool)| (of.0, of.1) == (shard, active.volume);
            let ended = || {
                let kinds = |kind| matches!(kind, EventKind::Ended | EventKind::Gone);
                let ended = active.events.iter().filter(move |event| kinds(event.kind));
                ended.map(|event| (shard, active.volume, event.seq))
            };
            let standby = records(shard).and_then(|held| held.record.standby);
            let confirming = match outcome.step {
                Step::Detach { host, .. } => Some(host),
                Step::ReleaseAttach { host, .. } => (standby == Some(host)).then_some(host),
                _ => None,
            };
            let confirming = confirming.and_then(entry);
            if confirming.is_some_and(|entry| !self.0.contains(&entry)) {
                let wrote = confirmations.iter().position(own);
                let wrote = wrote.map(|at| confirmations.remove(at));
                (owed.unconfirmed).push((shard.get(), wrote.is_some()));
                if let Some((.., true)) = wrote {
                    self.0.extend(ended());
                }
            }
            match outcome.step {
                Step::End { host, fenced, .. } => match outcome.reclaim {
                    Some(Reclaim::Ended | Reclaim::EndedNamed) => self.0.extend(entry(host)),
                    Some(Reclaim::RefusedStandby) => {
                        owed.reread.push(shard.get());
                        owed.judged.push(shard.get());
                        let wrote = confirmations.iter().position(own);
                        let wrote = wrote.map(|at| confirmations.remove(at));
                        let moved = Verdict::Wait(Reason::Moved);
                        let quiet = [moved, Verdict::Wait(Reason::Budget)];
                        if wrote.is_some() || !quiet.contains(&outcome.verdict) {
                            (owed.unconfirmed).push((shard.get(), wrote.is_some()));
                        }
                        if let Some((.., true)) = wrote {
                            self.0.extend(ended().chain(entry(host)));
                        }
                    }
                    _ if !fenced && outcome.verdict == Verdict::Wait(Reason::Moved) => {
                        owed.reread.push(shard.get());
                    }
                    _ => {}
                },
                Step::ReleaseAttach { host, .. }
                    if records(shard).is_some_and(|held| !takes_mark(held, host)) =>
                {
                    let hosts = active.events.iter().map(|event| event.host);
                    let mut open: BTreeSet<Host> =
                        hosts.filter(|&other| !active.fenced(other)).collect();
                    for &(_, other, opens) in stepped.iter().filter(|(of, ..)| *of == shard) {
                        match opens {
                            true => open.insert(other),
                            false => open.remove(&other),
                        };
                    }
                    open.remove(&host);
                    owed.reread.extend((open.len() < 2).then_some(shard.get()));
                }
                _ => {}
            }
            if outcome.verdict == Verdict::Advance {
                match outcome.step {
                    Step::ReleaseAttach { host, .. } => stepped.push((shard, host, false)),
                    Step::RecordAttach { host, .. } => stepped.push((shard, host, true)),
                    _ => {}
                }
            }
        }
        owed
    }
}

/// What a tick logs of the plan its survey made: the kind and shard of each of the plan's steps and, apart from
/// them, of each `End` the plan refused (`Plan::refused`), each list in the plan's order. `ZoneLoop::actuate`
/// returns one outcome for each step, in that order, and one for each refused `End` behind them.
/// `fenced` records the kind and shard of each `End`, `Detach` or `ReleaseAttach` whose host matches the surveyed
/// shard record's owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Logged {
    pub(crate) steps: Vec<(Kind, u32)>,
    pub(crate) refused: Vec<(Kind, u32)>,
    pub(crate) overdue: Vec<Step>,
    pub(crate) fenced: Vec<(Kind, u32)>,
    pub(crate) owed: Owed,
}

impl Logged {
    pub(crate) fn of(survey: &Survey) -> Self {
        let plan = survey.plan();
        let logged = |step: &Step| (Kind::of(step), step.shard().get());
        let view = survey.observation().zone.as_ref().ok();
        let held = |shard| {
            let held = view?.shards.iter().find(|held| held.shard == shard)?;
            held.records.as_ref().ok()?.as_ref()
        };
        let fenced = |step: &&Step| match **step {
            Step::End { fenced, .. } => fenced,
            Step::Detach { shard, host } | Step::ReleaseAttach { shard, host } => {
                held(shard).is_some_and(|held| takes_mark(held, host))
            }
            _ => false,
        };
        Self {
            steps: plan.steps.iter().map(logged).collect(),
            refused: (plan.unrun()).map(|(step, _)| logged(&step)).collect(),
            overdue: Vec::new(),
            fenced: plan.steps.iter().filter(fenced).map(logged).collect(),
            owed: Owed::default(),
        }
    }

    pub(crate) fn planned(&self) -> usize {
        self.steps.len() + self.refused.len()
    }
}

pub(crate) fn sent(outcome: &crate::failover::zone_loop::actuate::Outcome) -> bool {
    use crate::failover::zone_loop::actuate::Reclaim;
    let requests = [Reclaim::DetachRequested, Reclaim::DetachUnknown];
    outcome.reclaim.is_some_and(|made| requests.contains(&made))
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Deadlines {
    first_us: Option<u64>,
    ends: BTreeMap<Waited, (u64, bool)>,
    entries: BTreeMap<Waited, Option<u64>>,
}

type Waited = (Shard, Target, VolumeId, u32);

impl Deadlines {
    pub(crate) fn overdue(
        &mut self,
        survey: &Survey,
        rows: &[super::reconcile::Stepped],
        now_us: u64,
        (tick_us, fence_us, silent_us): (u64, u64, u64),
    ) -> Vec<Step> {
        use crate::failover::records::EventKind;
        use crate::failover::zone_loop::actuate::{Reason, Verdict};
        let floor = *self.first_us.get_or_insert(now_us) + tick_us;
        let start = now_us.max(floor);
        let late = |from: u64| now_us.saturating_sub(from.max(floor)) >= fence_us;
        for returned in self.entries.values_mut() {
            returned.get_or_insert(now_us);
        }
        let Ok(view) = &survey.observation().zone else {
            return Vec::new();
        };
        let read = |shard: Shard| {
            let held = view.shards.iter().find(|held| held.shard == shard)?;
            held.records.as_ref().ok()?.as_ref()
        };
        let lane = |step: &Step| match *step {
            Step::End { shard, host, .. }
            | Step::Detach { shard, host }
            | Step::ReleaseAttach { shard, host } => Some((shard, host)),
            _ => None,
        };
        let key = |held: &ShardRecords, seq: u32| {
            let record = &held.record;
            (record.shard, Target::of(record), record.active, seq)
        };
        let unknown = Verdict::Wait(Reason::Unknown);
        for row in rows {
            let detach = matches!(row.step, Step::Detach { .. });
            if !detach && !matches!(row.step, Step::ReleaseAttach { .. }) {
                continue;
            }
            let sent = detach && row.sent;
            let fenced = lane(&row.step).and_then(|(shard, host)| {
                let held = read(shard)?;
                let (seq, entry) = held.active.latest_entry(host)?;
                let ended = entry.kind == EventKind::Ended;
                ((sent && ended) || takes_mark(held, host)).then(|| key(held, seq))
            });
            if let Some(entry) = fenced {
                self.entries
                    .entry(entry)
                    .or_insert((!sent).then_some(start));
            }
        }
        let ran = |of: (Shard, Host)| rows.iter().filter(move |row| lane(&row.step) == Some(of));
        let mut waits = Vec::new();
        for held in view.shards.iter().filter_map(|held| read(held.shard)) {
            let ran = |host: Host| ran((held.record.shard, host)).next().is_some();
            for (step, host, seq) in waiting(view, held, silent_us, ran) {
                waits.push((step, (held.record.shard, host), key(held, seq)));
            }
        }
        let live = |step: &Step| matches!(step, Step::End { .. });
        let listed = |shard: Shard| view.shards.iter().any(|held| held.shard == shard);
        self.ends.retain(|at, _| {
            let named = waits.iter().any(|(step, _, key)| key == at && live(step));
            named || (listed(at.0) && read(at.0).is_none())
        });
        self.entries.retain(|at, _| {
            let runs = |held: &ShardRecords| {
                let owner = held.record.owner;
                let own = held.active.event(at.3).map(|event| event.host) == Some(owner);
                own || held.active.live(owner).is_none()
            };
            match read(at.0) {
                Some(held) => runs(held) || waits.iter().any(|(_, _, key)| key.0 == at.0),
                None => listed(at.0),
            }
        });
        let mut due = Vec::new();
        for (step, of, key) in waits {
            let ends = || ran(of).filter(|row| live(&row.step));
            let over = match live(&step) {
                true => {
                    let open = [unknown, Verdict::Wait(Reason::Moved)];
                    let raced = ends().any(|row| open.contains(&row.verdict));
                    let (from, before) = self.ends.entry(key).or_insert((start, false));
                    let again = std::mem::replace(before, raced);
                    late(*from) && (again || !raced)
                }
                false => (self.entries.entry(key).or_insert(Some(start))).is_some_and(late),
            };
            let alarm = Verdict::Alarm(Reason::Fence);
            let closes = |row: &&super::reconcile::Stepped| match step {
                Step::End { .. } => live(&row.step),
                Step::ReleaseAttach { .. } => matches!(row.step, Step::ReleaseAttach { .. }),
                _ => false,
            };
            let closed = ran(of).filter(closes).any(|row| row.advanced());
            let told = closed || ran(of).any(|row| row.verdict == alarm);
            due.extend((over && !told).then_some(step));
        }
        due
    }
}

fn waiting(
    view: &ZoneView,
    held: &ShardRecords,
    silent_us: u64,
    ran: impl Fn(Host) -> bool,
) -> Vec<(Step, Host, u32)> {
    use crate::failover::loss::Phase as Replaced;
    use crate::failover::records::EventKind;
    use crate::failover::report::{
        Phase, RecordedRole, RecoveryCheck, RecoveryKind, RecoveryOutcome, VolumeEntry, held_tenure,
    };
    let (record, volume) = (&held.record, &held.active);
    let (shard, owner) = (record.shard, record.owner);
    let shared = record.reach == crate::failover::records::Reach::Shared && record.storable();
    let named = volume.shard.is_none_or(|named| named == shard);
    if record.attempts == 0 || !shared || !named || volume.volume != record.active {
        return Vec::new();
    }
    let refused = |entry: &&VolumeEntry| {
        let recovery = &entry.recovery;
        (entry.shard, entry.volume, entry.phase) == (shard, record.active, Some(Phase::Standby))
            && entry.role == Some(RecordedRole::Standby)
            && entry.serving.is_none()
            && entry.named == Some(true)
            && entry.tenure.is_some()
            && entry.tenure == held_tenure(Target::of(record))
            && recovery.kind == Some(RecoveryKind::Takeover)
            && recovery.outcome == Some(RecoveryOutcome::Refused)
            && recovery.check == Some(RecoveryCheck::Unfenced)
    };
    let standby = record
        .standby
        .filter(|&host| volume.enrolled(host).is_some());
    let nominated = view.hosts.iter().any(|seen| {
        let entries = seen.report.iter().flat_map(|report| report.entries.iter());
        let ages = entries
            .filter(refused)
            .filter_map(|entry| entry.recovery.age_us);
        let mut ages = ages.map(|age_us| age_us.saturating_add(seen.held_us));
        Some(seen.entry.host) == standby && ages.any(|age_us| age_us <= silent_us)
    });
    if !nominated && volume.live(owner).is_some() {
        return Vec::new();
    }
    let flips = held.receipt.as_ref().is_some_and(|receipt| {
        let next = record.generation.get().checked_add(1);
        let created = record.spare.map(|(spare, _)| Replaced::Created(spare));
        !receipt.held
            && created == Some(receipt.phase)
            && next == Some(receipt.request.generation.get())
    });
    let listing = view.listing(record.active);
    let hosts: BTreeSet<Host> = volume.events.iter().map(|event| event.host).collect();
    let others = hosts.into_iter().filter(|&host| host != owner);
    let hosts = std::iter::once(owner).chain(others);
    let mut waits = Vec::new();
    for host in hosts.filter(|&host| record.standby != Some(host)) {
        let Some((seq, entry)) = volume.latest_entry(host) else {
            waits.push((Step::ReleaseAttach { shard, host }, host, u32::MAX));
            continue;
        };
        let behind = host != owner && volume.deposed(owner).is_some();
        let left = flips && !behind && !ran(host);
        let shown = (entry.instance.zip(listing))
            .map(|(bound, ids)| ids.iter().any(|id| id == bound.as_str()));
        let unfenced = match host == owner {
            true => volume.deposed(owner).is_none(),
            false => !volume.fenced(host),
        };
        let relisted = volume.marked(host).is_some() && shown == Some(true);
        let released = left && shown == Some(false) && volume.pinned(host, seq).is_some();
        let step = match entry.kind {
            EventKind::Attach if !left => Step::End {
                shard,
                host,
                fenced: true,
            },
            EventKind::Attach => continue,
            _ if relisted || (unfenced && shown == Some(true)) => Step::Detach { shard, host },
            _ if unfenced && !released => Step::ReleaseAttach { shard, host },
            _ => continue,
        };
        waits.push((step, host, seq));
    }
    let marked = volume
        .deposed(owner)
        .filter(|_| waits.is_empty() && nominated);
    let complete = standby.is_some_and(|standby| volume.fenced_beside(standby).is_ok());
    if let Some((seq, _)) = marked.filter(|_| complete) {
        let step = Step::ReleaseAttach { shard, host: owner };
        waits.push((step, owner, seq));
    }
    waits
}

/// One tick of a reconciler's loop in a run that logs its ticks (`Fleet::faulted`: every drawn-cycles run, and any
/// other run whose script holds a store fault that keeps a window of request counts, `Action::counted`, or a
/// control-plane outage, `Action::PlaneOutage`): its round since the hosts started, the reconciler's
/// actor id and zone, the zone's shards, each volume those shards' placements and records name with its shard,
/// whether the tick actuated its survey, the kind and shard of each step of an actuated plan and of each `End` that
/// plan refused, and the requests the reconciler sent on each key from the survey's start to the actuation's end.
/// The steps and the refused `End`s are read from the survey's plan before the actuation; the outcomes that
/// actuation returned are the rows of this round and actor in `ReconLog::outcomes`, and `oracles::unplanned`
/// requires the steps of the ticks of one round and actor, each tick's followed by its refused `End`s, in log
/// order, to be the kinds and shards of those rows.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Tick {
    pub(crate) round: u64,
    pub(crate) actor: u32,
    pub(crate) zone: u16,
    pub(crate) shards: Vec<u32>,
    pub(crate) volumes: Vec<(VolumeId, u32)>,
    pub(crate) actuated: bool,
    pub(crate) steps: Vec<(Kind, u32)>,
    /// The `End`s the tick's plan refused (`Plan::refused`), each an outcome row with no step: the actuation sends
    /// no request for one, so [`Tick::allowed`] grants it none, and no judgment of a tick's steps reads it as one.
    pub(crate) refused: Vec<(Kind, u32)>,
    pub(crate) overdue: Vec<Step>,
    /// The kind and shard of each `End`, `Detach` or `ReleaseAttach` of `steps` whose host matches the surveyed
    /// shard record's owner ([`Logged::fenced`]).
    pub(crate) fenced: Vec<(Kind, u32)>,
    /// The shard of each step of `steps` that reads its shard's record to confirm an end, and whether it wrote the
    /// record back: a `Detach`, or a `ReleaseAttach` of the record's own standby, that the loop's incarnation ran with
    /// the entry's end unconfirmed, and an `End` refused for a host the record names standby ([`Confirmed::owed`]).
    pub(crate) unconfirmed: Vec<(u32, bool)>,
    /// The shard of each `ReleaseAttach` of `steps` that reads the shard record for the hosts it finds open, and of
    /// each refused `End` that rereads it for its host's role ([`Confirmed::owed`]).
    pub(crate) reread: Vec<u32>,
    /// The shard of each refused `End` of `steps` that reads the volume record again, to see its entry ended
    /// ([`Confirmed::owed`]).
    pub(crate) judged: Vec<u32>,
    pub(crate) sent: Vec<(Key, Sent)>,
}

/// The form a report's closing line hashes (`Report::lines`): the tick's fields by name in their order, with
/// `refused` named only where the tick holds a refused `End`. Two ticks that differ in a field print two forms, and
/// the line of a run whose plans refuse no `End` does not depend on the field. The pattern names every field
/// and no rest, so a field added to `Tick` does not build until this form names it.
impl std::fmt::Debug for Tick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            round,
            actor,
            zone,
            shards,
            volumes,
            actuated,
            steps,
            refused,
            overdue,
            fenced,
            unconfirmed,
            reread,
            judged,
            sent,
        } = self;
        let mut tick = f.debug_struct("Tick");
        tick.field("round", round)
            .field("actor", actor)
            .field("zone", zone)
            .field("shards", shards)
            .field("volumes", volumes)
            .field("actuated", actuated)
            .field("steps", steps);
        if !refused.is_empty() {
            tick.field("refused", refused);
        }
        if !overdue.is_empty() {
            tick.field("overdue", overdue);
        }
        if !fenced.is_empty() {
            tick.field("fenced", fenced);
        }
        if !unconfirmed.is_empty() {
            tick.field("unconfirmed", unconfirmed);
        }
        if !reread.is_empty() {
            tick.field("reread", reread);
        }
        if !judged.is_empty() {
            tick.field("judged", judged);
        }
        tick.field("sent", sent).finish()
    }
}

impl Tick {
    /// The reads and writes the tick's intended operations send on `key`: one survey read of the zone's census and
    /// of each of its shards' record, volume records and receipt, and the [`Kind::footprint`] of each step, on the
    /// census for every step and on a shard's records for the steps of that shard. A key the tick's zone and shards
    /// do not name allows nothing, and so does an `End` the plan refused ([`Tick::refused`]), which is no step.
    /// `None` when the plan holds a step with no footprint.
    /// Each entry of `fenced` gives its [`Kind::fence_footprint`] to the first step of its kind and shard that no
    /// earlier entry took. Each entry of `unconfirmed` adds the read of its shard's record that opens the
    /// confirmation ahead of its detach and, where the step wrote one, that one write. Each entry of `reread` adds one
    /// read of its shard's record, and each of `judged` one read of its active volume's record.
    pub(crate) fn allowed(&self, key: &Key) -> Option<(u64, u64)> {
        let mut fenced = self.fenced.clone();
        let footprints: Option<Vec<_>> = (self.steps.iter())
            .map(|step| {
                let (kind, shard) = *step;
                let footprint = match fenced.iter().position(|of| of == step) {
                    Some(at) => {
                        fenced.remove(at);
                        kind.fence_footprint()?
                    }
                    None => kind.footprint()?,
                };
                Some((footprint, shard))
            })
            .collect();
        let footprints = footprints?;
        let volume = |volume: &VolumeId| {
            let named = self.volumes.iter().find(|(of, _)| of == volume);
            named.map(|(_, shard)| *shard)
        };
        let (class, shard) = match key {
            Key::Standbys(zone) if zone.0 == self.zone => (0, None),
            Key::Shard(shard) => (1, Some(shard.get())),
            Key::Volume(of) => (2, volume(of)),
            Key::Replacement(shard) => (3, Some(shard.get())),
            Key::Page(shard, 0) => (4, Some(shard.get())),
            Key::Standbys(_) | Key::Page(..) => return Some((0, 0)),
        };
        let census = class == 0;
        if !census && shard.is_none_or(|shard| !self.shards.contains(&shard)) {
            return Some((0, 0));
        }
        let naming = footprints
            .iter()
            .filter(|(_, of)| census || shard == Some(*of));
        let (reads, writes) = naming.fold((0u64, 0u64), |(reads, writes), (footprint, _)| {
            (reads + footprint[class].0, writes + footprint[class].1)
        });
        let owed = (self.unconfirmed.iter()).filter(|(of, _)| class == 1 && shard == Some(*of));
        let (confirms, wrote) = owed.fold((0, 0), |(confirms, wrote), (_, written)| {
            (confirms + 1, wrote + u64::from(*written))
        });
        let again = match class {
            1 => &self.reread[..],
            2 => &self.judged[..],
            _ => &[],
        };
        let again = again.iter().filter(|of| shard == Some(**of)).count() as u64;
        let reads = reads + confirms + again;
        Some((reads + u64::from(class != 4), writes + wrote))
    }

    /// The first key on which the tick sent more reads or writes than [`Tick::allowed`], with what it sent on the
    /// key summed over its rows; `Err` when the plan holds a step with no footprint, whatever the tick sent.
    pub(crate) fn over(&self) -> Result<Option<(Key, Sent)>, ()> {
        if (self.steps.iter()).any(|(kind, _)| kind.footprint().is_none()) {
            return Err(());
        }
        for (key, _) in &self.sent {
            let (reads, writes) = self.allowed(key).ok_or(())?;
            let rows = self.sent.iter().filter(|(of, _)| of == key);
            let sent = rows.fold(Sent::default(), |sum, (_, sent)| Sent {
                reads: sum.reads.saturating_add(sent.reads),
                writes: sum.writes.saturating_add(sent.writes),
                stopped: sum.stopped.saturating_add(sent.stopped),
            });
            if sent.reads > reads || sent.writes > writes {
                return Ok(Some((*key, sent)));
            }
        }
        Ok(None)
    }
}

/// The phase of a store window a plant sends its requests in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Fault,
    FirstRecovery,
}

/// The dependency faults of a run: each control-plane outage, each store window, each reconciler tick from the
/// start of a run that logs its ticks (`Fleet::faulted`), the reconciler ticks a latency
/// charge deferred, the sum of the rounds latency charged reconcilers, each such charge with its reconciler's actor and
/// the round since the hosts started at which the fleet took it, for each zone's census the requests the store counted and those the
/// actors' `Faulted` reaches passed on, the round since the hosts started at which the run ended, and the zones
/// whose control plane is down as the log is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DegradedLog {
    pub(crate) planes: Vec<Plane>,
    pub(crate) windows: Vec<Window>,
    /// Each episode's firing as the driver logged it when the trigger held (`Faults::firings`), the record a
    /// window's firing round is judged against.
    pub(crate) firings: Vec<super::faults::Firing>,
    /// Each zone whose loop booted, its census covering every live named standby or its loop past its warm-up
    /// (`ReconLog::booted`), as the zone and the round since the hosts started of the tick that first booted it: a
    /// row a window's `When` trigger reads.
    pub(crate) booted: Vec<(u16, u64)>,
    pub(crate) ticks: Vec<Tick>,
    pub(crate) delayed: u32,
    pub(crate) charged: u64,
    pub(crate) charges: Vec<(u32, u64, u64)>,
    pub(crate) census_requests: Vec<(u16, u64, u64)>,
    pub(crate) end: u64,
    pub(crate) down: BTreeSet<u16>,
    /// The serving phase of an owner-fault scenario.
    pub(crate) serving: ServingLog,
    /// The owner-process incarnations of a restart, takeover or successive cell.
    pub(crate) restarts: super::restarting::RestartLog,
    /// The deposed tenures and stopped successors of a successive cell.
    pub(crate) successive: super::successive::SuccessiveLog,
}

/// The rounds between two GETs of the serving phase to one shard.
pub(crate) const GET_ROUNDS: u64 = 2;
/// The rounds after the heal of the serving duties' store window through which the serving phase still sends GETs.
pub(crate) const AFTER_HEAL_ROUNDS: u64 = 8;
/// The rounds from a GET of the serving phase going out to its settling that a served GET stays within.
pub(crate) const SETTLE_ROUNDS: u64 = 4;
/// The record view periods from the heal within which the serving duties release every held INVALIDATE: the page
/// job's hold for one period after an unknown or unavailable write, the next view, the write of the page whose
/// condition the unknown commit moved and its rewrite, and one period for the phase of an owner's views against the
/// heal's round. On root 1 owner 4's duties view at rounds 1, 4 and on to 37 while the other owners view at rounds
/// 0, 3 and on to 39, and under unknown replies its release lands at round 52, twelve rounds after the heal.
pub(crate) const RELEASE_PERIODS: u64 = 5;

/// A point of an INVALIDATE of the serving phase, read without a store request: the round since the hosts started,
/// the commits of the object's coverage page, the writes of that page whose reply was an acknowledged commit
/// (`SimStore::replied`), the reads of that page the owner's duty actor sent, and what the page's committed versions
/// show of the INVALIDATE's entry ([`carried`]): whether the last version covers it, the commit position of the last
/// covering version whose write returned an acknowledged commit, and that of the last covering version whose write
/// returned any other reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) round: u64,
    pub(crate) commits: usize,
    pub(crate) replied: usize,
    pub(crate) reads: u64,
    pub(crate) carries: bool,
    pub(crate) acked: Option<usize>,
    pub(crate) unacked: Option<usize>,
}

/// The fence a tenure writes on its coverage pages: its session. `Cell::settle_held` and `oracles::fence_commits`
/// take it from here for their own reads of the page versions.
pub(crate) fn fence_of(tenure: crate::oracle::Tenure) -> u64 {
    (tenure.g << 32) | tenure.a
}

/// Whether the stored coverage page `value` covers `entry` for the tenure whose fence is `fence`: the value decodes,
/// carries that fence, and is saturated or holds an entry of the key whose interval contains the entry's interval.
/// `Cell::settle_held` reads the same versions for a tenure's close: it keeps saturation apart, since a saturated
/// page excludes every key on it, and requires each stored page to decode.
pub(crate) fn covers(
    value: &[u8],
    fence: u64,
    entry: &crate::storage::page_coverage::Entry,
) -> bool {
    use crate::failover::records::{CoveragePage, Record};
    let Ok(page) = CoveragePage::decode(value) else {
        return false;
    };
    let (key, interval) = entry;
    let holds = || {
        let entries = crate::storage::page_coverage::decode_entries(&page.entries);
        entries.is_some_and(|entries| {
            entries.iter().any(|(of, stored)| {
                of == key && stored.contains(interval.low()) && stored.contains(interval.high())
            })
        })
    };
    page.fence == fence && (page.saturated || holds())
}

/// What a coverage page's committed `versions`, oldest first, show of `entry` for the tenure whose fence is `fence`,
/// given `acknowledged`, the commit positions whose write returned an acknowledged commit (`SimStore::acknowledged`):
/// whether the last version covers the entry ([`covers`]), the position of the last covering version among
/// `acknowledged`, and the position of the last covering version outside it. Positions count from one.
pub(crate) fn carried(
    versions: &[crate::storage::store::Item],
    acknowledged: &[usize],
    fence: u64,
    entry: &crate::storage::page_coverage::Entry,
) -> (bool, Option<usize>, Option<usize>) {
    let covering: Vec<usize> = (versions.iter().enumerate())
        .filter(|(_, item)| covers(&item.value, fence, entry))
        .map(|(at, _)| at + 1)
        .collect();
    let last = covering.last().is_some_and(|&at| at == versions.len());
    let acked = covering.iter().rfind(|at| acknowledged.contains(at));
    let unacked = covering.iter().rfind(|at| !acknowledged.contains(at));
    (last, acked.copied(), unacked.copied())
}

/// One INVALIDATE of the serving phase: its shard, tenure and object, the object's coverage page, its place in the
/// run's order of holds, its marks at the hold, at the heal of the serving duties' store window and at the
/// acknowledgment the duties adopted, and its place in the run's order of acknowledgments, `None` until each
/// happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) shard: u32,
    pub(crate) tenure: crate::oracle::Tenure,
    pub(crate) n: u8,
    pub(crate) page: Key,
    pub(crate) order: u32,
    pub(crate) held: Mark,
    pub(crate) at_heal: Option<Mark>,
    pub(crate) acknowledged: Option<Mark>,
    pub(crate) released: Option<u32>,
    /// The coverage pages' commits at the hold, which the admission log reads.
    submitted: Vec<usize>,
}

impl Held {
    /// The entry the INVALIDATE holds: the object's key over the interval every held INVALIDATE of the fleet covers.
    pub(crate) fn entry(&self) -> crate::storage::page_coverage::Entry {
        (
            crate::storage::warm_sim::object_key(self.n),
            super::super::interval(),
        )
    }

    /// Whether `entry`, which the duties of `tenure` on shard `shard` acknowledged, is this INVALIDATE's own entry,
    /// key and interval, under its shard and tenure.
    pub(crate) fn answers(
        &self,
        (shard, tenure): (u32, crate::oracle::Tenure),
        entry: &crate::storage::page_coverage::Entry,
    ) -> bool {
        self.shard == shard && self.tenure == tenure && self.entry() == *entry
    }
}

/// A serving-phase GET requests object `n` in round `round`. `inside` records whether the serving duties' store
/// window was open in that round, and `held` whether the phase asked for an object the shard holds an INVALIDATE of;
/// the judgment classes the GET by its round and the window's (`oracles::sent_inside`) and by the hold records
/// (`oracles::held_object`). `served` records
/// whether the shard served the object's exact bytes, `missing` whether the owner answered Missing on an accepted
/// route, and `settled` the round the GET settled in, `None` while it is in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Get {
    pub(crate) shard: u32,
    pub(crate) n: u8,
    pub(crate) round: u64,
    pub(crate) inside: bool,
    pub(crate) held: bool,
    pub(crate) served: Option<bool>,
    pub(crate) missing: bool,
    pub(crate) settled: Option<u64>,
}

/// The FILL a shard's serving tenure published at the firing of the serving duties' store window: its shard, the
/// object it asked the tenure to fill, its round, and whether it published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fill {
    pub(crate) shard: u32,
    pub(crate) n: u8,
    pub(crate) round: u64,
    pub(crate) published: bool,
}

/// The object of the serving phase's FILL in a layout of `objects` checkpoint objects: two above them, one above
/// the boot workload's FILL.
pub(crate) fn serving_fill(objects: u8) -> u8 {
    objects + 2
}

/// A shard's requests on its records as the store double counted them (`SimStore::requests`) and as the actors'
/// `Faulted` reaches passed them on (`ActorFaults::passed`), at the firing of the serving duties' store window and
/// at its close: the heal, or the end of the run for a window that never healed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShardCount {
    pub(crate) shard: u32,
    pub(crate) fired: (u64, u64),
    pub(crate) closed: Option<(u64, u64)>,
}

/// The requests one serving-duty actor sent on one key in one round of the serving duties' store window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Requested {
    pub(crate) round: u64,
    pub(crate) actor: u32,
    pub(crate) key: Key,
    pub(crate) sent: Sent,
}

/// The serving phase of an owner-fault scenario (`hosts::Scenario::serving`). In the round the serving duties' store
/// window fires, each shard's serving tenure holds two INVALIDATEs of objects on one coverage page, the one with
/// the higher key first, and publishes a FILL; every [`GET_ROUNDS`] rounds while the window is open and for
/// [`AFTER_HEAL_ROUNDS`] rounds after its heal, each shard with no such GET in flight is offered a GET of an object
/// it holds, and inside the window every second such GET asks for a held object instead. `holds`, `gets`, `fills`
/// and `store` log them, `deferred` counts the duty turns a latency charge held, and `charged` the rounds latency
/// charged the duties. `sent` holds, for each round from the window's firing to its close, the requests each
/// serving-duty actor sent on each key, in round order; a round's requests are the counts at the start of the next
/// round less those at its own start, the instants the window's own counts are taken at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ServingLog {
    pub(crate) holds: Vec<Held>,
    pub(crate) gets: Vec<Get>,
    pub(crate) fills: Vec<Fill>,
    pub(crate) store: Vec<ShardCount>,
    pub(crate) deferred: u32,
    pub(crate) charged: u64,
    pub(crate) sent: Vec<Requested>,
    /// The duty turns a latency charge held, by the cell's serving-duty actor; `deferred` is their sum.
    pub(crate) deferrals: std::collections::BTreeMap<u32, u32>,
    /// The serving-duty actors' counts at the last sample, `None` before the first.
    sampled: Option<Counts>,
    /// The fleet round until which each cell's duties wait out a latency charge.
    waits: std::collections::BTreeMap<usize, u64>,
    started: bool,
    released: u32,
}

impl ServingLog {
    /// Takes `counts`, the serving-duty actors' request counts at the start of a round, as the next sample. With
    /// `round`, the round before it when the window was open in that round, the requests each actor sent on each key
    /// since the last sample are logged as that round's.
    fn sample(&mut self, round: Option<u64>, counts: Counts) {
        if let (Some(round), Some(before)) = (round, &self.sampled) {
            for (&(actor, key), sent) in &counts {
                let earlier = before.get(&(actor, key)).copied().unwrap_or_default();
                let sent = sent.since(earlier);
                if sent != Sent::default() {
                    let requested = Requested {
                        round,
                        actor,
                        key,
                        sent,
                    };
                    self.sent.push(requested);
                }
            }
        }
        self.sampled = Some(counts);
    }
}

/// After H5 fails, the loop reserves H2 as standby for [`STUCK_CELL`]'s shard.
/// The stuck-enrollment scenario then faults H2's store.
pub(crate) const STUCK_HOST: usize = 2;
pub(crate) const STUCK_HOST_ID: u64 = 1003;
/// The cell whose replacement standby the stuck-enrollment scenario holds unenrolled.
pub(crate) const STUCK_CELL: usize = 2;
/// [`STUCK_HOST`]'s store outage outlasts the scenario's enrollment deadline, [`STUCK_ENROLL_ROUNDS`] rounds from the
/// first listing of its instance, and the detach request that follows the attach's end.
pub(crate) const STUCK_ROUNDS: u64 = 140;
/// The stuck-enrollment scenario's `enroll_stuck_us`, in rounds. The loop also ends a live, unenrolled entry whose
/// last attach request is `attach_stuck_us` old. To isolate the enrollment rule, [`STUCK_HOST`]'s attach request
/// must be younger than `attach_stuck_us` when the enrollment deadline expires.
pub(crate) const STUCK_ENROLL_ROUNDS: u64 = 100;

/// [`STUCK_CELL`]'s volume record holds a live attach of [`STUCK_HOST`] that enrolls no pair: the loop recorded the
/// attach, and the host has yet to enroll.
pub(super) fn attach_recorded(fleet: &Fleet<'_>) -> bool {
    let host = fleet.topology.members[STUCK_HOST].host;
    let volume = fleet.volume_now(STUCK_CELL);
    volume.live(host).is_some() && volume.enrolled(host).is_none()
}

/// The episode of a fault scenario: `action` on `scope` from the first round every owner acknowledged its workload,
/// healing [`FAULT_ROUNDS`] later.
pub(super) fn window(scope: Vec<usize>, action: Action) -> Episode {
    Episode {
        trigger: Trigger::When(super::hosts::booted),
        scope,
        action,
        heal: Some(FAULT_ROUNDS),
    }
}

/// A host is down and the census slot of a shard whose record still names that host standby names a running host:
/// the loop reserved the lost standby's replacement and has yet to designate it.
pub(super) fn replacement_reserved(fleet: &Fleet<'_>) -> bool {
    (0..fleet.cells.len()).any(|at| {
        let record = fleet.record_now(at);
        let lost = record.standby.filter(|&standby| fleet.lost(standby));
        let census = fleet.census_now(fleet.zone_of(at));
        let slot = census.and_then(|census| census.slot(record.shard).map(|entry| entry.host));
        lost.is_some() && slot.is_some_and(|host| Some(host) != lost && !fleet.lost(host))
    })
}

impl Fleet<'_> {
    pub(super) fn plane_down(&self, zone: Zone) -> bool {
        self.degraded.down.contains(&zone.0)
    }

    fn census_slots(&self, zone: Zone) -> Vec<(u32, u64)> {
        let census = self.census_now(zone);
        let cells = self.zone_cells(zone).into_iter();
        let slot = |at: usize| {
            let shard = self.cells[at].placement.shard;
            let entry = census.as_ref()?.slot(shard)?;
            Some((shard.get(), entry.host.get()))
        };
        cells.filter_map(slot).collect()
    }

    fn returned(&self) -> u32 {
        let taken = self.log.takeovers.iter();
        taken.filter(|attempt| attempt.refused.is_none()).count() as u32
    }

    /// The requests `zone`'s double logged, none in a fleet with no zone double. In a fleet that holds zone doubles
    /// the read stops on a missing double of `zone`.
    pub(super) fn events(&self, zone: Zone) -> Vec<Event> {
        if self.zones.is_empty() {
            return Vec::new();
        }
        self.zones[self.double_at(zone)].events()
    }

    fn reading(&self, zone: Zone) -> Reading {
        let owner = |cell: usize| {
            let record = self.record_now(cell);
            (record.shard.get(), record.owner.get())
        };
        Reading {
            taken: self.returned(),
            census: self.census_slots(zone),
            owners: self.zone_cells(zone).into_iter().map(owner).collect(),
            creates: self.zone_provider_calls(zone),
        }
    }

    /// Takes zone `zone`'s control plane down when `on` and brings it back otherwise.
    pub(super) fn plane(&mut self, zone: u16, on: bool) {
        let since = self.round - self.host_start;
        let at = Zone(zone);
        let logged = self.events(at).len();
        let Some(double) = self.double(at) else {
            unreachable!("`Faults::admit_planes` admits an outage of a zone with a double alone")
        };
        double.faults.instances = on;
        double.faults.volumes = on;
        double.faults.attachments = on;
        let reading = self.reading(at);
        if on {
            self.degraded.down.insert(zone);
            let plane = Plane {
                zone,
                fired: since,
                healed: None,
                during: Vec::new(),
                first: None,
                ticks: 0,
                refused: 0,
                enrolls: Vec::new(),
                checks: Vec::new(),
                complete: Vec::new(),
                at_fire: reading,
                at_close: None,
                at_end: None,
                from: logged,
                to: None,
            };
            self.degraded.planes.push(plane);
            return;
        }
        self.degraded.down.remove(&zone);
        let events = self.events(at);
        let from = self.plane_of(zone).map(|plane| plane.from);
        let checks = from.map(|from| self.enrollment_checks(at, from, Some(logged)));
        let checks = checks.unwrap_or_default();
        if let Some(plane) = self.plane_of(zone) {
            plane.healed = Some(since);
            plane.to = Some(logged);
            plane.at_close = Some(reading);
            plane.during = events[plane.from..logged].to_vec();
            plane.checks = checks;
        }
    }

    /// The control-plane window of `zone`, which has at most one.
    fn plane_of(&mut self, zone: u16) -> Option<&mut Plane> {
        let mut planes = self.degraded.planes.iter_mut();
        planes.find(|plane| plane.zone == zone)
    }

    /// Counts a tick of zone `zone`'s loop while its control plane is down, the calls the outage failed, and whether
    /// the tick's status read the instance and the volume listing complete.
    pub(super) fn plane_tick(&mut self, zone: Zone, refused: u32, complete: (bool, bool)) {
        if !self.plane_down(zone) {
            return;
        }
        if let Some(plane) = self.plane_of(zone.0) {
            plane.ticks += 1;
            plane.refused += refused;
            plane.complete.push(complete);
        }
    }

    /// Counts host `host`'s enrollment check that listed `volume`'s attachments while zone `zone`'s control plane is
    /// down.
    pub(super) fn plane_enroll(&mut self, zone: Zone, host: Host, volume: VolumeId) {
        if !self.plane_down(zone) {
            return;
        }
        if let Some(plane) = self.plane_of(zone.0) {
            plane.enrolls.push((host, volume));
        }
    }

    /// The enrollment-check listings zone `zone`'s double logged from position `from` of its log to `to`, or to the
    /// end.
    fn enrollment_checks(
        &self,
        zone: Zone,
        from: usize,
        to: Option<usize>,
    ) -> Vec<(Host, VolumeId)> {
        let double = self.zones.iter().find(|double| double.zone == zone);
        double.map_or_else(Vec::new, |double| double.enrollment_checks(from, to))
    }

    /// Whether the run logs its reconcilers' ticks: every drawn-cycles run, and any other run whose script holds a
    /// counted store fault (`Action::counted`: an `Action::Store` arm, an outage, a latency or an unknown-reply
    /// window) or a control-plane outage (`Action::PlaneOutage`). A run of another scenario logs none where its
    /// script holds no control-plane outage and its only store faults are `Action::StoreWrite`, `Action::RestartArm`
    /// or `Action::ReconcilerRead` episodes.
    pub(super) fn faulted(&self) -> bool {
        self.config.scenario == super::hosts::Scenario::Cycles
            || (self.faults.episodes.iter()).any(|episode| {
                episode.action.counted() || matches!(episode.action, Action::PlaneOutage(_))
            })
    }

    /// Reconciler `r`'s counts by key before its tick, in a run that logs its ticks.
    pub(super) fn tick_start(&self, r: usize) -> Option<Vec<(Key, Sent)>> {
        let actor = self.reconcilers[r].actor_id(self.topology.members.len());
        (self.faulted()).then(|| self.faults.store.borrow().sent_by(actor))
    }

    /// Logs a tick of reconciler `r` that started at the counts `before`, with the steps of the plan it actuated and,
    /// apart from them, the `End`s that plan refused.
    pub(super) fn ticked(
        &mut self,
        r: usize,
        before: Option<Vec<(Key, Sent)>>,
        plan: Option<&Logged>,
    ) {
        let Some(before) = before else {
            return;
        };
        let (actor, zone) = {
            let of = &self.reconcilers[r];
            (of.actor_id(self.topology.members.len()), of.zone)
        };
        let after = self.faults.store.borrow().sent_by(actor);
        let sent = after.into_iter().filter_map(|(key, sent)| {
            let earlier = before.iter().find(|(of, _)| *of == key);
            let sent = sent.since(earlier.map_or_else(Sent::default, |(_, sent)| *sent));
            (sent != Sent::default()).then_some((key, sent))
        });
        let cells = self.zone_cells(zone);
        let shard = |at: &usize| self.cells[*at].placement.shard.get();
        let volumes = cells.iter().flat_map(|at| {
            let record = self.record_now(*at);
            let spare = record.spare.map(|(volume, _)| volume);
            let named = [
                Some(self.cells[*at].placement.volume),
                Some(record.active),
                spare,
            ];
            named
                .into_iter()
                .flatten()
                .map(|volume| (volume, shard(at)))
        });
        let mut volumes: Vec<(VolumeId, u32)> = volumes.collect();
        volumes.dedup();
        let tick = Tick {
            round: self.round - self.host_start,
            actor,
            zone: zone.0,
            shards: cells.iter().map(shard).collect(),
            volumes,
            actuated: plan.is_some(),
            steps: plan.map_or_else(Vec::new, |plan| plan.steps.clone()),
            refused: plan.map_or_else(Vec::new, |plan| plan.refused.clone()),
            overdue: plan.map_or_else(Vec::new, |plan| plan.overdue.clone()),
            fenced: plan.map_or_else(Vec::new, |plan| plan.fenced.clone()),
            unconfirmed: plan.map_or_else(Vec::new, |plan| plan.owed.unconfirmed.clone()),
            reread: plan.map_or_else(Vec::new, |plan| plan.owed.reread.clone()),
            judged: plan.map_or_else(Vec::new, |plan| plan.owed.judged.clone()),
            sent: sent.collect(),
        };
        self.degraded.ticks.push(tick);
    }

    /// The control-plane windows for the report: a window that never healed takes the zone double's requests and its
    /// closing reading at the end of the run, and every window takes the zone's final reading.
    pub(super) fn planes(&self) -> Vec<Plane> {
        let mut planes = self.degraded.planes.clone();
        for plane in planes.iter_mut().filter(|plane| plane.healed.is_none()) {
            let zone = Zone(plane.zone);
            plane.during = self.events(zone)[plane.from..].to_vec();
            plane.checks = self.enrollment_checks(zone, plane.from, None);
            plane.at_close = Some(self.reading(zone));
        }
        for plane in &mut planes {
            plane.at_end = Some(self.reading(Zone(plane.zone)));
        }
        planes
    }

    /// Starts a round of the dependency faults: the store windows whose heal or first recovery window ends at this
    /// round take their counts, a successive cell under the `DoubleWinner` plant commits its competing write
    /// (`successive_round`), and each control-plane window whose first recovery window ends takes the zone double's
    /// requests of that window, before any request of the round.
    pub(super) fn degraded_round(&mut self) {
        let since = self.round - self.host_start;
        self.faults.round(since);
        self.successive_round();
        for at in 0..self.degraded.planes.len() {
            let plane = &self.degraded.planes[at];
            let (Some(healed), Some(to), None) = (plane.healed, plane.to, &plane.first) else {
                continue;
            };
            if since < healed.saturating_add(RECOVERY_ROUNDS) {
                continue;
            }
            let events = self.events(Zone(plane.zone));
            self.degraded.planes[at].first = Some(events[to..].to_vec());
        }
    }

    /// Defers each reconciler whose last tick a latency window charged by the charged rounds.
    pub(super) fn charge_latency(&mut self) {
        let members = self.topology.members.len();
        let since = self.round - self.host_start;
        let mut faults = self.faults.store.borrow_mut();
        for actor in &mut self.reconcilers {
            let id = actor.actor_id(members);
            let charge = faults.charge(id);
            if charge > 0 {
                actor.waits = self.round.saturating_add(charge);
                self.degraded.charged = self.degraded.charged.saturating_add(charge);
                self.degraded.charges.push((id, since, charge));
            }
        }
    }

    /// Whether reconciler `r` waits out a latency charge this round, which counts as a deferred tick.
    pub(super) fn deferred(&mut self, r: usize) -> bool {
        let waits = self.round < self.reconcilers[r].waits;
        self.degraded.delayed += u32::from(waits);
        waits
    }

    /// Whether a store window that faults `actor` is in `phase`: fired and not yet healed, or healed and still
    /// inside its first recovery window.
    fn in_window(&self, actor: u32, phase: Phase) -> bool {
        let since = self.round - self.host_start;
        self.faults.windows.iter().any(|window| {
            let inside = match (phase, &window.close) {
                (Phase::Fault, Close::Open) => true,
                (Phase::FirstRecovery, Close::Healed { round, .. }) => {
                    since < round.saturating_add(window.recovery())
                }
                _ => false,
            };
            inside && window.reach.holds(actor)
        })
    }

    /// The request-storm and heal-burst plants: on a tick of reconciler 0 inside its store window, or in the first
    /// recovery window after the heal, loop 0's store reads its zone's census [`STORM`] more times.
    pub(super) fn plant_storm(&mut self, r: usize) {
        let phase = match self.config.profile {
            super::Profile::Hostile(Plant::RequestStorm, _) => Phase::Fault,
            super::Profile::Hostile(Plant::HealBurst, _) => Phase::FirstRecovery,
            _ => return,
        };
        if r != 0 {
            return;
        }
        let actor = &self.reconcilers[0];
        let (zone, id) = (actor.zone, actor.actor_id(self.topology.members.len()));
        if !self.in_window(id, phase) {
            return;
        }
        let mut store = self.recon_store(0);
        for _ in 0..STORM {
            let _ = store.read(&Key::Standbys(zone));
        }
        self.planted = true;
    }

    /// The listing-storm plant: while a zone's control plane is down, its double takes [`STORM`] more instance
    /// listings each tick of its loop.
    pub(super) fn plant_listings(&mut self, zone: Zone) {
        use crate::failover::zone_loop::sources::InstanceSource;
        if !self.config.planted(Plant::ListingStorm) || !self.plane_down(zone) {
            return;
        }
        if let Some(double) = self.double(zone) {
            for _ in 0..STORM {
                let _ = double.instances(zone);
            }
            self.planted = true;
        }
    }

    /// The outage-call plant: while `zone`'s control plane is down, the attach of cell 0's volume to member 0's
    /// instance that the loop's effect boundary takes on the tick.
    pub(super) fn outage_call(
        &self,
        zone: Zone,
    ) -> Option<(VolumeId, crate::failover::attachments::InstanceId)> {
        let planted = self.config.planted(Plant::OutageCall) && self.plane_down(zone);
        planted.then(|| {
            (
                self.cells[0].placement.volume,
                self.topology.members[0].instance,
            )
        })
    }

    /// The unhealed plant drops the heal of every store outage, store latency, unknown-reply and control-plane outage
    /// episode, so the fault lasts to the end of the run.
    pub(super) fn plant_unhealed(&mut self) {
        if !self.config.planted(Plant::Unhealed) {
            return;
        }
        for episode in &mut self.faults.episodes {
            let fault =
                episode.action.store_window() || matches!(episode.action, Action::PlaneOutage(_));
            if fault && episode.heal.is_some() {
                episode.heal = None;
                self.planted = true;
            }
        }
    }

    /// Each zone's census requests as the store counted them and as the actors' reaches passed them on.
    pub(super) fn census_requests(&self) -> Vec<(u16, u64, u64)> {
        let zones = 1..=self.config.shape.zones;
        let faults = self.faults.store.borrow();
        let store = self.store.0.borrow();
        let counted = |zone: u16| {
            let key = Key::Standbys(Zone(zone));
            (zone, store.requests(&key), faults.passed(&key))
        };
        zones.map(counted).collect()
    }

    /// The store windows for the report: a window the run ends in takes the counts at the end of the run.
    pub(super) fn store_windows(&self) -> Vec<Window> {
        let mut windows = self.faults.windows.clone();
        let round = self.round - self.host_start;
        for window in windows
            .iter_mut()
            .filter(|window| window.close == Close::Open)
        {
            let counts = self.faults.store.borrow().counts().clone();
            window.close = Close::Ended { round, counts };
        }
        windows
    }
}

impl Fleet<'_> {
    /// The store window of the serving duties in an owner-fault scenario: the first that faults cell 0's duty actor.
    fn owner_window(&self) -> Option<&Window> {
        let actor = super::duty_actor(0);
        (self.faults.windows.iter()).find(|window| window.reach.holds(actor))
    }

    /// A reach of the store of cell `at`'s serving duties, counted under their actor and with their counts, as the
    /// duties' own lane reaches it.
    fn duty_reach(&self, at: usize) -> crate::storage::store::sim::Faulted<super::DutyCounted> {
        crate::storage::store::sim::Faulted {
            inner: self.duty_store(),
            actor: super::duty_actor(at),
            faults: self.faults.store.clone(),
        }
    }

    /// The mark now of the INVALIDATE that `tenure` holds of object `n` on cell `at`'s coverage page `page`.
    fn mark(&self, at: usize, (n, tenure): (u8, crate::oracle::Tenure), page: &Key) -> Mark {
        let store = self.store.0.borrow();
        let entry = (
            crate::storage::warm_sim::object_key(n),
            super::super::interval(),
        );
        let acknowledged = store.acknowledged(page);
        let (carries, acked, unacked) =
            carried(store.versions(page), acknowledged, fence_of(tenure), &entry);
        let faults = self.faults.store.borrow();
        Mark {
            round: self.round - self.host_start,
            commits: store.commit_count(page),
            replied: store.replied.get(page).copied().unwrap_or(0),
            reads: faults.sent(super::duty_actor(at), page).reads,
            carries,
            acked,
            unacked,
        }
    }

    /// Cell `at`'s requests on its records as the store double counted them and as the actors' reaches passed them to
    /// the store. An owner process's request crosses its host's reach and then its owner actor's
    /// (`Fleet::owner_client`), and each reach counts it, so the host's count of a passed request holds every request
    /// the owner actor saw: the sum of the passed counts less the owner actors' reads and writes is what reached the
    /// store.
    fn shard_count(&self, at: usize) -> (u64, u64) {
        let faults = self.faults.store.borrow();
        let owners = (0..self.topology.members.len()).map(super::restarting::owner_actor);
        let owners: Vec<u32> = owners.collect();
        let passed = |key: &Key| {
            let stacked = owners.iter().map(|&actor| faults.sent(actor, key));
            let stacked: u64 = stacked.map(|sent| sent.reads + sent.writes).sum();
            faults.passed(key) - stacked
        };
        let passed = self.cells[at].keys().map(|key| passed(&key)).sum();
        (self.cells[at].requests(&self.store), passed)
    }

    /// Two objects of cell `at`'s checkpoint on one coverage page, the one with the higher key first, and an object
    /// it serves beside them; object 1, which the boot workload invalidated, is none of them.
    fn serving_objects(&self, at: usize) -> Option<((u8, u8), u8)> {
        let pages = std::num::NonZeroU16::new(self.cells[at].pages)?;
        let page = |n: u8| {
            let key = crate::storage::warm_sim::object_key(n);
            crate::storage::page_coverage::page_of(&key, pages)
        };
        let objects = 2..=self.config.shape.objects;
        let (a, b) = objects.clone().find_map(|a| {
            let b = (a + 1..=self.config.shape.objects).find(|&b| page(b) == page(a))?;
            Some((a, b))
        })?;
        let key = crate::storage::warm_sim::object_key;
        let pair = if key(a) > key(b) { (a, b) } else { (b, a) };
        let served = objects.into_iter().find(|&n| n != a && n != b)?;
        Some((pair, served))
    }

    /// One round of the serving phase, before the tenures step: in the round the serving duties' store window fires,
    /// each shard holds its two INVALIDATEs and publishes its FILL, and the acknowledged-reply plant queues its
    /// passing write arms; in the round the window heals, each INVALIDATE and each shard's count take their heal
    /// marks; then, inside the first recovery window, the owner-burst plant; and the round's GETs, one a shard every
    /// `GET_ROUNDS` rounds while the window is open and for `AFTER_HEAL_ROUNDS` rounds after its heal.
    pub(super) fn serving_round(&mut self, live: &mut super::Live<'_>) {
        let since = self.round - self.host_start;
        let Some(window) = self.owner_window() else {
            return;
        };
        let (fired, healed, open) = (window.fired, window.healed(), window.close == Close::Open);
        let recovery = window.recovery();
        // Each round of the window takes a sample, and so does the round of the heal, which closes the requests of
        // the round before it.
        if healed.is_none_or(|healed| since <= healed) {
            let last = since.checked_sub(1).filter(|last| *last >= fired);
            let counts = self.duty_sent();
            self.degraded.serving.sample(last, counts);
        }
        if !self.degraded.serving.started {
            self.degraded.serving.started = true;
            for at in 0..self.cells.len() {
                self.serving_start(live, at);
            }
            self.plant_ack_unknown();
        }
        if healed == Some(since) {
            self.serving_heal();
        }
        if let Some(healed) = healed
            && since < healed.saturating_add(recovery)
        {
            self.plant_owner_burst();
        }
        let sending =
            open || healed.is_some_and(|healed| since < healed.saturating_add(AFTER_HEAL_ROUNDS));
        if sending && (since - fired).is_multiple_of(GET_ROUNDS) {
            self.serving_gets(live, since, open);
        }
    }

    /// The request counts of the serving duties' actors now, by actor and key (`faults::duty_scoped`).
    fn duty_sent(&self) -> Counts {
        let faults = self.faults.store.borrow();
        let duties = faults
            .counts()
            .iter()
            .filter(|((actor, _), _)| super::faults::duty_scoped(*actor));
        duties.map(|(at, sent)| (*at, *sent)).collect()
    }

    /// Each INVALIDATE of the serving phase and each shard's count take their marks at the heal.
    fn serving_heal(&mut self) {
        let marks: Vec<Mark> = (self.degraded.serving.holds.iter())
            .map(|held| {
                let at = self.cell_of_shard(held.shard);
                self.mark(at, (held.n, held.tenure), &held.page)
            })
            .collect();
        let holds = self.degraded.serving.holds.iter_mut();
        for (held, mark) in holds.zip(marks) {
            held.at_heal = Some(mark);
        }
        let counts: Vec<(u64, u64)> = (0..self.cells.len())
            .map(|at| self.shard_count(at))
            .collect();
        for entry in &mut self.degraded.serving.store {
            let at = (self.cells.iter()).position(|cell| cell.placement.shard.get() == entry.shard);
            entry.closed = at.map(|at| counts[at]);
        }
    }

    /// The cell of shard `shard`.
    fn cell_of_shard(&self, shard: u32) -> usize {
        let shard = crate::net::ownership::Shard::new(shard);
        let at = shard.and_then(|shard| self.cell_of(shard));
        at.expect("a cell of the shard")
    }

    /// Each shard with serving duties has at most one GET of the phase in flight. While the window is `open`, a
    /// shard's GETs cycle through a served object, the object held first, a served object and the object held
    /// second; otherwise every GET asks for a served object.
    fn serving_gets(&mut self, live: &mut super::Live<'_>, since: u64, open: bool) {
        for at in 0..self.cells.len() {
            let shard = self.cells[at].placement.shard.get();
            let mut gets = self
                .degraded
                .serving
                .gets
                .iter()
                .filter(|get| get.shard == shard);
            let flying = gets.clone().any(|get| get.served.is_none());
            let sent = gets.by_ref().count();
            let serves = live[at]
                .as_ref()
                .is_some_and(|serving| serving.duties.is_some());
            let objects = self.serving_objects(at).filter(|_| serves && !flying);
            let Some(((first, second), n)) = objects else {
                continue;
            };
            let held = open && sent % 2 == 1;
            let object = match (held, sent / 2 % 2) {
                (false, _) => n,
                (true, 0) => first,
                (true, _) => second,
            };
            let get = Get {
                shard,
                n: object,
                round: since,
                inside: open,
                held,
                served: None,
                missing: false,
                settled: None,
            };
            self.degraded.serving.gets.push(get);
            self.send(live, at, object, super::Purpose::Degraded);
        }
    }

    /// Cell `at`'s serving tenure holds its two INVALIDATEs and publishes a FILL of a new object.
    fn serving_start(&mut self, live: &mut super::Live<'_>, at: usize) {
        let Some(((a, b), _)) = self.serving_objects(at) else {
            return;
        };
        let shard = self.cells[at].placement.shard;
        let pages = std::num::NonZeroU16::new(self.cells[at].pages).expect("a cell's pages");
        let Some(serving) = live[at].as_mut().filter(|serving| serving.duties.is_some()) else {
            return;
        };
        let tenure = serving.tenure;
        let count = ShardCount {
            shard: shard.get(),
            fired: self.shard_count(at),
            closed: None,
        };
        self.degraded.serving.store.push(count);
        for n in [a, b] {
            let submitted = self.page_counts(at);
            let serving = live[at].as_mut().expect("the serving tenure");
            if super::super::hold(serving, n) != Ok(true) {
                continue;
            }
            let key = crate::storage::warm_sim::object_key(n);
            let page = Key::Page(shard, crate::storage::page_coverage::page_of(&key, pages));
            let held = Held {
                shard: shard.get(),
                tenure,
                n,
                page,
                order: self.degraded.serving.holds.len() as u32,
                held: self.mark(at, (n, tenure), &page),
                at_heal: None,
                acknowledged: None,
                released: None,
                submitted,
            };
            self.degraded.serving.holds.push(held);
        }
        let fill = serving_fill(self.config.shape.objects);
        let submitted = self.page_counts(at);
        let serving = live[at].as_mut().expect("the serving tenure");
        let (world, flights) = (&mut self.cells[at].world, &mut self.flights);
        let version = crate::storage::CacheVersion(0);
        let published = serving.fill_stepped(world, fill, version, |serving, world| {
            super::read_flights(flights, at, world, serving);
            serving.step();
            super::read_flights(flights, at, world, serving);
        });
        let round = self.round - self.host_start;
        let entry = Fill {
            shard: shard.get(),
            n: fill,
            round,
            published,
        };
        self.degraded.serving.fills.push(entry);
        if published {
            self.admit(at, tenure, super::oracles::Admitted::Fill, submitted);
        }
    }

    /// After the tenures stepped: each INVALIDATE of the serving phase whose own entry, key and interval, a duty turn
    /// acknowledged this round takes its acknowledgment mark and its place in the order of acknowledgments, in the
    /// order the turn acknowledged it, and is recorded as the shard's INVALIDATE.
    pub(super) fn serving_acks(&mut self, live: &super::Live<'_>) {
        for (at, serving) in live.iter().enumerate().take(self.cells.len()) {
            let Some(serving) = serving.as_ref() else {
                continue;
            };
            let Some(duties) = serving.duties.as_ref() else {
                continue;
            };
            let shard = self.cells[at].placement.shard.get();
            let tenure = serving.tenure;
            for entry in duties.acknowledged() {
                let index = self.degraded.serving.holds.iter().position(|held| {
                    held.answers((shard, tenure), entry) && held.acknowledged.is_none()
                });
                let Some(index) = index else {
                    continue;
                };
                let held = &self.degraded.serving.holds[index];
                let mark = self.mark(at, (held.n, held.tenure), &held.page);
                let released = self.degraded.serving.released;
                self.degraded.serving.released += 1;
                let held = &mut self.degraded.serving.holds[index];
                held.acknowledged = Some(mark);
                held.released = Some(released);
                let (n, submitted) = (held.n, held.submitted.clone());
                let event = super::super::Event::Invalidate {
                    n,
                    tenure: Some(tenure),
                };
                self.cells[at].world.events.push(event);
                self.cells[at].invalidated.insert(n);
                let admitted = super::oracles::Admitted::Invalidate;
                self.admit(at, tenure, admitted, submitted);
            }
        }
    }

    /// Settles the serving phase's GET in flight to cell `at`. For a GET served inside the store window, the
    /// hit-read plant makes the duties' store of the cell at the index read its shard record once, and the
    /// hit-direct plant reads it through the shared store, past every actor's reach.
    pub(super) fn served(&mut self, at: usize, (served, missing): (bool, bool)) {
        let shard = self.cells[at].placement.shard.get();
        let round = self.round - self.host_start;
        let gets = self.degraded.serving.gets.iter_mut();
        let Some(get) = gets
            .into_iter()
            .find(|get| get.shard == shard && get.served.is_none())
        else {
            return;
        };
        get.served = Some(served);
        get.missing = missing;
        get.settled = Some(round);
        if !(served && get.inside) {
            return;
        }
        let key = Key::Shard(self.cells[at].placement.shard);
        if self.config.planted_at(Plant::HitRead, at) {
            let _ = self.duty_reach(at).read(&key);
            self.planted = true;
        }
        if self.config.planted_at(Plant::HitDirect, at) {
            let _ = self.store.read(&key);
            self.planted = true;
        }
    }

    /// The owner-burst plant: once, in the first recovery window after the serving duties' store window heals, the
    /// duties' store of the cell at the index reads its shard record [`STORM`] times.
    fn plant_owner_burst(&mut self) {
        let super::Profile::Hostile(Plant::OwnerBurst, at) = self.config.profile else {
            return;
        };
        let at = at as usize;
        if self.planted || at >= self.cells.len() {
            return;
        }
        let key = Key::Shard(self.cells[at].placement.shard);
        let mut store = self.duty_reach(at);
        for _ in 0..STORM {
            let _ = store.read(&key);
        }
        self.planted = true;
    }

    /// The acknowledged-reply plant: at the firing, the duty actor of the cell at the index takes [`STORM`] queued
    /// write arms that pass, ahead of the window's arm, so its first writes inside an unknown-reply window commit with
    /// an acknowledged reply.
    fn plant_ack_unknown(&mut self) {
        use crate::storage::store::sim::Arm;
        let super::Profile::Hostile(Plant::AckUnknown, at) = self.config.profile else {
            return;
        };
        let at = at as usize;
        if at >= self.cells.len() {
            return;
        }
        let mut faults = self.faults.store.borrow_mut();
        for _ in 0..STORM {
            faults.arm_write(super::duty_actor(at), Arm::Pass);
        }
        self.planted = true;
    }

    /// The serving phase for the report: under a window that lasts to the end of the run, a shard's count with no
    /// heal takes its count at the end of the run, and the run's last round takes its requests.
    pub(super) fn serving_log(&self) -> ServingLog {
        let mut serving = self.degraded.serving.clone();
        let open = (self.owner_window()).filter(|window| window.close == Close::Open);
        let ended = (self.round - self.host_start).checked_sub(1);
        let last = open.and_then(|window| ended.filter(|last| *last >= window.fired));
        serving.sample(last, self.duty_sent());
        serving.sampled = None;
        for entry in serving
            .store
            .iter_mut()
            .filter(|entry| entry.closed.is_none())
        {
            let at = (self.cells.iter()).position(|cell| cell.placement.shard.get() == entry.shard);
            entry.closed = at.map(|at| self.shard_count(at));
        }
        serving
    }

    /// Whether the duties of the tenure in slot `slot` wait out a latency charge this round, which counts as a
    /// deferred duty turn.
    pub(super) fn duty_waits(&mut self, slot: usize) -> bool {
        let serving = &mut self.degraded.serving;
        let waits = serving
            .waits
            .get(&slot)
            .is_some_and(|&until| self.round < until);
        if waits {
            serving.deferred += 1;
            *serving
                .deferrals
                .entry(super::duty_actor(slot))
                .or_default() += 1;
        }
        waits
    }

    /// Defers the next turn of the duties of the tenure in slot `slot` by the rounds a latency window charged the
    /// requests of its last turn.
    pub(super) fn charge_duties(&mut self, slot: usize) {
        if slot >= self.cells.len() {
            return;
        }
        let charge = self
            .faults
            .store
            .borrow_mut()
            .charge(super::duty_actor(slot));
        if charge > 0 {
            let serving = &mut self.degraded.serving;
            serving
                .waits
                .insert(slot, self.round.saturating_add(charge));
            serving.charged = serving.charged.saturating_add(charge);
        }
    }
}
