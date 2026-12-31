//! Shard format 8: a record that holds the account of a dropped load encodes 315 bytes for every reach and standby and
//! decodes back, and the decoder refuses every other value of the format, with the byte offsets and the table orders
//! below written by hand from the layout.

use super::reach_tests::SINGLE_REACH_GOLDEN;
use super::tests::{SHARD_GOLDEN, STANDBY_GOLDEN, hex, host, shard, unhex};
use super::*;
use crate::storage::{LoadCause, LoadRefusal};

const VERSION_AT: usize = 4;
const OWNER_AT: usize = 36;
const ATTEMPTS_AT: usize = 44;
const SPARE_AT: usize = 48;
const CHECKPOINT_AT: usize = 79;
const CUT_AT: usize = 100;
const ANCESTRY_AT: usize = 130;
const STANDBY_AT: usize = 259;
const REACH_AT: usize = 267;
const LABEL_AT: usize = 268;
const BINDING_AT: usize = 285;
const REFUSAL_AT: usize = 313;
const CAUSE_AT: usize = 314;

const REFUSALS: [LoadRefusal; 12] = [
    LoadRefusal::Limits,
    LoadRefusal::Memory,
    LoadRefusal::Bounds,
    LoadRefusal::Key,
    LoadRefusal::Slot,
    LoadRefusal::Overlap,
    LoadRefusal::Units,
    LoadRefusal::Entries,
    LoadRefusal::StaleWrite,
    LoadRefusal::Unreadable,
    LoadRefusal::Unrestorable,
    LoadRefusal::OtherEncoding,
];

/// A [`Reach::Shared`] record with a spare, a standby and the account of a stale write in saved state.
const SHARED_GOLDEN: &str = concat!(
    "53485244",
    "0008",
    "00000007",
    "00000003",
    "06",
    "766f6c2d3061",
    "000000000000000000000000000000",
    "000000000000000b",
    "00000005",
    "01",
    "06",
    "766f6c2d3062",
    "000000000000000000000000000000",
    "000000000000000c",
    "00",
    "0000000000000000000000000000000000000000",
    "0000000000000000",
    "0004",
    "00010000",
    "11111111111111111111111111111111",
    "00",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "000000000000000d",
    "00",
    "00",
    "00000000000000000000000000000000",
    "0000000000000000000000000000000000000000",
    "0000000000000000",
    "08",
    "00",
);

/// A [`Reach::Attached`] record with a committed label, a binding and the account of another encoding past a limit.
const ATTACHED_GOLDEN: &str = concat!(
    "53485244",
    "0008",
    "00000007",
    "00000003",
    "06",
    "766f6c2d3061",
    "000000000000000000000000000000",
    "000000000000000b",
    "00000005",
    "00",
    "00000000000000000000000000000000000000000000",
    "0000000000000000",
    "00",
    "0000000000000000000000000000000000000000",
    "0000000000000000",
    "0004",
    "00010000",
    "11111111111111111111111111111111",
    "00",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000",
    "02",
    "02",
    "505152535455565758595a5b5c5d5e5f",
    "13",
    "692d3031323334353637383961626364656630",
    "c0c1c2c3c4c5c6c7",
    "0b",
    "01",
);

fn accounting(refusal: LoadRefusal, cause: LoadCause) -> Ancestry {
    Ancestry::accounting(FellBack { refusal, cause }).expect("a cause that drops a checkpoint")
}

fn shared() -> ShardRecord {
    ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: accounting(LoadRefusal::StaleWrite, LoadCause::Saved),
        standby: Some(host(13)),
        ..shard()
    }
}

fn attached() -> ShardRecord {
    ShardRecord {
        ancestry: accounting(LoadRefusal::OtherEncoding, LoadCause::Limit),
        spare: None,
        standby: None,
        reach: Reach::Attached,
        label: Some(Label {
            state: LabelState::Committed,
            id: FormatId(core::array::from_fn(|i| 0x50 + i as u8)),
        }),
        binding: Some(TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(core::array::from_fn(|i| 0xc0 + i as u8)),
        }),
        ..shared()
    }
}

/// `golden` with `bytes` written at `at`.
fn patched(golden: &str, patches: &[(usize, &[u8])]) -> Vec<u8> {
    let mut value = unhex(golden);
    for &(at, bytes) in patches {
        value[at..at + bytes.len()].copy_from_slice(bytes);
    }
    value
}

#[test]
fn a_record_with_an_account_encodes_format_8_at_315_bytes_for_every_reach_and_standby() {
    for (record, golden) in [(shared(), SHARED_GOLDEN), (attached(), ATTACHED_GOLDEN)] {
        assert_eq!(hex(&record.encode()), golden);
        assert_eq!(ShardRecord::decode(&unhex(golden)), Ok(record));
    }
    let shapes = [
        ShardRecord {
            standby: None,
            ..shared()
        },
        ShardRecord {
            spare: None,
            standby: None,
            ..shared()
        },
        ShardRecord {
            reach: Reach::Instance,
            label: None,
            binding: None,
            ..attached()
        },
    ];
    for record in shapes {
        let bytes = record.encode();
        assert_eq!((bytes.len(), &bytes[VERSION_AT..6]), (315, &[0, 8][..]));
        assert_eq!(ShardRecord::decode(&bytes), Ok(record));
    }
}

#[test]
fn each_refusal_and_each_dropping_cause_has_one_byte_and_every_other_byte_refuses() {
    for (code, refusal) in (0_u8..).zip(REFUSALS) {
        for (cause_code, cause) in [(0_u8, LoadCause::Saved), (1, LoadCause::Limit)] {
            let bytes = patched(SHARED_GOLDEN, &[(REFUSAL_AT, &[code, cause_code])]);
            let record = ShardRecord {
                ancestry: accounting(refusal, cause),
                ..shared()
            };
            assert_eq!(
                ShardRecord::decode(&bytes),
                Ok(record),
                "{refusal:?} {cause:?}"
            );
            assert_eq!(record.encode(), bytes, "{refusal:?} {cause:?}");
        }
    }
    for code in 12..=u8::MAX {
        let bytes = patched(SHARED_GOLDEN, &[(REFUSAL_AT, &[code])]);
        assert_eq!(ShardRecord::decode(&bytes), Err(CodecError::Flag), "{code}");
    }
    for code in 2..=u8::MAX {
        let bytes = patched(SHARED_GOLDEN, &[(CAUSE_AT, &[code])]);
        let clock = [CodecError::Flag, CodecError::Field][usize::from(code == 2)];
        assert_eq!(ShardRecord::decode(&bytes), Err(clock), "{code}");
    }
    for cause in [LoadCause::Clock, LoadCause::Later] {
        let account = FellBack {
            refusal: LoadRefusal::Unrestorable,
            cause,
        };
        assert_eq!(Ancestry::accounting(account), None, "{cause:?}");
    }
}

#[test]
fn a_corrupted_format_8_record_refuses_or_re_encodes_its_bytes() {
    for golden in [SHARED_GOLDEN, ATTACHED_GOLDEN].map(unhex) {
        for mask in 1..=u8::MAX {
            for at in 0..golden.len() {
                let mut bytes = golden.clone();
                bytes[at] ^= mask;
                if let Ok(value) = ShardRecord::decode(&bytes) {
                    assert_eq!(value.encode(), bytes, "byte {at} mask {mask:#x}");
                }
            }
        }
    }
}

#[test]
fn format_8_stands_at_315_bytes_alone_and_no_other_version_does() {
    for golden in [SHARED_GOLDEN, ATTACHED_GOLDEN].map(unhex) {
        let mut long = golden.clone();
        long.resize(400, 0);
        for len in (0..=long.len()).filter(|len| *len != 315) {
            let expected = match len {
                259 | 267 | 313 => CodecError::Version,
                _ => CodecError::Length,
            };
            assert_eq!(ShardRecord::decode(&long[..len]), Err(expected), "{len}");
        }
        for version in (0..=u16::MAX).filter(|version| *version != 8) {
            let mut bytes = golden.clone();
            bytes[VERSION_AT..6].copy_from_slice(&version.to_be_bytes());
            assert_eq!(
                ShardRecord::decode(&bytes),
                Err(CodecError::Version),
                "version {version}"
            );
        }
    }
}

#[test]
fn format_8_refuses_each_combination_its_record_cannot_hold() {
    let named = [&[1, 0, 0, 0, 2][..], &(3_u64 << 32 | 10).to_be_bytes()].concat();
    let suffix = [3_u64 << 32 | 10, 140, 150, 160].map(u64::to_be_bytes);
    let suffix = [&[1][..], suffix.as_flattened()].concat();
    let owner = unhex(SHARED_GOLDEN)[OWNER_AT..OWNER_AT + 8].to_vec();
    let spare = unhex(SHARED_GOLDEN)[SPARE_AT..CHECKPOINT_AT].to_vec();
    let label = unhex(ATTACHED_GOLDEN)[LABEL_AT..BINDING_AT].to_vec();
    let binding = unhex(ATTACHED_GOLDEN)[BINDING_AT..REFUSAL_AT].to_vec();
    let both: [(&str, usize, &[u8]); 4] = [
        ("a named checkpoint", CHECKPOINT_AT, &named),
        ("a cut", CUT_AT, &1_u64.to_be_bytes()),
        ("a suffix", ANCESTRY_AT, &suffix),
        ("no attempt", ATTEMPTS_AT, &[0; 4]),
    ];
    let shared: [(&str, usize, &[u8]); 3] = [
        ("a label of a shared record", LABEL_AT, &label),
        ("a binding of a shared record", BINDING_AT, &binding),
        ("the owner as the standby", STANDBY_AT, &owner),
    ];
    let attached: [(&str, usize, &[u8]); 3] = [
        ("a spare of a single-reach record", SPARE_AT, &spare),
        (
            "a standby of a single-reach record",
            STANDBY_AT,
            &13_u64.to_be_bytes(),
        ),
        ("the shared reach under a label", REACH_AT, &[0]),
    ];
    let rows = [
        (SHARED_GOLDEN, [&both[..], &shared].concat()),
        (ATTACHED_GOLDEN, [&both[..], &attached].concat()),
    ];
    for (golden, rows) in rows {
        for (what, at, bytes) in rows {
            let value = patched(golden, &[(at, bytes)]);
            assert_eq!(
                ShardRecord::decode(&value),
                Err(CodecError::Field),
                "{what}"
            );
        }
    }
}

#[test]
fn a_record_of_an_earlier_format_decodes_with_no_account() {
    for golden in [SHARD_GOLDEN, STANDBY_GOLDEN, SINGLE_REACH_GOLDEN] {
        let record = ShardRecord::decode(&unhex(golden)).unwrap();
        assert_eq!(record.ancestry.account(), None);
        let unnamed = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..record
        };
        let bytes = unnamed.encode();
        assert_eq!(
            bytes.len(),
            golden.len() / 2,
            "no format 8 without an account"
        );
        assert_eq!(ShardRecord::decode(&bytes), Ok(unnamed));
    }
}
