//! Header verification names the first failing check in the documented order: the magic, the version, the
//! whole lengths, the verified length, the chunk parameters, the header crc, then the identity through the
//! read predicate (key, allocation, session, cache version, and the session against the reader's), the
//! extent index, the offset and the context crc.
//!
//! Each test encodes one valid one-extent record and forges it. A forged check is one field of the header
//! written with a value that fails that check alone, or, for the session against the reader's, a reader of
//! another generation. The header is then resealed with the crc over the header its own lengths derive, so
//! verification reaches the forged field's check; a forged header crc is the sealed crc with its low bit
//! flipped, stored after the reseal. The expected mismatch of a forged set is the earliest forged check in
//! `ORDER`, which is written from the property's text and not read back from `verify_header`.
//!
//! A second forgery seals a forged identity field or extent place with `seal_header`, so the context crc and
//! the header crc both cover the forged value and only the comparison with the reader's expectation refuses
//! it; its forged session is one the reader accepts, and its forged context crc is the sealed crc with its low
//! bit flipped. Records forged that way are read through `verify_header`, and from the header crc on through
//! `check_header` itself, given a header crc folded over the header in two pieces.

use super::super::layout::IO_UNIT;
use super::header::{
    ALLOCATION, BODY_LEN, CACHE_VERSION, CHUNK_LEN, CONTEXT_CRC, EXTENT_INDEX, EXTENT_LEN,
    HEADER_CRC, KEY, MAGIC, METADATA_LEN, OFFSET, SESSION, VERSION, header_crc,
};
use super::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity,
    RecordLayout, ValidRecordConfig, check_header, encode_header, feed_header, seal_header,
    verify_header,
};

const CHUNK: u32 = 8192;
const METADATA: u32 = 10;
const BODY: u32 = 2 * CHUNK;
/// A body one unit longer spans one more unit than the extent holds.
const LONGER: u32 = BODY + IO_UNIT as u32;

const IDENTITY: RecordIdentity = RecordIdentity {
    key: [0x5A; 32],
    allocation: 0x0102_0304_0506_0708,
    session: 0x1122_3344_5566_7788,
    version: 0x0C0D_0E0F_1011_1213,
};

/// A reader of another generation than `IDENTITY.session`'s.
const FOREIGN_READER: u64 = IDENTITY.session ^ (1 << 32);

/// A session of the writer's generation at an earlier even epoch, which a reader of `IDENTITY.session`
/// accepts: a record sealed under it is refused only because the index entry names another session.
const EARLIER_SESSION: u64 = IDENTITY.session - 2;

/// The checks a forged header can fail, in the order the property states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    Magic,
    Version,
    Lengths,
    ExtentLength,
    ChunkParameters,
    HeaderCrc,
    Key,
    Allocation,
    Session,
    CacheVersion,
    ForeignSession,
    ExtentIndex,
    Offset,
    ContextCrc,
}

const ORDER: [Check; 14] = [
    Check::Magic,
    Check::Version,
    Check::Lengths,
    Check::ExtentLength,
    Check::ChunkParameters,
    Check::HeaderCrc,
    Check::Key,
    Check::Allocation,
    Check::Session,
    Check::CacheVersion,
    Check::ForeignSession,
    Check::ExtentIndex,
    Check::Offset,
    Check::ContextCrc,
];

/// The checks `forged_under_seal` forges in its own way: the identity fields and the extent's place, which
/// `seal_header` writes, and the context crc.
const UNDER_SEAL: [Check; 7] = [
    Check::Key,
    Check::Allocation,
    Check::Session,
    Check::CacheVersion,
    Check::ExtentIndex,
    Check::Offset,
    Check::ContextCrc,
];

/// The check a mismatch names; `Truncated` names none of `ORDER`.
fn named(mismatch: &HeaderMismatch) -> Option<Check> {
    Some(match mismatch {
        HeaderMismatch::Truncated { .. } => return None,
        HeaderMismatch::Magic { .. } => Check::Magic,
        HeaderMismatch::Version { .. } => Check::Version,
        HeaderMismatch::Lengths { .. } => Check::Lengths,
        HeaderMismatch::ExtentLength { .. } => Check::ExtentLength,
        HeaderMismatch::ChunkParameters { .. } => Check::ChunkParameters,
        HeaderMismatch::HeaderCrc { .. } => Check::HeaderCrc,
        HeaderMismatch::Key => Check::Key,
        HeaderMismatch::Allocation { .. } => Check::Allocation,
        HeaderMismatch::Session { .. } => Check::Session,
        HeaderMismatch::CacheVersion { .. } => Check::CacheVersion,
        HeaderMismatch::ForeignSession { .. } => Check::ForeignSession,
        HeaderMismatch::ExtentIndex { .. } => Check::ExtentIndex,
        HeaderMismatch::Offset { .. } => Check::Offset,
        HeaderMismatch::ContextCrc { .. } => Check::ContextCrc,
    })
}

fn config() -> ValidRecordConfig {
    RecordConfig { chunk_len: CHUNK }.validate().expect("valid")
}

/// The layout of the valid record.
fn layout() -> RecordLayout {
    config().layout(METADATA, BODY)
}

/// A record's bytes with what its reader expects.
#[derive(Clone, PartialEq, Eq)]
struct Read {
    bytes: Vec<u8>,
    expected: ExpectedHeader,
}

impl Read {
    #[unit_fixture]
    fn verify(&self) -> Option<HeaderMismatch> {
        verify_header(Crc32c::detect(), &config(), &self.bytes, &self.expected).err()
    }

    /// What `check_header` answers under the valid record's layout, given the header crc folded over the
    /// header in two pieces, as a device read folds it across bounded steps.
    fn check(&self) -> Option<HeaderMismatch> {
        let crc = Crc32c::detect();
        let layout = layout();
        let header = &self.bytes[..layout.header_bytes()];
        let mut running = crc.start();
        feed_header(&mut running, header, 0..40);
        feed_header(&mut running, header, 40..header.len());
        check_header(crc, &self.bytes, &layout, &self.expected, running.finish()).err()
    }

    #[unit_fixture]
    fn u32_at(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().expect("four bytes"))
    }
}

#[unit_fixture]
/// The valid record: one extent of `METADATA + BODY` payload bytes written under `IDENTITY`, read by a
/// reader of the writer's own session.
fn valid() -> Read {
    let layout = layout();
    let mut bytes = vec![0xAB; layout.record_units() as usize * IO_UNIT];
    let header = layout.header_bytes();
    for (at, byte) in bytes[header..header + layout.payload_len() as usize]
        .iter_mut()
        .enumerate()
    {
        *byte = (at * 31 + 7) as u8;
    }
    encode_header(
        Crc32c::detect(),
        &layout,
        &IDENTITY,
        ExtentPosition::FIRST,
        &mut bytes,
    )
    .expect("fits");
    Read {
        bytes,
        expected: ExpectedHeader {
            identity: IDENTITY,
            reader: IDENTITY.session,
            position: ExtentPosition::FIRST,
            len_units: layout.record_units() as u32,
            lengths: None,
        },
    }
}

#[unit_fixture]
/// The crc over the header the lengths in `bytes` derive.
fn sealing(bytes: &[u8]) -> u32 {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
    let payload = u64::from(u32_at(METADATA_LEN)) + u64::from(u32_at(BODY_LEN));
    let header = config().layout(0, payload as u32).header_bytes();
    header_crc(Crc32c::detect(), &bytes[..header])
}

#[unit_fixture]
/// The valid record with every check of `checks` forged, resealed, and its stored header crc then damaged
/// when `checks` holds `HeaderCrc`.
fn forged(checks: &[Check]) -> Read {
    forged_from(valid(), checks)
}

#[unit_fixture]
/// `read` with every check of `checks` forged as [`forged`] forges the valid record.
fn forged_from(mut read: Read, checks: &[Check]) -> Read {
    let mut put = |at: usize, value: &[u8]| read.bytes[at..at + value.len()].copy_from_slice(value);
    for check in checks {
        match check {
            Check::Magic => put(MAGIC, &7u64.to_le_bytes()),
            Check::Version => put(VERSION, &1u32.to_le_bytes()),
            Check::Lengths => put(BODY_LEN, &LONGER.to_le_bytes()),
            Check::ExtentLength => put(EXTENT_LEN, &BODY.to_le_bytes()),
            Check::ChunkParameters => put(CHUNK_LEN, &4096u32.to_le_bytes()),
            Check::Key => put(KEY + 31, &[0]),
            Check::Allocation => put(ALLOCATION, &9u64.to_le_bytes()),
            Check::Session => put(SESSION, &5u64.to_le_bytes()),
            Check::CacheVersion => put(CACHE_VERSION, &5u64.to_le_bytes()),
            Check::ExtentIndex => put(EXTENT_INDEX, &1u32.to_le_bytes()),
            Check::Offset => put(OFFSET, &253_952u64.to_le_bytes()),
            Check::ContextCrc => put(CONTEXT_CRC, &0u32.to_le_bytes()),
            Check::HeaderCrc | Check::ForeignSession => {}
        }
    }
    if checks.contains(&Check::ForeignSession) {
        read.expected.reader = FOREIGN_READER;
    }
    let sealed = sealing(&read.bytes);
    let stored = sealed ^ u32::from(checks.contains(&Check::HeaderCrc));
    read.bytes[HEADER_CRC..HEADER_CRC + 4].copy_from_slice(&stored.to_le_bytes());
    read
}

#[unit_fixture]
/// The valid record with every check of `checks` forged under seal. `seal_header` writes a forged key,
/// allocation, session, cache version, extent index and offset, so the context crc and the header crc both
/// cover them; the forged session is `EARLIER_SESSION`. A forged context crc is the sealed one with its low
/// bit flipped. Every other check is forged over that header as [`forged`] forges it, the header crc last.
fn forged_under_seal(checks: &[Check]) -> Read {
    let mut identity = IDENTITY;
    let mut position = ExtentPosition::FIRST;
    for check in checks {
        match check {
            Check::Key => identity.key[31] = 0,
            Check::Allocation => identity.allocation = 9,
            Check::Session => identity.session = EARLIER_SESSION,
            Check::CacheVersion => identity.version = 5,
            Check::ExtentIndex => position.index = 1,
            Check::Offset => position.offset = 253_952,
            Check::Magic
            | Check::Version
            | Check::Lengths
            | Check::ExtentLength
            | Check::ChunkParameters
            | Check::HeaderCrc
            | Check::ForeignSession
            | Check::ContextCrc => {}
        }
    }
    let mut read = valid();
    seal_header(
        Crc32c::detect(),
        &layout(),
        &identity,
        position,
        &mut read.bytes,
    );
    if checks.contains(&Check::ContextCrc) {
        read.bytes[CONTEXT_CRC] ^= 1;
    }
    let over: Vec<Check> = checks
        .iter()
        .copied()
        .filter(|check| !UNDER_SEAL.contains(check))
        .collect();
    forged_from(read, &over)
}

#[unit_fixture]
/// The mismatch that names `check` in `read`, a record [`forged`] made whose earliest forged check is
/// `check`, with the values the forgery wrote.
fn mismatch_of(check: Check, read: &Read) -> HeaderMismatch {
    match check {
        Check::Magic => HeaderMismatch::Magic { found: 7 },
        Check::Version => HeaderMismatch::Version { found: 1 },
        Check::Lengths => HeaderMismatch::Lengths {
            metadata_len: METADATA,
            body_len: LONGER,
        },
        Check::ExtentLength => HeaderMismatch::ExtentLength {
            expected: u64::from(METADATA + BODY),
            found: BODY,
        },
        Check::ChunkParameters => HeaderMismatch::ChunkParameters {
            chunk_len: 4096,
            chunk_count: 3,
        },
        Check::HeaderCrc => {
            let computed = sealing(&read.bytes);
            HeaderMismatch::HeaderCrc {
                stored: computed ^ 1,
                computed,
            }
        }
        Check::Key => HeaderMismatch::Key,
        Check::Allocation => HeaderMismatch::Allocation {
            expected: IDENTITY.allocation,
            found: 9,
        },
        Check::Session => HeaderMismatch::Session {
            expected: IDENTITY.session,
            found: 5,
        },
        Check::CacheVersion => HeaderMismatch::CacheVersion {
            expected: IDENTITY.version,
            found: 5,
        },
        Check::ForeignSession => HeaderMismatch::ForeignSession {
            found: IDENTITY.session,
            reader: FOREIGN_READER,
        },
        Check::ExtentIndex => HeaderMismatch::ExtentIndex {
            expected: 0,
            found: 1,
        },
        Check::Offset => HeaderMismatch::Offset {
            expected: 0,
            found: 253_952,
        },
        Check::ContextCrc => HeaderMismatch::ContextCrc {
            stored: 0,
            computed: valid().u32_at(CONTEXT_CRC),
        },
    }
}

#[unit_fixture]
/// [`mismatch_of`] for a record [`forged_under_seal`] made: the session and the context crc carry the values
/// that forgery wrote.
fn mismatch_under_seal(check: Check, read: &Read) -> HeaderMismatch {
    match check {
        Check::Session => HeaderMismatch::Session {
            expected: IDENTITY.session,
            found: EARLIER_SESSION,
        },
        Check::ContextCrc => {
            let sealed = valid().u32_at(CONTEXT_CRC);
            HeaderMismatch::ContextCrc {
                stored: sealed ^ 1,
                computed: sealed,
            }
        }
        _ => mismatch_of(check, read),
    }
}

/// The premise of every forged case: the record verifies as written, through `verify_header` and through
/// `check_header`, and resealing it, its header crc alone or both crcs through `seal_header`, changes
/// nothing, so a mismatch below comes from a forged check. Its header verifies alone, with no payload byte
/// behind it.
#[test]
fn the_valid_record_verifies_and_its_reseal_is_its_own_crc() {
    let read = valid();
    assert_eq!(read.verify(), None);
    assert_eq!(read.check(), None);
    let header_alone = Read {
        bytes: read.bytes[..layout().header_bytes()].to_vec(),
        ..read.clone()
    };
    assert_eq!(header_alone.verify(), None, "the header alone verifies");
    assert!(
        forged(&[]) == read,
        "the reseal of the valid record is the crc it was encoded with"
    );
    assert!(
        forged_under_seal(&[]) == read,
        "sealing the valid record again under its own identity and place changes no byte"
    );
}

/// Each forged check alone fails as itself, with the values the forgery wrote.
#[test]
fn each_forged_check_alone_is_the_mismatch_named() {
    let original = valid();
    for check in ORDER {
        let read = forged(&[check]);
        assert!(read != original, "{check:?}: the forgery changed the read");
        assert_eq!(
            read.verify(),
            Some(mismatch_of(check, &read)),
            "{check:?} forged alone"
        );
    }
}

/// A forged key that the context crc and the header crc both cover is refused as `Key`, by `verify_header`
/// and by `check_header`: the identity is compared through the read predicate, and no crc stands in for
/// it. The same bytes verify for a reader whose index entry names the forged key.
#[test]
fn a_forged_key_sealed_under_both_crcs_is_refused_as_the_key() {
    let read = forged_under_seal(&[Check::Key]);
    let mut key = IDENTITY.key;
    key[31] = 0;
    let named = Read {
        bytes: read.bytes.clone(),
        expected: ExpectedHeader {
            identity: RecordIdentity { key, ..IDENTITY },
            ..read.expected
        },
    };
    assert_eq!(
        read.u32_at(HEADER_CRC),
        sealing(&read.bytes),
        "premise: the stored header crc is the crc of the header with the forged key"
    );
    assert_eq!(
        (named.verify(), named.check()),
        (None, None),
        "premise: both crcs cover the forged key"
    );
    assert_eq!(
        (read.verify(), read.check()),
        (Some(HeaderMismatch::Key), Some(HeaderMismatch::Key))
    );
}

/// Each identity field, each part of the extent's place and the context crc, forged alone under seal, fails
/// `verify_header` as itself with the values the forgery wrote. Every other check forged under seal is the
/// record `forged` makes. A header that `encode_header` writes whole for another offset, with both crcs, is
/// refused as the offset too.
#[test]
fn each_check_forged_under_seal_alone_is_the_mismatch_named() {
    let original = valid();
    let mut elsewhere = original.clone();
    encode_header(
        Crc32c::detect(),
        &layout(),
        &IDENTITY,
        ExtentPosition {
            index: 0,
            offset: 253_952,
        },
        &mut elsewhere.bytes,
    )
    .expect("fits");
    assert_eq!(
        elsewhere.verify(),
        Some(HeaderMismatch::Offset {
            expected: 0,
            found: 253_952,
        }),
        "a header encoded whole for another offset"
    );
    for check in ORDER {
        let read = forged_under_seal(&[check]);
        if !UNDER_SEAL.contains(&check) {
            assert!(
                read == forged(&[check]),
                "premise: {check:?} forged under seal is the record `forged` makes"
            );
            continue;
        }
        assert!(read != original, "{check:?}: the forgery changed the read");
        assert_eq!(
            read.verify(),
            Some(mismatch_under_seal(check, &read)),
            "{check:?} forged alone under seal"
        );
    }
}

/// Of two forged checks, verification names the one the order puts first, for every pair of the order.
#[test]
fn the_earlier_of_two_forged_checks_is_the_one_named() {
    let mut wrong = Vec::new();
    for (first, &earlier) in ORDER.iter().enumerate() {
        for &later in &ORDER[first + 1..] {
            let found = forged(&[earlier, later]).verify();
            if found.as_ref().and_then(named) != Some(earlier) {
                wrong.push((earlier, later, found));
            }
        }
    }
    assert_eq!(
        wrong,
        [],
        "(earlier forged check, later forged check, what verification returned) of each pair that named another check than the earlier"
    );
}

/// Of two checks forged under seal, verification fails as the one the order puts first, with the values
/// its forgery wrote, for every pair of the order.
#[test]
fn the_earlier_of_two_checks_forged_under_seal_is_named_with_its_values() {
    let mut wrong = Vec::new();
    let mut pairs = 0;
    for (first, &earlier) in ORDER.iter().enumerate() {
        for &later in &ORDER[first + 1..] {
            let read = forged_under_seal(&[earlier, later]);
            let found = read.verify();
            if found != Some(mismatch_under_seal(earlier, &read)) {
                wrong.push((earlier, later, found));
            }
            pairs += 1;
        }
    }
    assert_eq!(pairs, 91);
    assert_eq!(
        wrong,
        [],
        "(earlier forged check, later forged check, what verification returned) of each pair that failed otherwise than as the earlier with its values"
    );
}

/// `check_header`, given the folded header crc, names the same first failure from the header crc on: the
/// header crc, the identity through the read predicate, the extent's place, then the context crc. Each of
/// those checks is forged under seal alone and with every later one.
#[test]
fn check_header_names_the_first_failure_from_the_header_crc_on() {
    let from_crc = &ORDER[5..];
    assert_eq!(from_crc[0], Check::HeaderCrc);
    let mut wrong = Vec::new();
    for (first, &earlier) in from_crc.iter().enumerate() {
        let alone = forged_under_seal(&[earlier]);
        let found = alone.check();
        if found != Some(mismatch_under_seal(earlier, &alone)) {
            wrong.push((earlier, None, found));
        }
        for &later in &from_crc[first + 1..] {
            let read = forged_under_seal(&[earlier, later]);
            let found = read.check();
            if found != Some(mismatch_under_seal(earlier, &read)) {
                wrong.push((earlier, Some(later), found));
            }
        }
    }
    assert_eq!(
        wrong,
        [],
        "(earlier forged check, later forged check if any, what `check_header` returned) of each forgery that failed otherwise than as the earlier with its values"
    );
}

/// A header whose stored crc does not match its bytes fails `HeaderCrc` with the stored and the computed
/// crc, whichever field of the identity also differs from the expected one, and under a reader the read
/// predicate refuses: the bytes of an unverified header name no identity.
#[test]
fn a_damaged_header_crc_is_named_before_any_identity_difference() {
    let identity = [
        Check::Key,
        Check::Allocation,
        Check::Session,
        Check::CacheVersion,
        Check::ForeignSession,
    ];
    for differing in identity {
        let read = forged(&[Check::HeaderCrc, differing]);
        let computed = sealing(&read.bytes);
        assert_eq!(
            forged(&[differing]).verify().as_ref().and_then(named),
            Some(differing),
            "premise: {differing:?} alone is refused as itself"
        );
        assert_eq!(
            read.verify(),
            Some(HeaderMismatch::HeaderCrc {
                stored: computed ^ 1,
                computed,
            }),
            "a damaged header crc with {differing:?} also differing"
        );
    }
    let read = forged(&ORDER[5..]);
    let computed = sealing(&read.bytes);
    assert_eq!(
        read.verify(),
        Some(HeaderMismatch::HeaderCrc {
            stored: computed ^ 1,
            computed,
        }),
        "a damaged header crc with every later check forged"
    );
}
