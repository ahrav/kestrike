//! Each fixture reconstructs Identify pages from captured field values.

use sha2::{Digest, Sha256};

use super::identify::IdentifyFacts;
use super::identify_fixture::{EBS, Fields, HDD_8061, HDD_CD02, NVME_CD01, facts};
use super::profile::{
    AtomicsRefusal, DeriveRefusal, PersistenceProfile, ProfileRefusal, UnitSource,
    completion_is_durable,
};
use crate::failover::records::ACTIVATION_UNIT;
use crate::storage::recovery::{Area, AreaRefusal, TileRefusal};

struct Captured {
    model: &'static str,
    vwc: u8,
    awupf: u16,
    nsfeat: u8,
    nawupf: u16,
    nabo: u16,
    nabspf: u16,
    sector_size: u32,
    ctratt: u32,
    oncs: u16,
    mdts: u8,
    command: u32,
}

fn digest(fields: Fields) -> String {
    let facts = facts(fields);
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
    assert_eq!(decoded.awupf, captured.awupf, "AWUPF");
    assert_eq!(n[24], captured.nsfeat, "NSFEAT");
    assert_eq!(decoded.atomics.applies, captured.nsfeat & 2 != 0);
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
    let limits = facts.identify.transfer();
    assert_eq!(limits.command, captured.command, "largest command");
    assert_eq!(u64::from(limits.command), 4096 << captured.mdts);
}

fn changed(fields: Fields) -> [(&'static str, Fields); 14] {
    let (unit, granularity, boundary) = fields.vendor.unwrap_or((0, 0, 0));
    [
        (
            "vid",
            Fields {
                vid: fields.vid ^ 1,
                ..fields
            },
        ),
        (
            "serial",
            Fields {
                serial: "AWS0000000000000000F",
                ..fields
            },
        ),
        (
            "model",
            Fields {
                model: "Amazon EC2 NVMe",
                ..fields
            },
        ),
        (
            "mdts",
            Fields {
                mdts: fields.mdts ^ 1,
                ..fields
            },
        ),
        (
            "ctratt",
            Fields {
                ctratt: fields.ctratt ^ 1,
                ..fields
            },
        ),
        (
            "oncs",
            Fields {
                oncs: fields.oncs ^ 1,
                ..fields
            },
        ),
        (
            "vwc",
            Fields {
                vwc: fields.vwc ^ 1,
                ..fields
            },
        ),
        (
            "awupf",
            Fields {
                awupf: fields.awupf ^ 1,
                ..fields
            },
        ),
        (
            "nsfeat",
            Fields {
                nsfeat: fields.nsfeat ^ 1,
                ..fields
            },
        ),
        (
            "lbads",
            Fields {
                lbads: 12,
                ..fields
            },
        ),
        (
            "nawupf",
            Fields {
                nawupf: fields.nawupf ^ 1,
                ..fields
            },
        ),
        (
            "nabo",
            Fields {
                nabo: fields.nabo ^ 1,
                ..fields
            },
        ),
        (
            "nabspf",
            Fields {
                nabspf: fields.nabspf ^ 1,
                ..fields
            },
        ),
        (
            "vendor",
            Fields {
                vendor: Some((unit ^ 1, granularity, boundary)),
                ..fields
            },
        ),
    ]
}

fn assert_digest(fields: Fields, recorded: &str) {
    assert_eq!(
        digest(fields),
        recorded,
        "the pages differ from the capture's"
    );
    for (name, changed) in changed(fields) {
        assert_ne!(
            digest(changed),
            recorded,
            "a changed {name} keeps the digest"
        );
    }
}

#[test]
fn the_nvme_cd01_fixture_holds_its_capture_under_its_recorded_digest() {
    assert_holds(
        NVME_CD01,
        &Captured {
            model: "Amazon EC2 NVMe Instance Storage",
            vwc: 0,
            awupf: 0,
            nsfeat: 0,
            nawupf: 0,
            nabo: 0,
            nabspf: 0,
            sector_size: 512,
            ctratt: 0,
            oncs: 0x4,
            mdts: 5,
            command: 131_072,
        },
    );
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
            awupf: 0,
            nsfeat: 0,
            nawupf: 0,
            nabo: 0,
            nabspf: 0,
            sector_size: 512,
            ctratt: 0,
            oncs: 0,
            mdts: 9,
            command: 2_097_152,
        },
    );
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
            awupf: 0,
            nsfeat: 0x12,
            nawupf: 31,
            nabo: 0,
            nabspf: 31,
            sector_size: 512,
            ctratt: 0,
            oncs: 0,
            mdts: 6,
            command: 262_144,
        },
    );
    assert_eq!(HDD_8061.vendor, EBS.vendor, "the vendor unit premise");
    assert_digest(
        HDD_8061,
        "ba7cd129ddcf20f25cba76b5903171da3e2746f592a5ee47b37549f4048dbc08",
    );
}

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
}

/// For a metadata prefix of `ACTIVATION_UNIT + 4` units, `Area::new` rejects
/// the one-block `NVME_CD01` profile with `UnitBelowIoUnit` and builds the
/// area of the `HDD_8061` profile, whose 32-block units tile that prefix.
#[test]
fn tile_refusal_unit_below_io_unit_refuses_the_area_of_the_nvme_cd01_profile() {
    let units = ACTIVATION_UNIT + 4;
    let one_block = derive(NVME_CD01).expect("the capture derives a profile");
    assert_eq!(
        Area::new(one_block, units).err(),
        Some(AreaRefusal::Layout {
            refusal: TileRefusal::UnitBelowIoUnit,
            unit: 512,
        })
    );
    let whole = derive(HDD_8061).expect("the capture derives a profile");
    assert_eq!(Area::new(whole, units).err(), None);
}

#[test]
fn profile_refusal_volatile_write_cache_refuses_the_hdd_cd02_capture_on_its_cache_bit() {
    let ineligible = DeriveRefusal::Ineligible(ProfileRefusal::VolatileWriteCache);
    assert_eq!(derive(HDD_CD02).err(), Some(ineligible));
    let facts = facts(HDD_CD02);
    assert_eq!(
        completion_is_durable(facts.identify.raw().record(), &facts.identity),
        Err(ProfileRefusal::VolatileWriteCache)
    );
    assert_eq!(
        derive(Fields {
            vwc: 0b111,
            ..HDD_CD02
        })
        .err(),
        Some(ineligible)
    );
}

#[test]
fn negative_control_the_hdd_cd02_capture_with_its_cache_bit_cleared_derives_a_profile() {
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
