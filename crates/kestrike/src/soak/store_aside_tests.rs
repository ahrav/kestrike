use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::super::*;
use super::record_mount::run_over;
use super::state;
use crate::bind::move_kept;

#[test]
fn a_move_leaves_a_staged_watermark_for_the_sweep_that_removes_it_and_takes_one_that_sweep_keeps() {
    let root = state("aside-log");
    let held = root.join("state");
    let store = held.join(STORE_DIR);
    for dir in [&held, &store] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    super::staged(&held.join("bind.lock"), b"");
    let (log, stage) = (store.join("watermark"), store.join("watermark.tmp"));
    let moved = store.join("watermark.tmp.legacy");
    let names = |dir: &Path| {
        let mut names: Vec<OsString> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let run = || {
        let mut lines = Vec::new();
        let ended = move_kept(&held, &mut |line| lines.push(line));
        (ended, lines)
    };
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
