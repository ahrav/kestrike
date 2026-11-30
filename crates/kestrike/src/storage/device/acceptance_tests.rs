use super::acceptance::{
    AcceptedIdentity, AtomicReading, CacheReading, DeviceAcceptance, LossReading, Mechanism,
    Observation, OwnershipReading, Supply, SupplyRefusal, SupplyVerdict, mechanism,
};
use std::mem::offset_of;

use super::identify::{AttachFacts, IdentifyMalformed, IdentifyRaw, IdentifySnapshot};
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
    assert!(!disagreeing.accepted());
    let text = disagreeing.to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[2..],
        [
            "S1 completion-without-volatile-cache volatile_write_cache=false",
            "S2 derive refusal=atomics-units-disagree standard=16 vendor=32 sector_size=512 awupf=0 nawupf=15 namespace_atomics=true unit=none",
            "S3 nvme-reservations extended_host_id=false reservations=false share_fits=true",
            "S4 control-plane-listing reading=nothing-at-attach",
            "verdict=refused",
        ]
    );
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
            DeviceKind::Nvme | DeviceKind::Hdd => [NO_MECHANISM; 4],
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
fn a_refused_ebs_record_writes_each_derive_refusal_and_each_undecodable_reading() {
    let identity = "address=0000:00:1f.0 kind=ebs serial=vol0123456789abcdef0 nsid=1";
    let cached = form(DeviceKind::Ebs, Fields { vwc: 1, ..EBS });
    let expected = [
        identity,
        "model=\"Amazon Elastic Block Store\" pci=1d0f:8061 sector_size=512 capacity=68719476736",
        "S1 derive refusal=ineligible-volatile-write-cache volatile_write_cache=true",
        "S2 derive refusal=ineligible-volatile-write-cache sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=none",
        "S3 nvme-reservations extended_host_id=false reservations=false share_fits=true",
        "S4 control-plane-listing reading=nothing-at-attach",
        "verdict=refused",
    ];
    assert_eq!(cached.to_string(), expected.join("\n"));
    let malformed = form(DeviceKind::Ebs, Fields { lbads: 8, ..EBS });
    let refusal = "derive refusal=ineligible-malformed-sector-size exponent=8";
    let slots = [
        format!("S1 {refusal} undecodable=sector-size exponent=8"),
        format!("S2 {refusal} undecodable=sector-size exponent=8"),
        "S3 nvme-reservations undecodable=sector-size exponent=8".to_owned(),
        "S4 control-plane-listing reading=nothing-at-attach".to_owned(),
        "verdict=refused".to_owned(),
    ];
    let text = malformed.to_string();
    assert_eq!(text.lines().skip(2).collect::<Vec<_>>(), slots, "{text}");
}

#[test]
fn every_derive_refusal_writes_one_code_and_its_values_as_field_value_pairs() {
    let cases = [
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Incomplete),
            "ineligible-incomplete",
        ),
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Malformed(IdentifyMalformed::Text)),
            "ineligible-malformed-text",
        ),
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Malformed(IdentifyMalformed::LbaFormat {
                index: 3,
                last: 1,
            })),
            "ineligible-malformed-lba-format index=3 last=1",
        ),
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Mismatch),
            "ineligible-mismatch",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::UnitsDisagree {
                standard: 8,
                vendor: 16,
            }),
            "atomics-units-disagree standard=8 vendor=16",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::BoundaryOffset {
                offset: 16,
                period: 32,
            }),
            "atomics-boundary-offset offset=16 period=32",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::SectorSize { sector_size: 8192 }),
            "atomics-sector-size sector_size=8192",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::UnitExceedsCommand {
                unit_bytes: 1 << 20,
                command: 1 << 18,
            }),
            "atomics-unit-exceeds-command unit_bytes=1048576 command=262144",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::UnitNotGranularityPower {
                unit: 24,
                granularity: 8,
            }),
            "atomics-unit-not-granularity-power unit=24 granularity=8",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::StripeNotPowerOfTwo { stripe: 3 }),
            "atomics-stripe-not-power-of-two stripe=3",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::NoQualifyingRange),
            "atomics-no-qualifying-range",
        ),
    ];
    for (refusal, text) in cases {
        let verdict = SupplyVerdict::Refused(SupplyRefusal::Derive(refusal));
        assert_eq!(verdict.to_string(), format!("derive refusal={text}"));
    }
}

#[test]
fn each_ownership_flag_writes_under_its_own_name() {
    let reading = OwnershipReading {
        extended_host_id: true,
        reservations: false,
        share_fits: false,
    };
    assert_eq!(
        reading.to_string(),
        "extended_host_id=true reservations=false share_fits=false"
    );
    let reading = OwnershipReading {
        extended_host_id: false,
        reservations: true,
        share_fits: true,
    };
    assert_eq!(
        reading.to_string(),
        "extended_host_id=false reservations=true share_fits=true"
    );
}

#[test]
fn every_atomic_unit_source_writes_its_own_word() {
    let reading = |unit| AtomicReading {
        sector_size: 4096,
        awupf: 1,
        nawupf: 7,
        namespace_atomics: true,
        unit,
    };
    let fields = "sector_size=4096 awupf=1 nawupf=7 namespace_atomics=true";
    for (unit, text) in [
        (
            Some((1, UnitSource::OneBlock)),
            "unit=1 unit_source=one-block",
        ),
        (
            Some((8, UnitSource::Standard)),
            "unit=8 unit_source=standard",
        ),
        (Some((4, UnitSource::Vendor)), "unit=4 unit_source=vendor"),
        (Some((8, UnitSource::Both)), "unit=8 unit_source=both"),
        (None, "unit=none"),
    ] {
        assert_eq!(reading(unit).to_string(), format!("{fields} {text}"));
    }
}
