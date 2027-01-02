//! The lab build's acting start: it judges the start's premises, and where all four hold it makes the standby
//! gate from the qualification of its own host's assignment and carries each round's plan out through
//! `ZoneLoop::actuate`, the one call that runs a plan. A round acts behind the rules of `act` (ZONE-WORDS,
//! OWN-HOST, SHARED-REACH) and behind its own acknowledged write of the record of the zone's acting loop
//! (HOLD-PER-ROUND in `holder`).
//!
//! - TAKEOVER-ROAD: the effects the loop is given ([`Effects`]) attach and detach through the attacher and list
//!   a volume's attachments through the listing they were built with, so each provider call is the adapter's
//!   one request and each step's budget, settle time and alarm is the loop's own.
//! - NO-LOSS-FENCE: the effects turn down the detach that the witness of a displaced instance asks for, the
//!   request of a replacement's own fence (`Witness::loss_fence`): in the effects, the last place ahead of the
//!   provider, with a line that names the volume and the instance and a count, and the answer `Unknown`. A
//!   round in which a listed shard holds a receipt of a later generation than its record, a replacement that
//!   has not ended, is not carried out, whole, so no round reaches the step that makes that request. Neither
//!   rule reaches two detaches that go on from an earlier writer's loss fence: a leftover's, of an instance
//!   that a retired volume still lists behind a replacement whose receipt has ended, and the detach behind an
//!   end that a loss fence wrote. Both go to the attacher, as a takeover's detach and an ended or relisted
//!   entry's do. What keeps every round from them is ACT-PREMISES alone: a start of a build that writes no
//!   loss fence's mark plans.
//! - NO-CREATE: the effects' provider refuses every layout (`Provider::admits`), so a step that would start a
//!   create writes no receipt and ends at the alarm the loop gives a refused layout, on each round. A shard
//!   that already holds a receipt of a replacement that has not ended holds the whole round (NO-LOSS-FENCE), so
//!   an issued receipt stays issued and no round reaches its settling read. No step waits on a create. A
//!   `create` that a loop sends all the
//!   same is answered `Failed`, with no request. A round in which the provider gave such answers prints one
//!   line that counts them, where the count differs from the round before.
//! - NO-DELIVERY: the effects' sink hands no request to an owner host: it answers `Delivery::Unknown`, the
//!   answer of a transport that gave none, and counts it. The service opens no deploy phase, the one reader of
//!   the sink, so a round reaches it only behind a caller of the zone loop's `open_deploy`.
//! - ACT-LINES: three lines of a run's record, each with `at_us=`, the loop's clock as microseconds since the
//!   loop's origin, read behind the step's return ([`Carries`]): the owner host whose takeover fence the round's
//!   plan first holds, with what the service read of it; each step's answer, printed where it first appears
//!   and where it changes; and the standby a `Designate` step named.
//! - ONE-LOOP: the record of the zone's acting loop parts two loops that act (`holder`). The start also prints
//!   that it rests on one reconciler a zone, since a round of a loop whose record another took can be out at
//!   the provider for as long as one tick and one call last.
//! - LAST-CALL: each attach and detach is one blocking request of the adapter, made inside a round, and the
//!   loop reads its stop flag between rounds alone. So the loop's end has no call of this run open at the
//!   provider, and the start's last line names the last call, its reply and `at_us` of its round's return, or
//!   that none was sent. The act keeps no state outside the process: a start builds its memory empty and reads
//!   the zone's record from the table, so a start over another table carries nothing over.

use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;

use kestrike::bind::Host as Machine;
use kestrike::failover::assignment::{self, ASSIGNMENT_BYTES, AuthenticatedAssignment};
use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::loss::{CreateError, Phase, Provider, Receipt};
use kestrike::failover::planned::REQUEST_LEN;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::{Host, Layout, LayoutRefusal, Reach, VolumeId};
use kestrike::failover::report::VolumeEntry;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::ZoneLoop;
use kestrike::failover::zone_loop::actuate::{Outcome, Verdict, writes_fence_mark};
use kestrike::failover::zone_loop::directory::{Directory, HostEntry, ReconcilerProjection};
use kestrike::failover::zone_loop::evidence::{Instance, InstanceState};
use kestrike::failover::zone_loop::observe::{ShardRecords, ZoneView};
use kestrike::failover::zone_loop::plan::{Step, Survey};
use kestrike::failover::zone_loop::sources::{
    AttachReply, Attacher, Delivery, DetachReply, Elapsed, InstanceSource, ReportSource,
    RequestSink, VolumeSource, Witness,
};
use kestrike::host::{BuiltHere, LabQualification};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::Exchange;
use kestrike::storage::store::{Store, WatermarkLog};
use kestrike_aws::CallFaults;
use kestrike_aws::ec2::{VolumeActions, VolumeSpec, Volumes};

use super::holder::{Hold, Holder, Shared};
use super::{Acts, Premises, Round, SETTING, Words};
use crate::cli;
use crate::config::{LabActs, Service};
use crate::file::{self, Access};
use crate::run::{self, Exit};
use crate::sources::{NoReports, Refused};

/// The effects of an acting round (TAKEOVER-ROAD, NO-LOSS-FENCE, NO-CREATE, NO-DELIVERY).
pub struct Effects<A, L> {
    attacher: A,
    lists: L,
    refused: Cell<u32>,
    creates: u32,
    undelivered: u32,
    /// The count of detach requests that the witness of a displaced instance asked for, which these effects
    /// turned down and did not send.
    fences: u32,
    /// The count of attach and detach calls, and the last of them with its reply, both in words.
    calls: u32,
    last: Option<(String, String)>,
}

impl<A, L> Effects<A, L> {
    /// Effects that attach and detach through `attacher` and list a volume's attachments through `lists`.
    pub fn new(attacher: A, lists: L) -> Self {
        Self {
            attacher,
            lists,
            refused: Cell::new(0),
            creates: 0,
            undelivered: 0,
            fences: 0,
            calls: 0,
            last: None,
        }
    }

    /// One detach request of the loop, for `instance` on `volume`: `send` makes the adapter's call, and
    /// `loss_fence` says that the witness of a displaced instance asks for it (`Witness::loss_fence`). Such a
    /// request is
    /// turned down ahead of the provider (NO-LOSS-FENCE): `send` is not called, the count and a line say so, and
    /// the answer is `Unknown`, under which the loop lists the volume again before it asks again and sends
    /// nothing on that answer's word.
    fn asked(
        &mut self,
        loss_fence: bool,
        (volume, instance): (VolumeId, InstanceId),
        send: impl FnOnce(&mut A) -> DetachReply,
    ) -> DetachReply {
        if loss_fence {
            self.fences = self.fences.saturating_add(1);
            cli::report(format_args!(
                "act: this service turned down the detach that the witness of a displaced instance asked for, \
                 of volume {} and instance {}, and sent nothing: {} such requests in this run",
                volume.as_str(),
                instance.as_str(),
                self.fences
            ));
            return DetachReply::Unknown;
        }
        let reply = send(&mut self.attacher);
        let call = format!("DetachVolume {} {}", volume.as_str(), instance.as_str());
        self.calls = self.calls.saturating_add(1);
        self.last = Some((call, format!("{reply:?}")));
        reply
    }
}

impl<A: Attacher, L> Attacher for Effects<A, L> {
    fn attach(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply {
        let reply = self.attacher.attach(volume, instance);
        let call = format!("AttachVolume {} {}", volume.as_str(), instance.as_str());
        self.calls = self.calls.saturating_add(1);
        self.last = Some((call, format!("{reply:?}")));
        reply
    }

    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        let pair = (witness.volume(), witness.instance());
        self.asked(witness.loss_fence(), pair, |attacher| {
            attacher.detach(witness)
        })
    }
}

impl<A, L: ControlPlane> ControlPlane for Effects<A, L> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.lists.attachments(volume)
    }
}

impl<A, L> Provider for Effects<A, L> {
    fn create(&mut self, _token: &str, _layout: Layout) -> Result<VolumeId, CreateError> {
        self.creates = self.creates.saturating_add(1);
        Err(CreateError::Failed)
    }

    /// Refuses every layout as wider than the volumes this provider makes, which are none.
    fn admits(&self, layout: &Layout) -> Result<(), LayoutRefusal> {
        self.refused.set(self.refused.get().saturating_add(1));
        let units = layout.units;
        Err(LayoutRefusal::TooWide { units, max: 0 })
    }
}

impl<A, L> RequestSink for Effects<A, L> {
    fn deliver(&mut self, _host: Host, _request: &[u8; REQUEST_LEN]) -> Delivery {
        self.undelivered = self.undelivered.saturating_add(1);
        Delivery::Unknown
    }
}

/// The zone's instance listing, which keeps the rows of its last whole answer for the acting round's lines.
pub struct Shown<I> {
    instances: I,
    last: Rc<RefCell<Vec<Instance>>>,
}

impl<I: InstanceSource> InstanceSource for Shown<I> {
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        let listed = self.instances.instances(zone);
        if let Ok(rows) = &listed {
            self.last.borrow_mut().clone_from(rows);
        }
        listed
    }

    fn late(&mut self) -> bool {
        self.instances.late()
    }
}

impl<I: Refused> Refused for Shown<I> {
    fn refused(&self) -> Option<String> {
        self.instances.refused()
    }
}

/// What a step answered: its verdict, the attach reply, the reclaim result and the replacement's effect.
type Answer = (
    Verdict,
    Option<AttachReply>,
    Option<kestrike::failover::zone_loop::actuate::Reclaim>,
    Option<kestrike::failover::zone_loop::replace::Replaced>,
);

/// The rounds of a service that acts: each carries its survey's plan out under the standby gate and prints the
/// lines of ACT-LINES, where the zone's words and the service's own host let it (ZONE-WORDS, OWN-HOST).
pub struct Carries<A, L, J, X> {
    gate: StandbyGate,
    effects: Effects<A, L>,
    /// The loop's hold on the record of the zone's acting loop.
    holder: Holder<X>,
    /// The count of the effects' attach and detach calls at the last round's end, and `at_us` of the last
    /// round in which one was made.
    called: (u32, Option<u64>),
    /// The judgment over the words of the zone's hosts.
    words: J,
    /// The instance the assignment of the service's own host names.
    instance: String,
    /// The directory the words were judged for last, with the judgment's answer and the number the directory
    /// gives the service's own host.
    judged: Option<(Directory<ReconcilerProjection>, Words, Option<Host>)>,
    /// Why the last round carried nothing out, as printed; `None` behind a round that was carried out.
    held: Option<String>,
    /// Whether the loop's first round was entered.
    entered: bool,
    listed: Rc<RefCell<Vec<Instance>>>,
    /// Each instance a listing showed in another state than `running`: that state and `at_us` of the first
    /// round whose listing showed it. A listing that shows the instance running again drops its row.
    shown: Vec<(InstanceId, InstanceState, Option<u64>)>,
    /// The owners whose takeover fence a round's plan held, each printed once.
    fenced: Vec<(Shard, Host)>,
    /// The answer last printed for each step of the last round's outcomes.
    told: Vec<(Step, Answer)>,
    /// The effects' three counts at the last round's end, and what each rose by in that round.
    counted: (u32, u32, u32),
    rose: (u32, u32, u32),
}

struct At(Option<u64>);

impl std::fmt::Display for At {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(at_us) => write!(f, "at_us={at_us}"),
            None => f.write_str("at_us=unread"),
        }
    }
}

/// A step's kind, its shard and its host, as a line names them.
fn named(step: &Step) -> (&'static str, Shard, Option<Host>) {
    match *step {
        Step::Reserve { shard, host, .. } => ("Reserve", shard, Some(host)),
        Step::RecordAttach { shard, host, .. } => ("RecordAttach", shard, Some(host)),
        Step::Attach { shard, host, .. } => ("Attach", shard, Some(host)),
        Step::Designate { shard, host, .. } => ("Designate", shard, Some(host)),
        Step::Release { shard, host, .. } => ("Release", shard, Some(host)),
        Step::End { shard, host, .. } => ("End", shard, Some(host)),
        Step::Detach { shard, host } => ("Detach", shard, Some(host)),
        Step::ReleaseAttach { shard, host } => ("ReleaseAttach", shard, Some(host)),
        Step::Replace { shard, host, .. } => ("Replace", shard, host),
    }
}

/// The shard record of `shard` that the view read: its active volume, its owner and its standby.
fn active(view: &ZoneView, shard: Shard) -> Option<(VolumeId, Host, Option<Host>)> {
    let record = &records(view, shard)?.record;
    Some((record.active, record.owner, record.standby))
}

fn records(view: &ZoneView, shard: Shard) -> Option<&ShardRecords> {
    let held = view.shards.iter().find(|held| held.shard == shard)?;
    held.records.as_ref().ok()?.as_ref()
}

impl<A, L, J, X> Carries<A, L, J, X>
where
    J: FnMut(&Directory<ReconcilerProjection>) -> Words,
{
    fn new(
        gate: StandbyGate,
        effects: Effects<A, L>,
        (words, instance, holder): (J, String, Holder<X>),
        listed: Rc<RefCell<Vec<Instance>>>,
    ) -> Self {
        Self {
            gate,
            effects,
            holder,
            called: (0, None),
            words,
            instance,
            judged: None,
            held: None,
            entered: false,
            listed,
            shown: Vec::new(),
            fenced: Vec::new(),
            told: Vec::new(),
            counted: (0, 0, 0),
            rose: (0, 0, 0),
        }
    }

    /// Judges the zone's words for `directory` where it is another than the one judged last, and prints the
    /// answer: one line for each host whose word does not hold, or one line that every word holds (ZONE-WORDS).
    fn judge(&mut self, tick: u64, directory: &Directory<ReconcilerProjection>) {
        if (self.judged.as_ref()).is_some_and(|(judged, ..)| directory.repeats(judged)) {
            return;
        }
        let words = (self.words)(directory);
        let version = directory.version();
        for (host, cause) in words.failed() {
            cli::report(format_args!(
                "tick {tick}: act: host {}'s word for the zone does not hold: {cause}; the service plans until \
                 a directory file whose every host's word holds (directory version {version})",
                host.get()
            ));
        }
        let named = |entry: &&HostEntry| entry.instance.as_str() == self.instance;
        let own = directory.hosts().iter().find(named).map(|entry| entry.host);
        if words.failed().next().is_none() {
            let own = own.map_or("no host".to_owned(), |host| format!("host {}", host.get()));
            cli::report(format_args!(
                "tick {tick}: act: the words of the {} hosts of directory version {version} hold; this \
                 service's instance {} is {own} of it",
                words.hosts.len(),
                self.instance
            ));
        }
        self.judged = Some((directory.clone(), words, own));
    }

    /// Why this round's plan is not carried out, whole, or `None` for a round that may act: a word of the
    /// judged directory does not hold, the directory lists no host of the service's own instance, the
    /// directory lists a disk or a listed shard has no record that was read and states a shared reach
    /// (SHARED-REACH), a step's shard is owned by the service's own host (OWN-HOST), or a step's shard holds a
    /// volume that no word names (ZONE-WORDS).
    fn holds(&self, view: &ZoneView, steps: &[Step]) -> Option<String> {
        let (_, words, own) = self.judged.as_ref()?;
        if let Some((host, _)) = words.failed().next() {
            return Some(format!("the word of host {} does not hold", host.get()));
        }
        let Some(own) = *own else {
            let instance = &self.instance;
            return Some(format!(
                "the directory lists no host of this service's instance {instance}"
            ));
        };
        if let Some(disk) = view.directory.disks().first() {
            return Some(format!(
                "the directory lists a disk, {} of host {}, and this service acts for shards of shared reach \
                 alone",
                disk.volume.as_str(),
                disk.host.get()
            ));
        }
        for held in &view.shards {
            let shard = held.shard.get();
            let cause = match &held.records {
                Ok(Some(records)) if records.record.reach == Reach::Shared => continue,
                Ok(Some(records)) => format!(
                    "the record of shard {shard} states the reach {:?}, and this service acts for shards of \
                     shared reach alone",
                    records.record.reach
                ),
                Ok(None) => format!(
                    "shard {shard} has no record, and an absent record states no shared reach"
                ),
                Err(_) => format!("the record of shard {shard} was not read"),
            };
            return Some(cause);
        }
        for held in &view.shards {
            let Ok(Some(records)) = &held.records else {
                continue;
            };
            let pending =
                |receipt: &&Receipt| receipt.request.generation > records.record.generation;
            if let Some(receipt) = records.receipt.as_ref().filter(pending) {
                let phase = match receipt.phase {
                    Phase::Open => "Open".to_owned(),
                    Phase::Issued => "Issued".to_owned(),
                    Phase::Created(volume) => format!("Created {}", volume.as_str()),
                };
                let hold = match receipt.held {
                    true => ", under a hold",
                    false => "",
                };
                return Some(format!(
                    "shard {} holds a receipt that has not ended, at phase {phase}{hold}, and this service \
                     carries nothing out beside a replacement",
                    held.shard.get()
                ));
            }
        }
        for step in steps {
            let (_, shard, _) = named(step);
            let Some(held) = records(view, shard) else {
                continue;
            };
            if held.record.owner == own {
                return Some(format!(
                    "this service runs on host {}, which owns shard {}, and a loop acts for a shard from a \
                     standby's host alone",
                    own.get(),
                    shard.get()
                ));
            }
            let others = [held.spare.as_ref(), held.replacement.as_ref()];
            let others = others.into_iter().flatten().map(|record| record.volume);
            let mut volumes = std::iter::once(held.record.active).chain(others);
            if let Some(unnamed) = volumes.find(|volume| !words.names(*volume)) {
                return Some(format!(
                    "no host's word names volume {} of shard {}",
                    unnamed.as_str(),
                    shard.get()
                ));
            }
        }
        None
    }

    /// Keeps, for each instance the last listing shows outside `running`, the state and `at_us` of the first
    /// round that showed it so.
    fn note_shown(&mut self, at_us: Option<u64>) {
        let listed = self.listed.borrow();
        let down = |row: &&Instance| row.state != InstanceState::Running;
        (self.shown).retain(|(id, ..)| listed.iter().filter(down).any(|row| row.instance == *id));
        for row in listed.iter().filter(down) {
            match (self.shown.iter_mut()).find(|(id, ..)| *id == row.instance) {
                Some((_, state, _)) if *state == row.state => {}
                Some(held) => *held = (row.instance, row.state, at_us),
                None => self.shown.push((row.instance, row.state, at_us)),
            }
        }
    }

    /// Prints, once for each owner, the line of an owner host whose takeover fence the plan holds.
    fn tell_fenced(&mut self, tick: u64, view: &ZoneView, steps: &[Step], at: &At) {
        for step in steps {
            let Step::End {
                shard,
                host,
                fenced: true,
            } = *step
            else {
                continue;
            };
            let Some((volume, owner, standby)) = active(view, shard) else {
                continue;
            };
            if owner != host || self.fenced.contains(&(shard, host)) {
                continue;
            }
            self.fenced.push((shard, host));
            let of = |host: Host| view.hosts.iter().find(|held| held.entry.host == host);
            let Some(lost) = of(host) else {
                continue;
            };
            let instance = lost.entry.instance;
            let listed = self.listed.borrow();
            let provider = match listed.iter().find(|row| row.instance == instance) {
                None => "the provider's last listing holds no row of it".to_owned(),
                Some(row) => {
                    let first = (self.shown.iter()).find(|(id, ..)| *id == instance);
                    let first = first.map_or(At(None), |(.., at_us)| At(*at_us));
                    match row.state {
                        InstanceState::Running => "the provider lists it Running".to_owned(),
                        state => format!("the provider lists it {state:?}, first shown so {first}"),
                    }
                }
            };
            let report = standby.and_then(of).and_then(|held| held.report.as_deref());
            let entry = report.and_then(|report| {
                let named = |entry: &&VolumeEntry| entry.shard == shard && entry.volume == volume;
                report.entries.iter().find(named)
            });
            let refusal = match (standby, entry) {
                (Some(standby), Some(entry)) => {
                    let recovery = &entry.recovery;
                    format!(
                        "standby host {} reports kind={:?} outcome={:?} check={:?} age_us={:?}",
                        standby.get(),
                        recovery.kind,
                        recovery.outcome,
                        recovery.check,
                        recovery.age_us
                    )
                }
                (Some(standby), None) => format!(
                    "standby host {} holds no report entry of the shard's volume",
                    standby.get()
                ),
                (None, _) => "the shard record names no standby".to_owned(),
            };
            cli::report(format_args!(
                "tick {tick}: act: owner host {} of shard {} taken for lost: instance {}, volume {}, read {:?}; \
                 {refusal}; {provider}; {at}",
                host.get(),
                shard.get(),
                instance.as_str(),
                volume.as_str(),
                lost.verdict
            ));
        }
    }

    /// Prints each step's answer where it is the step's first or differs from the one printed last, and the
    /// line of a standby that a `Designate` step named.
    fn tell_steps(&mut self, tick: u64, view: Option<&ZoneView>, outcomes: &[Outcome], at: &At) {
        let mut told = Vec::with_capacity(outcomes.len());
        for outcome in outcomes {
            let answer: Answer = (
                outcome.verdict,
                outcome.reply,
                outcome.reclaim,
                outcome.replaced,
            );
            let held = self.told.iter().find(|(step, _)| *step == outcome.step);
            let printed = held.is_some_and(|(_, last)| *last == answer);
            told.push((outcome.step, answer));
            if printed {
                continue;
            }
            let (kind, shard, host) = named(&outcome.step);
            let host = host.map_or("none".to_owned(), |host| host.get().to_string());
            let volume = view.and_then(|view| active(view, shard));
            let volume = volume.map_or("unread".to_owned(), |(volume, ..)| {
                volume.as_str().to_owned()
            });
            let (verdict, reply, reclaim, replaced) = answer;
            let mut line = format!(
                "tick {tick}: act: step {kind} shard={} host={host} volume={volume} answer={verdict:?}",
                shard.get()
            );
            for (name, part) in [
                ("reply", reply.map(|reply| format!("{reply:?}"))),
                ("reclaim", reclaim.map(|reclaim| format!("{reclaim:?}"))),
                ("replaced", replaced.map(|replaced| format!("{replaced:?}"))),
            ] {
                if let Some(part) = part {
                    line.push_str(&format!(" {name}={part}"));
                }
            }
            cli::report(format_args!("{line} {at}"));
            if matches!(outcome.step, Step::Designate { .. }) && verdict == Verdict::Advance {
                cli::report(format_args!(
                    "tick {tick}: act: standby chosen: shard={} host={host} volume={volume} {at}",
                    shard.get()
                ));
            }
        }
        self.told = told;
    }

    /// Prints one line for each of the effects' counts whose rise in this round differs from its rise in the
    /// round before (NO-CREATE, NO-DELIVERY), so a refusal that stands prints once.
    fn tell_counts(&mut self, tick: u64) {
        let (refused, creates, undelivered) = self.counted;
        let now = (
            self.effects.refused.get(),
            self.effects.creates,
            self.effects.undelivered,
        );
        let rose = (
            now.0.wrapping_sub(refused),
            now.1.wrapping_sub(creates),
            now.2.wrapping_sub(undelivered),
        );
        if rose.0 != self.rose.0 && rose.0 != 0 {
            cli::report(format_args!(
                "tick {tick}: act: this service creates no volume: its provider refused {} layouts in this \
                 round, and each step that would create one stays at its alarm",
                rose.0
            ));
        }
        if rose.1 != self.rose.1 && rose.1 != 0 {
            cli::report(format_args!(
                "tick {tick}: act: this service creates no volume: its provider answered {} creates `Failed` \
                 in this round and sent none",
                rose.1
            ));
        }
        if rose.2 != self.rose.2 && rose.2 != 0 {
            cli::report(format_args!(
                "tick {tick}: act: this service hands no request to an owner host: its sink answered {} \
                 requests `Unknown` in this round",
                rose.2
            ));
        }
        (self.counted, self.rose) = (now, rose);
    }
}

impl<A, L, J, X> Acts for Carries<A, L, J, X>
where
    A: Attacher,
    L: ControlPlane,
    J: FnMut(&Directory<ReconcilerProjection>) -> Words,
    X: Exchange,
{
    fn act<S, T, C>(
        &mut self,
        zone_loop: &mut ZoneLoop<S, T>,
        survey: &Survey,
        mut round: Round<'_, C>,
    ) where
        S: Store,
        T: WatermarkLog,
        C: FnMut() -> io::Result<u64>,
    {
        let tick = survey.status().tick;
        let first = !std::mem::replace(&mut self.entered, true);
        let entered_us = round.elapsed_us();
        self.note_shown(entered_us);
        let view = survey.observation().zone.as_ref().ok();
        let mut held = match view {
            Some(view) => {
                self.judge(tick, &view.directory);
                self.holds(view, &survey.plan().steps)
            }
            None => Some("the round's survey holds no view of the zone".to_owned()),
        };
        let own = self.judged.as_ref().and_then(|(.., own)| *own);
        if let (None, Some(own)) = (&held, own) {
            // HOLD-PER-ROUND: the round's own acknowledged write of the zone's record, ahead of its first act.
            match self.holder.hold(own, first) {
                Hold::Held => {}
                Hold::TookOver(from) => cli::report(format_args!(
                    "tick {tick}: act: this loop of host {} took the zone over from host {} by the \
                     configuration's word, in the first round of its start, and carries its first step out \
                     behind that start's warm-up",
                    own.get(),
                    from.get()
                )),
                Hold::No(cause) => held = Some(cause),
                Hold::Overtaken(cause) => {
                    cli::report(format_args!(
                        "tick {tick}: act: another loop wrote the record of the zone's acting loop ahead of \
                         this round's write, which lost its condition"
                    ));
                    held = Some(cause);
                }
            }
        }
        if let Some(cause) = &held
            && self.held.as_ref() != Some(cause)
        {
            cli::report(format_args!(
                "tick {tick}: act: the round's plan is not carried out: {cause}; {}",
                At(entered_us)
            ));
        }
        self.held = held;
        let Some(view) = view.filter(|_| self.held.is_none()) else {
            return;
        };
        self.tell_fenced(tick, view, &survey.plan().steps, &At(entered_us));
        let carried = zone_loop.actuate(&self.gate, survey, &mut round, &mut self.effects);
        let returned_us = round.elapsed_us();
        if self.effects.calls != self.called.0 {
            self.called = (self.effects.calls, returned_us);
        }
        match carried {
            Ok(outcomes) => self.tell_steps(tick, Some(view), &outcomes, &At(returned_us)),
            Err(discard) => cli::report(format_args!(
                "tick {tick}: act: the round's plan is not carried out: {discard:?}; {}",
                At(returned_us)
            )),
        }
        self.tell_counts(tick);
        let behind = |at_us: u64| at_us.saturating_sub(round.now_us);
        if let (Some(entered_us), Some(returned_us)) = (entered_us, returned_us)
            && behind(returned_us) >= round.tick_us
        {
            cli::report(format_args!(
                "tick {tick}: act: the round's step returned {} us behind its survey's start, {} us of them its \
                 own, at or past tick_us ({} us)",
                behind(returned_us),
                returned_us.saturating_sub(entered_us),
                round.tick_us
            ));
        }
    }

    /// The service's last line: each attach and detach is one blocking request that returned ahead of the
    /// loop's next reading of its stop flag, so no call of this run is open at the provider.
    fn ended(&mut self) {
        match &self.effects.last {
            Some((call, reply)) => cli::report(format_args!(
                "act: the service ends with no call of it open at the provider: its last call was {call}, \
                 answered {reply}, in the round that returned {}",
                At(self.called.1)
            )),
            None => cli::report(format_args!(
                "act: the service ends with no call of it open at the provider: it sent no attach and no detach"
            )),
        }
    }
}

/// What the service takes from the one verification of its own host's assignment: the qualification of the
/// standby gate, the zone the assignment names, and the instance, by which a directory gives the host its number.
pub struct Own {
    qualification: LabQualification,
    az: String,
    instance: String,
}

impl Own {
    /// Takes the three from `assignment`, whose tag `assignment::verify` checked, with the host's answer `here`.
    pub fn of(assignment: &AuthenticatedAssignment, here: BuiltHere) -> Self {
        let fields = assignment.fields();
        Self {
            qualification: LabQualification::new(assignment, here),
            az: fields.az.clone(),
            instance: fields.instance.clone(),
        }
    }
}

/// What an acting start is given: the two premises its build states, the judgment over the zone's words where it
/// has one, what it took from its own host's assignment or why it took nothing, and the two provider clients of
/// its effects.
pub struct Start<R, J, A, L> {
    /// Whether the build's loop writes the loss fence's mark.
    pub marks: bool,
    /// The service's source of host reports, `None` for a service that has none.
    pub reports: Option<R>,
    /// The judgment over the words of the hosts a directory lists, `None` for a service that has none.
    pub words: Option<J>,
    pub own: Result<Own, String>,
    pub attacher: A,
    pub lists: L,
}

/// Runs the zone `service` configures for a configuration that holds the setting. Where the four premises of
/// `start` hold (ACT-PREMISES), each round carries its plan out under the standby gate of `start`'s own
/// assignment, over `start`'s report source and effects of its attacher and its listing. Where one is missing,
/// the start prints every missing premise and runs as the planner does, over the report source that answers no
/// host. `clock`, `wall` and `pause` are those of `run::served`.
pub fn serve<X, F, R, J, I, V, A, L>(
    service: &Service,
    table: impl FnOnce() -> Result<(X, F), String>,
    start: Start<R, J, A, L>,
    (instances, volumes): (I, V),
    (clock, wall): (impl FnMut() -> io::Result<u64>, impl FnMut() -> u64),
    pause: impl FnMut(u64, &mut dyn FnMut() -> io::Result<u64>) -> io::Result<bool>,
) -> Exit
where
    X: Exchange,
    F: FnMut() -> Option<CallFaults>,
    R: ReportSource,
    J: FnMut(&Directory<ReconcilerProjection>) -> Words,
    I: InstanceSource + Refused,
    V: VolumeSource + Refused,
    A: Attacher,
    L: ControlPlane,
{
    let config = service.bounds().config();
    let (name, zone) = (&config.name, config.zone);
    let premises = Premises {
        marks: start.marks,
        reports: start.reports.is_some(),
        words: start.words.is_some(),
        zone: start.own.as_ref().ok().map(|own| own.az.as_str()),
    };
    let missing = premises.missing(name);
    match (start.reports, start.words, start.own) {
        (Some(reports), Some(words), Ok(own)) if missing.is_empty() => {
            cli::report(format_args!(
                "act: {SETTING} is set and this start's premises hold, so each round carries its plan out behind \
                 its survey where every host's word for the zone holds and behind its own acknowledged write of \
                 the record acting#{} of the zone's acting loop. A round of a loop whose record another took \
                 can still be out at the provider for one tick and one call, so zone {name} rests on one \
                 reconciler a zone as well, which a person confirms at step 2 of RB-activation and step 3 of \
                 RB-control-plane",
                zone.0
            ));
            let listed = Rc::default();
            let effects = Effects::new(start.attacher, start.lists);
            let gate = StandbyGate::lab(&own.qualification);
            // The record of the zone's acting loop is read and written through a second handle of the
            // exchange the table opens.
            let opened: Rc<RefCell<Option<Rc<RefCell<X>>>>> = Rc::default();
            let word = service.lab_acts().and_then(|files| files.takes_over);
            let holder = Holder::new(Rc::clone(&opened), zone, word);
            let table = move || {
                let (exchange, faults) = table()?;
                let exchange = Rc::new(RefCell::new(exchange));
                *opened.borrow_mut() = Some(Rc::clone(&exchange));
                Ok((Shared(exchange), faults))
            };
            let judged = (words, own.instance, holder);
            let carries = Carries::new(gate, effects, judged, Rc::clone(&listed));
            let instances = Shown {
                instances,
                last: listed,
            };
            let sources = (reports, instances, volumes);
            run::served(service, table, sources, clock, wall, pause, carries)
        }
        (_, _, own) => {
            for premise in &missing {
                cli::report(format_args!(
                    "act: {SETTING} is set and this start plans only: {premise}"
                ));
            }
            match own {
                Ok(own) if own.az != *name => cli::report(format_args!(
                    "act: the assignment of this service's own host names zone {}, and this service's zone is \
                     {name}",
                    own.az
                )),
                Ok(_) => {}
                Err(cause) => cli::report(format_args!(
                    "act: the assignment of this service's own host gave no qualification: {cause}"
                )),
            }
            let sources = (NoReports, instances, volumes);
            let lacks = Lacks(missing.first().map(ToString::to_string));
            run::served(service, table, sources, clock, wall, pause, lacks)
        }
    }
}

/// The rounds of a start that holds the setting and lacks a premise: each carries nothing out, and the first
/// ends with the line of a round that is not carried out, which names the first premise the start lacks: the
/// missing mark, in a build that writes no loss fence's mark (ACT-PREMISES).
struct Lacks(Option<String>);

impl Acts for Lacks {
    fn act<S, T, C>(&mut self, _: &mut ZoneLoop<S, T>, survey: &Survey, mut round: Round<'_, C>)
    where
        S: Store,
        T: WatermarkLog,
        C: FnMut() -> io::Result<u64>,
    {
        if let Some(premise) = self.0.take() {
            cli::report(format_args!(
                "tick {}: act: the round's plan is not carried out: {premise}; {}",
                survey.status().tick,
                At(round.elapsed_us())
            ));
        }
    }
}

/// What the service takes from the two files the setting names, on the host `machine`: the assignment's tag
/// verifies under the host key, the host answers that it built this program (`BuiltHere::ask`), and the
/// assignment names the instance the host shows. The key is read for the one verification and held no longer.
/// Each file is read as its mode stands: the key under the rule of a key file, which the process's user owns
/// and no group and no other user may access.
///
/// # Errors
///
/// The first of those that fails, in words for the start's line, with no byte of the key.
pub fn qualified(files: &LabActs, machine: &Machine) -> Result<Own, String> {
    let key = file::read(&files.host_key, 32, Access::Private)
        .map_err(|error| format!("the host key file: {error}"))?;
    let key: [u8; 32] = (key.try_into())
        .map_err(|_| "the host key file holds another length than 32 bytes".to_owned())?;
    let bytes = file::read(&files.assignment, ASSIGNMENT_BYTES as u64, Access::Readable)
        .map_err(|error| format!("the assignment file: {error}"))?;
    let assignment = assignment::verify(&bytes, &key).map_err(|refused| {
        format!("the assignment does not verify under the host key ({refused:?})")
    })?;
    let here = BuiltHere::ask(machine).map_err(|elsewhere| elsewhere.to_string())?;
    let shown = machine.shown_instance();
    let named = &assignment.fields().instance;
    if shown.as_deref() != Some(named.as_str()) {
        let shown = shown.unwrap_or_else(|| "no instance".to_owned());
        return Err(format!(
            "the assignment names instance {named}, and the running host shows {shown}"
        ));
    }
    Ok(Own::of(&assignment, here))
}

/// The judgment of a service that has none, which names the type alone.
type NoWords = fn(&Directory<ReconcilerProjection>) -> Words;

/// The binary's acting start: the premises its own build states, which are the kernel crate's reading of the
/// fence mark's writer, the report source the service installs and no judgment over the zone's words, what the
/// setting's files give of this host's assignment, and the provider's attach and detach adapter and volume
/// listing over the service's EC2 endpoint. The adapter is built with the smallest volume shape it admits, which
/// it sends in no request: every create ends at the effects' own provider (NO-CREATE).
pub(super) fn started<X, F, I, V>(
    service: &Service,
    files: &LabActs,
    table: impl FnOnce() -> Result<(X, F), String>,
    sources: (I, V),
    clock: impl FnMut() -> io::Result<u64>,
    wall: impl FnMut() -> u64,
) -> Exit
where
    X: Exchange,
    F: FnMut() -> Option<CallFaults>,
    I: InstanceSource + Refused,
    V: VolumeSource + Refused,
{
    let spec = VolumeSpec {
        size_gib: 4,
        iops: 100,
        kms_key: None,
    };
    let client = || crate::aws::client(&service.ec2);
    let attacher = VolumeActions::new(client(), service.bounds(), spec);
    let (Some(attacher), Some(lists)) = (attacher, Volumes::new(client())) else {
        cli::report(format_args!(
            "act: {SETTING} is set and this start plans only: the provider's adapter takes no attach or detach \
             request for this zone's name"
        ));
        let (instances, volumes) = sources;
        return run::serve(service, table, instances, volumes, clock, wall);
    };
    let start = Start {
        marks: writes_fence_mark(),
        reports: None::<NoReports>,
        words: None::<NoWords>,
        own: qualified(files, &Machine::system()),
        attacher,
        lists,
    };
    let pause = |until_us, clock: &mut dyn FnMut() -> io::Result<u64>| {
        crate::signal::wait_until(until_us, clock)
    };
    serve(service, table, start, sources, (clock, wall), pause)
}

#[cfg(test)]
#[path = "lab_tests.rs"]
mod tests;
