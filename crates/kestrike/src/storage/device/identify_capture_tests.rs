//! Each fixture reconstructs Identify pages from captured field values.

use sha2::{Digest, Sha256};

use super::identify::{BlockWrite, IdentifyFacts, TransferLimits};
use super::identify_fixture::{
    EBS, Fields, HDD_8061, HDD_CD02, NVME_CD01, PCIE_MAX_TRANSFER, SECTORS, facts, facts_sized,
};
use super::profile::{
    AtomicsRefusal, DeriveRefusal, PersistenceProfile, ProfileRefusal, UnitSource,
    completion_is_durable,
};
use super::spdk::MAX_COMMAND;
use crate::failover::records::ACTIVATION_UNIT;
use crate::storage::recovery::{Area, AreaRefusal, TileRefusal};

struct Captured {
    model: &'static str,
    vwc: u8,
    awun: u16,
    awupf: u16,
    nsfeat: u8,
    nawun: u16,
    nawupf: u16,
    nabo: u16,
    nabspf: u16,
    sector_size: u32,
    ctratt: u32,
    oncs: u16,
    mdts: u8,
    namespace_max: u32,
}

/// The fixture spans [`SECTORS`] logical blocks of `1 << fields.lbads` bytes
/// each. Changing `lbads` preserves the `SECTORS` count in NSZE and NCAP.
fn digest(fields: Fields) -> String {
    let facts = facts_sized(fields, SECTORS * (1 << fields.lbads) / 512);
    let raw = facts.identify.raw();
    let mut hasher = Sha256::new();
    hasher.update(raw.controller());
    hasher.update(raw.namespace());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[unit_fixture]
fn assert_holds(fields: Fields, captured: &Captured) {
    let facts = facts(fields);
    let raw = facts.identify.raw();
    let decoded: &IdentifyFacts = facts.identify.decoded().expect("the pages decode");
    let (c, n) = (raw.controller(), raw.namespace());
    assert_eq!(decoded.vendor_id, 0x1d0f);
    assert_eq!(decoded.model, captured.model);
    assert_eq!(decoded.serial, fields.serial);
    assert_eq!(c[525], captured.vwc, "VWC");
    assert_eq!(decoded.volatile_write_cache.present, captured.vwc & 1 == 1);
    assert_eq!(decoded.awun, captured.awun, "AWUN");
    assert_eq!(decoded.awupf, captured.awupf, "AWUPF");
    assert_eq!(n[24], captured.nsfeat, "NSFEAT");
    assert_eq!(decoded.atomics.applies, captured.nsfeat & 2 != 0);
    assert_eq!(decoded.atomics.nawun, captured.nawun, "NAWUN");
    assert_eq!(decoded.atomics.nawupf, captured.nawupf, "NAWUPF");
    assert_eq!(decoded.atomics.nabo, captured.nabo, "NABO");
    assert_eq!(decoded.atomics.nabspf, captured.nabspf, "NABSPF");
    assert_eq!(decoded.sector_size, captured.sector_size, "block");
    assert_eq!((n[25], decoded.lba_format), (0, 0), "one LBA format");
    assert_eq!(n[31], 0, "RESCAP");
    assert_eq!(decoded.ctratt, captured.ctratt, "CTRATT");
    assert_eq!(decoded.oncs, captured.oncs, "ONCS");
    assert_eq!(decoded.oncs >> 5 & 1, 0, "ONCS bit 5, reservations");
    assert_eq!(decoded.mdts, captured.mdts, "MDTS");
    assert_eq!(
        facts.identify.transfer(),
        TransferLimits {
            namespace_max: captured.namespace_max,
            boundary: 0,
            command: captured.namespace_max.min(MAX_COMMAND),
        },
        "largest transfer, no stripe, the driver's command cap"
    );
    assert_eq!(
        captured.namespace_max,
        (4096 << captured.mdts).min(PCIE_MAX_TRANSFER),
        "the transfer MDTS admits in 4,096-byte pages, under the transport's cap"
    );
}

/// Each `Change` names the control and pairs a shared preparation with a
/// single-field mutation for the second fixture.
type Change = (&'static str, fn(&mut Fields), fn(&mut Fields));

const KEEP: fn(&mut Fields) = |_| {};

/// Each entry varies a single field that the builder writes to the Identify
/// pages. The `awupf` and `nawupf` entries prepare a normal unit that covers
/// both power-fail values, so their two fixtures differ in the power-fail
/// field alone.
const CHANGES: [Change; 16] = [
    ("vid", KEEP, |f| f.vid ^= 1),
    ("serial", KEEP, |f| f.serial = "AWS0000000000000000F"),
    ("model", KEEP, |f| f.model = "Amazon EC2 NVMe"),
    ("mdts", KEEP, |f| f.mdts ^= 1),
    ("ctratt", KEEP, |f| f.ctratt ^= 1),
    ("oncs", KEEP, |f| f.oncs ^= 1),
    ("vwc", KEEP, |f| f.vwc ^= 1),
    ("awun", KEEP, |f| f.awun += 1),
    (
        "awupf",
        |f| f.awun = f.awun.max(f.awupf | 1),
        |f| f.awupf ^= 1,
    ),
    ("nsfeat", KEEP, |f| f.nsfeat ^= 1),
    ("lbads", KEEP, |f| f.lbads = 12),
    ("nawun", KEEP, |f| f.nawun += 1),
    (
        "nawupf",
        |f| f.nawun = f.nawun.max(f.nawupf | 1),
        |f| f.nawupf ^= 1,
    ),
    ("nabo", KEEP, |f| f.nabo ^= 1),
    ("nabspf", KEEP, |f| f.nabspf ^= 1),
    ("vendor", KEEP, |f| {
        let (unit, granularity, boundary) = f.vendor.unwrap_or((0, 0, 0));
        f.vendor = Some((unit ^ 1, granularity, boundary));
    }),
];

#[unit_fixture]
fn assert_digest(fields: Fields, recorded: &str) {
    assert_eq!(
        digest(fields),
        recorded,
        "the fixture's pages differ from its recorded digest"
    );
    for (name, prepare, change) in CHANGES {
        let mut first = fields;
        prepare(&mut first);
        let mut second = first;
        change(&mut second);
        assert_ne!(
            digest(second),
            digest(first),
            "a changed {name} keeps the digest"
        );
    }
}

#[unit_fixture]
fn assert_made_serial(serial: &str) {
    let digits = serial.strip_prefix("AWS").expect("an AWS serial");
    assert_eq!(digits.len(), 17, "{serial}");
    assert!(digits.bytes().all(|b| b.is_ascii_hexdigit()), "{serial}");
}

#[test]
fn the_nvme_cd01_fixture_holds_its_capture_under_its_recorded_digest() {
    assert_holds(
        NVME_CD01,
        &Captured {
            model: "Amazon EC2 NVMe Instance Storage",
            vwc: 0,
            awun: 0,
            awupf: 0,
            nsfeat: 0,
            nawun: 0,
            nawupf: 0,
            nabo: 0,
            nabspf: 0,
            sector_size: 512,
            ctratt: 0,
            oncs: 0x4,
            mdts: 5,
            namespace_max: 131_072,
        },
    );
    assert_made_serial(NVME_CD01.serial);
    assert_digest(
        NVME_CD01,
        "76493a950e0146fb8e05599c2257738d7f548a175249d4c6f4e068a8df28e496",
    );
}

#[test]
fn the_hdd_cd02_fixture_holds_its_capture_under_its_recorded_digest() {
    assert_holds(
        HDD_CD02,
        &Captured {
            model: "Amazon EC2 NVMe Instance Storage",
            vwc: 1,
            awun: 0,
            awupf: 0,
            nsfeat: 0,
            nawun: 0,
            nawupf: 0,
            nabo: 0,
            nabspf: 0,
            sector_size: 512,
            ctratt: 0,
            oncs: 0,
            mdts: 9,
            namespace_max: 2_060_288,
        },
    );
    assert_made_serial(HDD_CD02.serial);
    assert_digest(
        HDD_CD02,
        "79f8e2b85c4fd5d79eac513cb85a35eada439ffc35cc45019acad2bd58cb0f24",
    );
}

#[test]
fn the_hdd_8061_fixture_holds_its_capture_under_its_recorded_digest() {
    assert_holds(
        HDD_8061,
        &Captured {
            model: "Amazon Elastic Block Store",
            vwc: 0,
            awun: 0,
            awupf: 0,
            nsfeat: 0x12,
            nawun: 31,
            nawupf: 31,
            nabo: 0,
            nabspf: 31,
            sector_size: 512,
            ctratt: 0,
            oncs: 0,
            mdts: 6,
            namespace_max: 262_144,
        },
    );
    assert_eq!(HDD_8061.vendor, EBS.vendor, "the vendor unit premise");
    assert_digest(
        HDD_8061,
        "5f342a8fcc482cdc01cd256350f3de12763b7a81feb25a411a52b560a1c39ae9",
    );
}

#[unit_fixture]
fn derive(fields: Fields) -> Result<PersistenceProfile, DeriveRefusal> {
    PersistenceProfile::derive(&facts(fields))
}

#[test]
fn unit_source_one_block_is_the_unit_the_nvme_cd01_capture_derives() {
    let profile = derive(NVME_CD01).expect("the capture derives a profile");
    assert_eq!(
        (profile.unit(), profile.unit_source(), profile.sector_size()),
        (1, UnitSource::OneBlock, 512)
    );
    assert_eq!(profile.kind().name(), "completion-without-volatile-cache");
    let beside_vendor_bytes = derive(Fields {
        vendor: Some((31, 7, 31)),
        ..NVME_CD01
    })
    .expect("the capture derives a profile");
    assert_eq!(
        (
            beside_vendor_bytes.unit(),
            beside_vendor_bytes.unit_source()
        ),
        (1, UnitSource::OneBlock),
        "under the instance storage model the vendor bytes supply no unit"
    );
}

/// For a metadata prefix of `ACTIVATION_UNIT + 4` units, `Area::new` rejects
/// the one-block `NVME_CD01` profile with `UnitBelowIoUnit`. It builds the
/// area for `HDD_8061` and for the two `NVME_CD01` variants with 4,096-byte
/// units: eight 512-byte blocks or one 4,096-byte block.
#[test]
fn tile_refusal_unit_below_io_unit_refuses_the_area_of_the_nvme_cd01_profile() {
    let units = ACTIVATION_UNIT + 4;
    let one_block = derive(NVME_CD01).expect("the capture derives a profile");
    assert_eq!(
        Area::new(one_block, units, BlockWrite::Atomic).err(),
        Some(AreaRefusal::Layout {
            refusal: TileRefusal::UnitBelowIoUnit,
            unit: 512,
        })
    );
    let whole = derive(HDD_8061).expect("the capture derives a profile");
    assert_eq!(Area::new(whole, units, BlockWrite::Atomic).err(), None);
    for (name, fields) in [
        (
            "eight 512-byte blocks",
            Fields {
                awun: 7,
                awupf: 7,
                ..NVME_CD01
            },
        ),
        (
            "one 4,096-byte block",
            Fields {
                lbads: 12,
                ..NVME_CD01
            },
        ),
    ] {
        let at_floor = derive(fields).expect("the fields derive a profile");
        assert_eq!(
            at_floor.unit() * u64::from(at_floor.sector_size()),
            4096,
            "{name}"
        );
        assert_eq!(
            Area::new(at_floor, units, BlockWrite::Atomic).err(),
            None,
            "{name}"
        );
    }
}

#[unit_fixture]
fn cd02_refuses_on_its_cache_bit(
    derive: impl Fn(Fields) -> Result<PersistenceProfile, DeriveRefusal>,
) -> Result<(), &'static str> {
    let ineligible = DeriveRefusal::Ineligible(ProfileRefusal::VolatileWriteCache);
    for vwc in [HDD_CD02.vwc, 0b111] {
        if derive(Fields { vwc, ..HDD_CD02 }).err() != Some(ineligible) {
            return Err("the cd02 capture with VWC bit 0 set derives a profile");
        }
    }
    Ok(())
}

#[test]
fn profile_refusal_volatile_write_cache_refuses_the_hdd_cd02_capture_on_its_cache_bit() {
    assert_eq!(cd02_refuses_on_its_cache_bit(derive), Ok(()));
    let facts = facts(HDD_CD02);
    assert_eq!(
        completion_is_durable(facts.identify.raw().record(), &facts.identity),
        Err(ProfileRefusal::VolatileWriteCache)
    );
    for vwc in [0, 0b110] {
        let profile = derive(Fields { vwc, ..HDD_CD02 })
            .expect("with VWC bit 0 clear the cd02 capture derives a profile");
        assert_eq!(
            (profile.unit(), profile.unit_source()),
            (1, UnitSource::OneBlock),
            "VWC {vwc:#05b}"
        );
    }
}

#[test]
fn negative_control_the_hdd_cd02_capture_with_its_cache_bit_cleared_derives_a_profile() {
    let ignoring_the_cache_bit = |fields: Fields| {
        derive(Fields {
            vwc: fields.vwc & !1,
            ..fields
        })
    };
    assert_eq!(
        cd02_refuses_on_its_cache_bit(ignoring_the_cache_bit),
        Err("the cd02 capture with VWC bit 0 set derives a profile")
    );
}

#[test]
fn profile_kind_completion_without_volatile_cache_is_the_hdd_8061_profile_of_32_blocks() {
    let profile = derive(HDD_8061).expect("the capture derives a profile");
    assert_eq!(profile.kind().name(), "completion-without-volatile-cache");
    assert_eq!(
        (profile.unit(), profile.unit_source()),
        (32, UnitSource::Both)
    );
    assert_eq!(profile.unit() * u64::from(profile.sector_size()), 16_384);
}

/// Clearing NSFEAT bit 1 on `HDD_8061` changes `unit_source()` from
/// `UnitSource::Both` to `UnitSource::Vendor` and keeps the 32-block unit.
#[test]
fn unit_source_vendor_gives_the_hdd_8061_capture_32_blocks_with_nsfeat_bit_1_cleared() {
    let fields = Fields {
        nsfeat: HDD_8061.nsfeat & !2,
        ..HDD_8061
    };
    let profile = derive(fields).expect("the vendor unit derives a profile");
    assert_eq!(
        (profile.unit(), profile.unit_source()),
        (32, UnitSource::Vendor)
    );
}

#[test]
fn atomics_refusal_units_disagree_refuses_the_hdd_8061_capture_beside_another_vendor_unit() {
    let fields = Fields {
        vendor: Some((15, 7, 31)),
        ..HDD_8061
    };
    assert_eq!(
        derive(fields).err(),
        Some(DeriveRefusal::Atomics(AtomicsRefusal::UnitsDisagree {
            standard: 32,
            vendor: 16,
        }))
    );
}

#[test]
#[should_panic(expected = "exceeds 20 bytes")]
fn a_fixture_serial_longer_than_its_field_panics() {
    facts(Fields {
        serial: "AWS1F2E3D4C5B6A798012",
        ..NVME_CD01
    });
}

#[test]
#[should_panic(expected = "does not round-trip")]
fn a_fixture_serial_ending_in_a_space_panics() {
    facts(Fields {
        serial: "AWS1F2E3D4C5B6A7980 ",
        ..NVME_CD01
    });
}
