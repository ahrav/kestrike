//! The zone loop reads sealed host reports, the zone's instance listing and its volume listing through these
//! traits, requests attachments through [`Attacher`], hands planned requests to owner hosts through
//! [`RequestSink`] and reads its clock through [`Elapsed`]. The instance and volume sources return `Unlisted` when
//! any page of a listing fails, so a listing is whole or absent.

use crate::failover::attachments::{InstanceId, Unlisted};
use crate::failover::planned::REQUEST_LEN;
use crate::failover::reconcile::{
    DeposedInstance, Detachable, DisplacedInstance, Leftover, Relisted,
};
use crate::failover::records::{Host, Layout, VolumeId};
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::evidence::{Instance, ListedVolumeState, VolumeCondition};

/// The source returned no answer for a host's report: the transport was unreachable, the call timed out or it
/// returned an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreachable;

pub trait ReportSource {
    /// `latest` returns one result per host in `hosts` order: the host's latest sealed report bytes, or `None` if
    /// the host has published no report. The bytes are unauthenticated until `report::Reader::accept` verifies
    /// them.
    ///
    /// An implementation reads each host's last publication from a medium that answers while the host is dead:
    /// for a non-retired host, `tick_evidence` maps `Lost` to `Unknown` when `answered_us <= rule.silent_us`.
    /// An implementation returns at most `report::MAX_LEN + 1` bytes per host, so the caller tells an oversized
    /// publication from one of exactly `report::MAX_LEN` bytes.
    ///
    /// `ReportSource::latest` uses the host's publication order.
    ///
    /// NEWEST-SEAL: the loop dates a standby's nomination by the spacing of its own reads (REPORT-GAP in
    /// `zone_loop::evidence`), on the premise that an answer is the newest report its host has sealed. The loop
    /// checks that premise by no clock: a report states its writer's wall clock and the loop reads its own run's
    /// elapsed clock. An implementation therefore states the longest time by which an answer can stand behind its
    /// host's newest seal at the survey's time, with the code behind each term, and shows that an answer later
    /// than that is late unevenly. A medium in which one sealed report waits behind another serves each report
    /// late, in order and evenly, which the spacing of the loop's reads does not show, so a nomination that ended
    /// long ago could start a fence. The store's source (`failover::store_reports`) states its sum and that
    /// ground under WRITER-LAG of `host::report_writer`.
    ///
    /// # Errors
    ///
    /// [`Unreachable`] when the medium gave no answer.
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>>;
}

pub trait InstanceSource {
    /// The state and status checks of every instance of `zone`, in one whole listing.
    ///
    /// # Errors
    ///
    /// [`Unlisted`] when the source gave no complete listing: a page failed or was unreadable, or the source refused
    /// `zone` before any request.
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted>;

    /// `late` returns true if the caller's loop paused before the last [`InstanceSource::instances`] call returned
    /// and the pause exceeded the source's bound. A late listing starts every dwell anew (LISTING-FRESH in
    /// `zone_loop::evidence`).
    fn late(&mut self) -> bool {
        false
    }
}

/// One volume row of a zone listing: its state and status, the instance ID of every attachment record, in
/// every state the control plane reports, as `attachments::ControlPlane::attachments` lists them, its capacity and
/// the layout its layout tag states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedVolume {
    pub volume: VolumeId,
    pub condition: VolumeCondition,
    pub attachments: Vec<String>,
    /// The volume's capacity in units of `storage::IO_UNIT` bytes, a partial unit dropped.
    pub units: u64,
    /// The layout the volume's layout tag states, `None` for a volume that carries no such tag or whose tag states
    /// no layout. `Layout::check_listed` reads both fields (LAYOUT-LISTED in `failover::records`).
    pub layout: Option<Layout>,
}

impl ListedVolume {
    /// `attachments_of` returns `Some` when at least one row matches `volume`, the matching attachment lists agree
    /// up to ordering, each identifier parses as an [`InstanceId`], and every matching `InUse` row lists at least
    /// one attachment.
    pub(crate) fn attachments_of(listed: &[Self], volume: VolumeId) -> Option<&[String]> {
        let rows = || listed.iter().filter(|row| row.volume == volume);
        let first = rows().next()?;
        let sorted = |ids: &[String]| {
            let mut ids = ids.to_vec();
            ids.sort();
            ids
        };
        let ids = sorted(&first.attachments);
        let agree = rows().all(|row| sorted(&row.attachments) == ids);
        let readable = ids.iter().all(|id| InstanceId::new(id).is_some());
        let in_use = rows().any(|row| row.condition.state == ListedVolumeState::InUse);
        let held = !in_use || !ids.is_empty();
        (agree && readable && held).then_some(first.attachments.as_slice())
    }
}

pub trait VolumeSource {
    /// Every cache volume of `zone`, in one whole listing, which may also hold the zone's other volumes.
    ///
    /// # Errors
    ///
    /// [`Unlisted`] when the source gave no complete listing: a page failed or was unreadable, or the source refused
    /// `zone` before any request.
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted>;

    /// The attachment sightings of the last [`VolumeSource::volumes`] call, where that call returned [`Unlisted`]:
    /// for each row whose volume and attachment records it read before it refused the listing, the row's volume and
    /// attachment entries, with a row that reads `in-use` and no attachment record as one empty entry, an attachment
    /// whose instance cannot be read.
    /// A sighting shows an attachment whatever the listing's completeness (SIGHTING-RESETS in `zone_loop::reclaim`).
    /// The call takes the sightings, so a second call returns none, and a source that keeps none returns none.
    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        Vec::new()
    }

    /// `late` returns true if the caller's loop paused before the last [`VolumeSource::volumes`] call returned and
    /// the pause exceeded the source's bound. A late listing starts every error run anew (LISTING-FRESH in
    /// `zone_loop::evidence`).
    fn late(&mut self) -> bool {
        false
    }

    fn spent_us(&mut self) -> Option<u64> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachRefusal {
    /// The volume or the instance is in a state that takes no new attachment.
    State,
    /// The instance or the volume is at an attachment limit.
    Limit,
    /// The control plane cannot identify the volume or instance, or it denies the request.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachReply {
    /// The control plane accepted the request. A later listing shows whether the attachment exists.
    Accepted,
    /// The control plane already holds an attachment record of the pair.
    AlreadyListed,
    Refused(AttachRefusal),
    /// The control plane may have attached the volume.
    Unknown,
}

/// The loop relies on the provider to create at most one attachment per volume and instance pair across repeated or
/// concurrent requests. For an attached pair, the provider returns `AlreadyListed` or `Accepted`. The client reports
/// `Unknown` when the outcome is uncertain, including after a timeout.
pub trait Attacher {
    /// Each `attach` call makes one control-plane request under one deadline.
    fn attach(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply;

    /// Each `detach` call makes one graceful control-plane detach request under one deadline for the attachment
    /// `witness` names.
    fn detach(&mut self, witness: Witness<'_>) -> DetachReply;
}

/// The witness a detach request takes: an ended entry the record leaves unpaired ([`Detachable`]), a gone entry whose
/// instance falls outside the volume record's attach and ended bindings ([`Relisted`]), a displaced instance
/// ([`DisplacedInstance`]), [`DeposedInstance`], or an instance that [`Leftover`] identifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Witness<'a> {
    Ended(&'a Detachable),
    Relisted(&'a Relisted),
    Displaced(DisplacedInstance<'a>),
    Deposed(DeposedInstance<'a>),
    Leftover(&'a Leftover),
}

impl Witness<'_> {
    pub fn volume(&self) -> VolumeId {
        match self {
            Self::Ended(witness) => witness.volume(),
            Self::Relisted(witness) => witness.volume(),
            Self::Displaced(witness) => witness.volume(),
            Self::Deposed(witness) => witness.volume(),
            Self::Leftover(witness) => witness.volume(),
        }
    }

    pub fn instance(&self) -> InstanceId {
        match self {
            Self::Ended(witness) => witness.instance(),
            Self::Relisted(witness) => witness.instance(),
            Self::Displaced(witness) => witness.instance(),
            Self::Deposed(witness) => witness.instance(),
            Self::Leftover(witness) => witness.instance(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetachReply {
    Accepted,
    /// The control plane reports that the pair is already detached.
    AlreadyDetached,
    /// The control plane may have detached the volume.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The transport accepted the request for the host.
    Delivered,
    /// The transport returned an error or timed out; the host may hold the request.
    Unknown,
}

/// `deliver` returns `Delivery::Unknown` on a transport error or timeout.
pub trait RequestSink {
    fn deliver(&mut self, host: Host, request: &[u8; REQUEST_LEN]) -> Delivery;
}

/// `ZoneLoop::actuate` reads the clock on entry and before each provider call.
pub trait Elapsed {
    /// Microseconds on the clock that supplies each survey's `now_us`. The clock belongs to one run of the
    /// process, never steps back and counts suspended time, as `CLOCK_BOOTTIME` does. A failed read returns `None`.
    fn elapsed_us(&mut self) -> Option<u64>;
}

impl<C: Elapsed + ?Sized> Elapsed for &mut C {
    fn elapsed_us(&mut self) -> Option<u64> {
        (**self).elapsed_us()
    }
}

/// A test world's clock stands at one reading through an actuation.
#[cfg(test)]
impl Elapsed for u64 {
    fn elapsed_us(&mut self) -> Option<u64> {
        Some(*self)
    }
}
