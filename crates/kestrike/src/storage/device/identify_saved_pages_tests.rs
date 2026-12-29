//! Identify decoding, the EBS vendor fields and the persistence profile over the Identify Controller page
//! and the Identify Namespace page that one `io2` volume returned, kept as text in
//! `identify_saved_pages_fixtures`.
//!
//! Each fixture holds one 4,096-byte page as 256 lines of 32 hexadecimal digits, sixteen bytes a line, so
//! line `n` holds bytes `16(n-1)` to `16n-1`. Five ranges of the `io2` pages and two of the `st1` page named a
//! volume or its attachment. Equal-length replacements preserve byte offsets:
//!
//! | Page | Bytes | Field | Fixture holds |
//! | --- | --- | --- | --- |
//! | controller | 4 to 23 | serial number | `vol00000000000000000` |
//! | controller | 799 to 818 | the serial inside the subsystem's qualified name (bytes 768 to 818) | `vol00000000000000000` |
//! | controller | 3072 to 3079 | the attachment's device name, in its field of the vendor area (bytes 3072 to 3103) | `xxxxxxxx` |
//! | namespace | 384 to 391 | the attachment's device name, in its field of the vendor area (bytes 384 to 415) | `xxxxxxxx` |
//! | namespace | 416 to 435 | the serial's copy in the vendor area | `vol00000000000000000` |
//! | `st1` namespace | 384 to 391 | attachment device name (vendor field: bytes 384 to 415) | `xxxxxxxx` |
//! | `st1` namespace | 416 to 435 | serial copy in the vendor area | `vol00000000000000000` |
//!
//! Every other byte is the device's, the vendor ID and the model text among them. The serial is the one
//! asserted field in a replaced range: the eligibility check compares it with the attached identity, so
//! that identity carries the same fixed text. The hand-built `EBS` fixture carries a serial and a size of
//! its own, states CTRATT 0, ONCS 0 and NAWUN 0 and leaves NABSN zero; these pages read CTRATT 1, ONCS 0x20,
//! NAWUN 31 and NABSN 31.
//!
//! No device ran: the fixtures copy saved pages with the five ranges replaced, and the case holds the
//! decoder, the vendor fields' decoder and the derivation to these bytes alone. Whether a write of the
//! reported unit lands whole stays outside what it shows.
//!
//! `st1_namespace.hex` contains the Identify Namespace page returned by one `st1` volume, with fixed bytes in
//! the table's two `st1` ranges. The page reads NMIC 0 at byte 30. In `acceptance_tests`,
//! `the_saved_page_of_an_st1_volume_reads_the_sharing_bit_clear_and_an_hdd_attach_accepts_single_reach`
//! checks the page's digest and verifies that an `hdd` attach accepts single reach.

use sha2::{Digest, Sha256};

use super::identify::{
    AttachFacts, AttachedIdentity, BlockWrite, IdentifyFacts, IdentifyRaw, IdentifyRecord,
    IdentifySnapshot, NamespaceAtomics, NvmeVersion, ReadShare, TransferLimits, VolatileWriteCache,
};
use super::profile::{Boundary, PersistenceProfile, ProfileKind, UnitSource};
use super::torn_write::TornWriteFields;

/// The fixed text that stands in each range that held the volume's serial.
const SERIAL: &str = "vol00000000000000000";

/// The driver's transfer limits, which an attach derives and the case states. The driver caps a command at
/// 256 KiB. The pages' MDTS of 6 allows 64 minimum memory pages, 262,144 bytes at a minimum page of 4 KiB;
/// that page size comes from a controller register, outside Identify data. The pages' NOIOB of 0 gives no
/// stripe.
const LIMITS: TransferLimits = TransferLimits {
    namespace_max: 262_144,
    boundary: 0,
    command: 262_144,
};

/// The bytes a fixture's lines of hexadecimal digits hold.
pub(super) fn page(text: &str) -> Vec<u8> {
    let digits: String = text.lines().collect();
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The fixtures decode to the facts the device reported, the serial as its fixed text, and an attach
/// identity that matches them derives a 16 KiB unit at a 4 KiB granularity from both sources, with both
/// 32-block boundaries at offset 0. The derived profile is asserted ahead of the vendor fields, the
/// identifier bytes and the two digests, so a change that reaches the profile fails at the assertion that
/// names its effect, and the digests refuse a changed byte that nothing else reads.
#[test]
fn the_saved_pages_of_a_real_volume_decode_and_derive_a_sixteen_kib_unit_at_four_kib_granularity() {
    let controller = page(include_str!("identify_saved_pages_fixtures/controller.hex"));
    let namespace = page(include_str!("identify_saved_pages_fixtures/namespace.hex"));
    assert_eq!((controller.len(), namespace.len()), (4096, 4096));
    let raw = IdentifyRaw::from_record(IdentifyRecord {
        nsid: 1,
        controller: Some(&controller),
        namespace: Some(&namespace),
    })
    .expect("both pages are whole");

    let facts = IdentifyFacts::decode(&raw).expect("the pages decode");
    assert_eq!(
        facts,
        IdentifyFacts {
            vendor_id: 0x1d0f,
            serial: SERIAL.to_owned(),
            model: "Amazon Elastic Block Store".to_owned(),
            firmware: "2.0".to_owned(),
            version: NvmeVersion {
                major: 1,
                minor: 4,
                tertiary: 0,
            },
            volatile_write_cache: VolatileWriteCache {
                present: false,
                flush_broadcast: 0,
            },
            oncs: 0x20,
            ctratt: 1,
            mdts: 6,
            awun: 0,
            awupf: 0,
            acwu: 0,
            nsid: 1,
            sectors: 268_435_456,
            lba_format: 0,
            sector_size: 512,
            metadata_size: 0,
            // NSFEAT 0x12: bit 1 applies the namespace's fields, and bit 6, the atomicity mode, is clear.
            atomics: NamespaceAtomics {
                applies: true,
                nawun: 31,
                nawupf: 31,
                nacwu: 0,
                nabsn: 31,
                nabo: 0,
                nabspf: 31,
                noiob: 0,
            },
            atomicity_mode: false,
        }
    );

    // 268,435,456 blocks of 512 bytes.
    let identity = AttachedIdentity {
        serial: SERIAL.to_owned(),
        nsid: 1,
        sector_size: 512,
        capacity: 137_438_953_472,
    };
    let attach = AttachFacts {
        identity: identity.clone(),
        identify: IdentifySnapshot::new(raw, LIMITS),
        kind: crate::bind::DeviceKind::Ebs,
        block_write: BlockWrite::Atomic,
        read_share: ReadShare::Lent,
    };
    let profile = PersistenceProfile::derive(&attach).expect("the pages support a profile");
    assert_eq!(profile.kind(), ProfileKind::CompletionWithoutVolatileCache);
    assert_eq!(profile.unit_source(), UnitSource::Both);
    assert_eq!((profile.unit(), profile.granularity()), (32, 8));
    let sector = u64::from(profile.sector_size());
    assert_eq!(
        (profile.unit() * sector, profile.granularity() * sector),
        (16_384, 4_096)
    );
    let boundary = Some(Boundary {
        offset: 0,
        period: 32,
    });
    assert_eq!(profile.standard_boundary(), boundary);
    assert_eq!(profile.vendor_boundary(), boundary);
    assert_eq!(profile.limits(), LIMITS);
    assert_eq!(profile.identity(), &identity);
    assert!(!profile.atomicity_mode());

    // NTWPU, NTWPG and NTWPB, the zero-based fields at namespace bytes 640 to 647.
    assert_eq!(
        TornWriteFields::decode(attach.identify.raw(), &facts),
        Some(TornWriteFields {
            unit: 31,
            granularity: 7,
            boundary: 31,
        })
    );

    // The identifier fields, none of them a decoded fact: the controller ID at controller bytes 78 and 79
    // reads 0xffff, and the FRU identifier at controller bytes 112 to 127 and the namespace's NGUID and
    // EUI64 at namespace bytes 104 to 127 read zero.
    assert_eq!(controller[78..80], [0xff; 2], "CNTLID");
    assert_eq!(controller[112..128], [0; 16], "FGUID");
    assert_eq!(namespace[104..128], [0; 24], "NGUID and EUI64");

    assert_eq!(
        sha256(&controller),
        "5c65d8f3aae1954826491fc3a6c1ef2a96a0d17e80159d3c23843642f91d36d3"
    );
    assert_eq!(
        sha256(&namespace),
        "24b8ec80c53de5ba5ce8bb58a8bc23688cc096a77c310beee36f12d42a30bc8b"
    );
}
