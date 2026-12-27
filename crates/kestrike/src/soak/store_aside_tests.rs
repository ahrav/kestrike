use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::super::*;
use super::record_mount::run_over;
use super::state;
use crate::bind::move_kept;

#[test]
fn a_move_leaves_a_staged_watermark_for_the_sweep_that_removes_it_and_takes_one_that_sweep_keeps() {
    let _live = crate::bind::fixture::Live::enter();
    let root = state("aside-log");
    let held = root.join("state");
    let store = held.join(STORE_DIR);
    for dir in [&held, &store] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    super::staged(&held.join("bind.lock"), b"");
    let (log, stage) = (store.join("watermark"), store.join("watermark.tmp"));
    let moved = store.join("watermark.tmp.legacy");
    let run = || run_move(&held);
    assert_eq!(
        [run_over(&store), run_over(&store)],
        [Ok("opened"), Ok("opened")],
        "premise: two runs over the store leave a log that holds marks"
    );
    let marks = fs::read(&log).unwrap();
    super::staged(&stage, &marks);
    let whole = run();
    let stood = (fs::read(&stage).ok(), moved.exists());
    let swept = (run_over(&store), stage.exists());
    super::staged(&stage, b"abc");
    let refused = run_over(&store);
    let cut = run();
    let aside = (stage.exists(), fs::read(&moved).ok());
    let opened = run_over(&store);
    let after = names(&store);
    fs::remove_dir_all(&root).unwrap();
    let awaited = format!(
        "left the staging entry \"watermark.tmp\" in {store:?} for the store's next open, whose sweep writes the log beside it back and removes the entry"
    );
    assert_eq!(
        (whole, stood),
        ((Ok(0), vec![awaited]), (Some(marks), false)),
        "a move that takes a whole staged watermark leaves the log beside it without the sweep's write-back"
    );
    assert_eq!(
        swept,
        (Ok("opened"), false),
        "premise: the store's own sweep removes the entry the move left"
    );
    assert!(
        refused.is_err_and(|line| line.contains("kept the staging entry \"watermark.tmp\"")),
        "premise: the store's sweep keeps a stage of three bytes and refuses the open"
    );
    assert_eq!(
        (cut.0, cut.1.len(), aside),
        (Ok(1), 1, (false, Some(b"abc".to_vec()))),
        "a move that leaves every staged watermark leaves the entry each open refuses over"
    );
    assert_eq!(opened, Ok("opened"));
    assert!(
        after.contains(&OsString::from("watermark.tmp.legacy"))
            && !after.contains(&OsString::from("watermark.tmp")),
        "{after:?}"
    );
}

fn names(dir: &Path) -> Vec<OsString> {
    let mut names: Vec<OsString> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

fn run_move(held: &Path) -> (Result<usize, crate::bind::Unmoved>, Vec<String>) {
    let mut lines = Vec::new();
    let ended = move_kept(held, &mut |line| lines.push(line));
    (ended, lines)
}

fn marks(root: &Path) -> Vec<u8> {
    let other = root.join("other");
    DirBuilder::new().mode(0o700).create(&other).unwrap();
    assert_eq!(
        [run_over(&other), run_over(&other)],
        [Ok("opened"), Ok("opened")],
        "premise: two runs over a store leave a log that holds marks"
    );
    fs::read(other.join("watermark")).unwrap()
}

#[test]
fn a_marked_stage_in_a_store_with_no_watermark_and_no_shard_record_refuses_the_run_whole() {
    let root = state("aside-last");
    let held = root.join("state");
    let store = held.join(STORE_DIR);
    for dir in [&held, &store] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    super::staged(&held.join("bind.lock"), b"");
    super::staged(&held.join("mappings.tmp"), b"abc");
    super::staged(&store.join("watermark.tmp"), &marks(&root));
    let (ended, lines) = run_move(&held);
    let after = (names(&held), names(&store));
    fs::remove_dir_all(&root).unwrap();
    let cause = format!(
        "left the staging entry \"watermark.tmp\" in {store:?}: it holds marks, and the store holds neither a watermark nor a shard record, so the store's next open would start a new watermark; {}",
        crate::bind::ESCALATE
    );
    assert_eq!(
        (ended, lines),
        (Err(crate::bind::Unmoved::Refused(vec![cause])), Vec::new()),
        "a move that takes the last marked stage of a store lets the next open start that store with an empty watermark"
    );
    assert_eq!(
        after,
        (
            ["bind.lock", "mappings.tmp", STORE_DIR]
                .map(OsString::from)
                .to_vec(),
            vec![OsString::from("watermark.tmp")]
        ),
        "a refused run renames nothing in either directory"
    );
}

#[test]
fn a_marked_stage_beside_a_log_that_cannot_be_read_refuses_the_run_whole() {
    use std::os::unix::fs::PermissionsExt;
    let _live = crate::bind::fixture::Live::enter();
    let root = state("aside-unread");
    let held = root.join("state");
    let store = held.join(STORE_DIR);
    for dir in [&held, &store] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    super::staged(&held.join("bind.lock"), b"");
    super::staged(&held.join("mappings.tmp"), b"abc");
    assert_eq!(
        [run_over(&store), run_over(&store)],
        [Ok("opened"), Ok("opened")]
    );
    let log = store.join("watermark");
    super::staged(&store.join("watermark.tmp"), &fs::read(&log).unwrap());
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable = fs::read(&log).is_err();
    let (ended, lines) = run_move(&held);
    let after = names(&held);
    let stage =
        store.join("watermark.tmp").exists() && !store.join("watermark.tmp.legacy").exists();
    fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).unwrap();
    let readable = run_move(&held);
    fs::remove_dir_all(&root).unwrap();
    if !unreadable {
        println!("not run: this user reads a file of mode 000");
        return;
    }
    let Err(crate::bind::Unmoved::Refused(causes)) = ended else {
        panic!("a move over a log that cannot be read: {ended:?}");
    };
    assert!(
        causes.len() == 1
            && causes[0].starts_with("left the staging entry \"watermark.tmp\" in ")
            && causes[0].contains(": its judgment failed: ")
            && lines.is_empty(),
        "a move that reads a failed judgment as a stage the sweep keeps renames a stage that sweep may remove: {causes:?}"
    );
    assert_eq!(
        (after, stage),
        (
            ["bind.lock", "mappings.tmp", STORE_DIR]
                .map(OsString::from)
                .to_vec(),
            true
        )
    );
    assert_eq!(readable.0, Ok(1), "{:?}", readable.1);
}
