//! The record of a cleared checkpoint stands in its state directory as its one form, behind a write that
//! removes a staging entry an ended process left, and reads back into a recovery status only as a private
//! file that decodes.
//!
//! The expected bytes are written out by hand from the record's form: the version 1; the refusal's code, one
//! past its place among the refusals `LoadRefusal` declares; the cause's code, 1 for `Saved` and 2 for
//! `Limit`; two zero bytes; the generation, the owner and `E`, little-endian; and the crc32c of those 28
//! bytes, worked apart from the crate, bit by bit over the reflected Castagnoli polynomial `0x82F63B78`.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use super::authority_tests::states;
use super::{DROP_RECORD_NAME, DropRecord, OwnerLock};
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
}

