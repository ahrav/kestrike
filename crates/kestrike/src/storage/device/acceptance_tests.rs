use super::acceptance::{
    AcceptedIdentity, AtomicReading, CacheReading, DeviceAcceptance, LossReading, Mechanism,
    Observation, OwnershipReading, Supply, SupplyRefusal, SupplyVerdict, mechanism,
};
use super::identify::{AttachFacts, IdentifyMalformed};
use super::identify_fixture::{EBS, Fields, SERIAL, facts};
use super::profile::{AtomicsRefusal, DeriveRefusal, ProfileRefusal, UnitSource};
use crate::bind::DeviceKind;

const KINDS: [DeviceKind; 3] = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];

const SUPPLIES: [Supply; 4] = [
    Supply::Durable,
    Supply::Atomic,
    Supply::Ownership,
    Supply::Loss,
];

fn identity(facts: &AttachFacts) -> AcceptedIdentity {
    AcceptedIdentity {
        address: "0000:00:1f.0".to_owned(),
        serial: SERIAL.to_owned(),
        model: "Amazon Elastic Block Store".to_owned(),
        pci: (0x1d0f, 0x8061),
        nsid: facts.identity.nsid,
        sector_size: facts.identity.sector_size,
        capacity: facts.identity.capacity,
    }
}

fn form(kind: DeviceKind, fields: Fields) -> DeviceAcceptance {
    let facts = facts(fields);
    DeviceAcceptance::form(kind, identity(&facts), &facts, true)
}

const NO_MECHANISM: SupplyVerdict = SupplyVerdict::Refused(SupplyRefusal::NoMechanism);

#[test]
fn no_mechanism_is_every_verdict_of_nvme_and_hdd_and_none_of_ebs() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        assert_eq!(SUPPLIES.map(|supply| mechanism(kind, supply)), [None; 4]);
        let record = form(kind, EBS);
        assert_eq!(record.verdicts(), [NO_MECHANISM; 4], "{kind}");
        assert!(record.unsupplied(), "{kind}");
    }
    let record = form(DeviceKind::Ebs, EBS);
    assert!(!record.verdicts().contains(&NO_MECHANISM));
    assert!(!record.unsupplied());
}

#[test]
fn completion_without_volatile_cache_accepts_s1_of_an_ebs_device_without_a_write_cache() {
    assert_eq!(
        mechanism(DeviceKind::Ebs, Supply::Durable),
        Some(Mechanism::CompletionWithoutVolatileCache)
    );
    let record = form(DeviceKind::Ebs, EBS);
    assert_eq!(
        record.durable().verdict(),
        SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache)
    );
    assert_eq!(
        *record.durable().reading(),
        Observation::Read(CacheReading {
            volatile_write_cache: false
        })
    );
}

#[test]
fn identify_atomic_unit_accepts_s2_with_the_derived_unit_and_its_source() {
    assert_eq!(
        mechanism(DeviceKind::Ebs, Supply::Atomic),
        Some(Mechanism::IdentifyAtomicUnit)
    );
    let record = form(DeviceKind::Ebs, EBS);
    assert_eq!(
        record.atomic().verdict(),
        SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit)
    );
    assert_eq!(
        *record.atomic().reading(),
        Observation::Read(AtomicReading {
            sector_size: 512,
            awupf: 0,
            nawupf: 31,
            namespace_atomics: true,
            unit: Some((32, UnitSource::Both)),
        })
    );
}

#[test]
fn nvme_reservations_accepts_s3_of_ebs_alone_with_its_reading() {
    assert_eq!(
        KINDS.map(|kind| mechanism(kind, Supply::Ownership)),
        [Some(Mechanism::NvmeReservations), None, None]
    );
    let record = form(DeviceKind::Ebs, EBS);
    assert_eq!(
        record.ownership().verdict(),
        SupplyVerdict::Accepted(Mechanism::NvmeReservations)
    );
    assert_eq!(
        *record.ownership().reading(),
        Observation::Read(OwnershipReading {
            extended_host_id: false,
            reservations: false,
            share_fits: true,
        }),
        "the fixture's pages leave CTRATT and ONCS zero"
    );
}

#[test]
fn control_plane_listing_accepts_s4_of_ebs_alone_and_s4_reads_nothing_at_attach() {
    assert_eq!(
        KINDS.map(|kind| mechanism(kind, Supply::Loss)),
        [Some(Mechanism::ControlPlaneListing), None, None]
    );
    for kind in KINDS {
        let record = form(kind, EBS);
        assert_eq!(*record.loss().reading(), LossReading::NothingAtAttach);
        let expected = match kind {
            DeviceKind::Ebs => SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
            DeviceKind::Nvme | DeviceKind::Hdd => NO_MECHANISM,
        };
        assert_eq!(record.loss().verdict(), expected, "{kind}");
    }
}

#[test]
fn derive_refuses_s1_and_s2_on_an_ineligible_device_and_s2_alone_on_refused_atomics() {
    let cached = form(DeviceKind::Ebs, Fields { vwc: 1, ..EBS });
    let ineligible = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    assert_eq!(
        cached.verdicts(),
        [
            ineligible,
            ineligible,
            SupplyVerdict::Accepted(Mechanism::NvmeReservations),
            SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
        ]
    );
    assert!(
        !cached.unsupplied(),
        "a derive refusal leaves the attach to the volume"
    );
    let disagreeing = form(DeviceKind::Ebs, Fields { nawupf: 15, ..EBS });
    assert_eq!(
        disagreeing.durable().verdict(),
        SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache)
    );
    assert_eq!(
        disagreeing.atomic().verdict(),
        SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Atomics(
            AtomicsRefusal::UnitsDisagree {
                standard: 16,
                vendor: 32,
            }
        )))
    );
    let Observation::Read(reading) = *disagreeing.atomic().reading() else {
        panic!("the pages decode");
    };
    assert_eq!(reading.unit, None, "a refused derivation gives no unit");
}

#[test]
fn every_kind_reads_s1_to_s3_from_the_pages_and_judges_each_supply_by_its_mechanism() {
    let fields = Fields {
        vwc: 1,
        awupf: 3,
        ..EBS
    };
    for kind in KINDS {
        let record = form(kind, fields);
        assert_eq!(record.kind(), kind);
        assert_eq!(
            *record.durable().reading(),
            Observation::Read(CacheReading {
                volatile_write_cache: true
            }),
            "{kind}"
        );
        let Observation::Read(atomic) = *record.atomic().reading() else {
            panic!("{kind}: the pages decode");
        };
        assert_eq!(
            (
                atomic.sector_size,
                atomic.awupf,
                atomic.nawupf,
                atomic.namespace_atomics
            ),
            (512, 3, 31, true),
            "{kind}"
        );
        let verdicts = record.verdicts();
        for (supply, verdict) in SUPPLIES.into_iter().zip(verdicts) {
            let refused_derive =
                matches!(verdict, SupplyVerdict::Refused(SupplyRefusal::Derive(_)));
            match mechanism(kind, supply) {
                None => assert_eq!(verdict, NO_MECHANISM, "{kind} {supply:?}"),
                Some(mechanism) => assert!(
                    verdict == SupplyVerdict::Accepted(mechanism) || refused_derive,
                    "{kind} {supply:?}: {verdict:?}"
                ),
            }
        }
    }
}

#[test]
fn an_undecodable_snapshot_reads_undecodable_on_s1_to_s3_with_its_malformation() {
    for kind in KINDS {
        let record = form(kind, Fields { lbads: 8, ..EBS });
        let malformed = IdentifyMalformed::SectorSize(8);
        assert_eq!(
            *record.durable().reading(),
            Observation::Undecodable(malformed),
            "{kind}"
        );
        assert_eq!(
            *record.atomic().reading(),
            Observation::Undecodable(malformed),
            "{kind}"
        );
        assert_eq!(
            *record.ownership().reading(),
            Observation::Undecodable(malformed),
            "{kind}"
        );
        assert_eq!(*record.loss().reading(), LossReading::NothingAtAttach);
    }
    let ebs = form(DeviceKind::Ebs, Fields { lbads: 8, ..EBS });
    assert_eq!(
        ebs.durable().verdict(),
        SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
            ProfileRefusal::Malformed(IdentifyMalformed::SectorSize(8))
        )))
    );
}
