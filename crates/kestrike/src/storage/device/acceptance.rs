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
//!   the kind for the supply, subject to the sealed rule when the supply is S2
//!   and the kind is `nvme` or `hdd`. A kind with none reads
//!   [`SupplyRefusal::NoMechanism`]; a mechanism that refuses reads its
//!   refusal; an accepting mechanism reads its [`Mechanism`] code. A new
//!   mechanism is a change of the table alone, and the record keeps its
//!   shape.
//! - The sealed rule: on `nvme` and `hdd`, an accepted S2 whose derived unit
//!   is below [`UNIT_BYTES`] bytes reads [`Mechanism::Sealed`], for which
//!   [`DeviceAcceptance::block_write`] returns `Sealed`. On `ebs` S2 reads
//!   its table mechanism for every unit.
//! - On a kind whose S1 or S2 has a mechanism, both slots take their
//!   verdicts from one call of [`PersistenceProfile::derive`] over the facts
//!   the volume later reads.
//!
//! Field names follow the NVM Express Base and NVM Command Set
//! specifications (<https://nvmexpress.org/specifications/>).

use super::identify::{AttachFacts, BlockWrite, IdentifyFacts, IdentifyMalformed};
use super::profile::{DeriveRefusal, PersistenceProfile, UnitSource};
use crate::bind::DeviceKind;
use crate::storage::recovery::UNIT_BYTES;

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
    /// S4: the control plane's listing of the volume.
    ControlPlaneListing,
}

/// Why a supply is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyRefusal {
    /// [`mechanism`] returns `None` for the kind and supply.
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
const fn mechanisms(kind: DeviceKind) -> [Option<Mechanism>; 4] {
    match kind {
        DeviceKind::Ebs => [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            Some(Mechanism::NvmeReservations),
            Some(Mechanism::ControlPlaneListing),
        ],
        DeviceKind::Nvme | DeviceKind::Hdd => [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            None,
            None,
        ],
    }
}

/// The kind's mechanism for the supply in the table. On `nvme` and `hdd` a
/// record's S2 verdict reads [`Mechanism::Sealed`] in its place for a derived
/// unit below [`UNIT_BYTES`] bytes.
pub fn mechanism(kind: DeviceKind, supply: Supply) -> Option<Mechanism> {
    mechanisms(kind)[supply.index()]
}

/// The S2 mechanism of `kind` for a derived unit below [`UNIT_BYTES`] bytes,
/// in place of the table's: [`Mechanism::Sealed`] on `nvme` and `hdd`, and
/// `None` on `ebs`, whose S2 keeps the table's mechanism for every unit.
const fn below_unit(kind: DeviceKind) -> Option<Mechanism> {
    match kind {
        DeviceKind::Ebs => None,
        DeviceKind::Nvme | DeviceKind::Hdd => Some(Mechanism::Sealed),
    }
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

    /// `form_over` replaces `facts.block_write` with the returned record's [`block_write`](Self::block_write) value.
    pub(crate) fn form_over(
        kind: DeviceKind,
        identity: AcceptedIdentity,
        mut facts: AttachFacts,
        share_fits: bool,
    ) -> (AttachFacts, Self) {
        let acceptance = Self::form(kind, identity, &facts, share_fits);
        facts.block_write = acceptance.block_write();
        (facts, acceptance)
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
        let verdict = |supply, refusal: Option<SupplyRefusal>| match (has(supply), refusal) {
            (None, _) => SupplyVerdict::Refused(SupplyRefusal::NoMechanism),
            (Some(_), Some(refusal)) => SupplyVerdict::Refused(refusal),
            (Some(mechanism), None) => SupplyVerdict::Accepted(mechanism),
        };
        let (durable_refusal, atomic_refusal, unit, small) = match derived {
            Some(Ok(profile)) => {
                let unit_bytes = profile
                    .unit()
                    .saturating_mul(u64::from(profile.sector_size()));
                let small = below_unit(kind).filter(|_| unit_bytes < UNIT_BYTES);
                let unit = Some((profile.unit(), profile.unit_source()));
                (None, None, unit, small)
            }
            Some(Err(refusal @ DeriveRefusal::Ineligible(_))) => (
                Some(SupplyRefusal::Derive(refusal)),
                Some(SupplyRefusal::Derive(refusal)),
                None,
                None,
            ),
            Some(Err(refusal @ DeriveRefusal::Atomics(_))) => {
                (None, Some(SupplyRefusal::Derive(refusal)), None, None)
            }
            None => (None, None, None, None),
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
                verdict: match (verdict(Supply::Atomic, atomic_refusal), small) {
                    (SupplyVerdict::Accepted(_), Some(mechanism)) => {
                        SupplyVerdict::Accepted(mechanism)
                    }
                    (judged, _) => judged,
                },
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

    /// `block_write` returns `Sealed` when the S2 verdict accepts
    /// [`Mechanism::Sealed`] and `Atomic` for every other verdict.
    pub fn block_write(&self) -> BlockWrite {
        match self.atomic.verdict {
            SupplyVerdict::Accepted(Mechanism::Sealed) => BlockWrite::Sealed,
            _ => BlockWrite::Atomic,
        }
    }

    /// Whether some slot reads [`SupplyRefusal::NoMechanism`].
    pub fn unsupplied(&self) -> bool {
        self.verdicts()
            .contains(&SupplyVerdict::Refused(SupplyRefusal::NoMechanism))
    }
}
