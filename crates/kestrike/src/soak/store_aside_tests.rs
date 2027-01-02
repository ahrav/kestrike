use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;

use super::super::*;
use super::record_mount::run_over;
use super::state;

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

/// The store's sweep keeps `label.tmp` when it holds a truncated label record or is a directory, and either
/// entry refuses the label's next write. Once a move has taken the entry aside, that write succeeds.
#[test]
fn a_move_takes_a_staged_label_that_the_store_s_sweep_keeps_and_the_label_s_next_write_succeeds() {
    let _live = crate::bind::fixture::Live::enter();
    type Plant = fn(&Path);
    let rows: [(&str, Plant); 2] = [
        ("a label cut short", |at| {
            super::staged(at, b"kestrike-soak-label 1\nnone ")
        }),
        ("a directory", |at| {
            DirBuilder::new().mode(0o700).create(at).unwrap()
        }),
    ];
    for (case, plant) in rows {
        let root = state("aside-label");
        let held = root.join("state");
        let store = held.join(STORE_DIR);
        for dir in [&held, &store] {
            DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        super::staged(&held.join("bind.lock"), b"");
        plant(&store.join("label.tmp"));
        let planted = fs::symlink_metadata(store.join("label.tmp")).unwrap().ino();
        let dir = HeldDir::open(&store).unwrap();
        let swept: Vec<String> = LocalStore::over(dir.clone(), super::owner())
            .unwrap()
            .swept()
            .iter()
            .map(|kept| kept.located(&store, KEPT_ACT).to_string())
            .collect();
        let mut label = VolumeLabel {
            dir: dir.clone(),
            owner: super::owner(),
            kept: StoreLabel::Unrecorded,
        };
        let refused = label.write(StoreLabel::Nothing).is_err();
        let (ended, lines) = run_move(&held);
        let moved = fs::symlink_metadata(store.join("label.tmp.legacy")).map(|at| at.ino());
        let wrote = label.write(StoreLabel::Nothing);
        let read = VolumeLabel::read(&dir, super::owner());
        let after = names(&store);
        fs::remove_dir_all(&root).unwrap();
        assert!(
            swept.len() == 1
                && swept[0].starts_with("kept the staging entry \"label.tmp\" in ")
                && swept[0].ends_with(KEPT_ACT)
                && refused,
            "{case}: premise: the sweep keeps the entry, its line names the move's step, and the entry refuses a write of the label: {swept:?}"
        );
        assert_eq!(
            (ended, lines.len(), moved.ok()),
            (Ok(1), 1, Some(planted)),
            "{case}: a move that lists the store's keyed records and its watermark alone ends at 0 over the entry the store's sweep keeps and prints no line of it: {lines:?}"
        );
        assert!(wrote.is_ok(), "{case}: {wrote:?}");
        assert_eq!(read.unwrap(), Some(StoreLabel::Nothing), "{case}");
        assert_eq!(
            after,
            ["label", "label.tmp.legacy"].map(OsString::from),
            "{case}"
        );
    }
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
    crate::bind::fixture::kept_moved_once_free(held)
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
    use std::os::unix::fs::PermissionsExt;
    let root = state("aside-last");
    let held = root.join("state");
    let store = held.join(STORE_DIR);
    for dir in [&held, &store] {
        DirBuilder::new().mode(0o700).create(dir).unwrap();
    }
    super::staged(&held.join("bind.lock"), b"");
    super::staged(&held.join("mappings.tmp"), b"abc");
    let stage = store.join("watermark.tmp");
    let marks = marks(&root);
    super::staged(&stage, &marks);
    let second = root.join("second");
    let runs = [
        (0o600, "it holds marks"),
        (0o644, "it stands at mode 0644, so its marks go unread"),
        (0o600, "it has 2 names, so its marks go unread"),
        (
            0o600,
            "its bytes are no table that this build stages, so its marks go unread",
        ),
        (
            0o600,
            "no build stages a watermark under that spelling, so its marks go unread",
        ),
    ]
    .map(|(mode, holds)| {
        fs::set_permissions(&stage, fs::Permissions::from_mode(mode)).unwrap();
        if holds.contains("names") {
            fs::hard_link(&stage, &second).unwrap();
        }
        if holds.contains("no table") {
            fs::write(&stage, &marks[..marks.len() - 1]).unwrap();
        }
        if holds.contains("spelling") {
            fs::remove_file(&stage).unwrap();
            super::staged(&store.join("watermark.TMP"), &marks);
        }
        let ended = run_move(&held);
        if second.exists() {
            fs::remove_file(&second).unwrap();
        }
        (holds, ended, (names(&held), names(&store)))
    });
    fs::remove_dir_all(&root).unwrap();
    for (holds, ended, after) in runs {
        let name = match holds.contains("spelling") {
            true => "watermark.TMP",
            false => "watermark.tmp",
        };
        let cause = format!(
            "left the staging entry {name:?} in {store:?}: {holds}, and the store holds neither a watermark nor a shard record, so the store's next open would start a new watermark; {}",
            crate::bind::ESCALATE
        );
        assert_eq!(
            ended,
            (Err(crate::bind::Unmoved::Refused(vec![cause])), Vec::new()),
            "a move that takes the last marked stage of a store lets the next open start that store with an empty watermark"
        );
        assert_eq!(
            after,
            (
                ["bind.lock", "mappings.tmp", STORE_DIR]
                    .map(OsString::from)
                    .to_vec(),
                vec![OsString::from(name)]
            ),
            "a refused run renames nothing in either directory: {holds}"
        );
    }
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
