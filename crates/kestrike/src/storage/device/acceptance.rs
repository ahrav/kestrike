//! The device acceptance record: why an attached controller is accepted or
//! refused, supply by supply.
//!
//! Every attach of the SPDK driver forms one [`DeviceAcceptance`] from the
//! one Identify snapshot its identity check read. The record names the
//! device kind, the identity it was formed for, and one slot for each supply
//! the cache takes from a device:
//!
//! - S1, [`durable`](DeviceAcceptance::durable): a completed write is durable.
//! - S2, [`atomic`](DeviceAcceptance::atomic): a write of the atomic unit
//!   lands whole or not at all.
//! - S3, [`ownership`](DeviceAcceptance::ownership): the device enforces
//!   exclusive ownership.
//! - S4, [`loss`](DeviceAcceptance::loss): loss is reported.
//!
//! Invariants owned by this module:
//!
//! - A slot holds a reading and a verdict. The reading is what the snapshot
//!   holds for the supply, on every kind; a snapshot that does not decode
//!   reads [`Observation::Undecodable`] with its [`IdentifyMalformed`], and
//!   S4 reads [`LossReading::LabelAtOpen`] where its mechanism is
//!   [`Mechanism::LabelAtOpen`] on a single-reach identity, and
//!   [`LossReading::NothingAtAttach`] otherwise.
//! - The verdict is the judgment of the one mechanism [`mechanism`] gives
//!   the kind for the supply, subject to the sealed rule when the supply is S2
//!   and the kind is `nvme` or `hdd`. A kind with none reads
//!   [`SupplyRefusal::NoMechanism`]; a mechanism that refuses reads its
//!   refusal; an accepting mechanism reads its [`Mechanism`] code. The
//!   table selects a mechanism for each kind and supply, and the verdict
//!   rules apply the sealed rule.
//! - The sealed rule: on `nvme` and `hdd`, an accepted S2 whose derived unit
//!   is below [`UNIT_BYTES`] bytes, the metadata layout's transfer unit,
//!   reads [`Mechanism::Sealed`], for which
//!   [`DeviceAcceptance::block_write`] returns `Sealed`. On `ebs` S2 reads
//!   its table mechanism for every derived unit, and the volume's attach
//!   refuses a unit below the layout's transfer unit.
//! - On `nvme` and `hdd`, S2 reads [`SupplyRefusal::BelowRootSpan`] when the
//!   namespace's capacity is below [`ROOT_SPAN`] bytes, and
//!   [`DeviceAcceptance::unsupplied`] then returns `true`.
//! - On `nvme` and `hdd` of a single-reach identity, S3's mechanism is
//!   [`Mechanism::SingleReach`], which reads
//!   [`SupplyRefusal::SharedNamespace`] when NMIC bit 0 of the mapped
//!   namespace's Identify data is set. Every build selects
//!   [`Mechanism::LabelAtOpen`] for S4 of a single-reach `nvme` identity.
//! - In crate tests or builds with both the `measure` feature and `kestrike_lab`,
//!   [`serves_kind`] accepts a single-reach pair exactly when [`attaches_kind`]
//!   returns `true` and the calling thread holds an [`Assumption`] for the kind.
//! - On a kind whose S1 or S2 has a mechanism, both slots take their
//!   verdicts from one call of [`PersistenceProfile::derive`] over the facts
//!   the volume later reads.
//! - [`OpenReport`] is formed from the result of one attach of the driver and
//!   states that attach's end on one line: the mapped device, the verdict
//!   and each reason. The verdict is `accepted` exactly when the attach
//!   returned a driver and [`DeviceAcceptance::accepted`] holds for its
//!   record. A report whose attach formed a record names the device that
//!   record was formed for.
//!
//! Field names follow the NVM Express Base and NVM Command Set
//! specifications (<https://nvmexpress.org/specifications/>).

use std::fmt;

use super::identify::{
    AttachFacts, BlockWrite, IDENTIFY_LEN, IdentifyFacts, IdentifyMalformed, IdentifySnapshot,
    ReadShare,
};
use super::profile::{DeriveRefusal, PersistenceProfile, UnitSource};
use super::torn_write::TornWriteFields;
use super::{SpdkAttachError, recorded_identity};

use crate::bind::{
    DeviceKind, InstanceMark, MappingsError, NvmeBinding, SERIAL_MAX, SerialRule, format_pci,
    identity_row, is_volume_id,
};
use crate::failover::admission::AdmissionError;
use crate::failover::identity::{MAX_VOLUME_LEN, is_volume};
use crate::failover::records::Reach;
use crate::storage::recovery::UNIT_BYTES;
use crate::storage::volume::Coded;

/// The four supplies, in the order S1 to S4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supply {
    /// S1: a completed write is durable.
    Durable,
    /// S2: a write of the atomic unit lands whole or not at all.
    Atomic,
    /// S3: the device enforces exclusive ownership.
    Ownership,
    /// S4: loss is reported.
    Loss,
}

impl Supply {
    /// The supply's position, S1 to S4, in a row of mechanisms.
    pub const fn index(self) -> usize {
        match self {
            Self::Durable => 0,
            Self::Atomic => 1,
            Self::Ownership => 2,
            Self::Loss => 3,
        }
    }
}

/// An accepted supply's code: the mechanism that supplies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    /// S1: the controller reports no volatile write cache, so a successful
    /// completion stands for persistence under the backend's service contract.
    CompletionWithoutVolatileCache,
    /// S2: the atomic unit the Identify data reports, as the persistence
    /// profile derives it.
    IdentifyAtomicUnit,
    /// S2 on `nvme` and `hdd` whose derived unit is below [`UNIT_BYTES`]
    /// bytes; [`DeviceAcceptance::block_write`] returns [`BlockWrite::Sealed`]
    /// for this verdict.
    Sealed,
    /// S3: NVMe reservations under extended host identifiers.
    NvmeReservations,
    /// S3: exactly one host can reach the device.
    SingleReach,
    /// S4: the control plane's listing of the volume.
    ControlPlaneListing,
    /// S4 reads the label at open on `nvme` and `hdd`.
    LabelAtOpen,
}

const REACH_FACTS: &str =
    "attach_facts=identity,vfio-pci,device-lock,connect statement_facts=ready";

impl Mechanism {
    pub const fn supply(self) -> Supply {
        match self {
            Self::CompletionWithoutVolatileCache => Supply::Durable,
            Self::IdentifyAtomicUnit | Self::Sealed => Supply::Atomic,
            Self::NvmeReservations | Self::SingleReach => Supply::Ownership,
            Self::ControlPlaneListing | Self::LabelAtOpen => Supply::Loss,
        }
    }

    fn judge(self, derived: Option<DeriveRefusal>) -> SupplyVerdict {
        let refused = match (self, derived) {
            (
                Self::CompletionWithoutVolatileCache,
                Some(refusal @ DeriveRefusal::Ineligible(_)),
            )
            | (Self::IdentifyAtomicUnit | Self::Sealed, Some(refusal)) => Some(refusal),
            (Self::CompletionWithoutVolatileCache | Self::IdentifyAtomicUnit | Self::Sealed, _)
            | (
                Self::NvmeReservations
                | Self::SingleReach
                | Self::ControlPlaneListing
                | Self::LabelAtOpen,
                _,
            ) => None,
        };
        match refused {
            Some(refusal) => SupplyVerdict::Refused(SupplyRefusal::Derive(refusal)),
            None => SupplyVerdict::Accepted(self),
        }
    }
}

/// Why a supply is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyRefusal {
    /// [`mechanism`] returns `None` for the kind and supply.
    NoMechanism,
    /// S3's mechanism is [`Mechanism::SingleReach`] and the mapped namespace's NMIC bit 0 is set: the namespace may
    /// be attached to two or more controllers.
    SharedNamespace,
    BelowRootSpan {
        capacity: u64,
        least: u64,
    },
    /// The persistence profile's derivation refused.
    Derive(DeriveRefusal),
}

/// The atomic-supply capacity threshold allows for two `WIDER_READ`-byte reads.
pub(crate) const ROOT_SPAN: u64 = 2 * crate::storage::recovery::WIDER_READ as u64;

const _: () = assert!(ROOT_SPAN == 524_288);

/// A slot's verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyVerdict {
    Accepted(Mechanism),
    Refused(SupplyRefusal),
}

impl fmt::Display for SupplyVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Accepted(mechanism) => write!(f, "Mechanism::{mechanism:?}"),
            Self::Refused(refusal) => crate::storage::OpenReason::Supply(*refusal).fmt(f),
        }
    }
}

/// A reading of the Identify snapshot, or why the snapshot does not decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation<T> {
    Read(T),
    Undecodable(IdentifyMalformed),
}

/// The S1 reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheReading {
    /// VWC bit 0: a volatile write cache is present.
    pub volatile_write_cache: bool,
}

/// The S2 reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtomicReading {
    /// The active LBA format's logical block size in bytes.
    pub sector_size: u32,
    /// Atomic write unit power fail, zero-based, in logical blocks.
    pub awupf: u16,
    /// Namespace atomic write unit power fail, zero-based, in logical blocks.
    pub nawupf: u16,
    /// NSFEAT bit 1: the namespace's atomic fields apply in place of the
    /// controller's.
    pub namespace_atomics: bool,
    /// The derived profile's atomic unit in logical blocks and its source
    /// fields; `None` when no derivation yields a profile.
    pub unit: Option<(u64, UnitSource)>,
}

/// The S3 reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnershipReading {
    /// CTRATT bit 0: the controller takes extended host identifiers.
    pub extended_host_id: bool,
    /// ONCS bit 5: the controller supports reservations.
    pub reservations: bool,
    /// Whether the reservation share and its Report buffer fit the queue
    /// limits the driver derived.
    pub share_fits: bool,
    /// NMIC bit 0 of the mapped namespace's Identify data: the namespace may be attached to two or more controllers.
    pub shared_namespace: bool,
}

/// The S4 reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossReading {
    /// S4's evidence lies outside the Identify data, so the attach records
    /// this marker in its place.
    NothingAtAttach,
    /// S4 reads the record's label at open, and `state` names whose state the label covers.
    LabelAtOpen { state: LossState },
}

/// Whose state S4's label covers on a single-reach row: the instance's on instance storage, the volume's on an
/// attached volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossState {
    Instance,
    Volume,
}

/// One supply's reading and verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupplySlot<R> {
    reading: R,
    verdict: SupplyVerdict,
}

impl<R> SupplySlot<R> {
    pub fn reading(&self) -> &R {
        &self.reading
    }

    pub fn verdict(&self) -> SupplyVerdict {
        self.verdict
    }
}

/// Attach checks the live controller against the identity recorded for its address; a [`DeviceAcceptance`] holds
/// that identity once the controller matched it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedIdentity {
    /// The controller's PCI address.
    pub address: String,
    pub serial: String,
    pub model: String,
    /// The PCI vendor and device.
    pub pci: (u16, u16),
    pub nsid: u32,
    pub sector_size: u32,
    /// Namespace capacity in bytes.
    pub capacity: u64,
}

impl AcceptedIdentity {
    fn of(address: String, model: String, pci: (u16, u16), facts: &AttachFacts) -> Self {
        Self {
            address,
            serial: facts.identity.serial.clone(),
            model,
            pci,
            nsid: facts.identity.nsid,
            sector_size: facts.identity.sector_size,
            capacity: facts.identity.capacity,
        }
    }
}

/// [`Supply::index`] maps S1 through S4 to slots in the returned array.
fn mechanisms(kind: DeviceKind, pci: (u16, u16)) -> [Option<Mechanism>; 4] {
    match kind {
        DeviceKind::Ebs => [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            Some(Mechanism::NvmeReservations),
            Some(Mechanism::ControlPlaneListing),
        ],
        DeviceKind::Nvme | DeviceKind::Hdd => {
            let reach = crate::bind::identity_reach(kind, pci);
            let ownership = match reach {
                Reach::Instance | Reach::Attached => Some(Mechanism::SingleReach),
                Reach::Shared => None,
            };
            [
                Some(Mechanism::CompletionWithoutVolatileCache),
                Some(Mechanism::IdentifyAtomicUnit),
                ownership,
                LossState::of(reach)
                    .filter(|_| labelled(kind, pci))
                    .map(|_| Mechanism::LabelAtOpen),
            ]
        }
    }
}

impl LossState {
    /// The state S4 reads at open for `reach`. `Shared` reach takes the control plane's listing instead.
    const fn of(reach: Reach) -> Option<Self> {
        match reach {
            Reach::Instance => Some(Self::Instance),
            Reach::Attached => Some(Self::Volume),
            Reach::Shared => None,
        }
    }
}

/// For `hdd` on a PCI pair other than the EBS controller's, S4 requires the calling thread to hold an
/// [`Assumption`] for `hdd` to select [`Mechanism::LabelAtOpen`].
fn labelled(kind: DeviceKind, pci: (u16, u16)) -> bool {
    let st1 = kind == DeviceKind::Hdd && pci == crate::bind::ControllerIdentity::EBS.pci;
    kind == DeviceKind::Nvme || st1 || assumed(kind)
}

#[cfg(any(test, feature = "measure"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Assumption {
    /// `Supplies` accepts S1, S2 and S4 unjudged.
    #[cfg(test)]
    Supplies,
    Label,
}

#[cfg(any(test, feature = "measure"))]
thread_local! {
    static ASSUMED: std::cell::Cell<Option<(DeviceKind, Assumption)>> =
        const { std::cell::Cell::new(None) };
}

/// Returns `true` when the calling thread holds either [`Assumption`] for `kind`.
#[cfg(any(test, feature = "measure"))]
fn assumed(kind: DeviceKind) -> bool {
    ASSUMED.get().is_some_and(|(selected, _)| selected == kind)
}

#[cfg(test)]
fn unjudged(kind: DeviceKind) -> bool {
    ASSUMED.get() == Some((kind, Assumption::Supplies))
}

#[cfg(not(any(test, feature = "measure")))]
const fn assumed(_: DeviceKind) -> bool {
    false
}

#[cfg(not(test))]
const fn unjudged(_: DeviceKind) -> bool {
    false
}

#[cfg(not(any(test, feature = "measure")))]
const _: () = assert!(
    !assumed(DeviceKind::Ebs) && !assumed(DeviceKind::Nvme) && !assumed(DeviceKind::Hdd),
    "only the crate's tests and a build with the feature `measure` select a kind whose label is assumed"
);

#[cfg(not(test))]
const _: () = assert!(
    !unjudged(DeviceKind::Ebs) && !unjudged(DeviceKind::Nvme) && !unjudged(DeviceKind::Hdd),
    "only the crate's tests select a kind whose supplies are accepted unjudged"
);

/// Each call selects `kind` for S1, S2 and S4 acceptance on the calling thread.
#[cfg(test)]
#[must_use]
pub(crate) fn assume_supplies(kind: DeviceKind) -> Assumed {
    Assumed::selecting(kind, Assumption::Supplies)
}

/// [`Assumption::Label`] selects `kind` for S4's label at open on a single-reach identity, on the calling thread.
/// In crate tests or builds with both the `measure` feature and `kestrike_lab`, while the calling thread holds this
/// selection, [`serves_kind`] accepts a single-reach pair for `kind` exactly when [`attaches_kind`] accepts the pair.
#[cfg(any(test, feature = "measure"))]
#[must_use]
pub(crate) fn assume_label(kind: DeviceKind) -> Assumed {
    Assumed::selecting(kind, Assumption::Label)
}

/// `Assumed` restores the selection its thread held before the call, on drop. The guard stays on that thread.
#[cfg(any(test, feature = "measure"))]
pub(crate) struct Assumed(
    Option<(DeviceKind, Assumption)>,
    std::marker::PhantomData<*const ()>,
);

#[cfg(any(test, feature = "measure"))]
impl Assumed {
    fn selecting(kind: DeviceKind, assumption: Assumption) -> Self {
        Self(
            ASSUMED.replace(Some((kind, assumption))),
            std::marker::PhantomData,
        )
    }
}

#[cfg(any(test, feature = "measure"))]
impl Drop for Assumed {
    fn drop(&mut self) {
        ASSUMED.set(self.0);
    }
}

/// If [`Assumed`] implements `Send`, two `AmbiguousIfSend` implementations apply and the lookup becomes ambiguous.
#[cfg(any(test, feature = "measure"))]
const _: () = {
    trait AmbiguousIfSend<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    let _ = <Assumed as AmbiguousIfSend<_>>::item;
};

pub(crate) fn mechanism(kind: DeviceKind, pci: (u16, u16), supply: Supply) -> Option<Mechanism> {
    mechanisms(kind, pci)[supply.index()]
}

/// [`Exclusion`] identifies how a device enforces single ownership ([`Supply::Ownership`]): by NVMe reservations,
/// or by the driver's claim that only one host reaches the device, with that device's [`Reach`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusion {
    Reservations,
    SingleReach(Reach),
}

/// [`exclusion`] returns the [`Supply::Ownership`] mechanism for `kind` and PCI identity `pci`, or `None` when
/// `kind` names no device kind or the acceptance table holds no such mechanism.
pub fn exclusion(kind: &str, pci: (u16, u16)) -> Option<Exclusion> {
    let kind = DeviceKind::parse(kind)?;
    match mechanism(kind, pci, Supply::Ownership)? {
        Mechanism::NvmeReservations => Some(Exclusion::Reservations),
        Mechanism::SingleReach => Some(Exclusion::SingleReach(crate::bind::identity_reach(
            kind, pci,
        ))),
        _ => None,
    }
}

pub(super) fn attaches_row(row: [Option<Mechanism>; 4]) -> bool {
    row.iter().all(Option::is_some)
}

/// The S2 mechanism of `kind` for a derived unit below [`UNIT_BYTES`] bytes,
/// in place of the table's: [`Mechanism::Sealed`] on `nvme` and `hdd`, and
/// `None` on `ebs`, whose S2 keeps the table's mechanism for every unit and
/// whose volume attach reports a metadata layout refusal for units below
/// [`UNIT_BYTES`].
const fn below_unit(kind: DeviceKind) -> Option<Mechanism> {
    match kind {
        DeviceKind::Ebs => None,
        DeviceKind::Nvme | DeviceKind::Hdd => Some(Mechanism::Sealed),
    }
}

pub(crate) const fn kind_block_write(kind: DeviceKind) -> Option<BlockWrite> {
    match below_unit(kind) {
        None => Some(BlockWrite::Atomic),
        Some(_) => None,
    }
}

pub(crate) fn attaches_kind(kind: DeviceKind, pci: (u16, u16)) -> bool {
    crate::bind::identity_row(kind, pci).is_some() && attaches_row(mechanisms(kind, pci))
}

/// In crate tests or builds with both the `measure` feature and `kestrike_lab`, `serves_kind` accepts a single-reach pair exactly when [`attaches_kind`] returns `true` and the calling thread holds an [`Assumption`] for `kind`.
/// Every other build refuses every single-reach pair.
pub(crate) fn serves_kind(kind: DeviceKind, pci: (u16, u16)) -> bool {
    let shared = crate::bind::identity_reach(kind, pci) == Reach::Shared;
    attaches_kind(kind, pci) && (shared || serving_selected(kind))
}

/// In crate tests or builds with both the `measure` feature and `kestrike_lab`, `serving_selected` returns `true` exactly when the calling thread holds an [`Assumption`] for `kind`. In every other build, `serving_selected` returns `false`.
#[cfg(any(test, all(feature = "measure", kestrike_lab)))]
pub(super) fn serving_selected(kind: DeviceKind) -> bool {
    assumed(kind)
}

#[cfg(not(any(test, all(feature = "measure", kestrike_lab))))]
pub(super) const fn serving_selected(_: DeviceKind) -> bool {
    false
}

#[cfg(not(any(test, all(feature = "measure", kestrike_lab))))]
const _: () = assert!(
    !serving_selected(DeviceKind::Ebs)
        && !serving_selected(DeviceKind::Nvme)
        && !serving_selected(DeviceKind::Hdd),
    "only the crate's tests and a lab build of the measuring program select a single-reach kind that a serving admission accepts"
);

/// `soaks_kind` governs admission of a single-reach pair to bound soak runs.
pub(crate) fn soaks_kind(kind: DeviceKind, pci: (u16, u16)) -> bool {
    let reach = crate::bind::identity_reach(kind, pci);
    let ruled = match kind {
        DeviceKind::Nvme => reach == Reach::Instance,
        DeviceKind::Hdd => {
            pci == crate::bind::ControllerIdentity::EBS.pci && reach == Reach::Attached
        }
        DeviceKind::Ebs => false,
    };
    ruled && attaches_kind(kind, pci)
}

/// `shared_namespace` tests NMIC bit 0 at byte 30 of the Identify Namespace structure `page`.
fn shared_namespace(page: &[u8; IDENTIFY_LEN]) -> bool {
    page[std::mem::offset_of!(spdk_sys::spdk_nvme_ns_data, nmic)] & 1 == 1
}

/// Whether `controller` and `namespace`, later bytes of the two Identify structures `accepted` holds, still
/// report what a driver holds of them while it runs: every fact the attach decodes and reads, with NMIC bit 0,
/// the torn-write fields and the reservation capabilities.
///
/// - Every fact [`IdentifyFacts::decode`] reads: the controller's vendor, serial, model, firmware, version,
///   volatile write cache, ONCS, CTRATT, MDTS, AWUN, AWUPF and ACWU, and the namespace's size (NSZE), active
///   format with its block size and metadata size, NSFEAT bits 1 and 6, NAWUN, NAWUPF, NACWU, NABSN, NABO,
///   NABSPF and NOIOB.
/// - NMIC bit 0, which S3 reads, and the torn-write fields the profile reads.
/// - RESCAP, the namespace's reservation capabilities: a driver that fences by reservations rests on the
///   reservation types the namespace takes and on whether a reservation persists through a power loss.
///
/// The fields it does not hold are the namespace's allocation counts (NCAP, NUSE, NVMCAP) and the fields that
/// neither the acceptance, the driver's limits nor the persistence profile reads, so bytes that differ in those
/// alone answer `true`. A snapshot that did not decode has no facts to hold: it is held byte for byte. The
/// comparison reads the bytes in place and allocates nothing.
pub(crate) fn facts_hold(
    accepted: &IdentifySnapshot,
    controller: &[u8; IDENTIFY_LEN],
    namespace: &[u8; IDENTIFY_LEN],
) -> bool {
    let raw = accepted.raw();
    let Ok(facts) = accepted.decoded() else {
        return controller == raw.controller() && namespace == raw.namespace();
    };
    let rescap = std::mem::offset_of!(spdk_sys::spdk_nvme_ns_data, nsrescap);
    raw.decoded_bytes_hold(facts.lba_format, controller, namespace)
        && shared_namespace(namespace) == shared_namespace(raw.namespace())
        && TornWriteFields::of_page(namespace, facts) == TornWriteFields::decode(raw, facts)
        && namespace[rescap] == raw.namespace()[rescap]
}

/// `facts_hold_grown` compares the namespace's NGUID and EUI64 beside the facts of [`facts_hold`], and passes every value of NSZE.
pub(crate) fn facts_hold_grown(
    accepted: &IdentifySnapshot,
    controller: &[u8; IDENTIFY_LEN],
    namespace: &[u8; IDENTIFY_LEN],
) -> bool {
    use std::mem::offset_of;
    let kept = accepted.raw().namespace();
    let size = offset_of!(spdk_sys::spdk_nvme_ns_data, nsze);
    let size = size..size + 8;
    let identity = offset_of!(spdk_sys::spdk_nvme_ns_data, nguid);
    let identity = identity..identity + 24;
    let mut page = *namespace;
    page[size.clone()].copy_from_slice(&kept[size]);
    namespace[identity.clone()] == kept[identity] && facts_hold(accepted, controller, &page)
}

fn observe<T>(
    decoded: Result<&IdentifyFacts, IdentifyMalformed>,
    read: impl FnOnce(&IdentifyFacts) -> T,
) -> Observation<T> {
    match decoded {
        Ok(facts) => Observation::Read(read(facts)),
        Err(malformed) => Observation::Undecodable(malformed),
    }
}

/// The record holds four supply slots: S1 [`durable`](Self::durable), S2
/// [`atomic`](Self::atomic), S3 [`ownership`](Self::ownership) and S4
/// [`loss`](Self::loss), each a reading of the Identify snapshot and a
/// verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAcceptance {
    kind: DeviceKind,
    identity: AcceptedIdentity,
    durable: SupplySlot<Observation<CacheReading>>,
    atomic: SupplySlot<Observation<AtomicReading>>,
    ownership: SupplySlot<Observation<OwnershipReading>>,
    loss: SupplySlot<LossReading>,
}

impl DeviceAcceptance {
    pub(crate) fn form(
        kind: DeviceKind,
        address: String,
        model: String,
        pci: (u16, u16),
        facts: &AttachFacts,
        share_fits: bool,
    ) -> Self {
        let identity = AcceptedIdentity::of(address, model, pci, facts);
        Self::judged(kind, mechanisms(kind, pci), identity, facts, share_fits)
    }

    /// `form_over` replaces `facts.block_write` with the returned record's [`block_write`](Self::block_write) value.
    pub(crate) fn form_over(
        kind: DeviceKind,
        address: String,
        model: String,
        pci: (u16, u16),
        mut facts: AttachFacts,
        share_fits: bool,
    ) -> (AttachFacts, Self) {
        let acceptance = Self::form(kind, address, model, pci, &facts, share_fits);
        facts.kind = kind;
        facts.block_write = acceptance.block_write();
        facts.read_share = acceptance.read_share();
        (facts, acceptance)
    }

    /// Tests supply `row` to select the mechanism for each supply.
    ///
    /// # Panics
    ///
    /// When a mechanism stands in the slot of another supply.
    #[cfg(test)]
    pub(super) fn with_row(
        kind: DeviceKind,
        row: [Option<Mechanism>; 4],
        address: String,
        model: String,
        pci: (u16, u16),
        facts: &AttachFacts,
        share_fits: bool,
    ) -> Self {
        for (index, mechanism) in row.iter().enumerate() {
            assert!(
                mechanism.is_none_or(|mechanism| mechanism.supply().index() == index),
                "{mechanism:?} stands in slot {index}"
            );
        }
        let identity = AcceptedIdentity::of(address, model, pci, facts);
        Self::judged(kind, row, identity, facts, share_fits)
    }

    fn judged(
        kind: DeviceKind,
        row: [Option<Mechanism>; 4],
        identity: AcceptedIdentity,
        facts: &AttachFacts,
        share_fits: bool,
    ) -> Self {
        let derived = PersistenceProfile::derive(facts);
        let unit = (derived.as_ref().ok()).map(|profile| (profile.unit(), profile.unit_source()));
        let small = derived.as_ref().ok().and_then(|profile| {
            let unit_bytes = profile
                .unit()
                .saturating_mul(u64::from(profile.sector_size()));
            unit_of!(kind).filter(|_| unit_bytes < UNIT_BYTES)
        });
        let refusal = derived.err();
        let capacity = identity.capacity;
        let short = below_unit(kind).is_some() && capacity < ROOT_SPAN;
        let shared_namespace = shared_namespace(facts.identify.raw().namespace());
        let verdict = |supply: Supply| {
            let assumed_supply = unjudged(kind) && supply != Supply::Ownership;
            let mechanism = row[supply.index()].map(|mechanism| match (mechanism, small) {
                (Mechanism::IdentifyAtomicUnit, Some(sealed)) => sealed,
                (mechanism, _) => mechanism,
            });
            match mechanism {
                None => SupplyVerdict::Refused(SupplyRefusal::NoMechanism),
                Some(Mechanism::SingleReach) if shared!(kind, shared_namespace) => {
                    SupplyVerdict::Refused(SupplyRefusal::SharedNamespace)
                }
                Some(mechanism) if assumed_supply => SupplyVerdict::Accepted(mechanism),
                Some(_) if supply == Supply::Atomic && short => {
                    let least = ROOT_SPAN;
                    SupplyVerdict::Refused(SupplyRefusal::BelowRootSpan { capacity, least })
                }
                Some(mechanism) => mechanism.judge(refusal),
            }
        };
        let decoded = facts.identify.decoded();
        let loss = match (
            row[Supply::Loss.index()],
            LossState::of(crate::bind::identity_reach(kind, identity.pci)),
        ) {
            (Some(Mechanism::LabelAtOpen), Some(state)) => LossReading::LabelAtOpen { state },
            _ => LossReading::NothingAtAttach,
        };
        Self {
            kind,
            identity,
            durable: SupplySlot {
                reading: observe(decoded, |identify| CacheReading {
                    volatile_write_cache: identify.volatile_write_cache.present,
                }),
                verdict: verdict(Supply::Durable),
            },
            atomic: SupplySlot {
                reading: observe(decoded, |identify| AtomicReading {
                    sector_size: identify.sector_size,
                    awupf: identify.awupf,
                    nawupf: identify.atomics.nawupf,
                    namespace_atomics: identify.atomics.applies,
                    unit,
                }),
                verdict: verdict(Supply::Atomic),
            },
            ownership: SupplySlot {
                reading: observe(decoded, |identify| OwnershipReading {
                    extended_host_id: identify.ctratt & 1 == 1,
                    reservations: identify.oncs >> 5 & 1 == 1,
                    share_fits,
                    shared_namespace,
                }),
                verdict: verdict(Supply::Ownership),
            },
            loss: SupplySlot {
                reading: loss,
                verdict: verdict(Supply::Loss),
            },
        }
    }

    pub fn kind(&self) -> DeviceKind {
        self.kind
    }

    pub fn identity(&self) -> &AcceptedIdentity {
        &self.identity
    }

    pub fn durable(&self) -> &SupplySlot<Observation<CacheReading>> {
        &self.durable
    }

    pub fn atomic(&self) -> &SupplySlot<Observation<AtomicReading>> {
        &self.atomic
    }

    pub fn ownership(&self) -> &SupplySlot<Observation<OwnershipReading>> {
        &self.ownership
    }

    pub fn loss(&self) -> &SupplySlot<LossReading> {
        &self.loss
    }

    /// The four verdicts, in [`Supply`] order.
    pub fn verdicts(&self) -> [SupplyVerdict; 4] {
        [
            self.durable.verdict,
            self.atomic.verdict,
            self.ownership.verdict,
            self.loss.verdict,
        ]
    }

    /// `block_write` returns `Sealed` when the S2 verdict accepts
    /// [`Mechanism::Sealed`] and `Atomic` for every other verdict.
    pub fn block_write(&self) -> BlockWrite {
        match self.atomic.verdict {
            SupplyVerdict::Accepted(Mechanism::Sealed) => BlockWrite::Sealed,
            _ => BlockWrite::Atomic,
        }
    }

    /// The read share of the kind's row of the attach shape's rule.
    pub fn read_share(&self) -> ReadShare {
        super::shape::AttachShape::facts(self.kind).read_share
    }

    pub fn unsupplied(&self) -> bool {
        self.verdicts().iter().any(|verdict| {
            matches!(
                verdict,
                SupplyVerdict::Refused(
                    SupplyRefusal::NoMechanism
                        | SupplyRefusal::SharedNamespace
                        | SupplyRefusal::BelowRootSpan { .. }
                )
            )
        })
    }

    pub fn accepted(&self) -> bool {
        (self.verdicts().iter()).all(|verdict| matches!(verdict, SupplyVerdict::Accepted(_)))
    }

    /// On a row whose serial is the volume ID, [`recorded_identity`] refuses a binding whose volume has another serial.
    pub(crate) fn formed_for(&self, binding: &NvmeBinding) -> bool {
        self.kind == binding.kind
            && recorded_identity(binding).is_ok_and(|identity| identity == self.identity)
    }

    /// The report prints slots in this order.
    fn slots(&self) -> [(&'static str, SupplyVerdict, &dyn fmt::Display); 4] {
        [
            ("S1", self.durable.verdict, &self.durable),
            ("S2", self.atomic.verdict, &self.atomic),
            ("S3", self.ownership.verdict, &self.ownership),
            ("S4", self.loss.verdict, &self.loss),
        ]
    }

    pub fn report<'r>(&'r self, provenance: Provenance<'r>) -> AcceptanceReport<'r> {
        AcceptanceReport {
            record: self,
            provenance: Some(provenance),
        }
    }
}

pub(crate) fn hdd_on_ebs(facts: &AttachFacts) -> bool {
    let model = crate::bind::ControllerIdentity::EBS.model;
    facts.kind == DeviceKind::Hdd
        && facts.read_share == ReadShare::Kept
        && (facts.identify.decoded()).is_ok_and(|identify| identify.model == model)
}

pub(crate) fn one_queue(facts: &AttachFacts) -> bool {
    facts.kind == DeviceKind::Hdd && !hdd_on_ebs(facts)
}

/// `instance` and `boot` identify the mappings file the attach read.
#[derive(Debug, Clone, Copy)]
pub struct Provenance<'r> {
    pub instance: &'r str,
    pub boot: &'r str,
}

/// When provenance is present, the report escapes control and non-ASCII characters in `instance` and `boot` on its
/// first line.
pub struct AcceptanceReport<'r> {
    record: &'r DeviceAcceptance,
    provenance: Option<Provenance<'r>>,
}

impl fmt::Display for DeviceAcceptance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        AcceptanceReport {
            record: self,
            provenance: None,
        }
        .fmt(f)
    }
}

impl fmt::Display for AcceptanceReport<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let record = self.record;
        let identity = &record.identity;
        if let Some(provenance) = self.provenance {
            write!(
                f,
                "instance={} boot={} ",
                Word(provenance.instance),
                Word(provenance.boot)
            )?;
        }
        writeln!(
            f,
            "address={} kind={} serial={} nsid={}",
            identity.address,
            record.kind,
            Word(&identity.serial),
            identity.nsid
        )?;
        writeln!(
            f,
            "model={:?} pci={} sector_size={} capacity={}",
            identity.model,
            format_pci(identity.pci),
            identity.sector_size,
            identity.capacity
        )?;
        if self.provenance.is_some() {
            writeln!(f, "host_id=unset")?;
        }
        for (name, _, slot) in record.slots() {
            writeln!(f, "{name} {slot}")?;
        }
        write!(f, "verdict={}", verdict_word(record.accepted()))
    }
}

const fn verdict_word(accepted: bool) -> &'static str {
    if accepted { "accepted" } else { "refused" }
}

impl<R: fmt::Display> fmt::Display for SupplySlot<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.verdict, self.reading)?;
        if self.verdict == SupplyVerdict::Accepted(Mechanism::SingleReach) {
            write!(f, " {REACH_FACTS}")?;
        }
        Ok(())
    }
}

/// `Display` keeps the text one word of a `name=value` line: it writes a backslash, `=` and each character outside
/// `!` to `~` as `\u{...}` with the code in hexadecimal, and every other character as it stands.
struct Word<'r>(&'r str);

impl fmt::Display for Word<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for character in self.0.chars() {
            if character.is_ascii_graphic() && !matches!(character, '\\' | '=') {
                fmt::Write::write_char(f, character)?;
            } else {
                write!(f, "{}", character.escape_unicode())?;
            }
        }
        Ok(())
    }
}

/// A mappings entry whose serial and volume fit a device line.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Named<'r>(&'r NvmeBinding, Option<InstanceMark>);

impl<'r> Named<'r> {
    /// # Errors
    ///
    /// `Named::of` returns `Format("nvme.serial")` when `serial` is empty or exceeds [`SERIAL_MAX`] bytes.
    pub(crate) fn of(device: &'r NvmeBinding) -> Result<Self, MappingsError> {
        let volume = device.volume.as_str();
        let named = match identity_row(device.kind, device.pci).map(|row| row.serial) {
            Some(SerialRule::VolumeId) => {
                volume.len() <= MAX_VOLUME_LEN && volume.starts_with("vol-") && is_volume_id(volume)
            }
            Some(SerialRule::Stated) | None => is_volume(volume),
        };
        if !named {
            return Err(MappingsError::Format("nvme.volume"));
        }
        if !(1..=SERIAL_MAX).contains(&device.serial.len()) {
            return Err(MappingsError::Format("nvme.serial"));
        }
        Ok(Self(device, None))
    }

    pub(crate) fn marked(self, mark: Option<InstanceMark>) -> Self {
        Self(self.0, mark)
    }

    pub(crate) fn mark(self) -> Option<InstanceMark> {
        self.1
    }

    pub(crate) fn entry(self) -> &'r NvmeBinding {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreported<'r> {
    Unread,
    Changed,
    Moved(&'r DeviceAcceptance),
}

/// The report of one open of a mapped device: how the driver's attach of the device ended, and why.
///
/// `Display` writes the record's own report first, where the attach formed a record, and ends with the device line,
/// which carries no line feed:
///
/// ```text
/// device kind=<kind> serial=<serial> volume=<volume> verdict=<accepted|refused> <reasons>
/// ```
///
/// `kind`, `serial` and `volume` are the mappings record's, the serial and the volume each written as one word,
/// so the first `verdict=` of the line is the report's. A reason is ` supply=S<n> reason=<code> <reading>` for a
/// slot of the record, with the text the record's slot line holds behind its name, or ` reason=<code>` with the
/// code of the attach's refusal. An accepted report holds the four slots. A refused report holds each refused slot
/// of its record, then the refusal's code. An `Unsupplied` refusal whose record refuses a slot adds no code.
/// A serial or a model the attach read from the controller stands in the code between double quotes, blanks included.
pub(crate) struct OpenReport<'r> {
    device: Named<'r>,
    provenance: Provenance<'r>,
    attached: Result<&'r DeviceAcceptance, &'r SpdkAttachError>,
}

impl<'r> OpenReport<'r> {
    /// An inspection connects with a zero host identifier, which the record's line `host_id=unset` states.
    pub(crate) fn of(
        device: Named<'r>,
        provenance: Provenance<'r>,
        attached: Result<&'r DeviceAcceptance, &'r SpdkAttachError>,
    ) -> Result<Self, Unreported<'r>> {
        let report = Self {
            device,
            provenance,
            attached,
        };
        match (attached, report.record()) {
            (Err(SpdkAttachError::Mappings), _) => Err(Unreported::Unread),
            (Err(SpdkAttachError::Authority(AdmissionError::Binding)), _) => {
                Err(Unreported::Changed)
            }
            (_, Some(record)) if !record.formed_for(device.0) => Err(Unreported::Moved(record)),
            _ => Ok(report),
        }
    }

    fn record(&self) -> Option<&'r DeviceAcceptance> {
        match self.attached {
            Ok(record) => Some(record),
            Err(SpdkAttachError::Unsupplied(record) | SpdkAttachError::Qpair(record)) => {
                Some(&**record)
            }
            Err(_) => None,
        }
    }

    /// Whether the open accepted the device: the attach returned a driver whose record accepts every supply.
    pub(crate) fn accepted(&self) -> bool {
        self.attached.is_ok_and(DeviceAcceptance::accepted)
    }
}

impl fmt::Display for OpenReport<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let record = self.record();
        if let Some(record) = record {
            writeln!(f, "{}", record.report(self.provenance))?;
        }
        let accepted = self.accepted();
        let device = self.device.0;
        write!(
            f,
            "device kind={} serial={} volume={} verdict={}",
            device.kind,
            Word(&device.serial),
            device.volume,
            verdict_word(accepted)
        )?;
        let mut stated = false;
        for (name, verdict, slot) in record.into_iter().flat_map(DeviceAcceptance::slots) {
            if matches!(verdict, SupplyVerdict::Accepted(_)) == accepted {
                write!(f, " supply={name} reason={slot}")?;
                stated = true;
            }
        }
        match self.attached {
            Ok(_) => Ok(()),
            Err(SpdkAttachError::Unsupplied(_)) if stated => Ok(()),
            Err(refusal) => {
                f.write_str(" reason=")?;
                Coded::write_code(refusal, f)
            }
        }
    }
}

impl<T: fmt::Display> fmt::Display for Observation<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(reading) => reading.fmt(f),
            Self::Undecodable(malformed) => write!(f, "undecodable={malformed}"),
        }
    }
}

impl fmt::Display for CacheReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "volatile_write_cache={}", self.volatile_write_cache)
    }
}

impl fmt::Display for AtomicReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "sector_size={} awupf={} nawupf={} namespace_atomics={} unit=",
            self.sector_size, self.awupf, self.nawupf, self.namespace_atomics
        )?;
        let Some((unit, source)) = self.unit else {
            return f.write_str("none");
        };
        let source = match source {
            UnitSource::OneBlock => "one-block",
            UnitSource::Standard => "standard",
            UnitSource::Vendor => "vendor",
            UnitSource::Both => "both",
        };
        write!(f, "{unit} unit_source={source}")
    }
}

impl fmt::Display for OwnershipReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "extended_host_id={} reservations={} share_fits={} shared_namespace={}",
            self.extended_host_id, self.reservations, self.share_fits, self.shared_namespace
        )
    }
}

impl fmt::Display for LossReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingAtAttach => f.write_str("reading=nothing-at-attach"),
            Self::LabelAtOpen { state } => {
                let state = match state {
                    LossState::Instance => "instance",
                    LossState::Volume => "volume",
                };
                write!(
                    f,
                    "reading=label-at-open state={state} limit=a-failure-under-a-running-instance-shows-as-io-errors-and-at-the-next-open"
                )
            }
        }
    }
}

#[cfg(not(test))]
macro_rules! unit_of {
    ($kind:expr) => {
        below_unit($kind)
    };
}

#[cfg(test)]
macro_rules! unit_of {
    ($kind:expr) => {
        match plant::broken($kind, plant::Break::UnitSwapped) {
            true => below_unit($kind).xor(Some(Mechanism::Sealed)),
            false => below_unit($kind),
        }
    };
}

#[cfg(not(test))]
macro_rules! shared {
    ($kind:expr, $shared:expr) => {
        $shared
    };
}

#[cfg(test)]
macro_rules! shared {
    ($kind:expr, $shared:expr) => {
        $shared && !plant::broken($kind, plant::Break::SharingUnread)
    };
}

use {shared, unit_of};

#[cfg(test)]
pub(crate) mod plant {
    use std::cell::Cell;

    use crate::bind::DeviceKind;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Break {
        /// S2 takes the sealed mechanism for a unit below `UNIT_BYTES` bytes on `ebs`, and the table's
        /// mechanism on `nvme` and `hdd`.
        UnitSwapped,
        /// S3 of a single-reach row reads its mechanism with NMIC bit 0 set.
        SharingUnread,
    }

    thread_local! {
        static BROKEN: Cell<Option<(DeviceKind, Break)>> = const { Cell::new(None) };
    }

    pub(super) fn broken(kind: DeviceKind, fault: Break) -> bool {
        BROKEN.get() == Some((kind, fault))
    }

    /// Dropping `Planted` clears the break on the thread that runs `drop`.
    pub(crate) struct Planted(());

    /// `arm` sets the calling thread's break to `(kind, fault)`.
    #[must_use]
    pub(crate) fn arm(kind: DeviceKind, fault: Break) -> Planted {
        BROKEN.set(Some((kind, fault)));
        Planted(())
    }

    impl Drop for Planted {
        fn drop(&mut self) {
            BROKEN.set(None);
        }
    }
}
