//! Tests of the watermark file log's in-place raises against a rename over its path.

use super::watermark::Watermark;
use super::{FileLog, Key, Version, WatermarkLog};
use crate::bind::fixture::temp_base;
use crate::net::ownership::Shard;
/// A record keeps the handle of the file it wrote for in-place raises, so a raise writes that file whatever file
/// the path names afterwards, and refuses `NotFound` once the path names another: a later load of the path reads
/// none of the raise. Here another writer renames its file over the path during the record, at the record's
/// directory open, after the record's own rename. That record refuses `NotFound` at its look behind the
/// directory's sync, and the log, which then knows its name lost, refuses the raise behind it and replaces
/// nothing. The sibling renames after the record returns. Each raise refuses
/// `NotFound` with the other file intact; the control renames nothing, and the raise is loaded.
#[test]
fn a_rename_over_the_path_during_the_record_keeps_the_raise_out_of_the_other_file() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-reopen", 0o700);
    let (path, other) = (directory.join("mark"), directory.join("other"));
    let ours_key = Key::Page(Shard::new(1).unwrap(), 0);
    let theirs_key = Key::Page(Shard::new(2).unwrap(), 0);
    let marked = |key, version| {
        let mut mark = Watermark::default();
        assert_eq!(
            mark.observe(key, (Version::new(version).unwrap(), (7, 0))),
            Ok(true)
        );
        mark
    };
    let (ours, theirs) = (marked(ours_key, 1), marked(theirs_key, 5));
    let raised = marked(ours_key, 2);
    let load = || {
        FileLog::new(path.clone())
            .unwrap()
            .load()
            .map_err(|error| error.kind())
    };
    let mut seen = Vec::new();
    for case in ["during record", "after record", "control"] {
        std::fs::remove_file(&path).ok();
        FileLog::new(other.clone())
            .unwrap()
            .record(&theirs)
            .unwrap();
        let renamed = Rc::new(Cell::new(false));
        let (flag, from, to) = (Rc::clone(&renamed), other.clone(), path.clone());
        let during = case == "during record";
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if during && step == RecordStep::DirectoryOpen && !flag.get() {
                    std::fs::rename(&from, &to).unwrap();
                    flag.set(true);
                }
            }),
        }));
        let mut log = FileLog::new(path.clone()).unwrap();
        let recorded = log.record(&ours).map_err(|error| error.kind());
        SCRIPT.set(None);
        let refused = match during {
            true => Err(std::io::ErrorKind::NotFound),
            false => Ok(()),
        };
        assert_eq!(recorded, refused, "{case}: the record");
        assert_eq!(
            renamed.get(),
            during,
            "{case}: the rename point was reached"
        );
        if case == "after record" {
            std::fs::rename(&other, &path).unwrap();
        }
        let raise = log
            .raise(&raised, &[ours_key])
            .map_err(|error| error.kind());
        seen.push((case, raise, load()));
        std::fs::remove_file(&other).ok();
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen,
        [
            (
                "during record",
                Err(std::io::ErrorKind::NotFound),
                Ok(theirs.clone())
            ),
            (
                "after record",
                Err(std::io::ErrorKind::NotFound),
                Ok(theirs)
            ),
            ("control", Ok(()), Ok(raised)),
        ],
        "each case: the raise and a later load of the path"
    );
}

/// A whole record and a seed return success, and keep the file they wrote for in-place raises, only where, at
/// the look behind the directory's sync, the log's name links that file and the file has its table's length: a
/// file the name does not link holds marks that no load of the name reads, and a load refuses a file cut short.
/// Each row changes the log's file or its name once, behind the writer's own look at the name: at the write's
/// directory open, or at the step of the directory's sync, which the script reaches behind the directory's open
/// and ahead of the sync's call. A look made ahead of that step reads the written file at the name and refuses
/// nothing. The script has no step behind the sync's return, so no row tells a look made inside that step from
/// one made behind it.
///
/// Five rows take the name from the written file ahead of the look, and the write refuses `NotFound`. Another
/// log's file is renamed over the name, at the directory's open and at the step of its sync. The name is
/// unlinked. The written file is renamed aside, which leaves it one link. And the written file is renamed
/// aside while another log's file of the same bytes is renamed over the name: a look that took an entry at the
/// name and a link of the written file for the written file would pass that row. The path then holds the other
/// log's file, by inode and bytes, or names nothing. The log knows its name lost, so the raise behind the
/// refusal answers `NotFound` and replaces nothing: the path loads what it loaded ahead of the raise and links
/// the file it linked.
///
/// Two rows act behind the look's pin of the name (`bind::PINNED`, armed at the step of the directory's sync).
/// The name unlinked there leaves the pinned file no link, and the write refuses `NotFound`. The written file
/// renamed aside there, with the other log's file of the same bytes renamed over the name, passes: the look
/// compares the pinned entry with the written file, reads that file's count of links and reads the name no
/// second time. That write returns over a name that links the other file, and the raise, which fits in place,
/// refuses `NotFound` at its own look.
///
/// Two rows leave the name as it is and refuse for a reason that is no lost name, so the raise behind each
/// records whole: the path then links another file than the one the case held open across the raise, and
/// loads the raise. One cuts the written file by one byte: the write refuses `InvalidData`, and a load of the
/// path ahead of the raise refuses the cut file. One fails the look's read of the entry's mount, as where the
/// kernel turns that read down for memory: the write refuses `InvalidData` that carries `Misplaced::Unread`
/// over `ENOMEM`, the look's own error as it is, and the path loads the written marks ahead of the raise.
///
/// The control changes nothing: its write returns, the path loads the written marks, and its raise fits in
/// place, so the path links the same file behind it. The case holds the path's file open across each raise,
/// which keeps a new file from its inode number.
#[test]
fn a_record_and_a_seed_refuse_a_file_that_lost_the_log_s_name_ahead_of_the_directory_s_sync_and_keep_no_open_file()
 {
    use std::cell::{Cell, RefCell};
    use std::fs::File;
    use std::io::ErrorKind::{InvalidData, NotFound};
    use std::os::unix::fs::MetadataExt;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};
    use crate::bind::{Misplaced, PINNED, UNREAD};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-lost-name", 0o700);
    let [path, other, aside] = ["mark", "other", "aside"].map(|name| directory.join(name));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let theirs = marked(Key::Page(Shard::new(2).unwrap(), 0), 5);
    let (first, raised) = (marked(key, 1), marked(key, 2));
    let (open, sync) = (RecordStep::DirectoryOpen, RecordStep::DirectorySync);
    // Each change, the step it is made at, and whether the other log's file holds the bytes of the write.
    let changes = [
        ("renamed over", open, false),
        ("unlinked", open, false),
        ("renamed aside", open, false),
        ("renamed aside and replaced", open, true),
        ("cut by one byte", open, false),
        ("renamed over at the sync", sync, false),
        ("placement unread at the sync", sync, false),
        ("unlinked behind the look's pin", sync, false),
        (
            "renamed aside and replaced behind the look's pin",
            sync,
            true,
        ),
        ("control", open, false),
    ];
    let mut seen = Vec::new();
    for (write, writes) in [("record", first.clone()), ("seed", Watermark::default())] {
        for (change, at, equal) in changes {
            for name in [&path, &aside] {
                std::fs::remove_file(name).ok();
            }
            let their = if equal { &writes } else { &theirs };
            FileLog::new(other.clone()).unwrap().record(their).unwrap();
            let held = (
                std::fs::metadata(&other).unwrap().ino(),
                std::fs::read(&other).unwrap(),
            );
            let (changed, own) = (Rc::new(Cell::new(false)), Rc::new(RefCell::new(None)));
            let (flag, moved) = (Rc::clone(&changed), Rc::clone(&own));
            let (name, from, to) = (path.clone(), other.clone(), aside.clone());
            let act: Box<dyn FnOnce()> = match change {
                "renamed over" | "renamed over at the sync" => {
                    Box::new(move || std::fs::rename(&from, &name).unwrap())
                }
                "unlinked" | "unlinked behind the look's pin" => {
                    Box::new(move || std::fs::remove_file(&name).unwrap())
                }
                "renamed aside" => Box::new(move || std::fs::rename(&name, &to).unwrap()),
                "renamed aside and replaced"
                | "renamed aside and replaced behind the look's pin" => Box::new(move || {
                    moved.replace(Some(File::open(&name).unwrap()));
                    std::fs::rename(&name, &to).unwrap();
                    std::fs::rename(&from, &name).unwrap();
                }),
                "cut by one byte" => Box::new(move || {
                    let file = File::options().write(true).open(&name).unwrap();
                    let length = file.metadata().unwrap().len();
                    file.set_len(length - 1).unwrap();
                }),
                "placement unread at the sync" => Box::new(|| UNREAD.set(Some(libc::ENOMEM))),
                _ => Box::new(|| ()),
            };
            let (pinned, mut act) = (change.ends_with("behind the look's pin"), Some(act));
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    let Some(act) = act.take_if(|_| step == at) else {
                        return;
                    };
                    flag.set(true);
                    match pinned {
                        true => PINNED.set(Some(act)),
                        false => act(),
                    }
                }),
            }));
            let mut log = FileLog::new(path.clone()).unwrap();
            let written = match write {
                "record" => log.record(&first),
                _ => log.seed(),
            };
            SCRIPT.set(None);
            // A write that made no look behind the sync leaves the scripted error or act untaken: no later
            // look of the row meets it.
            let met = UNREAD.take().is_none() & PINNED.take().is_none();
            assert!(
                changed.get(),
                "{write}, {change}: the write reached the step of its change"
            );
            let unread = written
                .as_ref()
                .err()
                .and_then(|error| match Misplaced::of(error) {
                    Some(Misplaced::Unread(name, cause)) => {
                        Some((name.clone(), cause.raw_os_error()))
                    }
                    _ => None,
                });
            let named = std::fs::symlink_metadata(&path)
                .map(|meta| (meta.ino(), std::fs::read(&path).unwrap()) == held)
                .map_err(|error| error.kind());
            let moved = own.take().map(|file: File| {
                let (own, linked) = (
                    file.metadata().unwrap(),
                    std::fs::symlink_metadata(&aside).unwrap(),
                );
                (
                    (own.dev(), own.ino()) == (linked.dev(), linked.ino()),
                    own.nlink(),
                    own.ino() != held.0,
                    std::fs::read(&aside).unwrap() == held.1,
                )
            });
            let load = || {
                let loaded = FileLog::new(path.clone()).unwrap().load();
                loaded.map_err(|error| error.kind())
            };
            let (ahead, before) = (load(), File::open(&path).ok());
            let raise = log.raise(&raised, &[key]).map_err(|error| error.kind());
            let same = before.map(|file| {
                let own = file.metadata().unwrap();
                std::fs::symlink_metadata(&path)
                    .is_ok_and(|linked| (own.dev(), own.ino()) == (linked.dev(), linked.ino()))
            });
            let answer = written.map_err(|error| error.kind());
            seen.push((
                write,
                change,
                answer,
                unread,
                met,
                named,
                moved,
                ahead,
                raise,
                same,
                load(),
            ));
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let rows = |write, writes: Watermark| {
        let (theirs, writes) = (|| Ok(theirs.clone()), || Ok(writes.clone()));
        let raised = || Ok(raised.clone());
        let unread = Some((std::ffi::OsString::from("mark"), Some(libc::ENOMEM)));
        let aside = Some((true, 1, true, true));
        [
            (
                "renamed over",
                (Err(NotFound), None, Ok(true), None),
                (theirs(), Err(NotFound), Some(true), theirs()),
            ),
            (
                "unlinked",
                (Err(NotFound), None, Err(NotFound), None),
                (Err(NotFound), Err(NotFound), None, Err(NotFound)),
            ),
            (
                "renamed aside",
                (Err(NotFound), None, Err(NotFound), None),
                (Err(NotFound), Err(NotFound), None, Err(NotFound)),
            ),
            (
                "renamed aside and replaced",
                (Err(NotFound), None, Ok(true), aside),
                (writes(), Err(NotFound), Some(true), writes()),
            ),
            (
                "cut by one byte",
                (Err(InvalidData), None, Ok(false), None),
                (Err(InvalidData), Ok(()), Some(false), raised()),
            ),
            (
                "renamed over at the sync",
                (Err(NotFound), None, Ok(true), None),
                (theirs(), Err(NotFound), Some(true), theirs()),
            ),
            (
                "placement unread at the sync",
                (Err(InvalidData), unread, Ok(false), None),
                (writes(), Ok(()), Some(false), raised()),
            ),
            (
                "unlinked behind the look's pin",
                (Err(NotFound), None, Err(NotFound), None),
                (Err(NotFound), Err(NotFound), None, Err(NotFound)),
            ),
            (
                "renamed aside and replaced behind the look's pin",
                (Ok(()), None, Ok(true), aside),
                (writes(), Err(NotFound), Some(true), writes()),
            ),
            (
                "control",
                (Ok(()), None, Ok(false), None),
                (writes(), Ok(()), Some(true), raised()),
            ),
        ]
        .map(|(change, (answer, unread, named, moved), behind)| {
            let (ahead, raise, same, loaded) = behind;
            (
                write, change, answer, unread, true, named, moved, ahead, raise, same, loaded,
            )
        })
    };
    assert_eq!(
        seen,
        [
            rows("record", first.clone()),
            rows("seed", Watermark::default())
        ]
        .concat(),
        "each row: the write, the change, the write's answer, the name and the errno under a placement's \
         refusal that was not read, whether the look met what the row scripted for it, whether the path holds \
         the other log's file or the error of its lookup, for a written file the row moved aside whether the \
         aside name links it, its count of links, whether it is another file than the other log's and whether \
         it holds that file's bytes, a load of the path ahead of the raise, the raise, whether the path links \
         the file it linked ahead of the raise, and a later load of the path"
    );
}

/// A log that refused a whole write for a lost name replaces nothing at that name by a call that does not say
/// so: each later raise, one that brings no durable mark included, and each later record answers `NotFound`
/// and writes nothing, until a reload or a seed that succeeds. Each row loses the name once, at the directory
/// open of a record, a seed or a reload: another log's file is renamed over it, or it is unlinked. Behind the
/// refused write the case calls a raise, a record and a raise of no key, and the path holds what it held: the
/// other log's file, by inode and bytes, or nothing. A call that says so and fails leaves the state standing,
/// a seed that refuses `AlreadyExists` over the other log's file and a reload of a name that links nothing:
/// the raise behind each still refuses. A reload over the other log's file, and a seed over the vacant name,
/// leaves the state: the raise behind it returns, and the path loads that raise over the marks the call took.
/// A new log over the path is in no such state, as a log is at each start: its raise records whole and the
/// path loads it.
#[test]
fn a_log_that_lost_its_name_refuses_each_raise_and_record_until_a_reload_or_a_seed_that_succeeds() {
    use std::cell::Cell;
    use std::io::ErrorKind::{AlreadyExists, NotFound};
    use std::os::unix::fs::MetadataExt;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-lost-state", 0o700);
    let (path, other) = (directory.join("mark"), directory.join("other"));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let theirs = marked(Key::Page(Shard::new(2).unwrap(), 0), 5);
    let (first, raised) = (marked(key, 1), marked(key, 2));
    let mut both = theirs.clone();
    assert_eq!(
        both.observe(key, (Version::new(2).unwrap(), (7, 0))),
        Ok(true)
    );
    let kind = |answer: std::io::Result<()>| answer.map_err(|error| error.kind());
    let mut seen = Vec::new();
    for write in ["record", "seed", "reload"] {
        for over in [true, false] {
            std::fs::remove_file(&path).ok();
            FileLog::new(other.clone())
                .unwrap()
                .record(&theirs)
                .unwrap();
            if write == "reload" {
                FileLog::new(path.clone()).unwrap().record(&first).unwrap();
            }
            let held = (
                std::fs::metadata(&other).unwrap().ino(),
                std::fs::read(&other).unwrap(),
            );
            let changed = Rc::new(Cell::new(false));
            let (flag, name, from) = (Rc::clone(&changed), path.clone(), other.clone());
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    if step != RecordStep::DirectoryOpen || flag.replace(true) {
                        return;
                    }
                    match over {
                        true => std::fs::rename(&from, &name).unwrap(),
                        false => std::fs::remove_file(&name).unwrap(),
                    }
                }),
            }));
            let mut log = FileLog::new(path.clone()).unwrap();
            let written = match write {
                "record" => log.record(&first),
                "seed" => log.seed(),
                _ => log.reload().map(drop),
            };
            SCRIPT.set(None);
            assert!(
                changed.get(),
                "{write}, {over}: the write reached its directory open"
            );
            let named = || {
                std::fs::symlink_metadata(&path)
                    .map(|meta| (meta.ino(), std::fs::read(&path).unwrap()) == held)
                    .map_err(|error| error.kind())
            };
            let refused = [
                kind(log.raise(&raised, &[key])),
                kind(log.record(&raised)),
                kind(log.raise(&raised, &[])),
            ];
            let standing = named();
            let failed = match over {
                true => kind(log.seed()),
                false => kind(log.reload().map(drop)),
            };
            let still = (kind(log.raise(&raised, &[key])), named());
            let left = match over {
                true => log.reload(),
                false => log.seed().map(|()| Watermark::default()),
            };
            let mark = if over { &both } else { &raised };
            let raise = kind(log.raise(mark, &[key]));
            let loaded = FileLog::new(path.clone()).unwrap().load();
            let mut new = FileLog::new(path.clone()).unwrap();
            let opened = (kind(new.raise(&first, &[key])), new.load());
            seen.push((
                (write, over, kind(written)),
                (refused, standing, failed, still),
                left.map_err(|error| error.kind()),
                (raise, loaded.map_err(|error| error.kind())),
                (opened.0, opened.1.map_err(|error| error.kind())),
            ));
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let rows = |write| {
        let lost = [Err(NotFound); 3];
        [
            (
                (write, true, Err(NotFound)),
                (
                    lost,
                    Ok(true),
                    Err(AlreadyExists),
                    (Err(NotFound), Ok(true)),
                ),
                Ok(theirs.clone()),
                (Ok(()), Ok(both.clone())),
                (Ok(()), Ok(first.clone())),
            ),
            (
                (write, false, Err(NotFound)),
                (
                    lost,
                    Err(NotFound),
                    Err(NotFound),
                    (Err(NotFound), Err(NotFound)),
                ),
                Ok(Watermark::default()),
                (Ok(()), Ok(raised.clone())),
                (Ok(()), Ok(first.clone())),
            ),
        ]
    };
    assert_eq!(
        seen,
        ["record", "seed", "reload"].map(rows).concat(),
        "each row: the write, whether another log's file was renamed over the name or the name unlinked, and \
         the write's answer; then the raise, the record and the raise of no key behind it, whether the path \
         holds the other log's file or the error of its lookup, the seed or the reload that fails, and the \
         raise and the path behind that; then the reload or the seed that succeeds; then the raise behind it \
         and a load of the path; then the raise of a new log over the path and that log's load"
    );
}

/// A reload keeps the handle of the file it read for in-place raises, and returns that file's watermark as the
/// one the path holds. A file another writer renames over the path during the reload, here at the reload's
/// directory open, after its read, is the one a later load reads, so the reload refuses `NotFound` as a raise
/// does once the path names another file. The control renames nothing, and the reload returns the path's
/// watermark.
#[test]
fn a_rename_over_the_path_during_the_reload_refuses_the_reload() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-reload", 0o700);
    let (path, other) = (directory.join("mark"), directory.join("other"));
    let marked = |shard, version| {
        let mut mark = Watermark::default();
        let key = Key::Page(Shard::new(shard).unwrap(), 0);
        assert_eq!(
            mark.observe(key, (Version::new(version).unwrap(), (7, 0))),
            Ok(true)
        );
        mark
    };
    let (ours, theirs) = (marked(1, 1), marked(2, 5));
    let mut seen = Vec::new();
    for during in [true, false] {
        for (at, mark) in [(&path, &ours), (&other, &theirs)] {
            FileLog::new(at.clone()).unwrap().record(mark).unwrap();
        }
        let renamed = Rc::new(Cell::new(false));
        let (flag, from, to) = (Rc::clone(&renamed), other.clone(), path.clone());
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if during && step == RecordStep::DirectoryOpen && !flag.get() {
                    std::fs::rename(&from, &to).unwrap();
                    flag.set(true);
                }
            }),
        }));
        let reloaded = FileLog::new(path.clone()).unwrap().reload();
        SCRIPT.set(None);
        assert_eq!(renamed.get(), during, "the rename point was reached");
        seen.push((during, reloaded.map_err(|error| error.kind())));
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen,
        [(true, Err(std::io::ErrorKind::NotFound)), (false, Ok(ours))],
        "each case: whether a file was renamed over the path, and the reload"
    );
}

#[test]
fn a_second_hard_link_to_the_log_refuses_an_in_place_raise_and_both_names_keep_their_bytes() {
    use std::os::unix::fs::MetadataExt;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-linked", 0o700);
    let (path, second) = (directory.join("mark"), directory.join("second"));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let marked = |version| {
        let mut mark = Watermark::default();
        assert_eq!(
            mark.observe(key, (Version::new(version).unwrap(), (7, 0))),
            Ok(true)
        );
        mark
    };
    let (first, raised) = (marked(1), marked(2));
    let mut seen = Vec::new();
    for linked in [true, false] {
        let mut log = FileLog::new(path.clone()).unwrap();
        log.record(&first).unwrap();
        let held = std::fs::read(&path).unwrap();
        let inode = std::fs::metadata(&path).unwrap().ino();
        if linked {
            std::fs::hard_link(&path, &second).unwrap();
        }
        let raise = log
            .raise(&raised, &[key])
            .map_err(|error| (error.kind(), error.to_string()));
        let kept = [&path, &second].map(|name| std::fs::read(name).ok().map(|bytes| bytes == held));
        let in_place = std::fs::metadata(&path).unwrap().ino() == inode;
        let loaded = log.load().map_err(|error| error.kind());
        seen.push((linked, raise, kept, in_place, loaded));
        std::fs::remove_file(&second).ok();
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen,
        [
            (
                true,
                Err((std::io::ErrorKind::InvalidData, LINKED.to_owned())),
                [Some(true), Some(true)],
                true,
                Ok(first)
            ),
            (false, Ok(()), [Some(false), None], true, Ok(raised)),
        ],
        "each case: whether a second name links the file, the raise with its error's text, whether the path and \
         the second name hold the recorded bytes, whether the path names the recorded file, and a later load of \
         the path"
    );
}

const LINKED: &str = "the watermark file has more than one hard link";

/// A reload writes the file it read and keeps it for in-place raises, so the log rejects the reload of a file
/// with a second hard link before it writes. A write-back changes the file's modification time.
#[test]
fn a_second_hard_link_to_the_log_refuses_the_reload_ahead_of_its_write_back() {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-linked-reload", 0o700);
    let (path, second) = (directory.join("mark"), directory.join("second"));
    let mut mark = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        mark.observe(key, (Version::new(1).unwrap(), (7, 0))),
        Ok(true)
    );
    FileLog::new(path.clone()).unwrap().record(&mark).unwrap();
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let mut seen = Vec::new();
    for linked in [true, false] {
        if linked {
            std::fs::hard_link(&path, &second).unwrap();
        }
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(past).unwrap();
        drop(file);
        let reloaded = FileLog::new(path.clone()).unwrap().reload();
        let unwritten = std::fs::metadata(&path).unwrap().modified().unwrap() == past;
        let reloaded = reloaded.map_err(|error| (error.kind(), error.to_string()));
        seen.push((linked, reloaded, unwritten));
        std::fs::remove_file(&second).ok();
    }
    std::fs::write(&path, b"no watermark\n").unwrap();
    std::fs::hard_link(&path, &second).unwrap();
    let undecoded = FileLog::new(path.clone()).unwrap().reload();
    let undecoded = undecoded.map_err(|error| (error.kind(), error.to_string() == LINKED));
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen,
        [
            (
                true,
                Err((std::io::ErrorKind::InvalidData, LINKED.to_owned())),
                true
            ),
            (false, Ok(mark), false)
        ],
        "each case: whether a second name links the file, the reload with its error's text, and whether the file \
         keeps the modification time set ahead of the reload"
    );
    assert_eq!(
        undecoded,
        Err((std::io::ErrorKind::InvalidData, false)),
        "a file under two names that does not decode refuses with the same kind and the decode's text"
    );
}

fn marked(key: Key, version: u64) -> Watermark {
    let mut mark = Watermark::default();
    assert_eq!(
        mark.observe(key, (Version::new(version).unwrap(), (7, 0))),
        Ok(true)
    );
    mark
}

/// The replacement differs in both watermark and hard-link count, so the case distinguishes the source of each
/// field of the `looked()` result.
#[test]
fn the_log_s_one_look_decodes_and_counts_the_links_of_the_file_it_pinned() {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-one-look", 0o700);
    let [path, other, second] = ["mark", "other", "second"].map(|name| directory.join(name));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let (held, replacing) = (marked(key, 1), marked(key, 2));
    let mut log = FileLog::new(path.clone()).unwrap();
    log.record(&held).unwrap();
    (FileLog::new(other.clone()).unwrap())
        .record(&replacing)
        .unwrap();
    std::fs::hard_link(&other, &second).unwrap();
    let (from, to) = (other.clone(), path.clone());
    crate::bind::PINNED.set(Some(Box::new(move || std::fs::rename(&from, &to).unwrap())));
    let looked = log.looked().map_err(|error| error.kind());
    let ran = crate::bind::PINNED.take().is_none();
    let later = log.looked().map_err(|error| error.kind());
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        (ran, looked, later),
        (true, Ok((held, 0)), Ok((replacing, 2))),
        "(the replacement ran behind the look's pin; the look across it; a look behind it)"
    );
}

#[test]
fn a_replaced_log_file_under_two_other_names_refuses_an_in_place_raise_as_replaced() {
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-aliases", 0o700);
    let [path, other, one, two] = ["mark", "other", "one", "two"].map(|name| directory.join(name));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let theirs = marked(Key::Page(Shard::new(2).unwrap(), 0), 5);
    let mut log = FileLog::new(path.clone()).unwrap();
    log.record(&marked(key, 1)).unwrap();
    FileLog::new(other.clone())
        .unwrap()
        .record(&theirs)
        .unwrap();
    let held = std::fs::read(&path).unwrap();
    std::fs::hard_link(&path, &one).unwrap();
    std::fs::hard_link(&path, &two).unwrap();
    std::fs::rename(&other, &path).unwrap();
    let raise = log
        .raise(&marked(key, 2), &[key])
        .map_err(|error| (error.kind(), error.to_string()));
    let kept = [&one, &two].map(|name| std::fs::read(name).unwrap() == held);
    let loaded = log.load().map_err(|error| error.kind());
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        (raise, kept, loaded),
        (
            Err((std::io::ErrorKind::NotFound, "entity not found".to_owned())),
            [true, true],
            Ok(theirs)
        ),
        "the raise with its error's text, whether each other name of the recorded file holds the recorded \
         bytes, and a later load of the path"
    );
}

#[test]
fn a_log_file_renamed_or_linked_after_the_reload_s_read_refuses_the_reload_ahead_of_its_exchange() {
    use std::os::unix::fs::MetadataExt;

    use super::watermark::DECODED;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-displaced", 0o700);
    let [path, other, one, two] = ["mark", "other", "one", "two"].map(|name| directory.join(name));
    let ours = marked(Key::Page(Shard::new(1).unwrap(), 0), 1);
    let theirs = marked(Key::Page(Shard::new(2).unwrap(), 0), 5);
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let mut seen = Vec::new();
    for case in [
        "linked",
        "renamed aside",
        "linked and replaced",
        "linked twice and replaced",
        "control",
    ] {
        for (at, mark) in [(&path, &ours), (&other, &theirs)] {
            FileLog::new(at.clone()).unwrap().record(mark).unwrap();
        }
        let read = std::fs::File::options().write(true).open(&path).unwrap();
        read.set_modified(past).unwrap();
        let (from, to) = (path.clone(), other.clone());
        let (first, second) = (one.clone(), two.clone());
        let change: Box<dyn FnOnce()> = match case {
            "linked" => Box::new(move || std::fs::hard_link(&from, &first).unwrap()),
            "renamed aside" => Box::new(move || std::fs::rename(&from, &first).unwrap()),
            "linked and replaced" => Box::new(move || {
                std::fs::hard_link(&from, &first).unwrap();
                std::fs::rename(&to, &from).unwrap();
            }),
            "linked twice and replaced" => Box::new(move || {
                std::fs::hard_link(&from, &first).unwrap();
                std::fs::hard_link(&from, &second).unwrap();
                std::fs::rename(&to, &from).unwrap();
            }),
            _ => Box::new(|| ()),
        };
        DECODED.set(Some(change));
        let reloaded = FileLog::new(path.clone()).unwrap().reload();
        assert!(
            DECODED.take().is_none(),
            "{case}: premise: the reload decoded the file"
        );
        let reloaded = reloaded.map_err(|error| (error.kind(), error.to_string() == LINKED));
        let read = read.metadata().unwrap();
        seen.push((
            case,
            reloaded,
            read.modified().unwrap() == past,
            read.nlink(),
        ));
        for name in [&path, &other, &one, &two] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let linked = Err((std::io::ErrorKind::InvalidData, true));
    let renamed = Err((std::io::ErrorKind::NotFound, false));
    assert_eq!(
        seen,
        [
            ("linked", linked, true, 2),
            ("renamed aside", renamed.clone(), true, 1),
            ("linked and replaced", renamed.clone(), true, 1),
            ("linked twice and replaced", renamed, true, 2),
            ("control", Ok(ours), true, 0),
        ],
        "each case: the reload, with whether its error's text names the hard link; whether the file the reload \
         read keeps the modification time set ahead of the reload; and that file's link count"
    );
}

#[test]
fn a_raise_that_replaces_the_log_file_whole_leaves_a_second_name_its_file_and_bytes() {
    use std::os::unix::fs::MetadataExt;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-replaced", 0o700);
    let (path, second) = (directory.join("mark"), directory.join("second"));
    let [held_key, new, newer] = [0, 1, 2].map(|page| Key::Page(Shard::new(1).unwrap(), page));
    let first = marked(held_key, 1);
    let mut raised = first.clone();
    for key in [new, newer] {
        assert_eq!(
            raised.observe(key, (Version::new(1).unwrap(), (7, 0))),
            Ok(true)
        );
    }
    let mut log = FileLog::new(path.clone()).unwrap();
    log.record(&first).unwrap();
    let held = std::fs::read(&path).unwrap();
    let inode = std::fs::metadata(&path).unwrap().ino();
    std::fs::hard_link(&path, &second).unwrap();
    let raise = log
        .raise(&raised, &[new, newer])
        .map_err(|error| error.kind());
    let replaced = std::fs::metadata(&path).unwrap().ino() != inode;
    let kept = std::fs::metadata(&second).unwrap().ino() == inode
        && std::fs::read(&second).unwrap() == held;
    let loaded = log.load().map_err(|error| error.kind());
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        (raise, replaced, kept, loaded),
        (Ok(()), true, true, Ok(raised)),
        "the raise of two new marks, whether the path names a new file, whether the second name keeps the \
         recorded file and its bytes, and a later load of the path"
    );
}

#[test]
fn a_log_s_sweep_removes_its_own_whole_staging_file_and_leaves_another_log_s() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::PermissionsExt;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-swept", 0o700);
    let whole = Watermark::default().encode().unwrap();
    for name in ["mark.tmp", "watermark.tmp"] {
        let stage = directory.join(name);
        std::fs::write(&stage, &whole).unwrap();
        std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let held = std::fs::File::open(&directory).unwrap();
    let mut log = FileLog::new(directory.join("mark")).unwrap();
    let kept: Vec<String> = log
        .swept(held.as_fd())
        .1
        .iter()
        .map(ToString::to_string)
        .collect();
    let mut left: Vec<String> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    let other = std::fs::read(directory.join("watermark.tmp")).unwrap();
    let recorded = log
        .record(&Watermark::default())
        .map_err(|error| error.kind());
    let loaded = log.load().map_err(|error| error.kind());
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(kept, Vec::<String>::new());
    assert_eq!(left, ["watermark.tmp"]);
    assert_eq!(other, whole, "the other log's staging file");
    assert_eq!((recorded, loaded), (Ok(()), Ok(Watermark::default())));
}

#[test]
fn a_log_s_sweep_keeps_a_staged_watermark_with_marks_unless_the_log_beside_it_loads() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    let mut marked = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        marked.observe(key, (Version::new(3).unwrap(), (7, 0))),
        Ok(true)
    );
    let (marks, empty) = (
        marked.encode().unwrap(),
        Watermark::default().encode().unwrap(),
    );
    let put = |path: &std::path::Path, bytes: &[u8]| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
    };
    type Row<'a> = (&'a [u8], Option<&'a [u8]>, bool);
    let rows: [Row<'_>; 6] = [
        (&marks, None, false),
        (&marks, Some(b"no watermark\n"), false),
        (&marks, Some(&empty), true),
        (&empty, None, true),
        (b"", None, true),
        (&empty, Some(b"no watermark\n"), true),
    ];
    for (staged, published, removed) in rows {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-marked", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, staged);
        if let Some(published) = published {
            put(&log_path, published);
        }
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path.clone()).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let left = std::fs::read(&staging).ok();
        let live = std::fs::read(&log_path).ok();
        std::fs::remove_dir_all(&directory).unwrap();
        let case = (staged.len(), published.map(<[u8]>::len));
        assert_eq!(live.as_deref(), published, "the log: {case:?}");
        match removed {
            true => {
                assert_eq!(kept, Vec::<String>::new(), "{case:?}");
                assert_eq!(left, None, "{case:?}");
            }
            false => {
                assert!(
                    matches!(&kept[..], [line] if line.starts_with("kept the staging entry \"watermark.tmp\": ")
                        && line.contains("does not load")),
                    "{case:?}: {kept:?}"
                );
                assert_eq!(left.as_deref(), Some(staged), "{case:?}");
            }
        }
    }
}

#[test]
fn a_log_s_sweep_keeps_a_marked_stage_of_mode_0666_and_removes_one_of_mode_0600() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let marks = marked(Key::Page(Shard::new(1).unwrap(), 0), 3)
        .encode()
        .unwrap();
    let put = |path: &std::path::Path| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &marks))
            .unwrap();
    };
    for (mode, stands) in [(0o600, false), (0o666, true)] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-stage-mode", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&log_path);
        put(&staging);
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(mode)).unwrap();
        let held = std::fs::File::open(&directory).unwrap();
        let kept = FileLog::new(log_path).unwrap().swept(held.as_fd()).1.len();
        let left = staging.exists();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(
            (kept, left),
            (usize::from(stands), stands),
            "(the entries the sweep kept; the stage stands), for a stage of mode {mode:o}"
        );
    }
}

#[test]
fn a_log_s_sweep_writes_back_and_syncs_the_live_log_ahead_of_a_marked_stage_s_unlink_and_keeps_the_stage_where_either_fails()
 {
    use std::os::fd::AsFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    use super::watermark::SYNCED;
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let mut marked = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        marked.observe(key, (Version::new(3).unwrap(), (7, 0))),
        Ok(true)
    );
    let marks = marked.encode().unwrap();
    let put = |path: &std::path::Path, bytes: &[u8]| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
    };
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let mut seen = Vec::new();
    for case in ["no failure", "the sync fails", "the write-back fails"] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-synced", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, &marks);
        put(&log_path, &marks);
        let live = std::fs::File::options()
            .write(true)
            .open(&log_path)
            .unwrap();
        live.set_modified(past).unwrap();
        let inode = live
            .metadata()
            .map(|meta| (meta.dev(), meta.ino()))
            .unwrap();
        let outcomes = match case {
            "the sync fails" => vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))],
            "the write-back fails" => vec![(RecordStep::Write, Scripted::Errno(libc::EIO))],
            _ => vec![],
        };
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path.clone()).unwrap();
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        SYNCED.take();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let synced = SYNCED.take() == [inode];
        let reached: Vec<RecordStep> = SCRIPT
            .take()
            .unwrap()
            .reached
            .into_iter()
            .map(|(step, _)| step)
            .collect();
        let left = std::fs::read(&staging).ok();
        let written = live.metadata().unwrap().modified().unwrap() != past;
        let stands = std::fs::read(&log_path).unwrap() == marks;
        std::fs::remove_dir_all(&directory).unwrap();
        seen.push((case, kept, reached, left, (written, synced, stands)));
    }
    let kept = |step: &str| {
        vec![format!(
            "kept the staging entry \"watermark.tmp\": its read failed: it holds marks and the {step} of the log \
             \"watermark\" beside it failed: Input/output error (os error 5)"
        )]
    };
    let removed = vec![
        RecordStep::Write,
        RecordStep::FileSync,
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    assert_eq!(
        seen,
        [
            ("no failure", vec![], removed, None, (true, true, true)),
            (
                "the sync fails",
                kept("sync"),
                vec![RecordStep::Write, RecordStep::FileSync],
                Some(marks.clone()),
                (true, false, true)
            ),
            (
                "the write-back fails",
                kept("write-back"),
                vec![RecordStep::Write],
                Some(marks),
                (false, false, true)
            ),
        ],
        "(the case, the reports, the steps in order, the stage, (the live log's file was written, the one sync was \
         of the live log's inode, the live log holds its bytes))"
    );
}

#[test]
fn a_log_s_sweep_writes_back_every_byte_it_read_of_the_live_log() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::{FileExt, OpenOptionsExt};

    use super::watermark::DECODED;

    let marks = marked(Key::Page(Shard::new(1).unwrap(), 0), 3)
        .encode()
        .unwrap();
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-whole", 0o700);
    let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
    for path in [&log_path, &staging] {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &marks))
            .unwrap();
    }
    let live = std::fs::File::options()
        .write(true)
        .open(&log_path)
        .unwrap();
    let last = (marks.len() - 64) as u64;
    DECODED.set(Some(Box::new(move || {
        live.write_all_at(&[0x55; 64], last).unwrap();
    })));
    let held = std::fs::File::open(&directory).unwrap();
    let log = FileLog::new(log_path.clone()).unwrap();
    let kept = log.swept(held.as_fd()).1.len();
    let changed = DECODED.take().is_none();
    let left = (std::fs::read(&log_path).unwrap() == marks, staging.exists());
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(
        changed,
        "premise: the last slot changed behind the sweep's read"
    );
    assert_eq!(
        (kept, left),
        (0, (true, false)),
        "(the kept entries, (the log holds the bytes the sweep read, the stage stands))"
    );
}

#[test]
fn a_log_s_sweep_keeps_a_marked_stage_whose_log_loses_its_name_behind_the_pin_of_the_look_behind_the_write_back()
 {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    use super::watermark::DECODED;

    let marks = marked(Key::Page(Shard::new(1).unwrap(), 0), 3)
        .encode()
        .unwrap();
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-unnamed", 0o700);
    let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
    let held = std::fs::File::open(&directory).unwrap();
    let mut seen = Vec::new();
    for change in ["unlinked", "interrupted", "none"] {
        for path in [&log_path, &staging] {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .and_then(|mut file| std::io::Write::write_all(&mut file, &marks))
                .unwrap();
        }
        let name = log_path.clone();
        DECODED.set(Some(Box::new(move || {
            if change == "interrupted" {
                crate::bind::INTERRUPTED.set(crate::bind::OPEN_RETRIES + 1);
            }
            crate::bind::PINNED.set(Some(Box::new(move || {
                if change == "unlinked" {
                    std::fs::remove_file(&name).unwrap();
                }
            })));
        })));
        let log = FileLog::new(log_path.clone()).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let ran = (
            DECODED.take().is_none(),
            crate::bind::PINNED.take().is_none() || change == "interrupted",
            crate::bind::INTERRUPTED.replace(0) == 0,
        );
        seen.push((ran, kept, staging.exists(), log_path.exists()));
        for path in [&log_path, &staging] {
            std::fs::remove_file(path).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let named = |found: &str| {
        format!(
            "kept the staging entry \"watermark.tmp\": its read failed: it holds marks and the log \
             \"watermark\" beside it {found}"
        )
    };
    let other = named("names another file behind the write-back: entity not found");
    let unread =
        named("could not be looked up behind the write-back: Interrupted system call (os error 4)");
    assert_eq!(
        seen,
        [
            ((true, true, true), vec![other], true, false),
            ((true, true, true), vec![unread], true, true),
            ((true, true, true), vec![], false, true),
        ],
        "((the write-back ran, the look behind it pinned the log's name or its pin was interrupted, every \
         interruption was taken), the reports, the stage stands, the log's name stands): with the name \
         unlinked behind that pin, with the pin's open interrupted past its retries, then with neither"
    );
}

#[test]
fn a_log_s_sweep_writes_nothing_where_the_log_s_name_changes_behind_the_first_pin_of_its_look() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let marks = marked(Key::Page(Shard::new(1).unwrap(), 0), 3)
        .encode()
        .unwrap();
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-first-pin", 0o700);
    let [log_path, staging, copy] =
        ["watermark", "watermark.tmp", "copy"].map(|name| directory.join(name));
    let held = std::fs::File::open(&directory).unwrap();
    let mut seen = Vec::new();
    for change in ["replaced", "unlinked", "none"] {
        for path in [&log_path, &staging] {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .and_then(|mut file| std::io::Write::write_all(&mut file, &marks))
                .unwrap();
        }
        let log = FileLog::new(log_path.clone()).unwrap();
        let (name, aside) = (log_path.clone(), copy.clone());
        fn at_the_pin_of(name: std::path::PathBuf, change: Box<dyn FnOnce()>) {
            crate::bind::PINNED.set(Some(Box::new(move || {
                let pins = std::fs::read_dir("/proc/thread-self/fd").unwrap();
                let targets = pins.filter_map(|pin| std::fs::read_link(pin.unwrap().path()).ok());
                match targets.into_iter().any(|target| target == name) {
                    true => change(),
                    false => at_the_pin_of(name, change),
                }
            })));
        }
        let changed: Box<dyn FnOnce()> = Box::new(move || match change {
            "replaced" => {
                std::fs::copy(&name, &aside).unwrap();
                std::fs::rename(&aside, &name).unwrap();
            }
            "unlinked" => std::fs::remove_file(&name).unwrap(),
            _ => {}
        });
        at_the_pin_of(log_path.canonicalize().unwrap(), changed);
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let reached = SCRIPT.take().unwrap().reached;
        let wrote = reached
            .iter()
            .any(|(step, _)| matches!(step, RecordStep::Write | RecordStep::FileSync));
        let pinned = crate::bind::PINNED.take().is_none();
        seen.push((change, pinned, kept, wrote, staging.exists()));
        for path in [&log_path, &staging] {
            std::fs::remove_file(path).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let named = |cause: &str| {
        format!(
            "kept the staging entry \"watermark.tmp\": its read failed: it holds marks and the log \
             \"watermark\" beside it does not load: {cause}"
        )
    };
    assert_eq!(
        seen,
        [
            (
                "replaced",
                true,
                vec![named("entity not found")],
                false,
                true
            ),
            (
                "unlinked",
                true,
                vec![named("No such file or directory (os error 2)")],
                false,
                true
            ),
            ("none", true, vec![], true, false),
        ],
        "(what happens to the log's name behind the first pin of the sweep's look at the log; that pin was \
         reached; the reports; a write or a sync of the log ran; the stage stands)"
    );
}

#[test]
fn a_log_s_sweep_of_another_directory_reads_and_writes_back_the_log_of_the_directory_it_sweeps() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    use super::watermark::SYNCED;

    let marks = marked(Key::Page(Shard::new(1).unwrap(), 0), 3)
        .encode()
        .unwrap();
    let other = marked(Key::Page(Shard::new(2).unwrap(), 0), 5)
        .encode()
        .unwrap();
    let root = crate::scratch::own_dir(&temp_base(), "watermark-two-directories", 0o700);
    let [built, swept] = ["built", "swept"].map(|name| root.join(name));
    let put = |path: std::path::PathBuf, bytes: &[u8]| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
    };
    for directory in [&built, &swept] {
        std::fs::DirBuilder::new().create(directory).unwrap();
    }
    put(built.join("watermark"), &other);
    put(swept.join("watermark"), &marks);
    put(swept.join("watermark.tmp"), &marks);
    let identity = |path: std::path::PathBuf| {
        let meta = std::fs::metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    let live = identity(swept.join("watermark"));
    let log = FileLog::new(built.join("watermark")).unwrap();
    let held = std::fs::File::open(&swept).unwrap();
    SYNCED.take();
    let kept: Vec<String> = log
        .swept(held.as_fd())
        .1
        .iter()
        .map(ToString::to_string)
        .collect();
    let synced = SYNCED.take();
    let stands = swept.join("watermark.tmp").exists();
    let unwritten = std::fs::read(built.join("watermark")).unwrap() == other;
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        (kept, synced, stands, unwritten),
        (vec![], vec![live], false, true),
        "(the reports; the files the write-back synced, against the swept directory's log; the stage stands; \
         the log of the directory the log value was built on holds its bytes)"
    );
}

#[test]
fn a_log_s_sweep_keeps_a_marked_stage_beside_a_log_with_a_second_hard_link_and_writes_nothing() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let marks = marked(Key::Page(Shard::new(1).unwrap(), 0), 3)
        .encode()
        .unwrap();
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-linked", 0o700);
    let [log_path, staging, second] =
        ["watermark", "watermark.tmp", "second-name"].map(|name| directory.join(name));
    for path in [&log_path, &staging] {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &marks))
            .unwrap();
    }
    std::fs::hard_link(&log_path, &second).unwrap();
    let live = std::fs::File::options()
        .write(true)
        .open(&log_path)
        .unwrap();
    let past = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    live.set_modified(past).unwrap();
    let held = std::fs::File::open(&directory).unwrap();
    let log = FileLog::new(log_path.clone()).unwrap();
    let mut seen = Vec::new();
    for linked in [true, false] {
        if !linked {
            std::fs::remove_file(&second).unwrap();
        }
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let reached = SCRIPT.take().unwrap().reached;
        let wrote = reached
            .iter()
            .any(|(step, _)| matches!(step, RecordStep::Write | RecordStep::FileSync));
        let unwritten = live.metadata().unwrap().modified().unwrap() == past;
        seen.push((kept, wrote, unwritten, staging.exists()));
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let named = "kept the staging entry \"watermark.tmp\": its read failed: it holds marks and the log \
                 \"watermark\" beside it does not load: the watermark file has more than one hard link";
    assert_eq!(
        seen,
        [
            (vec![named.to_owned()], false, true, true),
            (vec![], true, false, false)
        ],
        "(the reports, a write or a sync of the log ran, the log's file is unwritten, the stage stands): beside \
         a log with a second name, then beside the same log under one name"
    );
}

#[test]
fn a_log_s_sweep_keeps_a_marked_stage_whose_layout_an_in_place_raise_left() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    let later = Key::Page(Shard::new(1).unwrap(), 5);
    let earlier = Key::Page(Shard::new(1).unwrap(), 0);
    let mut mark = marked(later, 3);
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-raised", 0o700);
    let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
    let mut log = FileLog::new(log_path.clone()).unwrap();
    log.record(&mark).unwrap();
    assert_eq!(
        mark.observe(earlier, (Version::new(2).unwrap(), (7, 0))),
        Ok(true)
    );
    log.raise(&mark, &[earlier]).unwrap();
    let raised = std::fs::read(&log_path).unwrap();
    let whole = mark.encode().unwrap();
    assert_eq!(Watermark::decode(&raised).as_ref(), Ok(&mark));
    assert_ne!(raised, whole, "premise: the raise wrote its mark in place");
    let put = |bytes: &[u8]| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
    };
    let held = std::fs::File::open(&directory).unwrap();
    let mut seen = Vec::new();
    for staged in [&raised, &whole] {
        put(staged);
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let left = std::fs::read(&staging).ok();
        std::fs::remove_file(&staging).ok();
        seen.push((kept, left));
    }
    let live = std::fs::read(&log_path).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    let kept = "kept the staging entry \"watermark.tmp\": bytes its record's proof refuses";
    assert_eq!(
        seen,
        [
            (vec![kept.to_owned()], Some(raised.clone())),
            (vec![], None)
        ],
        "(the reports, the stage): the raised layout, then the same marks as a whole record writes them"
    );
    assert_eq!(live, raised, "the live log stands");
}

#[test]
fn a_record_under_a_umask_that_clears_the_owner_s_write_bit_leaves_a_log_its_load_takes() {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    crate::bind::fixture::in_own_working_directory(|| {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-umask", 0o700);
        let path = directory.join("watermark");
        let key = Key::Page(Shard::new(1).unwrap(), 0);
        let mark = marked(key, 3);
        let raised = marked(key, 4);
        let mut log = FileLog::new(path.clone()).unwrap();
        // SAFETY: `umask` takes the mask by value and always returns the previous mask.
        let before = unsafe { libc::umask(0o277) };
        let plain = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(directory.join("plain"))
            .and_then(|file| file.metadata())
            .map(|meta| meta.mode() & 0o777);
        let recorded = log.record(&mark).map_err(|error| error.kind());
        // SAFETY: `umask` takes `before` by value and restores the mask in effect before `umask(0o277)`.
        unsafe { libc::umask(before) };
        let mode = std::fs::metadata(&path).map(|meta| meta.mode() & 0o777);
        let loaded = log.load().map_err(|error| error.kind());
        let in_place = log.raise(&raised, &[key]).map_err(|error| error.kind());
        let reloaded = FileLog::new(path).unwrap().reload();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(
            plain.ok(),
            Some(0o400),
            "premise: a plain create of mode 0600 under the umask 0277 takes its mode from the umask"
        );
        assert_eq!(
            (recorded, mode.ok(), loaded, in_place),
            (Ok(()), Some(0o600), Ok(mark), Ok(())),
            "(the record, the log's mode, the load, an in-place raise)"
        );
        assert_eq!(reloaded.map_err(|error| error.kind()), Ok(raised));
    });
}

#[test]
fn a_reload_refuses_a_log_that_shrinks_between_its_length_and_its_read_as_a_load_does() {
    use super::watermark::SIZED;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-short", 0o700);
    let path = directory.join("watermark");
    let mark = marked(Key::Page(Shard::new(1).unwrap(), 0), 3);
    let whole = mark.encode().unwrap();
    let mut seen = Vec::new();
    for shrinks in [true, false] {
        let mut log = FileLog::new(path.clone()).unwrap();
        log.record(&mark).unwrap();
        let file = std::fs::File::options().append(true).open(&path).unwrap();
        std::io::Write::write_all(&mut &file, &[0; 64]).unwrap();
        let length = whole.len() as u64;
        match shrinks {
            true => SIZED.set(Some(Box::new(move || file.set_len(length).unwrap()))),
            false => file.set_len(length).unwrap(),
        }
        let reloaded = FileLog::new(path.clone()).unwrap().reload();
        assert!(SIZED.take().is_none(), "premise: the reload read the file");
        let left = std::fs::read(&path).unwrap() == whole;
        std::fs::remove_file(&path).unwrap();
        seen.push((shrinks, reloaded.map_err(|error| error.kind()), left));
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen,
        [
            (true, Err(std::io::ErrorKind::InvalidData), true),
            (false, Ok(mark), true)
        ],
        "(the file shrinks behind the length's read, the reload, the file holds the whole watermark)"
    );
}

#[test]
fn a_fifo_at_the_log_s_name_takes_no_data_open_from_the_sweep_the_load_or_the_reload() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    let mut marked = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        marked.observe(key, (Version::new(3).unwrap(), (7, 0))),
        Ok(true)
    );
    let marks = marked.encode().unwrap();
    let directory = crate::scratch::own_dir(&temp_base(), "watermark-fifo", 0o700);
    let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staging)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &marks))
        .unwrap();
    crate::bind::fixture::make_fifo(&log_path);
    let held = std::fs::File::open(&directory).unwrap();
    let mut log = FileLog::new(log_path.clone()).unwrap();
    let tells = crate::bind::fixture::watch_tells_a_pin(&log_path);
    let mut kept = Vec::new();
    let swept = crate::bind::fixture::data_opened(&log_path, || {
        kept = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
    });
    let mut loaded = None;
    let load = crate::bind::fixture::data_opened(&log_path, || {
        loaded = Some(log.load().map(drop).map_err(|error| error.kind()));
    });
    let mut reloaded = None;
    let reload = crate::bind::fixture::data_opened(&log_path, || {
        reloaded = Some(log.reload().map(drop).map_err(|error| error.kind()));
    });
    let left = std::fs::read(&staging).ok();
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(tells, "{}", crate::bind::fixture::NO_WATCH);
    assert_eq!(
        (swept, load, reload),
        (false, false, false),
        "(the sweep, the load, the reload) opened the FIFO"
    );
    assert!(
        matches!(&kept[..], [line] if line.contains("does not load")),
        "{kept:?}"
    );
    assert_eq!(left, Some(marks));
    let refused = Some(Err(std::io::ErrorKind::InvalidData));
    assert_eq!((loaded, reloaded), (refused, refused));
}

#[test]
fn a_zero_slot_watermark_neither_proves_a_live_log_nor_reads_as_a_staged_empty_one() {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    use sha2::{Digest, Sha256};

    let mut zero_slots = b"WMRK".to_vec();
    zero_slots.extend(super::WATERMARK_FORMAT.to_be_bytes());
    zero_slots.resize(32, 0);
    let digest = Sha256::digest(&zero_slots);
    zero_slots.extend_from_slice(&digest);
    assert_eq!(
        Watermark::decode(&zero_slots),
        Err(crate::failover::records::CodecError::Length)
    );
    let mut marked = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        marked.observe(key, (Version::new(3).unwrap(), (7, 0))),
        Ok(true)
    );
    let marks = marked.encode().unwrap();
    let put = |path: &std::path::Path, bytes: &[u8]| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
    };
    let mut seen = Vec::new();
    for (staged, published) in [(&marks, Some(&zero_slots)), (&zero_slots, None)] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-zero-slots", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, staged);
        if let Some(published) = published {
            put(&log_path, published);
        }
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let left = std::fs::read(&staging).ok();
        std::fs::remove_dir_all(&directory).unwrap();
        seen.push((kept.len(), left.as_ref() == Some(staged)));
    }
    assert_eq!(
        seen,
        [(1, true), (1, true)],
        "(the kept entries, the stage's bytes stand)"
    );
}

#[test]
fn a_log_s_sweep_keeps_a_staged_watermark_with_marks_beside_a_log_that_decodes_and_that_load_refuses()
 {
    use std::os::fd::AsFd;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut marked = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        marked.observe(key, (Version::new(3).unwrap(), (7, 0))),
        Ok(true)
    );
    let (marks, empty) = (
        marked.encode().unwrap(),
        Watermark::default().encode().unwrap(),
    );
    let put = |path: &std::path::Path, bytes: &[u8]| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
    };
    let mut seen = Vec::new();
    for live in ["shared", "linked"] {
        let directory = crate::scratch::own_dir(&temp_base(), "watermark-refused-live", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, &marks);
        match live {
            "shared" => {
                put(&log_path, &empty);
                std::fs::set_permissions(&log_path, std::fs::Permissions::from_mode(0o644))
                    .unwrap();
            }
            _ => {
                put(&directory.join("elsewhere"), &empty);
                std::os::unix::fs::symlink("elsewhere", &log_path).unwrap();
            }
        }
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path.clone()).unwrap();
        let loaded = log.load().map(drop).map_err(|error| error.kind());
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .1
            .iter()
            .map(ToString::to_string)
            .collect();
        let left = std::fs::read(&staging).ok();
        let read = std::fs::read(&log_path).ok();
        std::fs::remove_dir_all(&directory).unwrap();
        assert!(loaded.is_err(), "{live}: the load refuses the log");
        assert!(
            matches!(&kept[..], [line] if line.contains("does not load")),
            "{live}: {kept:?}"
        );
        seen.push((
            live,
            left.as_ref() == Some(&marks),
            read.as_ref() == Some(&empty),
        ));
    }
    assert_eq!(
        seen,
        [("shared", true, true), ("linked", true, true)],
        "(the live log, the stage stands, the log stands)"
    );
}

/// After an in-place raise's `sync_data` succeeds, the `WRITTEN` hook runs before `dir.links_placed` rechecks the path.
/// The hook renames another writer's file over the path: the raise returns `NotFound`, and a later load of
/// the path reads the other writer's marks. The control keeps the path bound to the raised file and reads the raised marks.
#[test]
fn a_rename_over_the_path_behind_an_in_place_raise_s_sync_refuses_the_raise() {
    use super::watermark::WRITTEN;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-raise-window", 0o700);
    let (path, other) = (directory.join("mark"), directory.join("other"));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let theirs = marked(Key::Page(Shard::new(2).unwrap(), 0), 5);
    let raised = marked(key, 2);
    let mut seen = Vec::new();
    for case in ["behind the sync", "control"] {
        std::fs::remove_file(&path).ok();
        FileLog::new(other.clone())
            .unwrap()
            .record(&theirs)
            .unwrap();
        let mut log = FileLog::new(path.clone()).unwrap();
        log.record(&marked(key, 1)).unwrap();
        if case == "behind the sync" {
            let (from, to) = (other.clone(), path.clone());
            WRITTEN.set(Some(Box::new(move || std::fs::rename(&from, &to).unwrap())));
        }
        let raise = log.raise(&raised, &[key]).map_err(|error| error.kind());
        let reached = WRITTEN.take().is_none();
        let loaded = (FileLog::new(path.clone()).unwrap().load()).map_err(|error| error.kind());
        seen.push((case, reached, raise, loaded));
        std::fs::remove_file(&other).ok();
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen,
        [
            (
                "behind the sync",
                true,
                Err(std::io::ErrorKind::NotFound),
                Ok(theirs)
            ),
            ("control", true, Ok(()), Ok(raised)),
        ],
        "each case: whether the raise wrote in place and reached its sync, the raise, and a later load of \
         the path"
    );
}

/// An in-place raise reads its open file's length ahead of its slot write and again behind its sync, each time
/// behind its look at the path, and the first time behind its count of the file's hard links. A file of another
/// length ahead of the raise is refused with nothing written, and the `WRITTEN` hook changes the length behind
/// the slot write. Both answer a bare `InvalidData`; a file renamed aside as well answers `NotFound`, and one
/// with a second hard link ahead of the raise answers that link's refusal. The read behind the sync refuses a
/// raise that brings a new mark as it refuses a raise of a mark the file holds. A file cut to nothing is
/// refused at both reads; at that length it equals the image of either version, and its row reads the first.
/// Each refusal drops the open file, so the log's next raise replaces the file whole.
#[test]
fn a_change_of_the_file_s_length_ahead_of_an_in_place_raise_or_behind_its_sync_refuses_the_raise() {
    use std::io::ErrorKind::{InvalidData, NotFound};

    use super::watermark::WRITTEN;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-raise-length", 0o700);
    let (path, aside) = (directory.join("mark"), directory.join("aside"));
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    let resized = |version, length| {
        let mut image = marked(key, version).encode().unwrap();
        image.resize(length, 0);
        image
    };
    let invalid = || Err((InvalidData, "invalid data".to_owned()));
    let linked = || Err((InvalidData, LINKED.to_owned()));
    let lost = || {
        let text = "No such file or directory (os error 2)";
        Err((NotFound, text.to_owned()))
    };
    let rows = [
        ("ahead", 8_319, invalid(), Some(1)),
        ("ahead", 8_321, invalid(), Some(1)),
        ("ahead", 0, invalid(), Some(1)),
        ("ahead, linked", 8_319, linked(), Some(1)),
        ("ahead, renamed", 8_319, lost(), Some(1)),
        ("behind", 8_319, invalid(), Some(2)),
        ("behind", 8_321, invalid(), Some(2)),
        ("behind", 8_448, invalid(), Some(2)),
        ("behind", 0, invalid(), Some(1)),
        ("behind, a new mark", 8_319, invalid(), Some(2)),
        ("behind, renamed", 8_319, lost(), Some(2)),
    ];
    let mut seen = Vec::new();
    for &(case, length, ..) in &rows {
        let mut log = FileLog::new(path.clone()).unwrap();
        let recorded = match case.ends_with("a new mark") {
            true => Watermark::default(),
            false => marked(key, 1),
        };
        log.record(&recorded).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert_eq!(
            file.metadata().unwrap().len(),
            8_320,
            "a header and 64 slots of 128 bytes each"
        );
        let (from, to) = (path.clone(), aside.clone());
        let change = move || {
            file.set_len(length as u64).unwrap();
            if case.ends_with("renamed") {
                std::fs::rename(&from, &to).unwrap();
            }
            if case.ends_with("linked") {
                std::fs::hard_link(&from, &to).unwrap();
            }
        };
        match case.starts_with("ahead") {
            true => change(),
            false => WRITTEN.set(Some(Box::new(change))),
        }
        let raise = log.raise(&marked(key, 2), &[key]);
        assert!(
            WRITTEN.take().is_none(),
            "{case}, {length}: premise: the raise reached its sync"
        );
        let raise = raise.map_err(|error| (error.kind(), error.to_string()));
        let left = if case.ends_with("renamed") {
            &aside
        } else {
            &path
        };
        let left = std::fs::read(left).unwrap();
        let holds = [1, 2]
            .into_iter()
            .find(|&version| left == resized(version, length));
        let next = log
            .raise(&marked(key, 3), &[key])
            .and_then(|()| log.load())
            .map_err(|error| error.kind());
        assert_eq!(
            next,
            Ok(marked(key, 3)),
            "{case}, {length}: a load behind the log's next raise"
        );
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&aside).ok();
        seen.push((case, length, raise, holds));
    }
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(
        seen, rows,
        "each case and length: the raise with its error's text, and the mark's version in the file the raise left, \
         1 for a file cut to nothing, `None` where its length or another byte differs"
    );
}

/// A watermark of the coverage pages 1 to 70 of one shard, at version 2 for each page of `raised` and at version 1
/// for the others, with page 0 where `raised` names it. A whole record of the 70 pages lays page `n` out at the
/// file's byte `128 * n`, behind the header, in a table of 140 slots. A raise that brings page 0 gives it the next
/// free slot, at byte 9,088, behind every page that follows it in key order.
fn paged(raised: &[u16]) -> Watermark {
    let pages: std::collections::BTreeSet<u16> = (1..=70).chain(raised.iter().copied()).collect();
    let mut mark = Watermark::default();
    for page in pages {
        let version = Version::new(1 + u64::from(raised.contains(&page))).unwrap();
        assert_eq!(mark.observe(page_key(page), (version, (7, 0))), Ok(true));
    }
    mark
}

fn page_key(page: u16) -> Key {
    Key::Page(Shard::new(1).unwrap(), page)
}

/// The offset of each 128-byte slot in which `before` and `after`, two images of one length, differ.
fn changed_slots(before: &[u8], after: &[u8]) -> Vec<usize> {
    assert_eq!(before.len(), after.len());
    let slots = before.chunks(128).zip(after.chunks(128)).enumerate();
    let changed = slots.filter(|(_, (before, after))| before != after);
    changed.map(|(at, _)| 128 * at).collect()
}

/// The write calls this thread has made and the bytes it passed to them, by the kernel's count. A kernel that gives
/// no such count fails the case with a message that says so.
fn thread_writes() -> (usize, usize) {
    const COUNTED: &str = "premise: /proc/thread-self/io counts this thread's write calls as `syscw` and their \
                           bytes as `wchar`; without that count the case cannot count the calls of a raise";
    let io = std::fs::read_to_string("/proc/thread-self/io").expect(COUNTED);
    let count = |name: &str| -> usize {
        let count = io.lines().find_map(|line| line.strip_prefix(name));
        count.expect(COUNTED).parse().expect(COUNTED)
    };
    (count("syscw: "), count("wchar: "))
}

/// A raise changes each 4,096-byte block of the file by one call between two data syncs, from the block's first
/// changed slot to its last, and leaves every slot between them as it stood. The header takes the first 128 bytes,
/// so page 31 ends the first block and page 32 begins the second.
///
/// An image of the file ahead of each call and ahead of the sync gives the span of the slots that each call
/// changed, and the kernel counts the calls and their bytes. The case shows those spans, that count and that sum. A
/// call whose ends lie on bytes that it leaves unchanged can differ from its span and pass.
#[test]
fn a_raise_writes_each_block_of_the_file_by_one_call_and_keeps_the_slots_between_the_changed_ones()
{
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, scripted_run};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-blocks", 0o700);
    let path = directory.join("mark");
    type Row = (&'static [u16], &'static [(usize, usize)]);
    let rows: [Row; 6] = [
        (&[6], &[(768, 128)]),
        (&[3, 6, 10], &[(384, 1_024)]),
        (&[3, 6, 10, 34, 37], &[(384, 1_024), (4_352, 512)]),
        (&[31, 32, 33], &[(3_968, 128), (4_096, 256)]),
        (&[1, 63, 64, 70], &[(128, 128), (8_064, 128), (8_192, 896)]),
        (&[68, 0], &[(8_704, 512)]),
    ];
    for (pages, calls) in rows {
        let mut log = FileLog::new(path.clone()).unwrap();
        log.record(&paged(&[])).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(before.len(), 128 * 141, "premise: the table's length");
        let raised = paged(pages);
        let keys: Vec<Key> = pages.iter().copied().map(page_key).collect();
        let images = Rc::new(RefCell::new(Vec::new()));
        let (taken, file) = (Rc::clone(&images), path.clone());
        let image = move |_| taken.borrow_mut().push(std::fs::read(&file).unwrap());
        let started = thread_writes();
        let (raise, reached) = scripted_run(&[], image, || log.raise(&raised, &keys));
        let ended = thread_writes();
        let steps: Vec<RecordStep> = reached.into_iter().map(|(step, _)| step).collect();
        let mut expected = vec![RecordStep::Write; calls.len()];
        expected.push(RecordStep::FileSync);
        assert_eq!(raise.map_err(|error| error.kind()), Ok(()), "{pages:?}");
        assert_eq!(steps, expected, "{pages:?}: each call, then the one sync");
        let spans: Vec<(usize, usize)> = (images.borrow().windows(2))
            .map(|pair| {
                let changed = changed_slots(&pair[0], &pair[1]);
                let (first, last) = (changed[0], changed[changed.len() - 1]);
                (first, last + 128 - first)
            })
            .collect();
        let bytes: usize = calls.iter().map(|(_, length)| length).sum();
        let slots: Vec<usize> = (pages.iter())
            .map(|&page| match page {
                0 => 9_088,
                page => 128 * usize::from(page),
            })
            .collect();
        assert_eq!(
            (ended.0 - started.0, ended.1 - started.1),
            (calls.len(), bytes),
            "{pages:?}: the write calls and their bytes, by the kernel's count"
        );
        assert_eq!(
            spans, calls,
            "{pages:?}: the offset and length of the span of the slots that each call changed"
        );
        let after = std::fs::read(&path).unwrap();
        assert_eq!(
            changed_slots(&before, &after),
            slots,
            "{pages:?}: the slots that changed, each other slot with the bytes it held"
        );
        let loaded = FileLog::new(path.clone()).unwrap().load();
        assert_eq!(loaded.map_err(|error| error.kind()), Ok(raised));
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// A raise reads the slots between the changed ones of every block ahead of its first write. Here the file loses
/// its bytes past 4,400 behind the raise's look at the length, so the first block's read returns its bytes and the
/// second's ends early: the raise fails with nothing written to either block. The refusal drops the open file, so the
/// log's next raise replaces the file whole.
#[test]
fn a_raise_whose_read_of_a_later_block_fails_writes_no_block() {
    use super::watermark::SIZED;

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-block-read", 0o700);
    let path = directory.join("mark");
    let pages = [3, 10, 34, 37];
    let (raised, keys) = (paged(&pages), pages.map(page_key));
    let mut log = FileLog::new(path.clone()).unwrap();
    log.record(&paged(&[])).unwrap();
    let before = std::fs::read(&path).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    SIZED.set(Some(Box::new(move || file.set_len(4_400).unwrap())));
    let raise = log.raise(&raised, &keys).map_err(|error| error.kind());
    let read = SIZED.take().is_none();
    let left = std::fs::read(&path).unwrap();
    let next = (log.raise(&raised, &keys).and_then(|()| log.load())).map_err(|error| error.kind());
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(read, "premise: the raise read the slots it keeps");
    assert_eq!(raise, Err(std::io::ErrorKind::UnexpectedEof));
    assert!(left == before[..4_400], "a byte of the file changed");
    assert_eq!(next, Ok(raised), "a load behind the log's next raise");
}

/// A raise whose write of its second block fails leaves the first block written and no sync made: the file loads
/// each mark of the first block after the raise and each of the second before it. A failure of the first write
/// leaves every mark before the raise.
#[test]
fn a_raise_whose_write_of_a_later_block_fails_leaves_each_mark_before_or_after_it() {
    use crate::bind::record_step::{RecordStep, Scripted, scripted_run};

    let directory = crate::scratch::own_dir(&temp_base(), "watermark-block-write", 0o700);
    let path = directory.join("mark");
    let pages = [3, 6, 10, 34, 37];
    let (raised, keys) = (paged(&pages), pages.map(page_key));
    let failed = (RecordStep::Write, Scripted::Errno(libc::EIO));
    let passed = (RecordStep::Write, Scripted::Pass);
    let rows: [(&[_], &[u16]); 2] = [(&[failed], &[]), (&[passed, failed], &[3, 6, 10])];
    for (outcomes, landed) in rows {
        let mut log = FileLog::new(path.clone()).unwrap();
        log.record(&paged(&[])).unwrap();
        let (raise, reached) = scripted_run(outcomes, |_| (), || log.raise(&raised, &keys));
        let expected: Vec<_> = (outcomes.iter())
            .map(|&(step, outcome)| (step, Some(outcome)))
            .collect();
        let loaded = FileLog::new(path.clone()).unwrap().load();
        assert_eq!(
            raise.map_err(|error| error.raw_os_error()),
            Err(Some(libc::EIO))
        );
        assert_eq!(reached, expected, "the raise ends at the failed write");
        assert_eq!(loaded.map_err(|error| error.kind()), Ok(paged(landed)));
    }
    std::fs::remove_dir_all(&directory).unwrap();
}
