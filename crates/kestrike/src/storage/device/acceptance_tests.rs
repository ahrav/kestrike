use super::acceptance::{
    AcceptedIdentity, AtomicReading, CacheReading, DeviceAcceptance, LossReading, Mechanism,
    Observation, OwnershipReading, Supply, SupplyRefusal, SupplyVerdict, mechanism,
};
use std::mem::offset_of;

use super::identify::{AttachFacts, BlockWrite, IdentifyMalformed, IdentifyRaw, IdentifySnapshot};
use super::identify_fixture::{EBS, Fields, HDD_8061, HDD_CD02, NVME_CD01, SERIAL, facts};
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
const ACCEPTED_S1: SupplyVerdict =
    SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache);
const ACCEPTED_S2: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit);
const SEALED: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::Sealed);

#[test]
fn no_mechanism_is_s3_and_s4_of_nvme_and_hdd_and_no_verdict_of_ebs() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        assert_eq!(
            SUPPLIES.map(|supply| mechanism(kind, supply)),
            [
                Some(Mechanism::CompletionWithoutVolatileCache),
                Some(Mechanism::IdentifyAtomicUnit),
                None,
                None,
            ]
        );
        let record = form(kind, EBS);
        assert_eq!(
            record.verdicts(),
            [ACCEPTED_S1, ACCEPTED_S2, NO_MECHANISM, NO_MECHANISM],
            "{kind}"
        );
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
    let facts = reserving(EBS);
    let record = DeviceAcceptance::form(DeviceKind::Ebs, identity(&facts), &facts, true);
    assert_eq!(
        record.ownership().verdict(),
        SupplyVerdict::Accepted(Mechanism::NvmeReservations)
    );
    assert_eq!(
        *record.ownership().reading(),
        Observation::Read(OwnershipReading {
            extended_host_id: true,
            reservations: true,
            share_fits: true,
        })
    );
}

fn reserving(fields: Fields) -> AttachFacts {
    let mut facts = facts(fields);
    let raw = facts.identify.raw();
    let (mut controller, namespace) = (Box::new(*raw.controller()), Box::new(*raw.namespace()));
    controller[offset_of!(spdk_sys::spdk_nvme_ctrlr_data, ctratt)] |= 1;
    controller[offset_of!(spdk_sys::spdk_nvme_ctrlr_data, oncs)] |= 1 << 5;
    facts.identify = IdentifySnapshot::new(
        IdentifyRaw::from_parts(raw.record().nsid, controller, namespace),
        fields.limits,
    );
    facts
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
        let ineligible = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
            ProfileRefusal::VolatileWriteCache,
        )));
        let expected = match kind {
            DeviceKind::Ebs => [
                ineligible,
                ineligible,
                SupplyVerdict::Accepted(Mechanism::NvmeReservations),
                SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
            ],
            DeviceKind::Nvme | DeviceKind::Hdd => {
                [ineligible, ineligible, NO_MECHANISM, NO_MECHANISM]
            }
        };
        assert_eq!(record.verdicts(), expected, "{kind}");
    }
}

#[test]
fn a_row_without_one_mechanism_refuses_that_supply_alone_and_is_unsupplied() {
    let facts = reserving(EBS);
    let row = [
        Some(Mechanism::CompletionWithoutVolatileCache),
        Some(Mechanism::IdentifyAtomicUnit),
        None,
        Some(Mechanism::ControlPlaneListing),
    ];
    let record = DeviceAcceptance::with_row(DeviceKind::Ebs, row, identity(&facts), &facts, true);
    assert_eq!(
        record.verdicts(),
        [
            SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
            SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit),
            NO_MECHANISM,
            SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
        ]
    );
    assert!(record.unsupplied());
    let full = DeviceAcceptance::with_row(
        DeviceKind::Ebs,
        [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            Some(Mechanism::NvmeReservations),
            Some(Mechanism::ControlPlaneListing),
        ],
        identity(&facts),
        &facts,
        true,
    );
    assert!(!full.unsupplied());
    let durable_only = DeviceAcceptance::with_row(
        DeviceKind::Ebs,
        [
            Some(Mechanism::CompletionWithoutVolatileCache),
            None,
            None,
            None,
        ],
        identity(&facts),
        &facts,
        true,
    );
    let Observation::Read(atomic) = *durable_only.atomic().reading() else {
        panic!("the pages decode");
    };
    assert_eq!(
        atomic.unit,
        Some((32, UnitSource::Both)),
        "one derivation serves a row with an S1 mechanism alone"
    );
    assert_eq!(
        durable_only.verdicts(),
        [
            SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
            NO_MECHANISM,
            NO_MECHANISM,
            NO_MECHANISM,
        ]
    );
    let atomic_only = DeviceAcceptance::with_row(
        DeviceKind::Ebs,
        [None, Some(Mechanism::IdentifyAtomicUnit), None, None],
        identity(&facts),
        &facts,
        true,
    );
    let Observation::Read(atomic) = *atomic_only.atomic().reading() else {
        panic!("the pages decode");
    };
    assert_eq!(
        atomic.unit,
        Some((32, UnitSource::Both)),
        "one derivation serves a row with an S2 mechanism alone"
    );
    assert_eq!(
        atomic_only.verdicts(),
        [
            NO_MECHANISM,
            SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit),
            NO_MECHANISM,
            NO_MECHANISM,
        ]
    );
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
    let malformed = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::Malformed(IdentifyMalformed::SectorSize(8)),
    )));
    assert_eq!(
        ebs.verdicts(),
        [
            malformed,
            malformed,
            SupplyVerdict::Accepted(Mechanism::NvmeReservations),
            SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
        ]
    );
}

#[test]
fn the_verdict_table_judges_s1_and_s2_of_nvme_and_hdd_with_sealed_blocks_below_4096_bytes() {
    let derive = |refusal| SupplyVerdict::Refused(SupplyRefusal::Derive(refusal));
    let cached = derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    ));
    let mut mismatched = facts(NVME_CD01);
    mismatched.identity.serial = "AWS0000000000000000F".to_owned();
    let disagreeing = derive(DeriveRefusal::Atomics(AtomicsRefusal::UnitsDisagree {
        standard: 32,
        vendor: 16,
    }));
    let malformed = derive(DeriveRefusal::Ineligible(ProfileRefusal::Malformed(
        IdentifyMalformed::SectorSize(8),
    )));
    let cases = [
        (
            "hdd 8061: 16 KiB",
            facts(HDD_8061),
            Some((32, UnitSource::Both)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "eight blocks: 4 KiB",
            facts(Fields {
                awupf: 7,
                ..NVME_CD01
            }),
            Some((8, UnitSource::Standard)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "one 4096-byte block",
            facts(Fields {
                lbads: 12,
                ..NVME_CD01
            }),
            Some((1, UnitSource::OneBlock)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "nvme cd01: one 512-byte block",
            facts(NVME_CD01),
            Some((1, UnitSource::OneBlock)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "four blocks: 2 KiB",
            facts(Fields {
                awupf: 3,
                ..NVME_CD01
            }),
            Some((4, UnitSource::Standard)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "seven vendor blocks: 3,584 bytes",
            facts(Fields {
                nsfeat: 0x10,
                vendor: Some((6, 6, 0)),
                ..HDD_8061
            }),
            Some((7, UnitSource::Vendor)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "hdd cd02: a write cache",
            facts(HDD_CD02),
            None,
            [cached, cached],
            [cached, cached],
        ),
        (
            "mismatched serial",
            mismatched,
            None,
            [derive(DeriveRefusal::Ineligible(ProfileRefusal::Mismatch)); 2],
            [derive(DeriveRefusal::Ineligible(ProfileRefusal::Mismatch)); 2],
        ),
        (
            "another vendor unit",
            facts(Fields {
                vendor: Some((15, 7, 31)),
                ..HDD_8061
            }),
            None,
            [ACCEPTED_S1, disagreeing],
            [ACCEPTED_S1, disagreeing],
        ),
    ];
    for (name, facts, unit, local, ebs) in cases {
        for kind in KINDS {
            let record = DeviceAcceptance::form(kind, identity(&facts), &facts, true);
            let expected = match kind {
                DeviceKind::Ebs => [
                    ebs[0],
                    ebs[1],
                    SupplyVerdict::Accepted(Mechanism::NvmeReservations),
                    SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
                ],
                DeviceKind::Nvme | DeviceKind::Hdd => {
                    [local[0], local[1], NO_MECHANISM, NO_MECHANISM]
                }
            };
            assert_eq!(record.verdicts(), expected, "{name} on {kind}");
            assert_eq!(
                record.block_write() == BlockWrite::Sealed,
                expected[1] == SEALED,
                "{name} on {kind}"
            );
            assert!(
                kind != DeviceKind::Ebs || record.block_write() == BlockWrite::Atomic,
                "{name}: ebs never reads Sealed"
            );
            assert_eq!(
                record.unsupplied(),
                kind != DeviceKind::Ebs,
                "{name} on {kind}"
            );
            let Observation::Read(atomic) = *record.atomic().reading() else {
                panic!("{name}: the pages decode");
            };
            assert_eq!(atomic.unit, unit, "{name} on {kind}");
        }
    }
    let undecodable = facts(Fields {
        lbads: 8,
        ..NVME_CD01
    });
    for kind in KINDS {
        let record = DeviceAcceptance::form(kind, identity(&undecodable), &undecodable, true);
        assert_eq!(
            record.verdicts()[..2],
            [malformed, malformed],
            "malformed on {kind}"
        );
    }
}

#[test]
fn form_over_writes_the_s2_verdict_into_the_facts_it_returns() {
    for (kind, fields, expected) in [
        (DeviceKind::Nvme, NVME_CD01, BlockWrite::Sealed),
        (DeviceKind::Hdd, NVME_CD01, BlockWrite::Sealed),
        (DeviceKind::Ebs, NVME_CD01, BlockWrite::Atomic),
        (DeviceKind::Hdd, HDD_8061, BlockWrite::Atomic),
        (DeviceKind::Hdd, HDD_CD02, BlockWrite::Atomic),
    ] {
        for held in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let mut given = facts(fields);
            given.block_write = held;
            let (returned, record) =
                DeviceAcceptance::form_over(kind, identity(&given), given.clone(), true);
            assert_eq!(returned.block_write, expected, "{kind}");
            assert_eq!(record.block_write(), expected, "{kind}");
            given.block_write = expected;
            assert_eq!(returned, given, "{kind}: every other fact stands");
        }
    }
}
