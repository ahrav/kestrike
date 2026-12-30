//! The record of a cleared checkpoint stands in its state directory as its one form, behind a write that
//! removes a staging entry an ended process left, and reads back into a recovery status only as a private
//! file that decodes.
//!
//! Three records are written out by hand from the record's form, each with a crc32c worked apart from the
//! crate, bit by bit over the reflected Castagnoli polynomial `0x82F63B78`: [`KEPT`], the record that
//! replaces it at the next `E`, and [`LAID`]. Their bytes are the version 1; the refusal's code, one past its
//! place among the refusals `LoadRefusal` declares; the cause's code, 1 for `Saved` and 2 for `Limit`; two
//! zero bytes; the generation, the owner and `E`, little-endian; and the crc32c of those 28 bytes. Every
//! other row is sealed with the crate's own crc32c, by [`sealed`] or as the encoder's bytes read back: the
//! rows of the twelve refusals and the two causes, the wide tenure, the bound of `E` and the departures
//! behind the checksum. Those rows hold the place of each code and the field checks, and show nothing of the
//! checksum.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use super::authority_tests::states;
use super::{DROP_RECORD_NAME, DropRecord, OwnerLock};
use crate::failover::record::RecordError;
use crate::failover::records::Host;
use crate::failover::report::{FellBack, RecoveryStatus};
use crate::failover::retire::Target;
use crate::net::ownership::ShardGeneration;
use crate::storage::{LoadCause, LoadRefusal};

/// The record's staging name: the record's name and the record writer's staging suffix.
const STAGING: &str = "checkpoint-drop.tmp";

/// The record of [`record`]: `StaleWrite` is the ninth refusal and `Saved` the first cause, the tenure is
/// `(3, 7, 5)`, and the crc32c of the 28 bytes is `0x339568B2`.
const KEPT: [u8; 32] = [
    1, 0, 0, 0, 9, 1, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0xB2, 0x68,
    0x95, 0x33,
];

const FELL: FellBack = FellBack {
    refusal: LoadRefusal::StaleWrite,
    cause: LoadCause::Saved,
};

/// A record that no writer of a case writes: `Unreadable` is the tenth refusal and `Limit` the second cause,
/// the tenure is `(6, 13, 2)`, and the crc32c of the 28 bytes is `0x7910A70B`.
const LAID: [u8; 32] = [
    1, 0, 0, 0, 10, 2, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0x0B,
    0xA7, 0x10, 0x79,
];

fn tenure(generation: u64, owner: u64, attempts: u32) -> Target {
    Target {
        generation: ShardGeneration::new(generation).unwrap(),
        owner: Host::new(owner).unwrap(),
        attempts,
    }
}

fn record() -> DropRecord {
    DropRecord {
        fell_back: FELL,
        tenure: tenure(3, 7, 5),
    }
}

/// A state directory of one case with its owner lock taken, removed at the drop.
struct State {
    dir: PathBuf,
    lock: OwnerLock,
}

impl State {
    fn new() -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let dir = crate::scratch::own_dir(&states(owner), "drop-record", 0o700);
        let lock = OwnerLock::acquire(&dir).unwrap();
        Self { dir, lock }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The bytes of the regular file at `name`, or `None` for another entry and for none.
    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        let path = self.path(name);
        let regular = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
        regular.then(|| fs::read(path).unwrap())
    }
}

impl Drop for State {
    /// A panicking case keeps its own panic: the removal's error is checked only outside an unwind.
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.dir);
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

/// The recovery status that notes `record` as a cold fallback and nothing else.
fn noting(record: &DropRecord) -> RecoveryStatus {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.fell_back(
        record.fell_back.refusal,
        record.fell_back.cause,
        record.tenure,
    );
    status
}

/// The writer leaves the record's 32 bytes at the record's name, private to its user, behind an entry at its
/// staging name that an ended process left, and removes that entry; a second write replaces the record; and
/// over a directory at the record's name the write fails, with the directory as it stood and no staging entry
/// left.
#[test]
fn the_writer_passes_a_leftover_at_its_staging_name_and_fails_over_a_directory_at_the_record_s_name()
 {
    let state = State::new();
    fs::write(
        state.path(STAGING),
        b"the staged record of an ended process",
    )
    .unwrap();
    let kept = state.lock.keep_drop(&record());
    assert_eq!(kept.map_err(|error| error.kind()), Ok(()));
    assert_eq!(state.bytes(DROP_RECORD_NAME).as_deref(), Some(&KEPT[..]));
    assert_eq!(state.bytes(STAGING), None, "the leftover is removed");
    let mode = fs::metadata(state.path(DROP_RECORD_NAME)).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o600);

    // The next clear's record replaces this one: E = 6 in the place of 5, under its own crc32c, 0x51B7E18B.
    let next = DropRecord {
        tenure: tenure(3, 7, 6),
        ..record()
    };
    state.lock.keep_drop(&next).unwrap();
    let mut replaced = KEPT;
    replaced[24] = 6;
    replaced[28..].copy_from_slice(&[0x8B, 0xE1, 0xB7, 0x51]);
    assert_eq!(
        state.bytes(DROP_RECORD_NAME).as_deref(),
        Some(&replaced[..])
    );

    fs::remove_file(state.path(DROP_RECORD_NAME)).unwrap();
    fs::create_dir(state.path(DROP_RECORD_NAME)).unwrap();
    assert!(state.lock.keep_drop(&record()).is_err());
    assert!(
        state.path(DROP_RECORD_NAME).is_dir(),
        "the directory stands"
    );
    assert_eq!(
        state.bytes(STAGING),
        None,
        "the refused write stages nothing"
    );
    fs::remove_dir(state.path(DROP_RECORD_NAME)).unwrap();
}

/// The reader gives the status of no attempt, and no line, where the record's name links nothing; the status
/// that notes the record's refusal, cause and tenure where the kept record stands, at a first reading and at a
/// second, with the record's bytes as they stood behind both; and the status of no attempt beside the line of
/// the refusing check for a record whose bytes its group can read and for a directory at the record's name.
/// Over the 32 bytes of [`LAID`], laid by hand into a state directory that no writer wrote into, it gives the
/// status that notes their refusal, cause and tenure, which no writer of the process was given: the note comes
/// from the file. Over a symbolic link at the record's name that points at a private record it gives the
/// status of no attempt beside the line of the read, and the link and its target stand as they stood.
#[test]
fn the_reader_notes_a_kept_record_and_gives_no_attempt_and_a_line_for_one_that_is_not_private() {
    let state = State::new();
    assert_eq!(state.lock.kept_status(), (RecoveryStatus::NO_ATTEMPT, None));
    state.lock.keep_drop(&record()).unwrap();
    for reading in 1..=2 {
        assert_eq!(
            state.lock.kept_status(),
            (noting(&record()), None),
            "reading {reading}"
        );
        assert_eq!(
            state.bytes(DROP_RECORD_NAME).as_deref(),
            Some(&KEPT[..]),
            "the record behind reading {reading}"
        );
    }

    let unread = |check: &str| {
        let line = format!(
            "the record checkpoint-drop is not read, and this start reports no cleared checkpoint from it: \
             {check}"
        );
        (RecoveryStatus::NO_ATTEMPT, Some(line))
    };
    let file = state.path(DROP_RECORD_NAME);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let private =
        "its read as a private file of the directory's user of at most 32 bytes: invalid data";
    assert_eq!(state.lock.kept_status(), unread(private));

    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    let (status, line) = state.lock.kept_status();
    assert_eq!(status, RecoveryStatus::NO_ATTEMPT);
    let opening = unread("").1.unwrap();
    assert!(
        line.as_deref()
            .is_some_and(|line| line.starts_with(&opening)),
        "{line:?}"
    );
    fs::remove_dir(&file).unwrap();

    let owner_only = fs::Permissions::from_mode(0o600);
    let fresh = State::new();
    fs::write(fresh.path(DROP_RECORD_NAME), LAID).unwrap();
    fs::set_permissions(fresh.path(DROP_RECORD_NAME), owner_only.clone()).unwrap();
    let laid = DropRecord {
        fell_back: FellBack {
            refusal: LoadRefusal::Unreadable,
            cause: LoadCause::Limit,
        },
        tenure: tenure(6, 13, 2),
    };
    assert_eq!(fresh.lock.kept_status(), (noting(&laid), None));

    let linked = State::new();
    let (link, target) = (linked.path(DROP_RECORD_NAME), linked.path("elsewhere"));
    fs::write(&target, KEPT).unwrap();
    fs::set_permissions(&target, owner_only).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let (status, line) = linked.lock.kept_status();
    assert_eq!(status, RecoveryStatus::NO_ATTEMPT);
    let read = unread("its read as a private file of the directory's user of at most 32 bytes: ");
    let read = read.1.unwrap();
    assert!(
        line.as_deref().is_some_and(|line| line.starts_with(&read)),
        "{line:?}"
    );
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(linked.bytes("elsewhere").as_deref(), Some(&KEPT[..]));
    let mode = fs::metadata(&target).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o600);
}

/// `record()` sealed by hand in [`KEPT`], with `change` applied to its first 28 bytes and the crc32c of the
/// changed bytes, as the crate's own checksum gives it, behind them: a record whose one departure from the
/// form is the change.
fn sealed(change: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let mut bytes = KEPT.to_vec();
    change(&mut bytes[..28]);
    let crc = crate::storage::Crc32c::detect().checksum(&bytes[..28]);
    bytes[28..].copy_from_slice(&crc.to_le_bytes());
    bytes
}

/// The codec writes the one form and reads it back: the record of the hand-written bytes encodes to them
/// and they decode to it, and each refusal and each cause the fallback drops behind takes the code of its
/// place, one past its place among the variants its type declares.
#[test]
fn the_record_encodes_to_its_32_bytes_and_decodes_from_them_with_each_refusal_and_cause_at_its_code()
 {
    assert_eq!(record().encode(), Ok(KEPT));
    assert_eq!(DropRecord::decode(&KEPT), Ok(record()));
    let refusals = [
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
    let causes = [LoadCause::Saved, LoadCause::Limit];
    for (refusal, code) in refusals.into_iter().zip(1_u8..) {
        for (cause, class) in causes.into_iter().zip(1_u8..) {
            let coded = DropRecord {
                fell_back: FellBack { refusal, cause },
                ..record()
            };
            let bytes = coded.encode().expect("a cause the fallback drops behind");
            assert_eq!((bytes[4], bytes[5]), (code, class), "{refusal:?} {cause:?}");
            assert_eq!(
                bytes,
                sealed(|head| head[4..6].copy_from_slice(&[code, class]))[..]
            );
            assert_eq!(DropRecord::decode(&bytes), Ok(coded));
        }
    }
    // The tenure's three numbers stand whole: the largest generation the records hold, an owner and an `E`
    // above 32 and 16 bits.
    let wide = DropRecord {
        tenure: tenure(u64::from(u32::MAX), 0x0102_0304_0506_0708, 0x0A0B_0C0D),
        ..record()
    };
    let bytes = wide.encode().unwrap();
    assert_eq!(
        bytes[8..28],
        [
            0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1, 0x0D, 0x0C, 0x0B, 0x0A
        ]
    );
    assert_eq!(DropRecord::decode(&bytes), Ok(wide));
    // `E` stands up to the largest attempt counter a shard record holds, 2^31 - 2.
    let last = DropRecord {
        tenure: tenure(3, 7, 0x7FFF_FFFE),
        ..record()
    };
    let bytes = last.encode().unwrap();
    assert_eq!(bytes[24..28], [0xFE, 0xFF, 0xFF, 0x7F]);
    assert_eq!(DropRecord::decode(&bytes), Ok(last));
}

/// A departure from the form behind the checksum: its name, and the change of the record's first 28 bytes that
/// makes it.
type Departure = (&'static str, fn(&mut [u8]));

/// The encoder refuses a cause the fallback does not drop behind and an `E` that no clearing tenure holds,
/// and the decoder refuses, each by its own check, every departure from the form: another length, another
/// version, a checksum that does not match, a refusal's or a cause's code outside its table, a padding byte
/// that is not zero, a generation or an owner of zero, and an `E` of zero or above the largest attempt counter
/// a shard record holds. The departures behind the checksum are sealed with their own crc32c, so the field's
/// check is the one that refuses.
#[test]
fn the_codec_refuses_a_cause_that_holds_and_each_departure_from_the_form_by_its_own_check() {
    for cause in [LoadCause::Clock, LoadCause::Later] {
        let held = DropRecord {
            fell_back: FellBack { cause, ..FELL },
            ..record()
        };
        assert_eq!(held.encode(), Err(RecordError::Field), "{cause:?}");
    }
    // No activated owner clears at `E` = 0, and no shard record holds an `E` of 2^31 - 1 or above.
    for attempts in [0, 0x7FFF_FFFF, u32::MAX] {
        let unheld = DropRecord {
            tenure: tenure(3, 7, attempts),
            ..record()
        };
        assert_eq!(unheld.encode(), Err(RecordError::Field), "E = {attempts}");
    }
    let decode = |bytes: &[u8]| DropRecord::decode(bytes);
    assert_eq!(decode(&KEPT[..31]), Err(RecordError::Length));
    let mut long = KEPT.to_vec();
    long.push(0);
    assert_eq!(decode(&long), Err(RecordError::Length));
    assert_eq!(decode(&[]), Err(RecordError::Length));
    assert_eq!(
        decode(&sealed(|head| head[0] = 2)),
        Err(RecordError::Version)
    );
    for at in 0..32 {
        let mut torn = KEPT;
        torn[at] ^= 0x10;
        let refused = match at {
            0..4 => RecordError::Version,
            _ => RecordError::Torn,
        };
        assert_eq!(decode(&torn), Err(refused), "byte {at}");
    }
    let fields: [Departure; 10] = [
        ("the refusal's code 0", |head| head[4] = 0),
        ("the refusal's code 13", |head| head[4] = 13),
        ("the cause's code 0", |head| head[5] = 0),
        ("the cause's code 3", |head| head[5] = 3),
        ("the first padding byte", |head| head[6] = 1),
        ("the second padding byte", |head| head[7] = 1),
        ("a generation of zero", |head| head[8..16].fill(0)),
        ("an owner of zero", |head| head[16..24].fill(0)),
        ("an E of zero", |head| head[24..28].fill(0)),
        ("an E of 2^31 - 1", |head| {
            head[24..28].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0x7F]);
        }),
    ];
    for (departure, change) in fields {
        assert_eq!(
            decode(&sealed(change)),
            Err(RecordError::Field),
            "{departure}"
        );
    }
    // The sealing itself passes the record it starts from, so each refusal above is its change's.
    assert_eq!(decode(&sealed(|_| {})), Ok(record()));
}
