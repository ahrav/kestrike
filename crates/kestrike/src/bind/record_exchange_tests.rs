//! The record write for a caller that replaces the file it read ([`Mappings::write_kept_over`]): its move to the
//! record's displaced name, its exchange with the record's name, its look at the entry the exchange displaced,
//! and what each of its refusals leaves under the record's name, its staging name and its displaced name.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::Unconfirmed;
use super::held_directory::{EXCHANGE_ERRNO, HeldDirectory};
use super::mappings::{CLEANUP_LOOK_ERRNO, CLEANUP_UNLINK_ERRNO, Mappings};
use super::record_step::{RecordStep, Scripted, scripted_run};

const READ: &[u8] = b"the file the caller read";
const WRITTEN: &[u8] = b"the written record";
const STOOD: &[u8] = b"another writer's record";
const TAKEN: &[u8] = b"an entry at the displaced name";
const SECOND: &[u8] = b"a second writer's record";
/// The words a refusal opens with where the directory's open or sync behind it failed.
const UNSYNCED: &str = "the sync of the record's directory behind this write's refusal failed";

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(
        &super::fixture::temp_base(),
        &format!("exchange-{name}"),
        0o700,
    )
}

/// What another party does in the record's directory at one occurrence of a step of the write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// Renames its own file over the record's name.
    Replace,
    /// Removes the entry at the record's name.
    Remove,
    /// Removes the entry at the record's displaced name.
    Vacate,
    /// Renames a second file of its own over the record's name.
    Supplant,
    /// Renames its own file over the record's displaced name.
    Displace,
}

/// The seam a row sets ahead of the write: none, the errno of the next exchange, or the errno of the look or of
/// the unlink of the next cleanup.
#[derive(Debug, Clone, Copy)]
enum Seam {
    No,
    Exchange(i32),
    Look(i32),
    Unlink(i32),
}

/// The file a name links behind the write, told by its inode: the file the caller read, the other writer's
/// file, a second writer's file, the entry that stood at the displaced name ahead of the write, or a file of
/// none of those inodes that
/// holds the written bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Links {
    Nothing,
    Read,
    Stood,
    Second,
    Taken,
    Written,
}

fn kind(errno: i32) -> ErrorKind {
    std::io::Error::from_raw_os_error(errno).kind()
}

fn inode(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path).ok().map(|meta| meta.ino())
}

/// The steps a published write of this form reaches behind its link.
const PUBLISHED: &[RecordStep] = &[
    RecordStep::Rename,
    RecordStep::Exchange,
    RecordStep::Probe,
    RecordStep::Unlink,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
/// The steps of a write that swaps the two names back, behind its link: the swap back, and behind it the
/// open and the sync of the directory that follow each refusal behind the move.
const SWAPPED_BACK: &[RecordStep] = &[
    RecordStep::Rename,
    RecordStep::Exchange,
    RecordStep::Probe,
    RecordStep::Exchange,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
/// The steps of a write that refuses at its move: no entry is renamed, and no directory sync follows.
const MOVED: &[RecordStep] = &[RecordStep::Rename];
/// The steps of a write whose exchange refuses behind its move, with the directory's open and sync behind the
/// refusal.
const EXCHANGED: &[RecordStep] = &[
    RecordStep::Rename,
    RecordStep::Exchange,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
/// The steps of a write whose unlink of the file read fails: those of a published write, with the directory's
/// open and sync behind the refusal in the place of the publication's.
const UNLINKED: &[RecordStep] = PUBLISHED;

/// One write and what it is held to.
struct Row<'a> {
    what: &'static str,
    /// Whether an entry stands at the displaced name ahead of the write.
    taken: bool,
    /// What another party does, at which occurrence of which step, counted from zero.
    act: Option<(RecordStep, usize, Act)>,
    /// A second act of another party, as `act`.
    then: Option<(RecordStep, usize, Act)>,
    outcomes: &'a [(RecordStep, Scripted)],
    seam: Seam,
    /// `None` for a write that returns its file; for a refusal its kind, its cause and a part of its text.
    refusal: Option<(ErrorKind, Option<Unconfirmed>, &'static str)>,
    /// What the record's name and its displaced name link behind the write.
    left: (Links, Links),
    /// Whether the write's file stands at the staging name behind the write.
    staged: bool,
    /// The steps the write reaches behind its link.
    steps: &'static [RecordStep],
}

/// A refusal as a row reads it: its kind, its cause, and whether its text holds the row's part.
type Refusal = Option<(ErrorKind, Option<Unconfirmed>, bool)>;

/// What [`ran`] returns of a row: its name; its refusal; what the record's name and its displaced name link;
/// whether an entry stands at the staging name; the steps reached behind the link; and whether a seam the
/// row set was left untaken.
type Seen = (
    &'static str,
    Refusal,
    (Links, Links),
    bool,
    Vec<RecordStep>,
    bool,
);

/// Runs `row`'s write over a record that holds [`READ`], which the caller read, in a directory of its own.
fn ran(row: &Row<'_>) -> Seen {
    let dir = scratch("row");
    let [record, staging, displaced, other, second] = [
        "record",
        "record.tmp",
        "record.displaced",
        "other",
        "second",
    ]
    .map(|name| dir.join(name));
    fs::write(&record, READ).unwrap();
    fs::write(&other, STOOD).unwrap();
    fs::write(&second, SECOND).unwrap();
    if row.taken {
        fs::write(&displaced, TAKEN).unwrap();
    }
    let read = fs::File::open(&record).unwrap();
    let known = [
        (inode(&record), Links::Read, READ),
        (inode(&other), Links::Stood, STOOD),
        (inode(&second), Links::Second, SECOND),
        (inode(&displaced), Links::Taken, TAKEN),
    ];
    match row.seam {
        Seam::No => {}
        Seam::Exchange(errno) => EXCHANGE_ERRNO.set(Some(errno)),
        Seam::Look(errno) => CLEANUP_LOOK_ERRNO.set(Some(errno)),
        Seam::Unlink(errno) => CLEANUP_UNLINK_ERRNO.set(Some(errno)),
    }
    let (acts, at, vacated) = ([row.act, row.then], record.clone(), displaced.clone());
    let (from, supplanting) = (other.clone(), second.clone());
    let mut seen = Vec::new();
    let observe = move |step: RecordStep| {
        let nth = seen.iter().filter(|earlier| **earlier == step).count();
        seen.push(step);
        for (when, occurrence, act) in acts.into_iter().flatten() {
            if when != step || occurrence != nth {
                continue;
            }
            match act {
                Act::Replace => fs::rename(&from, &at).unwrap(),
                Act::Remove => fs::remove_file(&at).unwrap(),
                Act::Vacate => fs::remove_file(&vacated).unwrap(),
                Act::Supplant => fs::rename(&supplanting, &at).unwrap(),
                Act::Displace => fs::rename(&from, &vacated).unwrap(),
            }
        }
    };
    let (written, reached) = scripted_run(row.outcomes, observe, || {
        let (directory, name) = HeldDirectory::containing(&record)?;
        Mappings::write_kept_over(&directory, name, WRITTEN, &read, None)
    });
    let untaken = (
        EXCHANGE_ERRNO.take(),
        CLEANUP_LOOK_ERRNO.take(),
        CLEANUP_UNLINK_ERRNO.take(),
    );
    let links = |path: &Path| {
        let Some(found) = inode(path) else {
            return Links::Nothing;
        };
        let file = known.iter().find(|(inode, ..)| *inode == Some(found));
        let (links, bytes) = file.map_or((Links::Written, WRITTEN), |(_, links, bytes)| {
            (*links, *bytes)
        });
        assert_eq!(
            fs::read(path).unwrap(),
            bytes,
            "{}: the bytes of {links:?}",
            row.what
        );
        links
    };
    let left = (links(&record), links(&displaced));
    let staged = staging.exists();
    fs::remove_dir_all(dir).unwrap();
    let refusal = written.err().map(|error| {
        let part = row.refusal.map_or("", |(.., part)| part);
        let named = error.to_string().contains(part);
        (error.kind(), Unconfirmed::of(&error), named)
    });
    let steps = reached.iter().map(|(step, _)| *step);
    let behind = steps.skip_while(|step| *step != RecordStep::Link).skip(1);
    (
        row.what,
        refusal,
        left,
        staged,
        behind.collect(),
        untaken != (None, None, None),
    )
}

/// Runs each of `rows` and holds what [`ran`] returns of it to what the row states.
fn held_to_their_rows(rows: &[Row<'_>]) {
    let seen: Vec<_> = rows.iter().map(ran).collect();
    let expected: Vec<_> = rows
        .iter()
        .map(|row| {
            let refusal = row.refusal.map(|(kind, cause, _)| (kind, cause, true));
            (
                row.what,
                refusal,
                row.left,
                row.staged,
                row.steps.to_vec(),
                false,
            )
        })
        .collect();
    assert_eq!(
        seen, expected,
        "each row: its name; its refusal's kind, its cause and whether its text holds the row's part; what \
         the record's name and the displaced name link; whether an entry stands at the staging name; the \
         steps behind the link; whether a seam was left untaken"
    );
}

/// REPLACES-READ, row by row. The write returns its file only where the entry its exchange took from the
/// record's name is the file its caller read, and it unlinks that file alone. Where another party's file
/// stands at the record's name at the move or at the exchange, the write swaps the two names back and refuses
/// `Displaced`: that file stands at the record's name with its inode and its bytes, and nothing of the write
/// is left. A name that links nothing at the exchange stays absent under the same refusal. A file system or
/// a kernel that refuses the exchange, an entry at the displaced name, and a move or an exchange that fails
/// leave the file read at the record's name and make no rename over it: the steps end at the refused call.
/// A cleanup that fails turns `Displaced` into `DisplacedUncleared` and leaves the written file at the
/// displaced name. A look at the displaced entry that fails swaps the names back. A swap back that fails, and
/// an unlink of the file read that fails, say in their text what the two names link. A record's name that
/// links nothing behind the publication refuses `NotFound` with `Absent`. A second file that takes the
/// record's name between the exchange and the swap back is displaced in its turn: it stands at the displaced
/// name, and the refusal says so. A cleanup that fails behind any
/// other refusal leaves the write's file where it stood and the refusal as it is. No other row leaves an
/// entry
/// at the staging name.
///
/// The second file is displaced in the same way where it takes the record's name between the look at the
/// displaced entry and the swap back.
///
/// An exchange that finds the displaced name empty, the write's own file removed there by another party,
/// returns the exchange's own `NotFound` with no cause of a displaced record: the record's name links the
/// file read and nothing of the write is left. A kernel with no `renameat2` refuses at the move, the first
/// call that needs it, with the file read in place and nothing staged; the row that scripts that answer at
/// the exchange holds the exchange's own refusal behind a move that ran, an order no kernel gives.
///
/// REFUSAL-SYNCED: a write that refuses behind its move opens and syncs the directory once, behind its last
/// rename and unlink, and a write that refuses at its move or ahead of it syncs nothing: each row's steps end
/// so. A look at the displaced entry that fails with `EIO` leaves the file read at the record's name with its
/// inode and its bytes and no entry at the other two names, and returns that `EIO` behind the directory's
/// sync.
#[test]
fn the_exchanging_write_replaces_the_file_read_alone_and_each_refusal_leaves_the_names_its_text_says()
 {
    use RecordStep::{Exchange, Probe, Rename, Unlink};
    let displaced = Some((ErrorKind::NotFound, Some(Unconfirmed::Displaced), ""));
    let uncleared = |errno| {
        let cause = Unconfirmed::DisplacedUncleared(kind(errno));
        Some((ErrorKind::NotFound, Some(cause), ""))
    };
    let failed = |errno, part| Some((kind(errno), None, part));
    let second_exchange = [
        (Exchange, Scripted::Pass),
        (Exchange, Scripted::Errno(libc::EIO)),
    ];
    let flags = "RENAME_NOREPLACE or RENAME_EXCHANGE: the file system refuses the flag (EINVAL)";
    let taken =
        "the displaced name \"record.displaced\" holds an entry, and this write changed nothing";
    let second_entry = "another file than the written one stood at the record's name behind the exchange: it \
                        stands at the displaced name \"record.displaced\", the entry the exchange displaced \
                        stands at the record's name, and the written file stands at neither";
    let row = |what, act, refusal, left, steps| Row {
        what,
        taken: false,
        act,
        then: None,
        outcomes: &[],
        seam: Seam::No,
        refusal,
        left,
        staged: false,
        steps,
    };
    let (replace, remove, vacate) = (Act::Replace, Act::Remove, Act::Vacate);
    let (read, stood, written, nothing) =
        (Links::Read, Links::Stood, Links::Written, Links::Nothing);
    let rows = [
        row(
            "the file read at the record's name",
            None,
            None,
            (written, nothing),
            PUBLISHED,
        ),
        row(
            "another file at the record's name ahead of the move",
            Some((Rename, 0, replace)),
            displaced,
            (stood, nothing),
            SWAPPED_BACK,
        ),
        row(
            "another file at the record's name ahead of the exchange",
            Some((Exchange, 0, replace)),
            displaced,
            (stood, nothing),
            SWAPPED_BACK,
        ),
        row(
            "no entry at the record's name at the exchange",
            Some((Exchange, 0, remove)),
            displaced,
            (nothing, nothing),
            EXCHANGED,
        ),
        Row {
            seam: Seam::Look(libc::EACCES),
            ..row(
                "another file, and the cleanup's look fails",
                Some((Exchange, 0, replace)),
                uncleared(libc::EACCES),
                (stood, written),
                SWAPPED_BACK,
            )
        },
        Row {
            seam: Seam::Unlink(libc::EROFS),
            ..row(
                "another file, and the cleanup's unlink fails",
                Some((Exchange, 0, replace)),
                uncleared(libc::EROFS),
                (stood, written),
                SWAPPED_BACK,
            )
        },
        Row {
            seam: Seam::Unlink(libc::EROFS),
            ..row(
                "no entry at the exchange, and the cleanup's unlink fails",
                Some((Exchange, 0, remove)),
                uncleared(libc::EROFS),
                (nothing, written),
                EXCHANGED,
            )
        },
        Row {
            seam: Seam::Exchange(libc::EINVAL),
            ..row(
                "a file system that refuses the exchange",
                None,
                failed(libc::EINVAL, flags),
                (read, nothing),
                EXCHANGED,
            )
        },
        Row {
            seam: Seam::Exchange(libc::ENOSYS),
            ..row(
                "a kernel with no renameat2 at the exchange, behind a move that ran",
                None,
                failed(libc::ENOSYS, "the kernel has no renameat2 (ENOSYS)"),
                (read, nothing),
                EXCHANGED,
            )
        },
        Row {
            taken: true,
            ..row(
                "an entry at the displaced name",
                None,
                Some((ErrorKind::AlreadyExists, None, taken)),
                (read, Links::Taken),
                MOVED,
            )
        },
        Row {
            outcomes: &[(Rename, Scripted::Errno(libc::EINVAL))],
            ..row(
                "a move the file system refuses",
                None,
                failed(libc::EINVAL, flags),
                (read, nothing),
                MOVED,
            )
        },
        Row {
            outcomes: &[(Rename, Scripted::Errno(libc::EIO))],
            ..row(
                "a move that fails",
                None,
                failed(libc::EIO, "os error 5"),
                (read, nothing),
                MOVED,
            )
        },
        Row {
            outcomes: &[(Exchange, Scripted::Errno(libc::EIO))],
            ..row(
                "an exchange that fails",
                None,
                failed(libc::EIO, "os error 5"),
                (read, nothing),
                EXCHANGED,
            )
        },
        Row {
            outcomes: &[(Exchange, Scripted::Errno(libc::EIO))],
            seam: Seam::Unlink(libc::EROFS),
            ..row(
                "an exchange that fails, and the cleanup's unlink fails",
                None,
                failed(libc::EIO, "os error 5"),
                (read, written),
                EXCHANGED,
            )
        },
        Row {
            taken: true,
            seam: Seam::Unlink(libc::EROFS),
            staged: true,
            ..row(
                "an entry at the displaced name, and the cleanup's unlink fails",
                None,
                Some((ErrorKind::AlreadyExists, None, taken)),
                (read, Links::Taken),
                MOVED,
            )
        },
        Row {
            outcomes: &[(Probe, Scripted::Errno(libc::EIO))],
            ..row(
                "a look at the displaced entry that fails",
                None,
                failed(libc::EIO, "os error 5"),
                (read, nothing),
                SWAPPED_BACK,
            )
        },
        Row {
            outcomes: &second_exchange,
            ..row(
                "a swap back that fails",
                Some((Exchange, 0, replace)),
                failed(
                    libc::EIO,
                    "the swap back of the record's name and the displaced name \"record.displaced\" failed: the \
                     record's name may link the written file, and the entry it displaced may stand at",
                ),
                (written, stood),
                SWAPPED_BACK,
            )
        },
        row(
            "the displaced entry removed ahead of the look",
            Some((Probe, 0, vacate)),
            Some((
                ErrorKind::NotFound,
                None,
                "the swap back of the record's name",
            )),
            (written, nothing),
            SWAPPED_BACK,
        ),
        Row {
            outcomes: &[(Unlink, Scripted::Errno(libc::EROFS))],
            ..row(
                "an unlink of the file read that fails",
                None,
                failed(
                    libc::EROFS,
                    "the record's name links the written file, and the file it replaced stands at the displaced \
                     name \"record.displaced\": its unlink failed",
                ),
                (written, read),
                UNLINKED,
            )
        },
        row(
            "the file read removed ahead of its unlink",
            Some((Unlink, 0, vacate)),
            None,
            (written, nothing),
            PUBLISHED,
        ),
        row(
            "another file at the record's name behind the exchange",
            Some((Probe, 0, replace)),
            Some((ErrorKind::NotFound, None, second_entry)),
            (read, stood),
            SWAPPED_BACK,
        ),
        row(
            "the record's name unlinked ahead of the look",
            Some((Probe, 0, remove)),
            displaced,
            (read, nothing),
            SWAPPED_BACK,
        ),
        row(
            "another file at the record's name ahead of the unlink",
            Some((Unlink, 0, replace)),
            Some((ErrorKind::Other, Some(Unconfirmed::Installed), "")),
            (stood, nothing),
            PUBLISHED,
        ),
        Row {
            then: Some((Probe, 0, Act::Supplant)),
            ..row(
                "a second file at the record's name behind the exchange",
                Some((Exchange, 0, replace)),
                Some((ErrorKind::NotFound, None, second_entry)),
                (stood, Links::Second),
                SWAPPED_BACK,
            )
        },
        Row {
            outcomes: &[(Probe, Scripted::Errno(libc::EIO))],
            then: Some((Probe, 0, Act::Supplant)),
            ..row(
                "a look that fails, and a second file at the record's name",
                None,
                Some((ErrorKind::NotFound, None, second_entry)),
                (read, Links::Second),
                SWAPPED_BACK,
            )
        },
        row(
            "the record's name unlinked behind the exchange",
            Some((Unlink, 0, remove)),
            Some((
                ErrorKind::NotFound,
                Some(Unconfirmed::Absent),
                "the record's name links no entry behind the write's publication",
            )),
            (nothing, nothing),
            PUBLISHED,
        ),
        Row {
            then: Some((Exchange, 1, Act::Supplant)),
            ..row(
                "a second file at the record's name ahead of the swap back",
                Some((Exchange, 0, replace)),
                Some((ErrorKind::NotFound, None, second_entry)),
                (stood, Links::Second),
                SWAPPED_BACK,
            )
        },
        row(
            "the write's own file removed from the displaced name ahead of the exchange",
            Some((Exchange, 0, vacate)),
            Some((ErrorKind::NotFound, None, "os error 2")),
            (read, nothing),
            EXCHANGED,
        ),
        Row {
            outcomes: &[(Rename, Scripted::Errno(libc::ENOSYS))],
            ..row(
                "a kernel with no renameat2 at the move",
                None,
                failed(libc::ENOSYS, "the kernel has no renameat2 (ENOSYS)"),
                (read, nothing),
                MOVED,
            )
        },
    ];
    held_to_their_rows(&rows);
}

#[test]
fn a_file_another_party_renames_over_the_displaced_entry_is_exchanged_swapped_back_or_unlinked_by_its_step()
 {
    use RecordStep::{Exchange, Probe, Unlink};
    let row = |what, at, refusal, left, steps| Row {
        what,
        taken: false,
        act: Some((at, 0, Act::Displace)),
        then: None,
        outcomes: &[],
        seam: Seam::No,
        refusal,
        left,
        staged: false,
        steps,
    };
    let (stood, written, nothing) = (Links::Stood, Links::Written, Links::Nothing);
    let rows = [
        row(
            "over the write's file, ahead of the exchange",
            Exchange,
            Some((
                ErrorKind::NotFound,
                None,
                "another file than the written one stood at the record's name behind the exchange",
            )),
            (Links::Read, stood),
            SWAPPED_BACK,
        ),
        row(
            "over the file read, ahead of the look",
            Probe,
            Some((ErrorKind::NotFound, Some(Unconfirmed::Displaced), "")),
            (stood, nothing),
            SWAPPED_BACK,
        ),
        row(
            "over the file read, ahead of its unlink",
            Unlink,
            None,
            (written, nothing),
            PUBLISHED,
        ),
    ];
    held_to_their_rows(&rows);
}

/// REFUSAL-SYNCED, where the directory's open or its sync fails behind the refusal. The write returns one error
/// of that failure's kind whose text opens with the sync, says that the directory's entries are not confirmed
/// on the device, and holds both causes, the refusal's and the failure's. It carries no cause of a displaced
/// record, under its text or at its top: a caller that answers `Displaced` as another file at the record's
/// name reads none where what the device holds of the directory is unknown. The names link what the refusal
/// left them, and the write opens the directory once and syncs it once at the most, with no second attempt.
/// The first case's refusal is `Displaced`, kind `NotFound`, behind another party's file at the record's name,
/// and its sync fails; the second's is the `EIO` of the look at the displaced entry, and the directory's open
/// fails, so no sync follows. A write that made no sync behind its refusal returns the refusal alone, with
/// the refusal's kind.
#[test]
fn a_directory_sync_that_fails_behind_a_refusal_returns_both_causes_and_no_cause_of_a_displaced_record()
 {
    use super::record_step::{SCRIPT, Script};
    use RecordStep::{DirectoryOpen, DirectorySync, Exchange, Probe};
    let displaced = Unconfirmed::Displaced.to_string();
    let cases = [
        (
            "another file at the record's name, and the sync fails",
            true,
            vec![(DirectorySync, Scripted::Errno(libc::ENOSPC))],
            (libc::ENOSPC, displaced.as_str(), "os error 28"),
            STOOD,
            (1, 1),
        ),
        (
            "a look that fails, and the directory's open fails",
            false,
            vec![
                (Probe, Scripted::Errno(libc::EIO)),
                (DirectoryOpen, Scripted::Errno(libc::EMFILE)),
            ],
            (libc::EMFILE, "os error 5", "os error 24"),
            READ,
            (1, 0),
        ),
    ];
    for (case, replace, outcomes, (errno, refusal, failure), left, synced) in cases {
        let dir = scratch("unsynced");
        let [record, other] = ["record", "other"].map(|name| dir.join(name));
        fs::write(&record, READ).unwrap();
        fs::write(&other, STOOD).unwrap();
        let read = fs::File::open(&record).unwrap();
        let stood = [&record, &other].map(|path| inode(path));
        let (from, at) = (other.clone(), record.clone());
        let mut replaced = !replace;
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == Exchange && !replaced {
                    fs::rename(&from, &at).unwrap();
                    replaced = true;
                }
            }),
        }));
        let written = HeldDirectory::containing(&record).and_then(|(directory, name)| {
            Mappings::write_kept_over(&directory, name, WRITTEN, &read, None)
        });
        let script = SCRIPT.take().unwrap();
        let error = written.map(drop).unwrap_err();
        let text = error.to_string();
        let causes = (
            error.kind(),
            Unconfirmed::of(&error),
            Unconfirmed::under(&error),
        );
        assert_eq!(
            causes,
            (kind(errno), None, None),
            "{case}: the error's kind and its causes of a record write, in {text}"
        );
        let named = [
            text.starts_with(UNSYNCED),
            text.contains("not confirmed on the device"),
            text.contains(refusal),
            text.contains(failure),
        ];
        assert_eq!(
            named, [true; 4],
            "{case}: the text opens with the sync, says what is unconfirmed and holds both causes: {text}"
        );
        let count = |at| {
            let reached = script.reached.iter();
            reached.filter(|(step, _)| *step == at).count()
        };
        assert_eq!(
            (count(DirectoryOpen), count(DirectorySync)),
            synced,
            "{case}: the directory's opens and syncs"
        );
        let names: Vec<_> = tree(&dir).into_iter().map(|(path, ..)| path).collect();
        let kept = match replace {
            true => (vec![PathBuf::from("record")], stood[1]),
            false => (
                vec![PathBuf::from("other"), PathBuf::from("record")],
                stood[0],
            ),
        };
        let found = (names, inode(&record), fs::read(&record).unwrap());
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            found,
            (kept.0, kept.1, left.to_vec()),
            "{case}: the directory's entries, and the inode and the bytes at the record's name"
        );
        assert!(
            script.outcomes.is_empty(),
            "{case}: the write reached each scripted step: {:?}",
            script.outcomes
        );
    }
}

/// The exchange is confined to the write with a file read. Each other form of the record write, the
/// replacing ones over a standing record and the create-only ones at an absent name, publishes its bytes
/// through the steps it took, with one rename and no exchange, look or unlink behind it, and leaves a scripted
/// refusal of the next exchange untaken. The write with a file read takes that refusal.
#[test]
fn a_write_with_no_file_read_reaches_no_exchange_and_takes_the_steps_it_took() {
    use RecordStep::{Create, DirectoryOpen, DirectorySync, FileSync, Link, Rename, Write};
    use std::ffi::OsStr;
    type Form = fn(&Path) -> std::io::Result<()>;
    let forms: [(&str, bool, Form); 6] = [
        ("write_kept", true, |record| {
            Mappings::write_kept(record, WRITTEN).map(drop)
        }),
        ("write_private", true, |record| {
            Mappings::write_private(record, WRITTEN).map(drop)
        }),
        ("write_bytes_in", true, |record| {
            let held = HeldDirectory::open(record.parent().unwrap())?;
            Mappings::write_bytes_in(&held, OsStr::new("record"), WRITTEN)
        }),
        ("write_private_in", true, |record| {
            let held = HeldDirectory::open(record.parent().unwrap())?;
            Mappings::write_private_in(&held, OsStr::new("record"), WRITTEN)
        }),
        ("create_bytes", false, |record| {
            Mappings::create_bytes(record, WRITTEN)
        }),
        ("create_bytes_in", false, |record| {
            let held = HeldDirectory::open(record.parent().unwrap())?;
            Mappings::create_bytes_in(&held, OsStr::new("record"), WRITTEN)
        }),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (form, standing, write) in forms {
        let dir = scratch("confined");
        let record = dir.join("record");
        if standing {
            fs::write(&record, STOOD).unwrap();
        }
        EXCHANGE_ERRNO.set(Some(libc::EINVAL));
        let (written, reached) = scripted_run(&[], |_| {}, || write(&record));
        let untaken = EXCHANGE_ERRNO.take();
        let steps: Vec<_> = reached.iter().map(|(step, _)| *step).collect();
        let left = fs::read(&record).ok();
        let entries = fs::read_dir(&dir).unwrap().count();
        fs::remove_dir_all(dir).unwrap();
        let written = written.map_err(|error| error.kind());
        seen.push((form, written, steps, untaken, left, entries));
        let steps = vec![
            Create,
            Write,
            FileSync,
            Link,
            Rename,
            DirectoryOpen,
            DirectorySync,
        ];
        let untaken = Some(libc::EINVAL);
        expected.push((form, Ok(()), steps, untaken, Some(WRITTEN.to_vec()), 1));
    }
    assert_eq!(
        seen, expected,
        "(the form, the write, its steps, the exchange's seam, the record's bytes, the directory's entries)"
    );

    let dir = scratch("confined");
    let record = dir.join("record");
    fs::write(&record, READ).unwrap();
    let read = fs::File::open(&record).unwrap();
    EXCHANGE_ERRNO.set(Some(libc::EINVAL));
    let refused = HeldDirectory::containing(&record).and_then(|(directory, name)| {
        Mappings::write_kept_over(&directory, name, WRITTEN, &read, None)
    });
    let untaken = EXCHANGE_ERRNO.take();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        refused.map(drop).map_err(|error| error.kind()),
        Err(kind(libc::EINVAL))
    );
    assert_eq!(untaken, None, "the write with a file read took the seam");
}

/// The refusal at a taken displaced name is the one instruction the operator reads, and the move of the entry
/// is what clears the refusal. Its text puts the record's check ahead of that move: the entry is moved aside
/// only once the record is shown to hold what its owner last wrote; where that is not shown, both stay and no
/// owner is started; and the moved entry is kept. A text that tells the move first lets a record another
/// party wrote stand as the file the next write replaces.
#[test]
fn the_refusal_at_a_taken_displaced_name_puts_the_record_s_check_ahead_of_the_entry_s_move() {
    let dir = scratch("taken-order");
    let record = dir.join("record");
    fs::write(&record, READ).unwrap();
    fs::write(dir.join("record.displaced"), TAKEN).unwrap();
    let read = fs::File::open(&record).unwrap();
    let refused = HeldDirectory::containing(&record).and_then(|(directory, name)| {
        Mappings::write_kept_over(&directory, name, WRITTEN, &read, None)
    });
    fs::remove_dir_all(dir).unwrap();
    let text = refused.map(drop).unwrap_err().to_string();
    let order = [
        "compare it with the record, and move it aside,",
        "only once the record is shown to hold what its owner last wrote;",
        "where that is not shown, leave both as they stand and start no owner over the directory.",
        "Keep the moved entry, and remove it only where its own origin shows that nothing else needs it",
    ];
    let places = order.map(|part| text.find(part));
    assert!(
        places.iter().all(Option::is_some) && places.is_sorted(),
        "the instruction's parts in their order: {places:?} in {text}"
    );
}

/// What `dir` holds, entry by entry in the order of their paths: the path below `dir`, the inode, and for a
/// regular file its bytes.
fn tree(dir: &Path) -> Vec<(PathBuf, u64, Option<Vec<u8>>)> {
    let mut entries = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let bytes = meta.is_file().then(|| fs::read(&path).unwrap());
            if meta.is_dir() {
                pending.push(path.clone());
            }
            let below = path.strip_prefix(dir).unwrap().to_path_buf();
            entries.push((below, meta.ino(), bytes));
        }
    }
    entries.sort();
    entries
}

/// REPLACES-READ names the file its caller read, and a write of the exchanging form removes that file by an
/// unlink, which takes no directory. The write compares the entry at the record's name with the file read by
/// device and inode, which a directory's descriptor passes as a file's does. So each of the two forms that
/// take a file read, the write of a conversion and the renewal that links its copy at the name it is given,
/// looks at the descriptor itself ahead of its staging file and refuses one that is no regular file with
/// `InvalidInput`: it reaches no step, and the directory holds what it held, entry by entry, with neither a
/// staging nor a displaced entry. A write that went on would exchange its file with the directory and then
/// fail to unlink it, with the written file at the record's name and the directory at the other name. The
/// control hands each form the regular file at the record's name, and each publishes.
#[test]
fn a_file_read_that_is_no_regular_file_is_refused_ahead_of_the_staging_file_and_the_directory_stands()
 {
    use super::mappings::{DISPLACED_SUFFIX, STAGING_SUFFIX};
    use std::ffi::OsStr;
    type Form = fn(&HeldDirectory, &OsStr, &fs::File) -> std::io::Result<fs::File>;
    let forms: [(&str, Form); 3] = [
        ("write_kept_over", |directory, name, read| {
            Mappings::write_kept_over(directory, name, WRITTEN, read, None)
        }),
        ("renewed_in at the staging name", |directory, name, read| {
            Mappings::renewed_in(directory, (name, STAGING_SUFFIX), WRITTEN, read, None)
        }),
        (
            "renewed_in at the displaced name",
            |directory, name, read| {
                Mappings::renewed_in(directory, (name, DISPLACED_SUFFIX), WRITTEN, read, None)
            },
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (form, write) in forms {
        for regular in [false, true] {
            let dir = scratch("read-kind");
            let record = dir.join("record");
            match regular {
                true => fs::write(&record, READ).unwrap(),
                false => {
                    fs::create_dir(&record).unwrap();
                    fs::write(record.join("inside"), STOOD).unwrap();
                }
            }
            let read = fs::File::open(&record).unwrap();
            let before = tree(&dir);
            let (written, reached) = scripted_run(
                &[],
                |_| {},
                || {
                    let (directory, name) = HeldDirectory::containing(&record)?;
                    write(&directory, name, &read)
                },
            );
            let after = tree(&dir);
            fs::remove_dir_all(dir).unwrap();
            let written = written.map(drop).map_err(|error| error.kind());
            seen.push((form, regular, written, reached.is_empty(), after == before));
            expected.push(match regular {
                false => (form, regular, Err(ErrorKind::InvalidInput), true, true),
                true => (form, regular, Ok(()), false, false),
            });
            if regular {
                let published: Vec<_> = after
                    .iter()
                    .map(|(path, _, bytes)| (path.as_path(), bytes.as_deref()))
                    .collect();
                assert_eq!(
                    published,
                    [(Path::new("record"), Some(WRITTEN))],
                    "{form}: the control's directory holds the written record alone"
                );
            }
        }
    }
    assert_eq!(
        seen, expected,
        "(the form, whether the file read is a regular file, the write, whether it reached no step, whether \
         the directory holds what it held)"
    );
}
