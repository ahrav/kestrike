//! The record write that asks the allocator for nothing ([`Mappings::write_bytes_unowned`]): the steps it reaches and the entry it leaves beside the held directory's write, what a refused step leaves at the record's name and at the staging name, and the names it refuses ahead of every step.
//!
//! The calling thread's allocation calls are counted around a write whose every step answers, around each write that a scripted step refuses and the write behind it, around the write into a directory that is gone, and around the write that meets a staging name another file took ahead of it. The script of record steps that such a case installs has its room made ahead of the count, so the count is the write's own. No count stands around a name the write refuses, around the longest name it takes, or around the write whose staging name another file takes behind its link.

use std::fs;

use super::super::held_directory::HeldDirectory;
use super::super::record_step::{Reached, RecordStep, SCRIPT, Script, Scripted};
use super::{LINKED, Mappings};

/// A scratch directory of one case's own, of mode 0700, under the cases' base.
fn scratch(name: &str) -> std::path::PathBuf {
    crate::scratch::own_dir(
        &super::super::fixture::temp_base(),
        &format!("unowned-{name}"),
        0o700,
    )
}

/// The steps a record write of the replacing form reaches, in its order, written out: the create of the unnamed file, its write and its sync, the link at the staging name, the rename onto the record's name, and the open and the sync of the directory.
const REPLACING_STEPS: [RecordStep; 7] = {
    use RecordStep::{Create, DirectoryOpen, DirectorySync, FileSync, Link, Rename, Write};
    [
        Create,
        Write,
        FileSync,
        Link,
        Rename,
        DirectoryOpen,
        DirectorySync,
    ]
};

/// Scripts `outcomes` for the record steps of this thread, with room made here for every step a case reaches: a write that is counted or refused under the script then grows no list of the script's.
fn scripted_with_room(outcomes: Vec<(RecordStep, Scripted)>) {
    SCRIPT.set(Some(Script {
        outcomes,
        reached: Vec::with_capacity(64),
        observe: Box::new(|_| {}),
    }));
}

/// The steps this thread's script reached, with the outcome each took, and no script behind it.
fn steps_reached() -> Reached {
    SCRIPT.take().expect("the case's script").reached
}

/// What `dir` holds: each entry's name, bytes, mode and count of names, in the order of the names.
fn entries(dir: &std::path::Path) -> Vec<(String, Vec<u8>, u32, u64)> {
    use std::os::unix::fs::MetadataExt;
    let listed = fs::read_dir(dir).unwrap();
    let mut entries: Vec<_> = listed
        .map(|entry| {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            let name = entry.file_name().into_string().unwrap();
            let bytes = fs::read(entry.path()).unwrap();
            (name, bytes, meta.mode() & 0o7777, meta.nlink())
        })
        .collect();
    entries.sort();
    entries
}

/// One entry named `record` that holds `bytes` at mode 0600 under its one name: what a record write leaves.
fn one_record(bytes: &[u8]) -> Vec<(String, Vec<u8>, u32, u64)> {
    vec![("record".to_owned(), bytes.to_vec(), 0o600, 1)]
}

/// The record write that asks the allocator for nothing takes the steps of the held directory's write, in their order, and leaves what that write leaves: the record's name links one file of the written bytes at mode 0600, over a record that stood as over none, and no staging entry stays. From its call to its return the thread's count of allocation calls does not move. A write that takes a part of its bytes goes on with the rest. The held directory's write is the control of both readings: it reaches the same steps and leaves the same entry, and it asks the allocator.
///
/// The case rejects a writer that copies the record's name into a staging name, that opens an entry through a copied name or that boxes a step's answer: each moves the count. It rejects a writer that leaves a step out or takes them in another order, and one that leaves its staging entry beside the record.
#[test]
fn the_unowned_write_takes_the_held_write_s_steps_and_leaves_its_record_with_nothing_asked_of_the_allocator()
 {
    use crate::instrument::allocations;
    use std::ffi::OsStr;
    let steps = |reached: &Reached| {
        let steps = reached.iter().map(|(step, _)| *step);
        steps.collect::<Vec<_>>()
    };
    let dir = scratch("steps");
    let directory = HeldDirectory::open(&dir).unwrap();
    let name = OsStr::new("record");

    // Over no record.
    scripted_with_room(Vec::new());
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the first record");
    let calls = allocations() - calls;
    assert!(written, "the write over no record");
    assert_eq!(calls, 0, "the allocation calls of the write over no record");
    assert_eq!(steps(&steps_reached()), REPLACING_STEPS, "over no record");
    assert_eq!(entries(&dir), one_record(b"the first record"));

    // Over a record that stands, with a write that takes five bytes first.
    scripted_with_room(vec![(RecordStep::Write, Scripted::Short(5))]);
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the second record");
    let calls = allocations() - calls;
    assert!(written, "the write over a record");
    assert_eq!(calls, 0, "the allocation calls of the write over a record");
    let mut twice = REPLACING_STEPS.to_vec();
    twice.insert(1, RecordStep::Write);
    assert_eq!(steps(&steps_reached()), twice, "a write in two parts");
    assert_eq!(entries(&dir), one_record(b"the second record"));

    // The control: the held directory's write.
    scripted_with_room(Vec::new());
    let calls = allocations();
    Mappings::write_bytes_in(&directory, name, b"the third record").unwrap();
    let calls = allocations() - calls;
    assert_eq!(
        steps(&steps_reached()),
        REPLACING_STEPS,
        "the held write's steps"
    );
    assert_eq!(entries(&dir), one_record(b"the third record"));
    assert_ne!(calls, 0, "the control: the held write asks the allocator");
    fs::remove_dir_all(dir).unwrap();
}

/// The refusals of the record write that asks the allocator for nothing, a step at a time: a full file system at the staging file's create and at the write, the file size limit at the write, a failed sync of the file, a failed link, a failed rename, and a failed open and a failed sync of the directory. Each is run over no record and over a record that stands. Each answers `false` with the thread's count of allocation calls unmoved, reaches no step behind the one that refused, and leaves a whole record or none: ahead of the rename the record's name links what it linked, the earlier record or nothing, and nothing is staged; behind the rename it links the written record. The write that follows each refusal, with nothing scripted, publishes its record and asks for nothing either. A directory that is gone takes no name: the write refuses at its create or, where the file system still gives a removed directory an unnamed file, at its link, the first step that names an entry.
///
/// The case rejects a refusal that forms a text or boxes its cause, which moves the count; a write that goes on behind a refused step; one that leaves its staging entry behind a refused rename; and one that answers for a record whose directory did not sync.
#[test]
fn each_refused_step_of_the_unowned_write_leaves_a_whole_record_or_none_and_asks_the_allocator_for_nothing()
 {
    use crate::instrument::allocations;
    use RecordStep::{Create, DirectoryOpen, DirectorySync, FileSync, Link, Rename, Write};
    use std::ffi::OsStr;
    let name = OsStr::new("record");
    let rows = [
        (
            "a full file system at the staging file's create",
            (Create, libc::ENOSPC),
            false,
        ),
        (
            "a full file system at the write",
            (Write, libc::ENOSPC),
            false,
        ),
        (
            "the file size limit at the write",
            (Write, libc::EFBIG),
            false,
        ),
        ("a failed sync of the file", (FileSync, libc::EIO), false),
        ("a failed link", (Link, libc::EIO), false),
        ("a failed rename", (Rename, libc::EIO), false),
        (
            "a failed open of the directory",
            (DirectoryOpen, libc::EMFILE),
            true,
        ),
        (
            "a failed sync of the directory",
            (DirectorySync, libc::EIO),
            true,
        ),
    ];
    for earlier in [false, true] {
        for (what, (step, errno), installed) in rows {
            let what = format!("{what}, over a record: {earlier}");
            let dir = scratch("refused");
            let directory = HeldDirectory::open(&dir).unwrap();
            if earlier {
                Mappings::write_bytes_in(&directory, name, b"the earlier record").unwrap();
            }
            scripted_with_room(vec![(step, Scripted::Errno(errno))]);
            let calls = allocations();
            let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
            let calls = allocations() - calls;
            let reached = steps_reached();
            assert!(!written, "{what}: the write's answer");
            assert_eq!(calls, 0, "{what}: the refusal's allocation calls");
            assert_eq!(
                reached.last(),
                Some(&(step, Some(Scripted::Errno(errno)))),
                "{what}: no step behind the one that refused"
            );
            let stands = match (installed, earlier) {
                (true, _) => one_record(b"the written record"),
                (false, true) => one_record(b"the earlier record"),
                (false, false) => Vec::new(),
            };
            assert_eq!(entries(&dir), stands, "{what}: a whole record or none");

            scripted_with_room(Vec::new());
            let calls = allocations();
            let written = Mappings::write_bytes_unowned(&directory, name, b"the next record");
            let calls = allocations() - calls;
            assert_eq!(steps_reached().len(), REPLACING_STEPS.len(), "{what}");
            assert!(written, "{what}: the write behind the refusal");
            assert_eq!(calls, 0, "{what}: the next write's allocation calls");
            assert_eq!(entries(&dir), one_record(b"the next record"), "{what}");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    let dir = scratch("gone");
    let directory = HeldDirectory::open(&dir).unwrap();
    fs::remove_dir(&dir).unwrap();
    scripted_with_room(Vec::new());
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
    let calls = allocations() - calls;
    assert!(!written, "a directory that is gone");
    assert_eq!(calls, 0, "a directory that is gone: allocation calls");
    // A removed directory takes no name. Where its file system still gives it an unnamed file, the write goes on to its link, which is the first step that names an entry.
    let named = steps_reached().into_iter().skip(3).map(|(step, _)| step);
    let named: Vec<_> = named.collect();
    assert!(
        named == [Link] || named.is_empty(),
        "a directory that is gone: no step behind the link: {named:?}"
    );
}

/// A staging name that another file holds refuses the record write that asks the allocator for nothing, and that file and the record stay as they stood: a file that stood at the staging name ahead of the write, which refuses the link, and a file that took the name between the write's link and its look at the name, which the look finds. A refused link asks the allocator for nothing.
///
/// The case rejects a write that renames whatever the staging name links onto the record's name, a cleanup that unlinks a staging entry which is not the write's own, and a refused link that forms the text of its cause.
#[test]
fn the_unowned_write_refuses_a_staging_name_another_file_holds_and_leaves_that_file_and_the_record()
{
    use crate::instrument::allocations;
    use std::ffi::OsStr;
    let name = OsStr::new("record");
    let held = |dir: &std::path::Path| {
        let entries = entries(dir).into_iter();
        entries
            .map(|(name, bytes, _, _)| (name, String::from_utf8(bytes).unwrap()))
            .collect::<Vec<_>>()
    };
    let both = [
        ("record".to_owned(), "the earlier record".to_owned()),
        ("record.tmp".to_owned(), "another file".to_owned()),
    ];
    let dir = scratch("staging");
    let directory = HeldDirectory::open(&dir).unwrap();
    Mappings::write_bytes_in(&directory, name, b"the earlier record").unwrap();
    let staging = dir.join("record.tmp");

    fs::write(&staging, "another file").unwrap();
    let calls = allocations();
    let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
    let calls = allocations() - calls;
    assert!(!written, "a staging name that is taken ahead of the write");
    assert_eq!(calls, 0, "the refused link's allocation calls");
    assert_eq!(held(&dir), both, "ahead of the write");

    fs::remove_file(&staging).unwrap();
    let taken = staging.clone();
    LINKED.set(Some(Box::new(move || {
        fs::remove_file(&taken).unwrap();
        fs::write(&taken, "another file").unwrap();
    })));
    let written = Mappings::write_bytes_unowned(&directory, name, b"the written record");
    assert!(!written, "a staging name that is taken behind the link");
    assert_eq!(held(&dir), both, "behind the link");
    fs::remove_dir_all(dir).unwrap();
}

/// The record write that asks the allocator for nothing refuses a name ahead of every step where the name is reserved for a staging entry or a displaced one, in any ASCII case, where it is no entry's name, and where its staging name passes the 255 bytes a name holds. The directory stays empty behind each. A name of 251 bytes, whose staging name holds 255, is written.
///
/// The case rejects a write that stages a file under a record's staging name, one that cuts a long name to its room, and one that reaches its create ahead of the check of its name.
#[test]
fn the_unowned_write_refuses_a_reserved_or_unusable_name_ahead_of_every_step() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("names");
    let directory = HeldDirectory::open(&dir).unwrap();
    let long = "r".repeat(252);
    let names: [&[u8]; 9] = [
        b"record.tmp",
        b"record.TMP",
        b"record.displaced",
        b"",
        b".",
        b"..",
        b"a/b",
        b"a\0b",
        long.as_bytes(),
    ];
    for name in names {
        scripted_with_room(Vec::new());
        let written = Mappings::write_bytes_unowned(&directory, OsStr::from_bytes(name), b"w");
        let shown = String::from_utf8_lossy(name);
        assert!(!written, "{shown:?}: the write's answer");
        assert_eq!(steps_reached(), [], "{shown:?}: no step is reached");
        assert_eq!(entries(&dir), [], "{shown:?}: the directory");
    }
    let fits = "r".repeat(251);
    let written = Mappings::write_bytes_unowned(&directory, OsStr::new(&fits), b"written");
    assert!(written, "a name whose staging name holds 255 bytes");
    assert_eq!(entries(&dir), [(fits, b"written".to_vec(), 0o600, 1)]);
    fs::remove_dir_all(dir).unwrap();
}
