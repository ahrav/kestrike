//! Tests of the watermark file log's in-place raises against a rename over its path.

use super::watermark::Watermark;
use super::{FileLog, Key, Version, WatermarkLog};
use crate::net::ownership::Shard;
/// A record keeps the handle of the file it wrote for in-place raises, so a raise writes that file whatever file
/// the path names afterwards, and refuses `NotFound` once the path names another: a later load of the path reads
/// none of the raise. Here another writer renames its file over the path during the record, at the record's
/// directory open, after the record's own rename. The sibling renames after the record returns. Each raise refuses
/// `NotFound` with the other file intact; the control renames nothing, and the raise is loaded.
#[test]
fn a_rename_over_the_path_during_the_record_keeps_the_raise_out_of_the_other_file() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script};

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-reopen", 0o777);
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
        assert_eq!(recorded, Ok(()), "{case}: the record");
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

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-reload", 0o777);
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

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-linked", 0o700);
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
    let directory =
        crate::scratch::own_dir(&std::env::temp_dir(), "watermark-linked-reload", 0o700);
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

#[test]
fn a_replaced_log_file_under_two_other_names_refuses_an_in_place_raise_as_linked() {
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-aliases", 0o700);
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
            Err((std::io::ErrorKind::InvalidData, LINKED.to_owned())),
            [true, true],
            Ok(theirs)
        ),
        "the raise with its error's text, whether each other name of the recorded file holds the recorded \
         bytes, and a later load of the path"
    );
}

#[test]
fn a_log_file_renamed_or_linked_after_the_reload_s_read_refuses_the_reload_ahead_of_its_write_back()
{
    use super::watermark::DECODED;

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-displaced", 0o700);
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
        let unwritten = read.metadata().unwrap().modified().unwrap() == past;
        seen.push((case, reloaded, unwritten));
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
            ("linked", linked.clone(), true),
            ("renamed aside", renamed.clone(), true),
            ("linked and replaced", renamed, true),
            ("linked twice and replaced", linked, true),
            ("control", Ok(ours), false),
        ],
        "each case: the reload, with whether its error's text names the hard link, and whether the file the \
         reload read keeps the modification time set ahead of the reload"
    );
}

#[test]
fn a_raise_that_replaces_the_log_file_whole_leaves_a_second_name_its_file_and_bytes() {
    use std::os::unix::fs::MetadataExt;

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-replaced", 0o700);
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

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-swept", 0o700);
    let whole = Watermark::default().encode();
    for name in ["mark.tmp", "watermark.tmp"] {
        std::fs::write(directory.join(name), &whole).unwrap();
    }
    let held = std::fs::File::open(&directory).unwrap();
    let mut log = FileLog::new(directory.join("mark")).unwrap();
    let kept: Vec<String> = log
        .swept(held.as_fd())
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
    let (marks, empty) = (marked.encode(), Watermark::default().encode());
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
        let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-marked", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, staged);
        if let Some(published) = published {
            put(&log_path, published);
        }
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path.clone()).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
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
fn a_log_s_sweep_syncs_the_log_ahead_of_a_marked_stage_s_unlink_and_keeps_the_stage_where_that_sync_fails()
 {
    use std::os::fd::AsFd;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

    let mut marked = Watermark::default();
    let key = Key::Page(Shard::new(1).unwrap(), 0);
    assert_eq!(
        marked.observe(key, (Version::new(3).unwrap(), (7, 0))),
        Ok(true)
    );
    let marks = marked.encode();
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
    for outcomes in [
        vec![],
        vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))],
    ] {
        let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-synced", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, &marks);
        put(&log_path, &marks);
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path.clone()).unwrap();
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept: Vec<String> = log
            .swept(held.as_fd())
            .iter()
            .map(ToString::to_string)
            .collect();
        let reached: Vec<RecordStep> = SCRIPT
            .take()
            .unwrap()
            .reached
            .into_iter()
            .map(|(step, _)| step)
            .collect();
        let left = std::fs::read(&staging).ok();
        std::fs::remove_dir_all(&directory).unwrap();
        seen.push((kept, reached, left));
    }
    let kept = "kept the staging entry \"watermark.tmp\": its read failed: it holds marks and the sync of the \
                log \"watermark\" beside it failed: Input/output error (os error 5)";
    assert_eq!(
        seen,
        [
            (
                vec![],
                vec![
                    RecordStep::FileSync,
                    RecordStep::Unlink,
                    RecordStep::DirectoryOpen,
                    RecordStep::DirectorySync
                ],
                None
            ),
            (
                vec![kept.to_owned()],
                vec![RecordStep::FileSync],
                Some(marks)
            ),
        ],
        "(the reports, the steps in order, the stage)"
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
    let marks = marked.encode();
    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-fifo", 0o700);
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
    let mut kept = Vec::new();
    let swept = crate::bind::fixture::data_opened(&log_path, || {
        kept = log
            .swept(held.as_fd())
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
    let marks = marked.encode();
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
        let directory =
            crate::scratch::own_dir(&std::env::temp_dir(), "watermark-zero-slots", 0o700);
        let (log_path, staging) = (directory.join("watermark"), directory.join("watermark.tmp"));
        put(&staging, staged);
        if let Some(published) = published {
            put(&log_path, published);
        }
        let held = std::fs::File::open(&directory).unwrap();
        let log = FileLog::new(log_path).unwrap();
        let kept: Vec<String> = log
            .swept(held.as_fd())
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
    let (marks, empty) = (marked.encode(), Watermark::default().encode());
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
        let directory =
            crate::scratch::own_dir(&std::env::temp_dir(), "watermark-refused-live", 0o700);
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

/// [`FileLog::checked`] names the cause of each file the load refuses: a whole header of another format version
/// with that version, a changed byte and a cut file by the decoder's error, a file of another mode, and an entry
/// that is no regular file. For each of them [`WatermarkLog::load`] answers `InvalidData` with no text of its own,
/// and for an absent file both answer `NotFound`.
#[test]
fn a_refused_log_file_names_its_cause_and_the_load_answers_its_kind_alone() {
    use std::io::ErrorKind;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    use sha2::{Digest, Sha256};

    use super::Unloaded;

    let directory = crate::scratch::own_dir(&std::env::temp_dir(), "watermark-unloaded", 0o700);
    let path = directory.join("watermark");
    let log = FileLog::new(path.clone()).unwrap();
    let mark = marked(Key::Page(Shard::new(1).unwrap(), 0), 3);
    let sound = mark.encode();
    let put = |bytes: &[u8], mode: u32| {
        std::fs::remove_file(&path).ok();
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    // What the log answers for the entry in place: the cause `checked` names, in its debug form or by the kind
    // of its I/O error, and the kind of the load's error with whether that error holds no text of its own.
    let answers = || {
        let cause = log.checked().map(drop).map_err(|cause| match cause {
            Unloaded::Io(error) => format!("Io({:?})", error.kind()),
            other => format!("{other:?}"),
        });
        let load = log
            .load()
            .map(drop)
            .map_err(|error| (error.kind(), error.get_ref().is_none()));
        (cause, load)
    };

    put(&sound, 0o600);
    let loaded = (log.checked().ok(), log.load().ok());

    let later = super::WATERMARK_FORMAT + 1;
    let mut unsealed = sound.clone();
    unsealed[4..6].copy_from_slice(&later.to_be_bytes());
    let mut other_format = unsealed.clone();
    let digest = Sha256::digest(&other_format[..32]);
    other_format[32..64].copy_from_slice(&digest);
    put(&other_format, 0o600);
    let text = log.checked().err().map(|cause| cause.to_string());
    let mut seen = vec![("another format", answers())];

    let mut slot = sound.clone();
    slot[64 + 7] ^= 1;
    for (case, bytes, mode) in [
        ("a version byte under the old digest", &unsealed[..], 0o600),
        ("a changed slot byte", &slot[..], 0o600),
        ("a file cut by one slot", &sound[..sound.len() - 64], 0o600),
        ("an empty file", &[][..], 0o600),
        ("a mode of 0640", &sound[..], 0o640),
    ] {
        put(bytes, mode);
        seen.push((case, answers()));
    }
    std::fs::remove_file(&path).unwrap();
    seen.push(("an absent file", answers()));
    std::fs::create_dir(&path).unwrap();
    seen.push(("a directory", answers()));
    std::fs::remove_dir_all(&directory).unwrap();

    assert_eq!(
        loaded,
        (Some(mark.clone()), Some(mark)),
        "control: a sound file"
    );
    assert_eq!(
        text,
        Some(format!(
            "the watermark file's header is whole and names format {later}, and this build reads format {}",
            super::WATERMARK_FORMAT
        ))
    );
    let refused = Err((ErrorKind::InvalidData, true));
    let named = |cause: &str| Err(cause.to_owned());
    assert_eq!(
        seen,
        [
            (
                "another format",
                (named(&format!("Format({later})")), refused)
            ),
            (
                "a version byte under the old digest",
                (named("Bytes(Checksum)"), refused)
            ),
            ("a changed slot byte", (named("Bytes(Checksum)"), refused)),
            ("a file cut by one slot", (named("Bytes(Length)"), refused)),
            ("an empty file", (named("Bytes(Length)"), refused)),
            ("a mode of 0640", (named("Private"), refused)),
            (
                "an absent file",
                (named("Io(NotFound)"), Err((ErrorKind::NotFound, true)))
            ),
            ("a directory", (named("Entry"), refused)),
        ]
    );
}
