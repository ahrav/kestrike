//! Volume faults and the zone loop's replacement.
//!
//! A stall or a loss of one volume drops the shard's serving tenure without quiesce, and the holder's restart then
//! refuses at its device step and holds. The fleet sets the control plane's evidence on the zone double: status
//! `impaired` for an impairment and state `error` for a loss. The zone loop's survey judges that listing in its own
//! volume memory, and `ZoneLoop::actuate` runs each `Step::Replace` effect: the receipt, the create on the zone
//! double's provider, the attach record, the attach request, the spare and the flip. A restarted loop starts with an
//! empty memory and finds its earlier writes. The flipped shard's owner then runs `Fresh::run` at `E = 0` on the
//! replacement's blank media and reservation table and attaches cold. The operator's `release_hold` is a harness
//! action.
//!
//! A replacement's shard record names no checkpoint until a tenure of the replacement publishes one. Its first
//! tenure attaches cold and holds a capture policy (`Fleet::duties_of`), and a cold tenure's first publication is
//! due at its open under any capture policy (`Duties::settle`), so it publishes one, and a restart or a takeover
//! that reads the record after that Publish carries a warm source of it.
//! One that reads the record before it, or over owners a case builds with no capture policy (`Fleet::plain`),
//! builds no warm source (`WarmSource::new`), and its tenure attaches cold as the fresh
//! activation's does: the bring-up formats a volume no tenure formatted and rewrites the roots of one that a tenure
//! did, and the tenure serves an empty index. Each tenure rises from the source it carries (`Fleet::opened`), and
//! the replacement's cold start is counted once, by the first tenure that serves it ([`VolumeLog::cold`]).
//!
//! The fleet takes each shard's blocker from the loop's status rows: `VolumeImpaired` for a retained impaired volume,
//! `CorrelatedHold` for a latched receipt and `DeviceFailureHold` for a shard whose restart or takeover holds at a
//! device step of a stalled or lost volume.

use crate::failover::fresh::{LocalRecords, Refusals};
use crate::failover::loss::{Phase, Receipt};
use crate::failover::poll::Holder;
use crate::failover::reconcile::OperatorRelease;
use crate::failover::record::LocalRecord;
use crate::failover::records::{Record, VolumeId, VolumeRecord};

use crate::failover::report::{RecoveryKind, RecoveryRefusal};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::Reservation;
use crate::failover::zone_loop::actuate::Outcome;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
use crate::failover::zone_loop::replace::Replaced;
use crate::storage::store::Key;

use super::super::Event;
use super::hosts::{REPORT_ROUNDS, Up};
use super::reconcile::{Aim, Ending, RESTART_ROUNDS};
use super::supervised::Supervised;
use super::{FIRST_KEY_EPOCH, Fleet, Live, Slots, Stopped, Stored};

/// The rounds the operator's release follows the latched hold by.
pub(crate) const RELEASE_ROUNDS: u64 = 20;
const SWEEP_RESENDS: u32 = 3;

pub(super) const UNREAD_AT_LOSS: &str =
    "each object's answered GET by every tenure that read ahead of the volume's loss";

thread_local! {
    /// `SEEDED` selects the initial contents of replacement media on the calling thread: `Some(seed)` selects `seeded_media(seed)`; `None` selects zeroed media.
    pub(super) static SEEDED: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[must_use = "the replacement media return to zeros once the guard drops"]
pub(super) struct Seeded(std::marker::PhantomData<*const ()>);

impl Seeded {
    pub(super) fn hold(seed: u64) -> Self {
        assert_eq!(SEEDED.get(), None, "the replacement media are seeded once");
        SEEDED.set(Some(seed));
        Self(std::marker::PhantomData)
    }
}

impl Drop for Seeded {
    fn drop(&mut self) {
        SEEDED.set(None);
    }
}
/// The rounds after the injector's last volume fault at which the operator releases with no hold read. They leave a
/// hold several survey turns to latch first.
pub(crate) const UNHELD_ROUNDS: u64 = 64;

/// The state of a shard's volume, as the injector set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Device {
    Up,
    Stalled,
    Lost,
}

/// The write of the replacement steps that a crash-table cell ends. `CreateOpen` is the issue write of
/// `create_replacement`, `CreateIssued` its volume-record create and `CreateCreated` its write of the created volume
/// into the receipt. `Replacement`, `RecordAttach` and `AddSpare` are the one receipt or volume-record write of their
/// step. `Flip` is the shard-record write of the flip step; the volume-record writes that step makes before it pass
/// with no cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Boundary {
    Replacement,
    CreateOpen,
    CreateIssued,
    CreateCreated,
    RecordAttach,
    AddSpare,
    Flip,
}

impl Boundary {
    pub(crate) const ALL: [Self; 7] = [
        Self::Replacement,
        Self::CreateOpen,
        Self::CreateIssued,
        Self::CreateCreated,
        Self::RecordAttach,
        Self::AddSpare,
        Self::Flip,
    ];
}

/// On `tiny`, after the loss of s0's volume, reconciler 0 crashes in the step of `boundary`, right after that write
/// ends as `ending`, and restarts `down_rounds` rounds later. After an
/// acknowledged write the step's next write, when it has one, does not commit, as when the crash precedes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ReplaceCell {
    pub(crate) boundary: Boundary,
    pub(crate) ending: Ending,
}

impl ReplaceCell {
    /// Every cell, each boundary's three endings in turn.
    pub(crate) fn all() -> Vec<Self> {
        let cells = Boundary::ALL.into_iter().flat_map(|boundary| {
            Ending::ALL
                .into_iter()
                .map(move |ending| Self { boundary, ending })
        });
        cells.collect()
    }

    /// The cell's byte in the run identity.
    pub(crate) fn code(self) -> u8 {
        let boundary = Boundary::ALL.iter().position(|&of| of == self.boundary);
        let ending = Ending::ALL.iter().position(|&of| of == self.ending);
        (boundary.expect("a boundary") * 3 + ending.expect("an ending")) as u8
    }

    pub(crate) fn name(self) -> String {
        format!("replace-{:?}-{:?}", self.boundary, self.ending).to_lowercase()
    }

    /// Whether the cell's crash follows the flip's landed shard-record write, acknowledged or with its reply unknown.
    /// Such a crash precedes the displaced volume's retirement and strands that volume.
    pub(crate) fn strands(self) -> bool {
        self.boundary == Boundary::Flip && self.ending != Ending::Lost
    }

    pub(crate) fn down_rounds(self) -> u64 {
        let second_survey =
            crate::failover::records::delta_blocks(&crate::storage::warm_sim::layout());
        let served = if self.strands() {
            REPORT_ROUNDS + second_survey
        } else {
            0
        };
        RESTART_ROUNDS + served
    }
}

/// What a host's restart of a shard ended in.
pub(super) enum Restarted {
    /// The record read before the incarnation named another owner. `check` is the waiting role from the role read,
    /// the blocker of a refusal, or the error of a failed role read; `None` when the incarnation acquired a tenure,
    /// which is dropped unserved.
    /// `attempts` is that record's attempt count.
    Deposed {
        check: Option<String>,
        attempts: u32,
    },
    /// The host was down, or the restart held at a refusal.
    Held,
    /// The tenure's bring-up joined the bring-ups in progress ([`super::owners::Rise`]); its recovery is accounted
    /// once its client session is active.
    Rising,
}

/// What a crash-table cell's step left when its crash ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CrashPoint {
    /// The store commits the step made.
    pub(crate) commits: usize,
    /// The provider's calls up to the crash.
    pub(crate) calls: usize,
    /// The phase of the shard's replacement receipt, `None` while the store holds no receipt.
    pub(crate) receipt: Option<Phase>,
}

/// The recovery a held restart, takeover or fresh activation reports: its kind and refusal, as the production mapping
/// of the refusal gives them, the start of the incarnation that last held, on the host agents' clock
/// ([`Fleet::detector_now`]) at the round it held, and the member's recovery attempts on the cell's volume since its
/// host booted ([`Cell::attempt`](super::Cell::attempt)). `refusal` is `None` for a sequence that succeeded while its
/// fencer still held a command (DEVICE-FAILURE-HOLD in `host::recover`): that attempt stays running, so its status
/// names no check and holds its recovery slot.
///
/// `kind` is the sequence the held incarnation ran, which the report's label names. `activation` says which model
/// step the hold belongs to, and the two differ for a retry: a fresh activation that ended after its own bump
/// retries in the restart role, so its retry's hold reports kind `Restart` and is still the activation's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) kind: RecoveryKind,
    pub(crate) refusal: Option<RecoveryRefusal>,
    pub(crate) started_us: u64,
    pub(crate) attempts: u32,
    /// Whether the hold is a fresh activation's or its retry's ([`Fleet::activate_fresh`]): the replacement never
    /// attached. While the record still names that replacement active and the member's host owner, the hold's rerun
    /// is the activation's retry, which brings the tenure up cold ([`Fleet::queue_held`]), and a crash of the
    /// member's host leaves the activation due and no tenure to restart ([`Fleet::lose_host`]).
    pub(crate) activation: bool,
    pub(crate) target: Option<Target>,
    /// The round since the hosts started in which [`Fleet::held`] recorded the hold, and zero until then.
    pub(crate) since: u64,
    /// Whether the held incarnation followed a loss of its shard's tenure, and the round its recovery counted from
    /// ([`Fleet::rerun_starts`]), none for one that counts from its own start. The rerun arm hands both to the entry
    /// of the process's next incarnation ([`Fleet::queue_held`]), as an exit that names a rerun hands them on
    /// ([`Fleet::queue_rerun`]).
    pub(crate) after_loss: bool,
    pub(crate) rerun_from: Option<u64>,
}

impl Held {
    /// The hold of a production restart whose `Ended` carries `refusal`: one attempt, started at zero until
    /// [`Fleet::held`] records it.
    pub(crate) fn of_restart(refusal: Option<RecoveryRefusal>) -> Self {
        Self {
            kind: RecoveryKind::Restart,
            refusal,
            started_us: 0,
            attempts: 1,
            activation: false,
            target: None,
            since: 0,
            after_loss: true,
            rerun_from: None,
        }
    }

    /// The hold of a `host::recover` incarnation whose role read returned `role` and whose `Ended` carries
    /// `refusal`, as [`Held::of_restart`] builds a restart's. Its kind is the sequence `host::recover` runs for
    /// `role`: the restart for `Role::Restart` and the fresh first acquisition for `Role::Fresh`.
    ///
    /// # Panics
    ///
    /// When `role` is a waiting or retired role: `host::recover` runs no sequence for one, and only a sequence ends
    /// `Exit::Held`.
    pub(crate) fn of_role(role: crate::host::Role, refusal: Option<RecoveryRefusal>) -> Self {
        let kind = match role {
            crate::host::Role::Restart => RecoveryKind::Restart,
            crate::host::Role::Fresh => RecoveryKind::Fresh,
            waiting => {
                panic!("an incarnation that read {waiting:?} ran no sequence and holds nothing")
            }
        };
        Self {
            kind,
            ..Self::of_restart(refusal)
        }
    }

    /// The hold of a fresh activation's incarnation, or of its retry's: [`Held::of_role`] with the mark that the
    /// hold is an activation's ([`Held::activation`]).
    pub(crate) fn of_activation(role: crate::host::Role, refusal: Option<RecoveryRefusal>) -> Self {
        Self {
            activation: true,
            ..Self::of_role(role, refusal)
        }
    }

    /// The hold of a production takeover whose `Ended` carries `refusal`, as [`Held::of_restart`] builds a restart's.
    pub(crate) fn of_takeover(refusal: Option<RecoveryRefusal>) -> Self {
        Self {
            kind: RecoveryKind::Takeover,
            ..Self::of_restart(refusal)
        }
    }

    /// The hold's recovery status: `attempts` attempts, the last of kind `kind` started at `started_us` and refused
    /// with `refusal`, or still running with no refusal, so its age at a turn is that turn's time less the last
    /// incarnation's start.
    pub(crate) fn status(self) -> crate::failover::report::RecoveryStatus {
        let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
        for _ in 0..self.attempts {
            status.start(self.kind, self.started_us);
        }
        if let Some(refusal) = self.refusal {
            status.refuse(refusal);
        }
        status
    }
}

/// The volume faults and replacement steps of one run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VolumeLog {
    /// Each volume whose record reads `Active` at the end of the run while no shard record names it active or spare:
    /// a displaced volume a crash between its replacement's flip and its retirement stranded. The operator clears
    /// it with `Reconciler::retire(shard, displaced)` and then `Reconciler::release_hold` for the latched receipt.
    pub(crate) stranded: Vec<VolumeId>,
    /// The shards whose volume stalled, and those whose volume the injector marked lost or the operator retired
    /// through RB-retirement exit B ([`Fleet::serve_retirement`]).
    pub(crate) stalled: Vec<u32>,
    pub(crate) lost: Vec<u32>,
    /// Each stall's shard, the versions its shard record held when the stall began and, once the stall closed, the
    /// versions it held then, in stall order: the stall's window opens at the next version and ends at the closing
    /// count. A stall closes when a tenure serves its shard over a volume that is up after its clearing, by a
    /// restart, a takeover or a first activation, or when its shard stalls again.
    pub(crate) stall_versions: Vec<(u32, usize, Option<usize>)>,
    /// Status rows that newly named `VolumeImpaired` for a shard.
    pub(crate) retained: u32,
    /// Replacement receipts a decide call first read held.
    pub(crate) latched: u32,
    /// Create steps that refused `Held` over a receipt no decide call had read held: the step latched the hold itself.
    pub(crate) latched_at_create: u32,
    pub(crate) released: u32,
    /// The shards whose held replacement receipt read unreleased before the operator's release and released after it.
    pub(crate) cleared: Vec<u32>,
    /// The provider's calls when the operator released the hold.
    pub(crate) calls_at_release: Option<usize>,
    /// The provider's calls, the volumes it made, and each volume a create step returned with its shard.
    pub(crate) calls: usize,
    pub(crate) made: usize,
    pub(crate) created: Vec<(u32, String)>,
    /// The provider's volumes in creation order, each after the token of its create call.
    pub(crate) provided: Vec<(String, VolumeId)>,
    /// Flips this run's reconcilers committed and were acknowledged for.
    pub(crate) flipped: u32,
    /// Each retirement request the operator served through RB-retirement exit B ([`Fleet::serve_retirement`]), by
    /// shard, with the shard's flip requests until then and whether the displaced volume's retirement committed.
    pub(crate) served_retirements: Vec<(u32, usize, bool)>,
    /// The shard of each replacement volume a tenure served, counted once a replacement by the first tenure that
    /// served it: the fresh activation's, or the restart's or the takeover's that followed an activation whose
    /// tenure a crash dropped while it rose. That tenure attached cold.
    pub(crate) cold: Vec<u32>,
    /// Fresh activations that refused, by check.
    pub(crate) fresh_refused: Vec<String>,
    /// The crash-table cells whose crash ran, by name.
    pub(crate) crashed: Vec<String>,
    /// What the step of each crash that ran left, in the order of `crashed`.
    pub(crate) crash_points: Vec<CrashPoint>,
    /// The round a receipt was first read held or a create step first refused `Held`.
    pub(crate) held_since: Option<u64>,
    /// The round of the injector's last loss or impairment of a volume.
    pub(crate) faulted_at: Option<u64>,
    /// Each span of rounds from the injector's impairment of a shard's volume to its heal, in the order the spans
    /// opened: the shard, the round the impairment fired, from which a zone double lists the volume `impaired`, and,
    /// once the heal listed it `ok` again, the round of that heal, each counted from the first host round, as an
    /// episode's firing is. A span with no heal is in force when the run ends. An impairment that fires on a shard
    /// whose span is open joins that span, and the first heal closes it, as the double's one listing of the volume
    /// reads.
    pub(crate) impaired: Vec<(u32, u64, Option<u64>)>,
    /// The round of the injector's last loss of a volume.
    pub(crate) lost_at: Option<u64>,
    /// The device commands a window of device errors failed.
    pub(crate) errored: u32,
    /// Each restart that served through its lineage arm: the shard, the host, and the round counted from the first
    /// host round, as a designation's round is.
    pub(crate) arm: Vec<(u32, u64, u64)>,
}

/// During fresh activation, the host binds this record to the replacement volume.
struct FreshLocal(LocalRecord, super::owners::Hold);

impl crate::failover::restart::LocalSource for FreshLocal {
    fn local(&self) -> Result<LocalRecord, crate::failover::restart::Local> {
        Ok(self.0.clone())
    }
}

impl LocalRecords for FreshLocal {
    fn persist(
        &mut self,
        _: &Holder,
        attempt: u32,
        key: crate::failover::identity::Key,
    ) -> Result<LocalRecord, crate::failover::admission::AdmissionError> {
        use crate::failover::admission::AdmissionError;
        match attempt {
            0 if self.0.pair().key != key => Err(AdmissionError::Key),
            0 => Ok(self.0.clone()),
            _ => Err(AdmissionError::AttemptConsumed),
        }
    }

    fn retain_refusal(
        &mut self,
        _: &LocalRecord,
    ) -> Result<(), crate::failover::admission::AdmissionError> {
        Ok(())
    }
}

impl crate::failover::single_reach::HoldSource for FreshLocal {
    fn held(&self, _: &LocalRecord) -> Result<bool, crate::failover::restart::Local> {
        Ok(self.1.get())
    }

    fn release_held(
        &self,
        _: &LocalRecord,
    ) -> Result<(), crate::failover::admission::AdmissionError> {
        self.1.set(false);
        Ok(())
    }
}

impl crate::failover::single_reach::HoldRecords for FreshLocal {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), crate::failover::admission::AdmissionError> {
        self.1.set(true);
        Ok(())
    }

    fn release_hold(
        &mut self,
        _: &LocalRecord,
    ) -> Result<(), crate::failover::admission::AdmissionError> {
        self.1.set(false);
        Ok(())
    }
}

fn condition(state: ListedVolumeState, status: VolumeStatus) -> VolumeCondition {
    VolumeCondition { state, status }
}

impl Fleet<'_> {
    /// A shard's loss flip awaits its fence when its unheld receipt, at the generation after the shard record's,
    /// holds the shard record's spare in `Phase::Created`.
    pub(super) fn fencing(&self) -> bool {
        (0..self.cells.len()).any(|at| {
            let record = self.record_now(at);
            let Some(receipt) = self.receipt_now(at) else {
                return false;
            };
            let next = receipt.request.generation.get() == record.generation.get() + 1;
            let named =
                (record.spare).is_some_and(|(spare, _)| receipt.phase == Phase::Created(spare));
            next && named && !receipt.held
        })
    }

    pub(super) fn receipt_now(&self, at: usize) -> Option<Receipt> {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Replacement(self.cells[at].placement.shard))?;
        Some(Receipt::decode(&item.value).expect("a stored receipt"))
    }

    pub(super) fn volume_record(&self, volume: VolumeId) -> Option<VolumeRecord> {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Volume(volume))?;
        Some(VolumeRecord::decode(&item.value).expect("a stored volume record"))
    }

    fn set_condition(&mut self, at: usize, condition: VolumeCondition) {
        let volume = self.cells[at].placement.volume;
        if let Some(zone) = self.double(self.zone_of(at)) {
            zone.volume(volume, condition);
        }
    }

    /// The injector's stall or loss of cell `at`'s volume: the serving tenure drops without quiesce, the holder's
    /// incarnation runs its role read and `host::recover` over a device that completes no reservation command, and a
    /// loss window opens for the shards that serve. The faulted shard has no tenure, so the episode offers it no
    /// GET.
    pub(super) fn fail_volume<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        at: usize,
        device: Device,
    ) -> Result<(), Stopped> {
        self.drain(live)?;
        if device == Device::Lost {
            // The history's grouped judgement needs a tenure that read before a damage row to have read every object,
            // those published during the sweep's own turns included.
            self.sweep_before_loss(live, at)?;
        }
        if let Some(serving) = live[at].take() {
            let counted = !self.rising_at(at);
            self.cells[at].close(&serving, counted);
        }
        let shard = self.cells[at].placement.shard;
        self.cells[at].device = device;
        self.cells[at].lost_at = Some(self.round);
        self.volumes.faulted_at = Some(self.round);
        self.open_fault(shard);
        match device {
            Device::Lost => {
                self.volumes.lost.push(shard.get());
                self.volumes.lost_at = Some(self.round);
                self.record_loss(at)?;
                let lost = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
                // The plant changes the run only where a zone double lists the volume.
                let listed = self.config.planted_at(super::Plant::LostListedHealthy, at);
                self.planted |= listed && self.double(self.zone_of(at)).is_some();
                if !listed {
                    self.set_condition(at, lost);
                }
            }
            _ => {
                self.volumes.stalled.push(shard.get());
                let versions = self.store.0.borrow().versions(&Key::Shard(shard)).len();
                self.close_stall(shard);
                self.volumes
                    .stall_versions
                    .push((shard.get(), versions, None));
            }
        }
        self.crashes += 1;
        let member = self.cells[at].holder;
        // A parked holder's process stays parked through the fault.
        if self.parked_on(at).contains(&member) {
            return self.open_loss(live, vec![at], super::hosts::Ends::Hosts);
        }
        let (pair, local) = self.cells[at]
            .local_of(member)
            .expect("the holder's local record");
        // A park that ended in a turn of the drains above frees its slot before this incarnation takes one.
        self.free_unparked(slots);
        // Under the rerun arm a hold of the process can stand with its next incarnation queued. This incarnation
        // replaces both, as a restart's does, and takes over what is open of them.
        let returns = self.held_rerun_rounds.is_some() && self.replace_held(at, member);
        let ground = slots.take(member);
        let mut client = self.client(member);
        let mut local = super::owners::OwnerLocal(local, self.cells[at].hold.clone());
        let mut plane = crate::failover::fresh::tests::plane();
        let mut refusals = Refusals::default();
        let sources = (&mut local, &mut plane, &mut refusals);
        let of = self.topology.members[member];
        let cell = (&self.cells[at], of, pair);
        let started = self.start(member, at);
        let (ended, role, _) =
            super::owners::incarnate_read(cell, started, ground.0, &mut client, sources);
        self.note_ended(member, at, &ended);
        slots.put_back(member, ground.0);
        // A restart over a device that completes no reservation command acquires no tenure. A failed role read, or
        // a role that names another owner, is the shard's blocker; an incarnation that ended `Exit::Held` holds with
        // its refusal's class. The loss opens whichever check ended the incarnation.
        match ended {
            super::owners::Incarnation::Ended(exit, refusal) => {
                let flip = matches!(exit, crate::host::Exit::Retire(_));
                self.cells[at].refuse(super::owners::blocker(&exit, refusal), flip);
                if let crate::host::Exit::Held { recovery } = exit {
                    let role = role.expect("the role an ended incarnation read");
                    self.held_as_marked(at, member, Held::of_role(role, refusal), recovery);
                }
                self.queue_rerun(at, member, &exit, true);
            }
            super::owners::Incarnation::Unread(error) => {
                self.cells[at].refuse(format!("{error:?}"), false);
                let records = crate::host::Exit::Rerun(crate::host::Rerun::Records);
                self.queue_rerun(at, member, &records, true);
            }
            super::owners::Incarnation::Waits(role) => {
                self.cells[at].refuse(format!("{role:?}"), false);
                self.publish_role(at, member, role);
            }
            super::owners::Incarnation::Tenure(..) => {
                panic!(
                    "a restart over a device that completes no reservation command acquired a tenure"
                )
            }
        }
        if returns && self.refused.contains_key(&(at, member)) {
            self.returning.insert((at, member));
        }
        self.open_loss(live, vec![at], super::hosts::Ends::Hosts)
    }

    pub(super) fn sweep_before_loss(
        &mut self,
        live: &mut Live<'_>,
        at: usize,
    ) -> Result<(), Stopped> {
        let waited = "an answered GET ahead of the volume's loss";
        let mut asked_in_round = std::collections::BTreeMap::new();
        let mut resends = SWEEP_RESENDS;
        let tenure = live[at].as_ref().map(|serving| serving.tenure);
        while let Some(tenure) = tenure
            && live[at].as_ref().map(|serving| serving.tenure) == Some(tenure)
        {
            let world = &self.cells[at].world;
            let answered = (world.events.iter()).filter_map(Event::answered);
            let read: Vec<u8> = (answered.filter(|&(by, _)| by == tenure))
                .map(|(_, n)| n)
                .collect();
            let mut listed = world.objects.iter().map(|object| object.n);
            let unasked = (listed.clone()).find(|n| !asked_in_round.contains_key(n));
            let unread = listed.find(|n| !read.is_empty() && !read.contains(n));
            let Some(n) = unasked.or(unread) else {
                break;
            };
            if let Some(&round) = asked_in_round.get(&n) {
                if resends == 0 {
                    return Err(self.stalled(Some(at), waited));
                }
                if round == self.round {
                    self.turns_while(live, (Some(at), waited), |fleet, _| fleet.round == round)?;
                    continue;
                }
                resends -= 1;
            }
            asked_in_round.insert(n, self.round);
            self.send(live, at, n, super::Purpose::Sweep);
            self.drain(live)?;
        }
        Ok(())
    }

    /// Records the loss of cell `at`'s whole volume in the shard's history. The history's grouped judgement needs an
    /// answered read of every object the history names from each tenure with an answered read before the loss
    /// (`World::unread_ahead`).
    ///
    /// # Errors
    ///
    /// `record_loss` returns `Stopped::Stalled` before it appends `Event::VolumeLost` when a tenure lacks a required
    /// answered read.
    pub(super) fn record_loss(&mut self, at: usize) -> Result<(), Stopped> {
        let world = &mut self.cells[at].world;
        if world.unread_ahead(world.events.len()).is_some() {
            return Err(self.stalled(Some(at), UNREAD_AT_LOSS));
        }
        world.events.push(Event::VolumeLost);
        Ok(())
    }

    /// Closes the open stall window of `shard` at the versions its shard record holds now.
    pub(super) fn close_stall(&mut self, shard: crate::net::ownership::Shard) {
        let versions = self.store.0.borrow().versions(&Key::Shard(shard)).len();
        let open = (self.volumes.stall_versions.iter_mut())
            .rev()
            .find(|(of, _, until)| *of == shard.get() && until.is_none());
        if let Some((_, _, until)) = open {
            *until = Some(versions);
        }
    }

    /// Opening a fault records `self.round` as its start. Reopening it preserves the original start round.
    pub(super) fn open_fault(&mut self, shard: crate::net::ownership::Shard) {
        let shard = shard.get();
        let mut faults = self.volume_faults.iter();
        if !faults.any(|&(of, _, ended)| of == shard && ended.is_none()) {
            self.volume_faults.push((shard, self.round, None));
        }
    }

    /// A stall's fault ends at `self.round`. The fault stays open if `self.volumes.lost` contains the shard.
    pub(super) fn close_fault(&mut self, shard: crate::net::ownership::Shard) {
        let (shard, round) = (shard.get(), self.round);
        if self.volumes.lost.contains(&shard) {
            return;
        }
        let faults = self.volume_faults.iter_mut();
        for (_, _, ended) in faults.filter(|(of, _, ended)| *of == shard && ended.is_none()) {
            *ended = Some(round);
        }
    }

    /// Whether the fleet rounds `from..=to` overlap a fault of `shard`'s volume. A closed stall interval includes its
    /// start and end rounds. An open fault overlaps any range whose `to` is at or after its start round.
    pub(super) fn faulted_during(&self, shard: u32, (from, to): (u64, u64)) -> bool {
        self.volume_faults.iter().any(|&(of, began, ended)| {
            of == shard && began <= to && ended.is_none_or(|ended| from <= ended)
        })
    }

    /// The stall of cell `at`'s volume cleared: the host the shard record names owner is due its restart.
    pub(super) fn unstall(&mut self, at: usize) {
        self.cells[at].device = Device::Up;
        let round = self.round - self.host_start;
        self.cells[at].given_back.push(round);
        self.restarts.push_back(at);
    }

    /// The injector's impairment of cell `at`'s volume when `on`, and its heal otherwise: the zone double lists the
    /// volume `impaired`, or `ok` again, and the volume log opens or closes the shard's span
    /// ([`VolumeLog::impaired`]).
    pub(super) fn impair(&mut self, at: usize, on: bool) {
        let status = match on {
            true => VolumeStatus::Impaired,
            false => VolumeStatus::Ok,
        };
        if on {
            self.volumes.faulted_at = Some(self.round);
        }
        let (shard, round) = (
            self.cells[at].placement.shard.get(),
            self.round - self.host_start,
        );
        let spans = &mut self.volumes.impaired;
        let open = (spans.iter_mut()).rfind(|(of, _, healed)| *of == shard && healed.is_none());
        match (on, open) {
            (true, None) => spans.push((shard, round, None)),
            (false, Some((.., healed))) => *healed = Some(round),
            _ => {}
        }
        self.set_condition(at, condition(ListedVolumeState::InUse, status));
    }

    /// Lists cell `at`'s volume in state `error` when `error`, and healthy otherwise.
    pub(super) fn list_state(&mut self, at: usize, error: bool) {
        let listed = match error {
            true => condition(ListedVolumeState::Error, VolumeStatus::Impaired),
            false => condition(ListedVolumeState::InUse, VolumeStatus::Ok),
        };
        self.set_condition(at, listed);
    }

    /// The operator's `release_hold` of cell `at`'s receipt, with the provider's call count before it. The count is
    /// taken with or without a receipt to release.
    pub(super) fn release_hold(&mut self, at: usize) {
        self.volumes.calls_at_release = Some(self.provider_calls());
        let Some(receipt) = self.receipt_now(at) else {
            return;
        };
        let mut reconciler = self.recon_client(0);
        let released = reconciler.release_hold(&OperatorRelease::diagnosed(), receipt.request);
        let released = released.is_ok_and(|read| read.value().released);
        self.volumes.released += u32::from(released);
        if released && receipt.held && !receipt.released {
            let shard = self.cells[at].placement.shard.get();
            self.volumes.cleared.push(shard);
        }
    }

    /// The operator's exit B of RB-retirement for cell `at`, whose owner parked with a retirement request on its
    /// volume's stored format, with the spare on the named standby's host: the flip ([`Fleet::flip_to_spare`]) and
    /// then the refused volume's retirement ([`Fleet::retire_refused`]). The flipped shard's owner then starts on the
    /// spare cold ([`Fleet::activate_fresh`]). A step that refuses ends the act and leaves the request standing.
    pub(super) fn serve_retirement(&mut self, at: usize) {
        let Some(host) = self.record_now(at).standby else {
            return;
        };
        if let Some(refused) = self.flip_to_spare(at, host, false) {
            self.retire_refused(at, refused);
        }
    }

    /// Exit B's steps up to the flip, for cell `at` and a spare on `host`: once a shard read holds the parked
    /// tenure's `(g, owner, E)` with that volume active, the zone double's provider creates a spare, which the
    /// reconciler provisions with the shard named on its record, as a create under the shard's replacement receipt
    /// leaves it, and records attached to `host`, and which the zone double then lists attached to that host's
    /// instance alone (LISTED-SPARE); the reconciler names it the shard's spare, and `flip_for` serves the request
    /// under the operator's release. Returns the refused volume once the flip committed. With `parked`, the flip's
    /// shard write is delayed: the store parks it (`reconcile::Parking`), `flip_for` returns the unknown reply, and
    /// the refused volume is returned with the shard record still naming it active. A step that refuses returns
    /// `None` and leaves the request standing.
    pub(super) fn flip_to_spare(
        &mut self,
        at: usize,
        host: crate::failover::records::Host,
        parked: bool,
    ) -> Option<VolumeId> {
        use crate::failover::loss::Provider as _;
        use crate::failover::reconcile::{ReconcileError, Reconciler};
        use crate::failover::retire::{Retirement, Role, Target, Trigger};
        use crate::storage::store::sim::MemLog;
        use crate::storage::store::{Client, StoreError};
        // The operator serves a request a host raised, and nothing on a shard that raised none.
        if self.cells[at].flip_requests == 0 {
            return None;
        }
        let record = self.record_now(at);
        let (shard, target, refused) = (record.shard, Target::of(&record), record.active);
        let layout = self.volume_record(refused).map(|held| held.layout)?;
        let zone = self.zone_of(at);
        let double = self.double(zone)?;
        let token = format!("spare-{}", shard.get());
        let spare = double.provider.create(&token, layout).ok()?;
        let available = VolumeCondition {
            state: ListedVolumeState::Available,
            status: VolumeStatus::Ok,
        };
        double.volume(spare, available);
        let mut reconciler = self.recon_client(0);
        reconciler
            .provision(
                shard,
                spare,
                layout,
                crate::failover::records::Reach::Shared,
            )
            .ok()?;
        let era = crate::failover::records::ERA;
        let attached = reconciler.record_attach(spare, host, era).ok()?;
        let instance = crate::failover::sim::instance_of_host(host);
        if let Some(double) = self.double(zone) {
            double.attach(spare, instance);
        }
        reconciler.add_spare(shard, target, &attached).ok()?;
        let trigger = Trigger::Format { version: 0x8003 };
        let request = Retirement::new(shard, refused, Role::Active, target, trigger)?;
        let release = OperatorRelease::diagnosed();
        if !parked {
            reconciler.flip_for(&release, shard, &request).ok()?;
            return Some(refused);
        }
        let parking = super::reconcile::Parking {
            inner: self.recon_store(0),
            key: Key::Shard(shard),
        };
        let client = Client::open(parking, MemLog::default());
        let mut delayed = Reconciler::new(client.expect("the operator's store client"));
        let flipped = delayed.flip_for(&release, shard, &request);
        let unknown = Err(ReconcileError::Store(StoreError::Unknown));
        (flipped == unknown).then_some(refused)
    }

    /// Exit B's last step for cell `at`, whose shard record names the spare active: `retire` retires `refused`, the
    /// volume the flip displaced.
    pub(super) fn retire_refused(&mut self, at: usize, refused: VolumeId) {
        let record = self.record_now(at);
        let (shard, spare) = (record.shard, record.active);
        let retired = self.recon_client(0).retire(shard, refused);
        let requests = self.cells[at].flip_requests;
        self.volumes
            .served_retirements
            .push((shard.get(), requests, retired.is_ok()));
        // The retired volume's cached objects are lost to the cache, as a lost volume's are, and the oracles judge
        // the shard as one whose volume was replaced: by the created volume, and by the whole volume's damage in the
        // shard's history.
        self.volumes.lost.push(shard.get());
        self.open_fault(shard);
        let spare = spare.as_str().to_owned();
        self.volumes.created.push((shard.get(), spare));
        self.cells[at].world.events.push(Event::VolumeLost);
    }

    /// The zone doubles' provider calls.
    pub(super) fn provider_calls(&self) -> usize {
        self.zones.iter().map(|double| double.provider.calls).sum()
    }

    /// The provider calls of `zone`'s double, zero in a fleet without zone doubles.
    pub(super) fn zone_provider_calls(&self, zone: crate::failover::standbys::Zone) -> usize {
        if self.zones.is_empty() {
            return 0;
        }
        let double = self.zones.iter().find(|double| double.zone == zone);
        let double = double.expect("a repairing fleet's zone double for the zone");
        double.provider.calls
    }

    /// Keeps the hold of a restart, takeover or fresh activation of cell `at` by `member` whose incarnation ended
    /// `Exit::Held`, with its refusal's class, or with no refusal for a sequence that succeeded while its fencer kept
    /// a command, as one more recovery attempt of the member on the cell, started at this round on the host agents'
    /// clock. `member`'s next report carries the held entry `host::held_status` builds for the hold, if any, from
    /// which the loop's status names the shard's blocker.
    /// A hold other than `RecordedHolder` joins the cell's device holds, which the survey's device-hold guard reads,
    /// while the volume is stalled or lost, and a hold with no refusal joins them on any device state, since its
    /// fencer keeps a command; any other hold ends the member's earlier device hold. A fleet with no reconciler keeps
    /// no device hold.
    /// Under `UnrefusedHold` the planted cell keeps no hold whose incarnation carries no refusal.
    /// An activation's hold ([`Held::activation`]), of either kind, sets the boundary of the activation's retry
    /// (`Cell::fresh_from`) to the count of the shard record's versions committed so far.
    pub(super) fn held(&mut self, at: usize, member: usize, recovery: Held) {
        if recovery.refusal.is_none() && self.config.planted_at(super::Plant::UnrefusedHold, at) {
            self.planted = true;
            return;
        }
        // The new hold replaces the process's earlier one, a returned host's included.
        self.held_returns.remove(&(at, member));
        let check = recovery.status().recovery(0).check;
        let recorded = check == Some(crate::failover::report::RecoveryCheck::RecordedHolder);
        let kept = recovery.refusal.is_none();
        let device_hold =
            self.repairs() && !recorded && (self.cells[at].device != Device::Up || kept);
        match device_hold {
            true => self.cells[at].device_holds.insert(member),
            false => self.cells[at].device_holds.remove(&member),
        };
        let started_us = self.detector_now();
        if recovery.activation {
            self.cells[at].fresh_from = self.cells[at].history(&self.store).len();
        }
        let target = (recovery.target).unwrap_or_else(|| Target::of(&self.record_now(at)));
        let cell = &mut self.cells[at];
        let attempts = cell.attempt(member);
        cell.held.retain(|(of, _)| *of != member);
        let recovery = Held {
            started_us,
            attempts,
            target: Some(target),
            since: self.round - self.host_start,
            rerun_from: cell.rerun_from,
            ..recovery
        };
        cell.held.push((member, recovery));
    }

    /// [`Fleet::held`] for an incarnation the production composition just ran for `member` on cell `at`. Under the
    /// fleet's rerun arm ([`Fleet::held_rerun_rounds`]) the process's next incarnation is queued here
    /// ([`Fleet::queue_held`]): its entry is due that many rounds behind this round, in which the incarnation
    /// ended, and the host loop gives it its turn at its first pass at or behind the due round in which its host is
    /// not paused; a turn that finds no free tenure slot runs no incarnation ([`Fleet::rerun_refused`]). The hold
    /// and the device of the cell's volume stay as they are.
    ///
    /// # Panics
    ///
    /// When the hold's own mapping and the composition disagree: the status `recovery` builds reads another kind,
    /// outcome, check, next step or store class than the status `host::recover` or `host::stand_by` marked for the
    /// incarnation ([`Cell::marked`](super::Cell::marked)).
    pub(super) fn held_as_marked(
        &mut self,
        at: usize,
        member: usize,
        recovery: Held,
        target: Target,
    ) {
        let recovery = Held {
            target: Some(target),
            ..recovery
        };
        let host = self.topology.members[member].host;
        let marked = self.cells[at].marked(host).recovery(0);
        let built = recovery.status().recovery(0);
        assert_eq!(
            (
                built.kind,
                built.outcome,
                built.check,
                built.next,
                built.store
            ),
            (
                marked.kind,
                marked.outcome,
                marked.check,
                marked.next,
                marked.store
            ),
            "cell {at}: the hold of member {member} and the composition's marks name one recovery"
        );
        self.held(at, member, recovery);
        let cell = &mut self.cells[at];
        let kept = cell.held.iter().find(|(of, _)| *of == member).copied();
        cell.handed.retain(|(of, _)| *of != member);
        cell.handed.extend(kept);
        let last = (cell.supervised.borrow().iter().rev()).find_map(|entry| match entry {
            Supervised::Start {
                host: of,
                incarnation,
                ..
            } if *of == host => Some(*incarnation),
            _ => None,
        });
        let ended = last.zip(kept.map(|(_, held)| held));
        cell.held_ends
            .extend(ended.map(|(run, held)| (host, run, held)));
        if let Some(rounds) = self.held_rerun_rounds {
            // The queue runs an entry from the round after the one it carries (`Fleet::refused_due`). A count
            // past the last round saturates there, and the entry never comes due.
            let carried = self.round.saturating_add(rounds.saturating_sub(1));
            self.queue_held(at, member, carried);
        }
    }

    /// The restart of the host that cell `at`'s record names owner, after the stall cleared. A restart that returns
    /// loads warm, and it ends the member's device hold; a successor that held before its preempt returns through
    /// the restart's lineage arm. An incarnation that ends `Exit::Held` holds, `RecordedHolder` as
    /// `RecordedHolderHold`; a failed role read and an exit that names a rerun queue the next incarnation
    /// ([`Fleet::queue_rerun`]); an incarnation that ends with a parking exit parks with its tenure slot
    /// ([`Fleet::park`]). An owner whose process is parked on the cell runs no restart: the park's view periods
    /// read its role.
    ///
    /// When the owner's return stays open, this restart is the return's ([`Fleet::restart_returned`]): the owner
    /// holds the shard from its return's restart ([`Fleet::held_returns`]), or that restart's next incarnation is
    /// queued with its return marker ([`Fleet::returning`]). The rerun of the hold, and the queued incarnation that
    /// this restart's incarnation replaces, would each have run the return.
    pub(super) fn restart_named<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        at: usize,
    ) -> Result<(), Stopped> {
        let record = self.record_now(at);
        let Some(member) = self.member_of(record.owner) else {
            return Ok(());
        };
        // An owner whose tenure already serves the shard runs no second restart over it.
        if live[at].is_some() && self.cells[at].holder == member {
            return Ok(());
        }
        // A parked process is the owner's running process for the shard: it starts no second incarnation, and its
        // own view periods end the park.
        if self.parked_on(at).contains(&member) {
            return Ok(());
        }
        // Under the rerun arm an activation that stands for a retry is the owner's process for the shard: the retry
        // starts at the round its marker carries, and a restart here would end its hold and leave the marker.
        if self.held_rerun_rounds.is_some() && self.fresh_stands(at, &record) {
            return Ok(());
        }
        let held = self.held_returns.remove(&(at, member));
        if held || self.returning.contains(&(at, member)) {
            self.restarting_return = true;
            let restarted = self.restart_returned(live, slots, (at, member));
            self.restarting_return = false;
            return restarted;
        }
        self.restart_by(live, slots, (at, true, false), member)
            .map(|_| ())
    }

    /// The next incarnation of `member`'s process, whose tenure `tenure` of cell `at` ended at its exit in round
    /// `ended`: its restart, once the record still names its host owner at that tenure, no tenure serves the cell and
    /// the host runs, on a free tenure slot of the host. It follows no loss or crash, so its recovery arms no loss
    /// plant, counts no drop and counts its rounds from `ended`. A rerun the record, the cell or the host no longer
    /// admits, and one with no free slot, runs no incarnation and is counted. Either leaves the queue with no next
    /// incarnation, so on a running host the process is over, and its supervisor reads the end there
    /// ([`Fleet::end_dropped`]). The host loop calls this for a host that is not paused (`Fleet::rerun_due`), so a
    /// host that does not run here is a stopped one.
    pub(super) fn rerun<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        (at, member, tenure, ended): (usize, usize, crate::oracle::Tenure, u64),
    ) -> Result<(), Stopped> {
        let record = self.record_now(at);
        let named = record.owner == self.topology.members[member].host
            && super::owners::tenure_at(crate::failover::retire::Target::of(&record)) == tenure;
        let runs = self.hosts[member].up == Up::Running;
        if !named || live[at].is_some() || !runs {
            self.log.rerun_dropped += 1;
            // A dropped rerun queues no next incarnation. A stopped host's supervisors ended with its processes
            // and read no end.
            if runs {
                self.end_dropped(member, at);
            }
            return Ok(());
        }
        if !slots.free(member) {
            self.log.unslotted += 1;
            // The rerun left the queue and none follows it: the supervisor reads the end here too.
            self.end_dropped(member, at);
            return Ok(());
        }
        // The rerun's recovery counts its rounds from the round its tenure ended.
        self.cells[at].rerun_from = Some(ended);
        let restarted = self.restart_by(live, slots, (at, false, false), member);
        self.cells[at].rerun_from = None;
        restarted.map(|_| ())
    }

    /// The next incarnation of `member`'s process for cell `at`, queued in [`Fleet::refused`]: a process whose
    /// restart, takeover or park, or whose standby view period under a record that names its host owner, ended with
    /// an exit that names a rerun or with a failed role read ([`Fleet::queue_rerun`], and [`Fleet::leave_park`] for a
    /// park), or a held process (`Exit::Held`) whose next incarnation is a restart, once the device of the cell's
    /// volume completes commands again ([`Fleet::rerun_held`]) or, under the fleet's rerun arm, once the rounds it
    /// states have passed behind the hold ([`Fleet::held_as_marked`]). The incarnation is its role read and
    /// `host::recover`
    /// through [`Fleet::restart_by`], on a free tenure slot of the host, while the host runs and serves no tenure of
    /// the cell. The next incarnation of a returned host's restart ([`Fleet::returning`]) runs through
    /// [`Fleet::restart_returned`], which completes the return. A role read that names the member standby of another
    /// owner makes the process wait there (a retake). The next incarnation of a serving tenure's rerun, a standby
    /// wait or a park ([`Fleet::rerun_starts`]) counts its recovery's rounds from the round that tenure, wait or park
    /// ended, as [`Fleet::rerun`] does. An incarnation that ends with a rerun exit again, or under the rerun arm
    /// ends held, its first hold behind a rerun exit among them, is queued as a refusal that recurred
    /// ([`Fleet::recurred`]) and records no wait. A rerun of a
    /// host that stopped, already serves the cell or
    /// has the cell's restart queued as its return, and one with no free slot, runs no incarnation and is counted, as
    /// [`Fleet::rerun`] counts its own. A held process's rerun that finds no free slot stays queued, with its return
    /// marker, the round its recovery counts from and its mark of a refusal that recurred, and is counted again in
    /// each later round it finds none.
    pub(super) fn rerun_refused<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        (at, member, after_loss): (usize, usize, bool),
    ) -> Result<(), Stopped> {
        // The host loop freed the slot of every park that ended before this call, so a park's own rerun finds the
        // slot its park held.
        assert!(
            self.unparked.is_empty(),
            "a rerun reads its host's slots with an ended park's slot still taken: {:?}",
            self.unparked
        );
        let returning = self.returning.remove(&(at, member));
        let ended = self.rerun_starts.remove(&(at, member));
        let recurred = self.recurred.remove(&(at, member));
        // A host that stopped runs no incarnation, and one that already serves the cell needs none. A host whose
        // return has the cell's restart queued runs that restart, which this entry's incarnation would repeat.
        let serves = live[at].is_some() && self.cells[at].holder == member;
        let returns = self.returns.contains(&(at, member));
        if self.hosts[member].up != Up::Running || serves || returns {
            self.log.rerun_dropped += 1;
            return Ok(());
        }
        // Under the plant a restart cell's queued rerun runs no incarnation. The plant changes the run where it
        // drops a rerun the three tests above admit.
        if self.config.scenario.restart_cell().is_some()
            && self.config.planted(super::Plant::DroppedRerun)
        {
            self.planted = true;
            self.log.rerun_dropped += 1;
            return Ok(());
        }
        if !slots.free(member) {
            self.log.unslotted += 1;
            // A held process's rerun stays due, with its return marker and its mark of a refusal that recurred,
            // until a slot is free and its incarnation starts: the turn ran no incarnation, so the entry is the
            // one it was.
            if (self.cells[at].held.iter()).any(|(of, _)| *of == member) {
                self.refused.insert((at, member), (self.round, after_loss));
                if recurred {
                    self.recurred.insert((at, member));
                }
                if returning {
                    self.returning.insert((at, member));
                }
                if let Some(ended) = ended {
                    self.rerun_starts.insert((at, member), ended);
                }
            }
            return Ok(());
        }
        self.log.refused_reruns += 1;
        (self.log.rerun_shards).push(self.cells[at].placement.shard.get());
        self.cells[at].rerun_from = ended;
        let restarted = if returning {
            self.restarting_return = true;
            let restarted = self.restart_returned(live, slots, (at, member));
            self.restarting_return = false;
            restarted
        } else {
            (self.restart_by(live, slots, (at, after_loss, false), member)).map(|_| ())
        };
        self.cells[at].rerun_from = None;
        restarted?;
        if self.refused.contains_key(&(at, member)) {
            // The incarnation ended with a rerun exit of its own, or under the rerun arm ended held, whether
            // the entry this turn ran was a hold's or a rerun exit's: the queue ran it, so the refusal recurred.
            self.recurred.insert((at, member));
        } else {
            // The incarnation's own role read decides: a record that names another owner makes it wait, and
            // `retake` records the wait when that record names the member standby.
            self.retake(at, member);
        }
        Ok(())
    }

    /// `member`'s incarnation for cell `at`, its role read and then `host::recover`, with the shard record read just
    /// before it. When that record names another owner the attempt returns [`Restarted::Deposed`] with the waiting
    /// role from the read, the refusal's blocker or the read error, or `None` for an incarnation that acquired a
    /// tenure. The fleet drops that incarnation unserved and leaves the cell unchanged. Under a record that names
    /// the member's host a refusal is the cell's blocker: an incarnation that ended `Exit::Held` holds as
    /// [`Fleet::restart_named`] states. Under that record an incarnation that ended with a parking exit
    /// (`host::Exit::parks`) parks ([`Fleet::park`]) and ends the hold an earlier incarnation of the process left on
    /// the cell: the process keeps its tenure slot until a view period of its park (`host::serve::wait`) ends it, on
    /// another role or on a failed role read of a withdrawn client, or its host crashes, so the host has one slot
    /// fewer for a later incarnation meanwhile. Under [`super::Plant::ParkedCommand`] that incarnation first issues
    /// one extended Report through the host's device double. Every other ended incarnation gives its slot back. An
    /// exit that names a rerun and a failed role read queue the next incarnation under either record
    /// ([`Fleet::queue_rerun`]). A tenure it acquires rises ([`Restarted::Rising`]) with `after_loss` and `returned`,
    /// a returning host's restart, carried to its accounting. The tenure rises from the source it carries: warm
    /// where the record the restart read names a checkpoint, and cold where the record names none, as over a
    /// replacement before its first tenure publishes, where the bring-up writes the roots and the tenure retains
    /// nothing.
    ///
    /// A host that does not run starts no incarnation. While another holder's tenure of the cell is live, the
    /// incarnation starts once every GET in flight to the cell has its outcome ([`Fleet::drain_cell`], whose stall
    /// or refused decision stops the run), so a GET settles under the tenure it was sent to before
    /// [`Fleet::depose_other`] moves that tenure. An incarnation ends the hold its process kept from an earlier one
    /// as it starts, and replaces a next incarnation or a tenure's rerun still queued for the process
    /// ([`Fleet::drop_queued`]).
    ///
    /// # Panics
    ///
    /// When an incarnation whose role read returned `Role::Fresh` parks: a park's view periods wait in the restart
    /// role alone.
    pub(super) fn restart_by<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        (at, after_loss, returned): (usize, bool, bool),
        member: usize,
    ) -> Result<Restarted, Stopped> {
        if self.hosts[member].up != Up::Running {
            return Ok(Restarted::Held);
        }
        // A parked process is the member's running process for the shard.
        if self.parked_on(at).contains(&member) {
            return Ok(Restarted::Held);
        }
        // A live tenure of the cell is another holder's, which this incarnation deposes when it ends or acquires
        // under a record that names its host. That tenure keeps serving the GETs in flight to it until each has its
        // outcome, as before a takeover (`Fleet::take_over`): the incarnation starts once they settled. A park that
        // ended in a turn of that wait frees its slot before this incarnation takes one.
        if live[at].is_some() {
            self.drain_cell(live, at)?;
            self.free_unparked(slots);
        }
        // A hold belongs to the incarnation that returned `Exit::Held` and ends as the next one starts.
        self.end_earlier(at, member);
        let of = self.topology.members[member];
        let cell = &self.cells[at];
        let (pair, local) = cell.local_of(member).expect("the owner's local record");
        let mut before = self.record_now(at);
        let from = self.cells[at].world.reservation.borrow().log.len();
        // No turn runs between the last freeing of ended parks' slots, the host loop's or the one behind this
        // incarnation's wait for its cell's GETs, and this take.
        assert!(
            self.unparked.is_empty(),
            "a restart takes a slot with an ended park's slot still taken: {:?}",
            self.unparked
        );
        let ground = slots.take(member);
        let start = self.restart_start((at, member), false);
        let mut client = self.owner_client(member, at);
        let mut local = super::owners::OwnerLocal(local, self.cells[at].hold.clone());
        let mut plane = crate::failover::fresh::tests::plane();
        let mut refusals = Refusals::default();
        let sources = (&mut local, &mut plane, &mut refusals);
        let cell = (&self.cells[at], of, pair);
        let started = self.start(member, at);
        let (incarnation, role, named) =
            super::owners::incarnate_read(cell, started, ground.0, &mut client, sources);
        drop(client);
        self.note_ended(member, at, &incarnation);
        // The mutant logs an activation at the tenure the role read named for this host as owner, the tenure the
        // record held ahead of this restart's bump. It appends that one entry to the log once the incarnation
        // returned and starts no session. A role read that failed, or that returned a fresh, waiting or retired
        // role, names no tenure.
        if let Some(named) = named
            && self.config.planted_at(super::Plant::RoleReadActivation, at)
        {
            self.activations
                .push((at, named, of.host, super::BringUp::Rising));
            self.planted = true;
        }
        let closed = self.restart_close(at, start);
        let closed = closed.map(|closed| closed.of(&incarnation));
        let ending = match &incarnation {
            super::owners::Incarnation::Tenure(..) => None,
            super::owners::Incarnation::Waits(role) => Some(Self::waiting_ending(role)),
            super::owners::Incarnation::Ended(exit, refusal) => {
                Some(Self::refused_ending(exit, *refusal))
            }
            super::owners::Incarnation::Unread(error) => Some(Self::unread_ending(error)),
        };
        let closed = match ending {
            Some(ending) => {
                self.restart_end(at, closed, ending);
                None
            }
            None => closed,
        };
        let acquired = matches!(incarnation, super::owners::Incarnation::Tenure(..));
        if acquired && returned && self.config.planted_at(super::Plant::ForeignPreRead, at) {
            let other = (self.topology.members.iter()).find(|other| other.host != of.host);
            before.owner = other.expect("another host").host;
            self.planted = true;
        }
        let (tenure, control, now) = match incarnation {
            // A tenure acquired under a record that named another owner is dropped unserved; its driver returned
            // every command, and the cell keeps its holder and its live tenure.
            super::owners::Incarnation::Tenure(tenure, ..) if before.owner != of.host => {
                drop(tenure);
                self.restart_end(at, closed, super::restarting::Ending::Discarded);
                slots.put_back(member, ground.0);
                let attempts = before.attempts;
                return Ok(Restarted::Deposed {
                    check: None,
                    attempts,
                });
            }
            super::owners::Incarnation::Tenure(tenure, control, now) => (tenure, control, now),
            // A role read that names another owner starts no restart: the process waits as a standby or unnamed
            // host, and the cell stays as it was.
            super::owners::Incarnation::Waits(role) => {
                slots.put_back(member, ground.0);
                self.publish_role(at, member, role);
                let check = Some(format!("{role:?}"));
                let attempts = before.attempts;
                return Ok(Restarted::Deposed { check, attempts });
            }
            super::owners::Incarnation::Ended(exit, refusal) => {
                // A bump whose reply was unknown may have committed. The drawn cycles release such a hold by the
                // named standby's takeover: the zone's running hosts read a record the incarnation moved, so each
                // agent's nomination names the record's current tenure. Every other scenario's hosts keep the
                // record they read before the bump, so a standby's nomination names the earlier attempt and its
                // takeover does not commit. The restart cell whose bump committed releases its hold by its script's
                // later restart: its judgment admits a tenure of the cell's shard from the owner's restarts or from
                // a standby's takeover that read the attempt the held restart read (`oracles::superseding`), and a
                // takeover from the bumped attempt is neither (`oracles::RESTART_MINTED`).
                let cycles = self.config.scenario == super::hosts::Scenario::Cycles;
                if cycles && self.record_now(at) != before {
                    match self.config.planted(super::Plant::UnreadBump) {
                        true => self.planted = true,
                        false => self.reread_hosts(at),
                    }
                }
                // A parking exit keeps the process running with its tenure slot.
                let parks = exit.parks() && before.owner == of.host;
                if parks && self.config.planted_at(super::Plant::ParkedCommand, at) {
                    super::owners::report_as(&self.cells[at], pair, ground.0);
                    self.planted = true;
                }
                match parks {
                    true => {
                        // Every view period of a park waits in the restart role (`Fleet::park_periods`), and
                        // `host::wait` holds a park in the role it began in: a park that began in the fresh role
                        // stays while its reads return that role and ends at a read of the restart role, and a
                        // wait in the restart role does the reverse.
                        assert_ne!(
                            role,
                            Some(crate::host::Role::Fresh),
                            "a park began in the fresh role at {exit:?}, and its view periods wait in the restart \
                             role"
                        );
                        // A hold belongs to the incarnation that returned `Exit::Held` and ends as this one parks:
                        // a parked process publishes no `Held` status.
                        let cell = &mut self.cells[at];
                        cell.held.retain(|(of, _)| *of != member);
                        cell.device_holds.remove(&member);
                        self.park(slots, (at, member, from), ground.0, &exit);
                    }
                    false => slots.put_back(member, ground.0),
                }
                self.end_wait(at, member);
                // An exit that names a rerun ends the process under either record: its next incarnation reads its
                // role again.
                self.queue_rerun(at, member, &exit, after_loss);
                if before.owner != of.host {
                    let flip = matches!(exit, crate::host::Exit::Retire(_));
                    self.cells[at].flip_requests += usize::from(flip);
                    let check = Some(super::owners::blocker(&exit, refusal));
                    let attempts = before.attempts;
                    return Ok(Restarted::Deposed { check, attempts });
                }
                self.depose_other(live, at, member);
                self.cells[at].holder = member;
                let flip = matches!(exit, crate::host::Exit::Retire(_));
                self.cells[at].refuse(super::owners::blocker(&exit, refusal), flip);
                if let crate::host::Exit::Held { recovery } = exit {
                    let role = role.expect("the role an ended incarnation read");
                    let held = Held {
                        after_loss,
                        ..Held::of_role(role, refusal)
                    };
                    self.held_as_marked(at, member, held, recovery);
                }
                return Ok(Restarted::Held);
            }
            // A failed role read ends the incarnation with `Rerun::Records`, whichever owner the record names: the
            // process read no role, so its next incarnation runs. Under a record that names the member's host the
            // member is the cell's holder, as after an incarnation that ended at an exit.
            super::owners::Incarnation::Unread(error) => {
                slots.put_back(member, ground.0);
                self.end_wait(at, member);
                let check = format!("{error:?}");
                let records = crate::host::Exit::Rerun(crate::host::Rerun::Records);
                self.queue_rerun(at, member, &records, after_loss);
                if before.owner != of.host {
                    let attempts = before.attempts;
                    return Ok(Restarted::Deposed {
                        check: Some(check),
                        attempts,
                    });
                }
                self.depose_other(live, at, member);
                self.cells[at].holder = member;
                self.cells[at].refuse(check, false);
                return Ok(Restarted::Held);
            }
        };
        self.depose_other(live, at, member);
        self.cells[at].holder = member;
        self.cells[at].blocked = false;
        let lost_at = (self.cells[at].rerun_from)
            .or(self.cells[at].lost_at)
            .unwrap_or(self.round);
        let lineage = tenure.lineage();
        let charged = self.restart_charge(closed.as_ref());
        self.restart_defer(live, charged);
        let deferred = self.restart_waited(closed.as_ref());
        let risen = self.rise(live, ground, (at, pair), (*tenure, control, now));
        self.restart_rising(at, closed, (charged, deferred));
        let then = super::owners::Then::Restart {
            member,
            lost_at,
            after_loss,
            lineage,
            from: before.attempts,
            returned,
        };
        self.queue_rise(live, at, risen, then)?;
        Ok(Restarted::Rising)
    }

    /// Ends what an earlier incarnation of `member`'s process for cell `at` left, as the next one starts: its hold
    /// with its device hold, and what is still queued for the process, a next incarnation or the rerun of an ended
    /// tenure, counted among the dropped reruns ([`Fleet::drop_queued`]). An entry of the process that stands in a
    /// queue once the incarnation returned is then the one it queued itself, so an incarnation that parks leaves no
    /// entry that would start a second one beside its park.
    fn end_earlier(&mut self, at: usize, member: usize) {
        let cell = &mut self.cells[at];
        cell.held.retain(|(of, _)| *of != member);
        cell.device_holds.remove(&member);
        self.drop_queued(|cell, of| (cell, of) == (at, member));
    }

    /// [`Fleet::end_earlier`] for the incarnation that a volume fault starts under the rerun arm, which replaces the
    /// process of an activation as well: the marker of that activation's pending retry ends with its hold. Returns
    /// whether the entry it dropped carried a returned host's open return ([`Fleet::returning`]), which the entry of the
    /// fault's incarnation then carries on.
    fn replace_held(&mut self, at: usize, member: usize) -> bool {
        let returns = self.returning.contains(&(at, member));
        self.end_earlier(at, member);
        self.end_retry(at, member);
        returns
    }

    /// Ends the pending retry of `member`'s activation on cell `at`: its marker (`Cell::fresh_unread`) is cleared.
    pub(super) fn end_retry(&mut self, at: usize, member: usize) {
        let marker = &mut self.cells[at].fresh_unread;
        marker.take_if(|(.., of)| *of == member);
    }

    /// Moves a live tenure of cell `at` that another member holds to the deposed slots, as `Fleet::take_over` does
    /// before its tenure rises. The record names `member`'s host owner, so that tenure is deposed: it steps under its
    /// own host until it withdraws, and the run's end counts it if it never does.
    pub(super) fn depose_other<'w>(&mut self, live: &mut Live<'w>, at: usize, member: usize) {
        let holder = self.cells[at].holder;
        if holder != member
            && let Some(deposed) = live[at].take()
        {
            live.push(Some(deposed));
            self.depose(at, holder);
        }
    }

    /// Makes `member` the holder of cell `at` when the shard record names its host owner, and does nothing under a
    /// record that names another owner: the holder, the cell's blocked flag and the hosts' record views stay.
    /// `Fleet::take_over` calls it for a process of `member` that ended short of a tenure where the record may
    /// name its host owner: a takeover period that ended with any exit but `Stopped`, whether its own takeover
    /// wrote the record (`Exit::Held` behind the write) or the period read the restart role ahead of any takeover
    /// and wrote nothing (`Rerun(RoleChanged)`), and the next incarnation of a refused takeover, at its exit or at
    /// its failed role read, whatever the state of the cell's volume. A live tenure of the earlier holder moves to
    /// the deposed slots first, the cell reads blocked, and each running host of the cell's zone reads the shard's
    /// record again ([`Fleet::reread_hosts`]), so its agent syncs the record that names the member's host. A crash
    /// of `member` then counts the shard among the ones it held, and its return restarts it.
    pub(super) fn hold_as_owner<'w>(&mut self, live: &mut Live<'w>, at: usize, member: usize) {
        if self.record_now(at).owner != self.topology.members[member].host {
            return;
        }
        self.depose_other(live, at, member);
        let cell = &mut self.cells[at];
        (cell.holder, cell.blocked) = (member, true);
        self.reread_hosts(at);
    }

    /// Ends what the processes of the volume that cell `at`'s replacement displaces left queued: each next
    /// incarnation queued for the cell and the rerun of its ended tenure, counted among the dropped reruns, its
    /// held returns, the cell's restart after a cleared stall ([`Fleet::restarts`]), and the cell's restart at the
    /// return of a host that stopped while it held the cell, queued ([`Fleet::returns`]) or still to queue
    /// (`Fleet::held_at_stop`). Those processes hold no local record on the replacement (`Cell::local_of`), so an
    /// incarnation or a restart queued for one of them runs nowhere. The host loop calls this once the cell's
    /// first activation is due, ahead of the queue's turn ([`Fleet::run_hosts`]), and the activation as it
    /// installs the replacement.
    pub(super) fn end_displaced(&mut self, at: usize) {
        self.drop_queued(|cell, _| cell == at);
        self.held_returns.retain(|&(cell, _)| cell != at);
        self.restarts.retain(|&cell| cell != at);
        self.held_at_stop.retain(|&(cell, _)| cell != at);
        self.returns.retain(|&(cell, _)| cell != at);
    }

    /// Drops the held entry of cell `at`'s holder once its tenure serves.
    pub(super) fn unhold(&mut self, at: usize) {
        let holder = self.cells[at].holder;
        self.cells[at].held.retain(|(of, _)| *of != holder);
    }

    /// The first cell whose record names a volume other than the one its cell runs, at `E = 0` with its owner
    /// running: a flip made the replacement active and its owner has not activated. A cell may retry its fresh
    /// activation over the installed replacement after the round in its marker (`Cell::fresh_unread`) has passed. The
    /// marked volume must still be active, and the marked member's host must have remained owner since the marker's
    /// boundary. That member must hold the cell and its host must be running. The activation may already have bumped
    /// the record, so the retry can be due at any `E`, and its role read finds the record's current one.
    pub(super) fn fresh_due(&self) -> Option<usize> {
        self.fresh_dues().next()
    }

    /// Every cell whose fresh activation is due as [`Fleet::fresh_due`] describes, in cell order.
    pub(super) fn fresh_dues(&self) -> impl Iterator<Item = usize> + '_ {
        let activated = self.volumes.cold.len() + self.volumes.fresh_refused.len();
        let flipped = self.store.0.borrow().flips.len() > activated;
        (0..self.cells.len()).filter(move |&at| {
            if !flipped {
                return false;
            }
            let record = self.record_now(at);
            let owner = self.member_of(record.owner);
            // For a retry over the installed replacement, `fresh_retries` checks that the marker's round has passed,
            // its volume is active and its member's host has remained owner since the marker's boundary. That member
            // must hold the cell and its host must be running.
            let cell = &self.cells[at];
            let retry = self.fresh_retries(at, &record) && owner == Some(cell.holder);
            let pending = record.active != cell.placement.volume
                && !cell.fresh_refused
                && record.attempts == 0;
            (pending || retry) && owner.is_some_and(|owner| self.hosts[owner].up == Up::Running)
        })
    }

    /// Whether cell `at`'s fresh activation retries over its installed replacement: the round in its marker
    /// (`Cell::fresh_unread`) is earlier than the current round, `record` names the marked replacement active and the
    /// marked member's host owner, and every version committed since the marker's ownership boundary
    /// (`Cell::fresh_from`) names that host owner.
    pub(super) fn fresh_retries(
        &self,
        at: usize,
        record: &crate::failover::records::ShardRecord,
    ) -> bool {
        (self.cells[at].fresh_unread).is_some_and(|(round, ..)| self.round > round)
            && self.fresh_stands(at, record)
    }

    /// Whether cell `at`'s marker of a due fresh activation (`Cell::fresh_unread`) still stands for a retry, in
    /// whichever round the retry falls due: `record` names the marker's replacement active and its member owner,
    /// and every version committed since the marker's boundary names that member ([`Fleet::fresh_unbroken`]).
    pub(super) fn fresh_stands(
        &self,
        at: usize,
        record: &crate::failover::records::ShardRecord,
    ) -> bool {
        (self.cells[at].fresh_unread).is_some_and(|(_, volume, member)| {
            record.active == volume
                && self.member_of(record.owner) == Some(member)
                && self.fresh_unbroken(at, member)
        })
    }

    /// Whether every version of cell `at`'s shard record committed since the boundary of its due fresh activation
    /// ([`Fleet::mark_fresh`]) names `member`'s host owner.
    pub(super) fn fresh_unbroken(&self, at: usize, member: usize) -> bool {
        let host = self.topology.members[member].host;
        let cell = &self.cells[at];
        let history = cell.history(&self.store);
        (history.iter().skip(cell.fresh_from)).all(|version| version.owner == host)
    }

    /// Marks cell `at`'s fresh activation due again from a later round than `round`, over `volume`, for `member`. The
    /// mark of an activation whose hold stands keeps the boundary of that hold ([`Fleet::held`]); any other mark sets
    /// the boundary to the count of the shard record's versions committed so far.
    pub(super) fn mark_fresh(
        &mut self,
        at: usize,
        marker: (u64, crate::failover::records::VolumeId, usize),
    ) {
        let versions = self.cells[at].history(&self.store).len();
        let cell = &mut self.cells[at];
        let fresh = |(of, held): &(usize, Held)| *of == marker.2 && held.activation;
        if !cell.held.iter().any(fresh) {
            cell.fresh_from = versions;
        }
        cell.fresh_unread = Some(marker);
    }

    /// The owner's fresh activation on cell `at`'s replacement volume: the cell moves to the replacement's blank
    /// media and empty reservation table, drops each status a wait published on the volume it displaces
    /// (`Cell::published`) and ends the wait a standby held there (`Cell::waiting`), `Fresh::run` activates `E = 1` over the zone double's listing, and the tenure attaches
    /// cold and sweeps, with no object counted as retained. An incarnation of the activation that ends `Exit::Held`
    /// holds as the activation's ([`Held::of_activation`], [`Fleet::held`]), with the recovery kind of the sequence
    /// its role read chose, and its rerun is the activation's retry. A first activation reads the fresh role and
    /// holds with kind `Fresh`, as `host::recover` ends a fresh success whose fencer still holds a command. A retry
    /// that follows the activation's bump reads the restart role and holds with kind `Restart`, at a kept command or
    /// at a restart's refusal that carries a recovery hint. A retry after a failed role read, an exit that names a
    /// rerun or a hold keeps the installed media, reservation table and local record, and its tenure attaches cold as
    /// the activation's would, whichever role it read. The first tenure that serves the replacement counts its cold
    /// start (`Cell::cold_start_due`): this one, or a later restart's or takeover's when a crash drops this one while
    /// it rises.
    ///
    /// A first activation ends what the displaced volume's processes left: the cell's holds and, through
    /// [`Fleet::end_displaced`], each next incarnation and each tenure's rerun queued for the cell, which are
    /// counted among the dropped reruns, the cell's held returns, its restart after a cleared stall
    /// ([`Fleet::restarts`]), and its restart at the return of a host that stopped while it held the cell, queued
    /// ([`Fleet::returns`]) or still to queue (`Fleet::held_at_stop`).
    ///
    /// # Panics
    ///
    /// When a park of the cell stands: the activation ends no park, and a park's view periods wait on the cell's
    /// volume, which a first activation moves.
    pub(super) fn activate_fresh<'w>(
        &mut self,
        live: &mut Live<'w>,
        slots: &mut Slots<'w>,
        at: usize,
    ) -> Result<(), Stopped> {
        self.drain(live)?;
        // A replaced tenure whose `Rerun`, `Deposed` or `Retire` exit waited for a GET's outcome ends through
        // `serve::teardown` while its host runs, and each open loss drops its watch of the shard. The fresh
        // activation is the shard's next process. On a paused host the ended tenure's process runs no teardown,
        // and the cell's holder, read here ahead of the activation's change of it, may be such a host while the
        // record's owner runs: that tenure closes uncounted with its watches dropped, as a host crash and the run's
        // end close one. A tenure the activation drops during its bring-up closes uncounted.
        if let Some(serving) = live[at].take() {
            let ended = super::awaits_teardown(&serving);
            if ended && self.stepping(at) {
                // The activation is the shard's next process, so the replaced tenure's process is over once its
                // teardown returned the owner's parts: its supervisor reads the end here, under the label of
                // that exit, ahead of the retirement that a first activation makes of the cell's supervisors.
                // A kept owner's process runs on and reads no end.
                let holder = self.cells[at].holder;
                let exit = serving.duty_exit.clone();
                let shut = self.tear_down(at, serving);
                if let Some(exit) = exit.filter(|_| shut) {
                    self.end_process(holder, at, &exit);
                }
            } else {
                let counted = !self.rising_at(at);
                self.cells[at].close(&serving, counted);
            }
            if ended {
                self.release_watches(at);
            }
        }
        let record = self.record_now(at);
        let member = self.member_of(record.owner).expect("a running owner");
        let of = self.topology.members[member];
        // A park's view periods wait on the cell's volume (`Fleet::park_periods`), which a first activation moves to
        // the replacement, and no step of the activation ends a park. A park that stood here would wait on a volume
        // its process never parked for, and the owner's would stand beside the tenure the activation raises.
        self.leave_displaced(at);
        let parked = self.parked_on(at);
        assert!(
            parked.is_empty(),
            "the fresh activation of member {member} found its cell's parks of members {parked:?}"
        );
        // A retry keeps the replacement's media, reservation table and local record. A flag the record no longer
        // bears out, a later replacement or another owner, is dropped, and the replacement the record names installs
        // as a first activation would.
        let retry = self.fresh_retries(at, &record);
        self.cells[at].fresh_unread = None;
        // A hold belongs to the incarnation that returned `Exit::Held` and ends as the retry starts.
        if retry {
            let cell = &mut self.cells[at];
            cell.held.retain(|(of, _)| *of != member);
            cell.device_holds.remove(&member);
        }
        // A retry's refusal is one that recurred; a first activation's refusal holds the host loop for its retry's
        // turn (`Fleet::fresh_first`).
        match retry {
            true => self.recurred.insert((at, member)),
            false => self.recurred.remove(&(at, member)),
        };
        let local = match retry {
            true => (self.cells[at].local.0.clone()).expect("the replacement's local record"),
            false => {
                let root = self.medium_of(record.active);
                let shard = record.shard.get();
                let swapped = record.reach != crate::failover::records::Reach::Shared
                    && self.volumes.lost.contains(&shard);
                if swapped && self.cells[at].device != Device::Lost {
                    self.record_loss(at)?;
                }
                let cell = &mut self.cells[at];
                cell.placement.volume = record.active;
                (cell.owner, cell.holder, cell.device) = (of.host, member, Device::Up);
                (cell.seeded_standby, cell.third) = (false, None);
                cell.enrolled.clear();
                cell.device_holds.clear();
                cell.held.clear();
                cell.attempts.clear();
                cell.recovery.get_mut().clear();
                // The waits that published these statuses ran on the volume the replacement displaces, and the
                // standby that waited there waits on it no more: its wait ends with them, so no status of the
                // displaced volume is built behind the replacement, and no start is taken for one.
                cell.published.get_mut().clear();
                (cell.waiting, cell.target_waits) = (None, None);
                (cell.cold, cell.cold_start_due) = (true, true);
                cell.hold = Default::default();
                // The cell's queue ends with its holds.
                self.end_displaced(at);
                // The displaced volume's supervisors end with it: the replacement's first start reads no end.
                self.retire_supervisors(at);
                let cell = &mut self.cells[at];
                let fresh = match (root, SEEDED.get()) {
                    (Some(root), _) => root,
                    (None, Some(seed)) => crate::storage::volume_fixture::seeded_media(seed),
                    (None, None) => {
                        crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA)
                    }
                };
                let slotted = cell.world.a.media.clone();
                cell.displaced = cell.recorded.take().or(Some(slotted));
                cell.world.replace_media(fresh);
                cell.world.reservation =
                    std::rc::Rc::new(std::cell::RefCell::new(Reservation::default()));
                // KEY-PER-ATTACH: the owner's local record stands under the key `Fresh::run` hands its `persist`,
                // the key of the owner's live attach in the replacement's record. A record that gives no such key
                // refuses before any persist, and the local record then keeps the member's seeded key.
                let seeded =
                    ((member as u64 + FIRST_KEY_EPOCH) << 32) | u64::from(record.shard.get());
                let key = (self.volume_record(record.active))
                    .and_then(|held| held.enrollment_key(of.host))
                    .unwrap_or_else(|| {
                        crate::failover::identity::Key::decode(seeded)
                            .expect("a member's seeded key")
                    });
                let local = self.local_record(at, member, key);
                let cell = &mut self.cells[at];
                (cell.pair, cell.local) = (local.pair(), Stored(Ok(local.clone())));
                if cell.reach != crate::failover::records::Reach::Shared {
                    cell.world.reservation =
                        crate::failover::takeover::tests::holds_registered(local.pair(), &[]);
                }
                // The replacement's owner is found by its own member index, whichever host the seed placed as
                // owner.
                cell.enrolled(member, local.pair(), Stored(Ok(local.clone())));
                local
            }
        };
        let mut records = FreshLocal(local.clone(), self.cells[at].hold.clone());
        let mut refusals = Refusals::default();
        let mut client = self.client(member);
        let zone = self.cells[at].placement.zone;
        // The host loop calls this activation only once it read a free slot of the record's owner, and no turn of
        // the drain above takes a slot, so the take finds that slot whether or not a park of the owner ended in the
        // drain. The loop frees an ended park's slot at its next pass (`Fleet::free_unparked`).
        let ground = slots.take(member);
        let started = self.start(member, at);
        let (incarnation, role, _) = {
            let double = (self.zones.iter_mut()).find(|double| double.zone == zone);
            let double = double.expect("a repairing fleet's zone double");
            let sources = (&mut records, double, &mut refusals);
            let cell = (&self.cells[at], of, local.pair());
            super::owners::incarnate_read(cell, started, ground.0, &mut client, sources)
        };
        drop(client);
        self.note_ended(member, at, &incarnation);
        let (tenure, control, now) = match incarnation {
            super::owners::Incarnation::Tenure(tenure, control, now) => (tenure, control, now),
            // A held activation holds as a held restart does, with the kind of the sequence its role read chose, and
            // the held process's rerun retries the activation over the installed replacement (`Fleet::queue_held`).
            // An exit that names a rerun keeps the activation due, as a failed role read does; any other exit ends
            // the replacement's activation.
            super::owners::Incarnation::Ended(crate::host::Exit::Held { recovery }, refusal) => {
                let exit = crate::host::Exit::Held { recovery };
                slots.put_back(member, ground.0);
                self.cells[at].refuse(super::owners::blocker(&exit, refusal), false);
                let role = role.expect("the role an ended incarnation read");
                self.held_as_marked(at, member, Held::of_activation(role, refusal), recovery);
                return Ok(());
            }
            super::owners::Incarnation::Ended(exit @ crate::host::Exit::Rerun(_), refusal) => {
                slots.put_back(member, ground.0);
                self.cells[at].refuse(super::owners::blocker(&exit, refusal), false);
                self.mark_fresh(at, (self.round, record.active, member));
                return Ok(());
            }
            super::owners::Incarnation::Ended(exit, refusal) => {
                slots.put_back(member, ground.0);
                let check = super::owners::blocker(&exit, refusal);
                let cell = &mut self.cells[at];
                cell.refuse(check.clone(), matches!(exit, crate::host::Exit::Retire(_)));
                cell.fresh_refused = true;
                self.volumes.fresh_refused.push(check);
                return Ok(());
            }
            super::owners::Incarnation::Waits(role) => {
                panic!("the replacement's owner reads {role:?}")
            }
            // The activation stays due and retries from a later round over the installed replacement.
            super::owners::Incarnation::Unread(error) => {
                slots.put_back(member, ground.0);
                self.cells[at].refuse(format!("{error:?}"), false);
                self.mark_fresh(at, (self.round, record.active, member));
                return Ok(());
            }
        };
        let lost_at = self.cells[at].lost_at.unwrap_or(self.round);
        let risen = self.rise(live, ground, (at, local.pair()), (*tenure, control, now));
        let then = super::owners::Then::Fresh { lost_at };
        self.queue_rise(live, at, risen, then)
    }

    /// The replacement crash-table cell's effect: the `n`-th write of the lost shard's receipt, shard record or new
    /// volume record that the cell's boundary names, counted from the volume loss.
    pub(super) fn replace_aim(&self, cell: ReplaceCell) -> Option<Aim> {
        if !self.recon.crashed.is_empty() || self.volumes.lost.is_empty() {
            return None;
        }
        let shard = self.cells[0].placement.shard;
        let (receipt, record) = (Key::Replacement(shard), Key::Shard(shard));
        Some(match cell.boundary {
            Boundary::Replacement => Aim::Write(receipt, 0),
            Boundary::CreateOpen => Aim::Write(receipt, 1),
            Boundary::CreateIssued => Aim::Spare(0),
            Boundary::CreateCreated => Aim::Write(receipt, 2),
            Boundary::RecordAttach => Aim::Spare(1),
            Boundary::AddSpare => Aim::Write(record, 0),
            Boundary::Flip => Aim::Flip(shard),
        })
    }

    /// Records what the replacement cell's crash left: the commits of its aimed write, the provider's calls and the
    /// receipt's phase.
    pub(super) fn replace_crashed(&mut self, cell: ReplaceCell) {
        self.volumes.crashed.push(cell.name());
        self.volumes.crash_points.push(CrashPoint {
            commits: self.step_commits,
            calls: self.provider_calls(),
            receipt: self.receipt_now(0).map(|receipt| receipt.phase),
        });
    }

    /// Logs the effect a replacement step of cell `at` made or observed.
    pub(super) fn replace_logged(&mut self, at: usize, outcome: &Outcome) {
        let shard = self.cells[at].placement.shard.get();
        let held = self.receipt_now(at).is_some_and(|receipt| receipt.held);
        match outcome.replaced {
            Some(Replaced::Decided(_)) if held && self.volumes.held_since.is_none() => {
                self.volumes.latched += 1;
                self.volumes.held_since = Some(self.round);
            }
            Some(Replaced::Latched) if self.volumes.held_since.is_none() => {
                self.volumes.latched_at_create += 1;
                self.volumes.held_since = Some(self.round);
            }
            Some(Replaced::Created(Ok(()))) => {
                if let Some(Phase::Created(volume)) = self.receipt_now(at).map(|r| r.phase) {
                    let made = (shard, volume.as_str().to_owned());
                    if !self.volumes.created.contains(&made) {
                        self.volumes.created.push(made);
                    }
                }
            }
            Some(Replaced::Flipped) => self.volumes.flipped += 1,
            _ => {}
        }
    }

    /// The zone doubles' provider counts after a reconciler round.
    pub(super) fn provided(&mut self) {
        let providers = self.zones.iter().map(|double| &double.provider);
        let (mut calls, mut made, mut provided) = (0, 0, Vec::new());
        for provider in providers {
            calls += provider.calls;
            made += provider.created.len();
            provided.extend(provider.created.iter().cloned());
        }
        (self.volumes.calls, self.volumes.made) = (calls, made);
        self.volumes.provided = provided;
    }
}
