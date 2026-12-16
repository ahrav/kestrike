//! The record's name in the state directory: what an admitted run retires there, and what a publication leaves.

use std::ffi::OsString;
use std::path::Path;

use super::super::cell::owner::Opened;
use super::super::cell::state;
use super::judged::judging;
use super::judged_tests::{given, opened};
use super::record::{self, published, retired};
use super::requests::Row;
use super::run_tests::Scratch;
use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

const RUN: &str = "batch-7";

/// Runs `act` under a script of the record's filesystem steps: `outcomes` fail their steps and `observe` runs as each step is reached. Returns what `act` returned and the steps reached.
fn scripted<T>(
    outcomes: Vec<(RecordStep, Scripted)>,
    observe: Box<dyn FnMut(RecordStep)>,
    act: impl FnOnce() -> T,
) -> (T, Vec<RecordStep>) {
    let script = Script {
        outcomes,
        reached: Vec::new(),
        observe,
    };
    SCRIPT.with(|slot| *slot.borrow_mut() = Some(script));
    let value = act();
    let script = SCRIPT.with(|slot| slot.borrow_mut().take());
    let reached = script.expect("the script this call set").reached;
    (value, reached.into_iter().map(|(at, _)| at).collect())
}

/// The record's name is `cell-batch.<run>.<cycle>`, the name the usage texts state.
#[test]
fn the_record_is_named_for_its_run_and_cycle() {
    assert_eq!(record::name("batch-7", 4), "cell-batch.batch-7.4");
    assert_eq!(record::name("a.b", 0), "cell-batch.a.b.0");
}

/// The checker's status for cycle 4 of the run in `dir`.
fn judged(dir: &Path) -> i32 {
    let var = |name: &str| -> Option<OsString> {
        match name {
            "KESTRIKE_CELL_RUN" => Some(RUN.into()),
            "KESTRIKE_CELL_CYCLE" => Some("4".into()),
            "KESTRIKE_CELL_STATE" => Some(dir.into()),
            _ => None,
        }
    };
    judging(&var, &mut Vec::new())
}

/// An admitted run retires the record an earlier run of its run and cycle left, so a run that is cut leaves no record for the checker. A published record is gone behind `retired` and the checker then finds none, another cycle's record stays, an absent name is no refusal, and an entry that is no regular file is refused and stays.
#[test]
fn an_earlier_record_is_retired_and_an_entry_that_is_no_file_is_refused() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    assert_eq!(retired(dir, &name), Ok(()), "no record stands");
    let whole = given(Row::Hit, dir);
    let lines = ("BATCH {\"row\": \"hit\"}", "WORK 0a1b2c3d");
    let line = record::line(&whole, &opened(Opened::Warm), lines, false);
    let other = record::name(RUN, 5);
    assert_eq!(published(dir, &name, &line), Ok(()));
    assert_eq!(published(dir, &other, &line), Ok(()));
    assert_eq!(state::read(dir, &name).unwrap().as_ref(), Some(&line));
    assert_eq!(judged(dir), 0, "the earlier run's record reads ok");
    assert_eq!(retired(dir, &name), Ok(()));
    assert_eq!(state::read(dir, &name).unwrap(), None, "the record is gone");
    assert_eq!(judged(dir), 1, "no record of the cycle stands");
    assert_eq!(state::read(dir, &other).unwrap().as_ref(), Some(&line));
    std::fs::create_dir(dir.join(&name)).unwrap();
    let refused = format!("{name}: no regular file");
    assert_eq!(retired(dir, &name), Err(refused));
    assert!(dir.join(&name).is_dir(), "the entry stays");
}

/// A publication replaces the record at the name, and a refused one leaves no record there. Over an entry that is no regular file `published` returns the refusal with the refusal of the entry's retirement, and the entry stays: a directory, and a symbolic link with the file it names. Where the publication's staging name holds another entry, `published` removes the earlier record at the name, so the checker finds none.
#[test]
fn a_refused_publication_leaves_no_record() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    assert_eq!(published(dir, &name, "{}\n"), Ok(()));
    assert_eq!(published(dir, &name, "[]\n"), Ok(()));
    assert_eq!(state::read(dir, &name).unwrap().as_deref(), Some("[]\n"));
    let whole = given(Row::Hit, dir);
    let lines = ("BATCH {\"row\": \"hit\"}", "WORK 0a1b2c3d");
    let line = record::line(&whole, &opened(Opened::Warm), lines, false);
    assert_eq!(published(dir, &name, &line), Ok(()));
    assert_eq!(judged(dir), 0);
    std::fs::create_dir(dir.join(format!("{name}.tmp"))).unwrap();
    let refused = published(dir, &name, &line).unwrap_err();
    assert_eq!(refused, "AlreadyExists", "a foreign staging entry");
    assert_eq!(state::read(dir, &name).unwrap(), None, "the earlier record");
    assert_eq!(judged(dir), 1);
    std::fs::create_dir(dir.join(&name)).unwrap();
    let refused = published(dir, &name, &line).unwrap_err();
    let kept = format!("AlreadyExists; the entry's removal: {name}: no regular file");
    assert_eq!(refused, kept);
    assert!(dir.join(&name).is_dir(), "the entry stays");
    assert_eq!(judged(dir), 1);
    let linked = record::name(RUN, 6);
    let aside = dir.join("aside");
    std::fs::write(&aside, &line).unwrap();
    std::os::unix::fs::symlink(&aside, dir.join(&linked)).unwrap();
    let refused = published(dir, &linked, &line).unwrap_err();
    let kept = format!("AlreadyExists; the entry's removal: {linked}: no regular file");
    assert_eq!(refused, kept, "a link at the name");
    let entry = std::fs::symlink_metadata(dir.join(&linked)).unwrap();
    assert!(entry.file_type().is_symlink(), "the link stays");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), line);
}

/// Another writer's file that the publication finds at the name behind its rename stays: `published` returns the publication's refusal with no removal, and the checker reads that writer's bytes.
#[test]
fn another_writer_s_file_at_the_name_stays_behind_a_refused_publication() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path().to_owned(), record::name(RUN, 4));
    let whole = given(Row::Hit, &dir);
    let lines = ("BATCH {\"row\": \"hit\"}", "WORK 0a1b2c3d");
    let line = record::line(&whole, &opened(Opened::Warm), lines, false);
    let staged = dir.join(format!("{name}.tmp"));
    let observe = Box::new(move |at: RecordStep| {
        if at == RecordStep::Rename {
            std::fs::remove_file(&staged).unwrap();
            std::fs::write(&staged, "another writer's\n").unwrap();
        }
    });
    let (refused, reached) = scripted(Vec::new(), observe, || published(&dir, &name, &line));
    assert!(reached.contains(&RecordStep::Rename), "{reached:?}");
    assert_eq!(refused, Err("Other".to_owned()), "no removal");
    let stands = state::read(&dir, &name).unwrap();
    assert_eq!(stands.as_deref(), Some("another writer's\n"));
}

/// A publication that fails behind its rename leaves no record: where the directory's sync fails, the record the rename installed is retired and the checker finds none. A retirement whose removal fails is refused with the record standing.
#[test]
fn a_publication_that_fails_behind_its_rename_leaves_no_record() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name(RUN, 4));
    let whole = given(Row::Hit, dir);
    let lines = ("BATCH {\"row\": \"hit\"}", "WORK 0a1b2c3d");
    let line = record::line(&whole, &opened(Opened::Warm), lines, false);
    let unsynced = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let observe = Box::new(|_: RecordStep| {});
    let (refused, reached) = scripted(unsynced, observe, || published(dir, &name, &line));
    let renamed = reached.iter().position(|at| *at == RecordStep::Rename);
    let synced = reached
        .iter()
        .position(|at| *at == RecordStep::DirectorySync);
    assert!(renamed.is_some() && renamed < synced, "{reached:?}");
    let refused = refused.unwrap_err();
    assert!(!refused.contains("the entry's removal"), "{refused}");
    assert_eq!(state::read(dir, &name).unwrap(), None, "no record stands");
    assert_eq!(judged(dir), 1);
    assert_eq!(published(dir, &name, &line), Ok(()));
    let kept = vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
    let unmoved = Box::new(|_: RecordStep| {});
    let (refused, reached) = scripted(kept, unmoved, || retired(dir, &name));
    assert!(reached.contains(&RecordStep::Unlink), "{reached:?}");
    assert_eq!(refused, Err(format!("{name}: PermissionDenied")));
    assert_eq!(state::read(dir, &name).unwrap().as_ref(), Some(&line));
}
