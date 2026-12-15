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

const RUN: &str = "batch-7";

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

/// A publication replaces the record at the name, and a refused one leaves no record there. Over an entry that is no regular file `published` returns the refusal with the refusal of the entry's removal, and the entry stays. Where the publication's staging name holds another entry, `published` removes the earlier record at the name, so the checker finds none.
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
    assert_eq!(refused, "AlreadyExists; the entry's removal: IsADirectory");
    assert!(dir.join(&name).is_dir(), "the entry stays");
    assert_eq!(judged(dir), 1);
}
