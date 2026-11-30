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
//!   S4 reads nothing at attach.
//! - The verdict is the judgment of the one mechanism [`mechanism`] gives
//!   the kind for the supply. A kind with none reads
//!   [`SupplyRefusal::NoMechanism`]; a mechanism that refuses reads its
//!   refusal; an accepting mechanism reads its [`Mechanism`] code. A new
//!   mechanism is a change of the table alone, and the record keeps its
//!   shape.
//! - On a kind whose S1 or S2 has a mechanism, both slots take their
//!   verdicts from one call of [`PersistenceProfile::derive`] over the facts
//!   the volume later reads.
//!
//! Field names follow the NVM Express Base and NVM Command Set
//! specifications (<https://nvmexpress.org/specifications/>).

use std::fmt;

use super::identify::{AttachFacts, IdentifyFacts, IdentifyMalformed};
use super::profile::{DeriveRefusal, PersistenceProfile, UnitSource};
use crate::bind::{DeviceKind, format_pci};
use crate::failover::evidence::Pair;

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
    /// S3: NVMe reservations under extended host identifiers.
    NvmeReservations,
    /// S3: one host alone reaches the device, on the facts of [`REACH_FACTS`].
    SingleReach,
    /// S4: the control plane's listing of the volume.
    ControlPlaneListing,
}

impl Mechanism {
    pub const fn code(self) -> &'static str {
        match self {
            Self::CompletionWithoutVolatileCache => "completion-without-volatile-cache",
            Self::IdentifyAtomicUnit => "identify-atomic-unit",
            Self::NvmeReservations => "nvme-reservations",
            Self::SingleReach => "single-reach",
            Self::ControlPlaneListing => "control-plane-listing",
        }
    }
}

/// A fact of the [`Mechanism::SingleReach`] verdict of S3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReachFact {
    /// The attach establishes the live controller's identity.
    Identity,
    /// The controller's function is bound to `vfio-pci`.
    VfioPci,
    /// The attach establishes that the driver holds the device lock.
    DeviceLock,
    /// The driver runs on the connect of its own attach.
    Connect,
    /// The controller's enable and ready bits read set.
    Ready,
}

impl ReachFact {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::VfioPci => "vfio-pci",
            Self::DeviceLock => "device-lock",
            Self::Connect => "connect",
            Self::Ready => "ready",
        }
    }

    /// `true` for a fact the attach establishes ahead of the record, `false` for the ready read of each statement.
    pub const fn at_attach(self) -> bool {
        !matches!(self, Self::Ready)
    }
}

/// A `SingleReach` verdict requires every fact in `REACH_FACTS`.
pub const REACH_FACTS: [ReachFact; 5] = [
    ReachFact::Identity,
    ReachFact::VfioPci,
    ReachFact::DeviceLock,
    ReachFact::Connect,
    ReachFact::Ready,
];

/// Why a supply is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyRefusal {
    /// The kind has no mechanism for the supply in this build.
    NoMechanism,
    /// The persistence profile's derivation refused.
    Derive(DeriveRefusal),
}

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
}

/// The S4 reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossReading {
    /// S4's evidence lies outside the Identify data, so the attach records
    /// this marker in its place.
    NothingAtAttach,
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

/// Each kind's mechanism for S1 to S4, indexed by [`Supply::index`].
fn mechanisms(kind: DeviceKind) -> [Option<Mechanism>; 4] {
    match kind {
        DeviceKind::Ebs => [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            Some(Mechanism::NvmeReservations),
            Some(Mechanism::ControlPlaneListing),
        ],
        DeviceKind::Nvme | DeviceKind::Hdd if assumed(kind) => [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            Some(Mechanism::SingleReach),
            Some(Mechanism::ControlPlaneListing),
        ],
        DeviceKind::Nvme | DeviceKind::Hdd => [None, None, Some(Mechanism::SingleReach), None],
    }
}

#[cfg(test)]
thread_local! {
    static ASSUMED: std::cell::Cell<Option<DeviceKind>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn assumed(kind: DeviceKind) -> bool {
    ASSUMED.get() == Some(kind)
}

#[cfg(not(test))]
const fn assumed(_: DeviceKind) -> bool {
    false
}

/// Each call selects `kind` for S1, S2 and S4 acceptance on the calling thread. Dropping the guard clears the
/// selection on the thread that drops it.
#[cfg(test)]
pub(crate) fn assume_supplies(kind: DeviceKind) -> impl Drop {
    struct Assumed;
    impl Drop for Assumed {
        fn drop(&mut self) {
            ASSUMED.set(None);
        }
    }
    ASSUMED.set(Some(kind));
    Assumed
}

pub fn mechanism(kind: DeviceKind, supply: Supply) -> Option<Mechanism> {
    mechanisms(kind)[supply.index()]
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
        identity: AcceptedIdentity,
        facts: &AttachFacts,
        share_fits: bool,
    ) -> Self {
        Self::judged(kind, mechanisms(kind), identity, facts, share_fits)
    }

    #[cfg(test)]
    pub(super) fn with_row(
        kind: DeviceKind,
        row: [Option<Mechanism>; 4],
        identity: AcceptedIdentity,
        facts: &AttachFacts,
        share_fits: bool,
    ) -> Self {
        Self::judged(kind, row, identity, facts, share_fits)
    }

    fn judged(
        kind: DeviceKind,
        row: [Option<Mechanism>; 4],
        identity: AcceptedIdentity,
        facts: &AttachFacts,
        share_fits: bool,
    ) -> Self {
        let has = |supply: Supply| row[supply.index()];
        let derived = (has(Supply::Durable).is_some() || has(Supply::Atomic).is_some())
            .then(|| PersistenceProfile::derive(facts));
        let verdict = |supply, refusal: Option<DeriveRefusal>| match (has(supply), refusal) {
            (None, _) => SupplyVerdict::Refused(SupplyRefusal::NoMechanism),
            (Some(_), Some(refusal)) => SupplyVerdict::Refused(SupplyRefusal::Derive(refusal)),
            (Some(mechanism), None) => SupplyVerdict::Accepted(mechanism),
        };
        let (durable_refusal, atomic_refusal, unit) = match derived {
            Some(Ok(profile)) => (None, None, Some((profile.unit(), profile.unit_source()))),
            _ if assumed(kind) => (None, None, None),
            Some(Err(refusal @ DeriveRefusal::Ineligible(_))) => {
                (Some(refusal), Some(refusal), None)
            }
            Some(Err(refusal @ DeriveRefusal::Atomics(_))) => (None, Some(refusal), None),
            None => (None, None, None),
        };
        let decoded = facts.identify.decoded();
        Self {
            kind,
            identity,
            durable: SupplySlot {
                reading: observe(decoded, |facts| CacheReading {
                    volatile_write_cache: facts.volatile_write_cache.present,
                }),
                verdict: verdict(Supply::Durable, durable_refusal),
            },
            atomic: SupplySlot {
                reading: observe(decoded, |facts| AtomicReading {
                    sector_size: facts.sector_size,
                    awupf: facts.awupf,
                    nawupf: facts.atomics.nawupf,
                    namespace_atomics: facts.atomics.applies,
                    unit,
                }),
                verdict: verdict(Supply::Atomic, atomic_refusal),
            },
            ownership: SupplySlot {
                reading: observe(decoded, |facts| OwnershipReading {
                    extended_host_id: facts.ctratt & 1 == 1,
                    reservations: facts.oncs >> 5 & 1 == 1,
                    share_fits,
                }),
                verdict: verdict(Supply::Ownership, None),
            },
            loss: SupplySlot {
                reading: LossReading::NothingAtAttach,
                verdict: verdict(Supply::Loss, None),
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

    /// Whether the kind lacks a mechanism for some supply.
    pub fn unsupplied(&self) -> bool {
        self.verdicts()
            .contains(&SupplyVerdict::Refused(SupplyRefusal::NoMechanism))
    }

    pub fn accepted(&self) -> bool {
        (self.verdicts().iter()).all(|verdict| matches!(verdict, SupplyVerdict::Accepted(_)))
    }

    pub fn report<'r>(&'r self, provenance: Provenance<'r>) -> AcceptanceReport<'r> {
        AcceptanceReport {
            record: self,
            provenance: Some(provenance),
        }
    }
}

/// `instance` and `boot` identify the mappings file the attach read; `own`
/// is the pair the controller used to connect.
#[derive(Debug, Clone, Copy)]
pub struct Provenance<'r> {
    pub instance: &'r str,
    pub boot: &'r str,
    pub own: Pair,
}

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
                provenance.instance, provenance.boot
            )?;
        }
        writeln!(
            f,
            "address={} kind={} serial={} nsid={}",
            identity.address, record.kind, identity.serial, identity.nsid
        )?;
        writeln!(
            f,
            "model={:?} pci={} sector_size={} capacity={}",
            identity.model,
            format_pci(identity.pci),
            identity.sector_size,
            identity.capacity
        )?;
        if let Some(Provenance { own, .. }) = self.provenance {
            f.write_str("host_id=")?;
            for byte in own.exhid.bytes() {
                write!(f, "{byte:02x}")?;
            }
            writeln!(f, " key={:016x}", own.key.encode())?;
        }
        let slot = |f: &mut fmt::Formatter<'_>, name, verdict, reading: &dyn fmt::Display| {
            writeln!(f, "{name} {verdict} {reading}")
        };
        slot(f, "S1", record.durable.verdict, &record.durable.reading)?;
        slot(f, "S2", record.atomic.verdict, &record.atomic.reading)?;
        if record.ownership.verdict == SupplyVerdict::Accepted(Mechanism::SingleReach) {
            let facts = |at_attach: bool| {
                let named = REACH_FACTS
                    .iter()
                    .filter(move |fact| fact.at_attach() == at_attach);
                named.map(|fact| fact.code()).collect::<Vec<_>>().join(",")
            };
            writeln!(
                f,
                "S3 {} {} attach_facts={} statement_facts={}",
                record.ownership.verdict,
                record.ownership.reading,
                facts(true),
                facts(false)
            )?;
        } else {
            slot(f, "S3", record.ownership.verdict, &record.ownership.reading)?;
        }
        slot(f, "S4", record.loss.verdict, &record.loss.reading)?;
        let verdict = if record.accepted() {
            "accepted"
        } else {
            "refused"
        };
        write!(f, "verdict={verdict}")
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
            "extended_host_id={} reservations={} share_fits={}",
            self.extended_host_id, self.reservations, self.share_fits
        )
    }
}

impl fmt::Display for LossReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NothingAtAttach => f.write_str("reading=nothing-at-attach"),
        }
    }
}
