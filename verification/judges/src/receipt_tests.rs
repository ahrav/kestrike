use std::fs;
use std::io;

use serde_json::json;

use super::*;
use crate::phase::tests::fresh;

#[test]
fn a_receipt_outside_the_root_is_published_once_beside_its_evidence() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("receipt.json");
    let target = target(&root, &file).expect("a new receipt outside the root");
    assert_eq!(
        target.evidence(),
        scratch
            .path()
            .canonicalize()
            .expect("the scratch directory")
            .join("receipt.json.evidence")
    );
    reserve(&target).expect("the evidence directory");
    assert!(
        reserve(&target).is_err(),
        "the evidence directory is made once"
    );
    publish(&target, &json!({"key": 1})).expect("the receipt");
    assert_eq!(
        fs::read_to_string(&file).expect("the receipt"),
        "{\n  \"key\": 1\n}\n"
    );
    let detail = publish(&target, &json!({"key": 2}))
        .expect_err("a second publish")
        .detail;
    assert!(detail.contains("took a publish already"), "{detail}");
    assert_eq!(
        fs::read_to_string(&file).expect("the receipt"),
        "{\n  \"key\": 1\n}\n"
    );
    let staged: Vec<_> = fs::read_dir(scratch.path())
        .expect("the directory")
        .collect();
    assert_eq!(
        staged.len(),
        3,
        "the root, the receipt and its evidence alone stand"
    );
}

#[test]
fn a_receipt_that_exists_lies_in_the_root_or_names_no_file_is_refused() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir_all(root.join("verification")).expect("a root");
    let taken = scratch.path().join("taken.json");
    fs::write(&taken, "{}").expect("a taken receipt");
    let cases = [
        (taken, "taken.json exists"),
        (root.join("verification/receipt.json"), "lies in the root"),
        (root.join("receipt.json"), "lies in the root"),
        (
            scratch.path().join("absent/receipt.json"),
            "the receipt's directory",
        ),
        (scratch.path().join("dir/"), "names no file"),
    ];
    for (file, reason) in cases {
        let detail = target(&root, &file).err().map(failed).unwrap_or_default();
        assert!(detail.contains(reason), "{}: {detail}", file.display());
    }
    let alias = root.join("verification/..");
    let detail = target(&alias, &root.join("aliased.json"))
        .err()
        .map(failed)
        .unwrap_or_default();
    assert!(detail.contains("lies in the root"), "alias: {detail}");
    let linked = scratch.path().join("linked-root");
    std::os::unix::fs::symlink(&root, &linked).expect("a link to the root");
    let detail = target(&linked, &root.join("linked.json"))
        .err()
        .map(failed)
        .unwrap_or_default();
    assert!(detail.contains("lies in the root"), "link: {detail}");
    let detail = target(
        &scratch.path().join("absent-root"),
        &scratch.path().join("r.json"),
    )
    .err()
    .map(failed)
    .unwrap_or_default();
    assert!(detail.contains("the root"), "absent root: {detail}");
    for name in ["new/.", "new/..", "."] {
        let detail = target(&root, &scratch.path().join(name))
            .err()
            .map(failed)
            .unwrap_or_default();
        assert!(detail.contains("names no file"), "{name}: {detail}");
    }
}

#[test]
fn the_evidence_directory_is_private_and_a_replay_publishes_without_one() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let live = target(&root, &scratch.path().join("live.json")).expect("a target");
    reserve(&live).expect("the evidence directory");
    let mode = fs::metadata(live.evidence())
        .expect("its metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    publish(&live, &json!({"key": 1})).expect("a live receipt");
    let replay = target(&root, &scratch.path().join("replay.json")).expect("a target");
    publish(&replay, &json!({"key": 2})).expect("a replay's receipt");
    assert!(!replay.evidence().exists());
    assert_eq!(
        fs::read_to_string(scratch.path().join("replay.json")).expect("the receipt"),
        "{\n  \"key\": 2\n}\n"
    );
}

#[test]
fn a_receipt_is_published_beside_stale_or_long_names() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("receipt.json");
    let stale = format!("receipt.json.{}.staged", std::process::id());
    fs::write(scratch.path().join(stale), "stale").expect("a stale staged file");
    let stood = target(&root, &file).expect("a target");
    publish(&stood, &json!({"key": 1})).expect("a receipt beside a stale name");
    let long = scratch.path().join(format!("{}.json", "r".repeat(250)));
    let stood = target(&root, &long).expect("a target");
    publish(&stood, &json!({"key": 1})).expect("a receipt of a long name");
    assert!(long.is_file());
}

#[test]
fn a_directory_the_judge_cannot_open_is_refused_before_any_name_stands() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` reads the process's effective user id.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let shut = scratch.path().join("shut");
    fs::create_dir(&shut).expect("a directory");
    let file = shut.join("receipt.json");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o300)).expect("write and search");
    let targeted = target(&root, &file).err().map(failed);
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).expect("the mode again");
    let detail = targeted.expect("a directory the judge cannot open");
    assert!(detail.contains("the receipt's directory"), "{detail}");
    assert_eq!(fs::read_dir(&shut).expect("the directory").count(), 0);
}

fn failing(_: &File) -> io::Result<()> {
    Err(io::Error::other("a failed sync"))
}

#[test]
fn an_evidence_directory_that_cannot_sync_or_was_replaced_leaves_no_receipt() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("unsynced.json");
    let stood = target(&root, &file).expect("a target");
    reserve(&stood).expect("the evidence directory");
    let syncs = Syncs {
        evidence: failing,
        ..SYNCS
    };
    let detail = published(&stood, &json!({"key": 1}), syncs)
        .expect_err("an unsynced evidence directory")
        .detail;
    assert!(
        detail.contains("the evidence directory: a failed sync"),
        "{detail}"
    );
    assert!(!file.exists(), "no receipt stands");
    let file = scratch.path().join("replaced.json");
    let stood = target(&root, &file).expect("a target");
    reserve(&stood).expect("the evidence directory");
    let shelf = scratch.path().join("replaced.json.evidence");
    fs::rename(&shelf, scratch.path().join("moved")).expect("the directory moves");
    fs::write(&shelf, "a file").expect("a file in its place");
    let detail = publish(&stood, &json!({"key": 1}))
        .expect_err("a replaced evidence directory")
        .detail;
    assert!(
        detail.contains("is another than the judge made"),
        "{detail}"
    );
    assert!(!file.exists(), "no receipt stands");
}

#[test]
fn a_directory_sync_that_fails_after_the_link_removes_the_receipt_again() {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn first(dir: &File) -> io::Result<()> {
        match CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Err(io::Error::other("a failed sync")),
            _ => dir.sync_all(),
        }
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("linked.json");
    let stood = target(&root, &file).expect("a target");
    let syncs = Syncs {
        dir: first,
        ..SYNCS
    };
    let detail = published(&stood, &json!({"key": 1}), syncs)
        .expect_err("an unsynced directory")
        .detail;
    assert!(
        detail.contains(
            "did not sync after the link (a failed sync), and the judge removed it again"
        ),
        "{detail}"
    );
    assert!(
        !file.exists(),
        "no receipt stands beside the judge's refusal"
    );
    assert_eq!(
        CALLS.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the removal synced"
    );
    assert_eq!(rollbacks(scratch.path()), 0, "the rollback directory goes");
}

static REPLACED: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

#[test]
fn a_rollback_leaves_a_file_that_replaced_the_receipt() {
    fn replacing(_: &File) -> io::Result<()> {
        let path = REPLACED
            .lock()
            .map_err(|_| io::Error::other("a poisoned lock"))?
            .clone();
        if let Some(path) = path {
            let staged = path.with_extension("other");
            fs::write(&staged, "another\n")?;
            fs::rename(&staged, &path)?;
        }
        Err(io::Error::other("a failed sync"))
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("replaced.json");
    let stood = target(&root, &file).expect("a target");
    *REPLACED.lock().expect("the lock") = Some(file.clone());
    let syncs = Syncs {
        dir: replacing,
        ..SYNCS
    };
    let detail = published(&stood, &json!({"key": 1}), syncs)
        .expect_err("an unsynced directory")
        .detail;
    assert!(
        detail.contains("another file stood at its name, which the judge put back"),
        "{detail}"
    );
    assert_eq!(
        fs::read_to_string(&file).expect("the replacement"),
        "another\n"
    );
    assert_eq!(rollbacks(scratch.path()), 0, "the rollback directory goes");
}

fn rollbacks(dir: &std::path::Path) -> usize {
    fs::read_dir(dir)
        .expect("the directory")
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|entry| entry.file_name().to_string_lossy().contains(".rollback."))
        })
        .count()
}

#[test]
fn a_receipt_is_linked_into_the_directory_its_target_opened() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let first = scratch.path().join("first");
    fs::create_dir(&first).expect("a directory");
    let stood = target(&root, &first.join("receipt.json")).expect("a target");
    let moved = scratch.path().join("moved");
    fs::rename(&first, &moved).expect("the directory moves");
    fs::create_dir(&first).expect("another directory at its old name");
    publish(&stood, &json!({"key": 1})).expect("the receipt");
    assert!(
        moved.join("receipt.json").is_file(),
        "the receipt stands in the opened directory"
    );
    assert!(
        !first.join("receipt.json").exists(),
        "the new directory holds no receipt"
    );
}

#[test]
fn a_relative_root_is_resolved_before_it_holds_a_receipt() {
    for (root, file) in [
        (".", "src/absent-receipt.json"),
        ("src/..", "absent-receipt.json"),
        ("src", "src/../src/absent-receipt.json"),
    ] {
        let detail = target(Path::new(root), Path::new(file))
            .err()
            .map(failed)
            .unwrap_or_default();
        assert!(
            detail.contains("lies in the root"),
            "{root} {file}: {detail}"
        );
    }
}

#[test]
fn records_land_in_the_evidence_directory_reserve_made_after_its_parent_moves() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let first = scratch.path().join("first");
    fs::create_dir(&first).expect("a directory");
    let stood = target(&root, &first.join("receipt.json")).expect("a target");
    reserve(&stood).expect("the evidence directory");
    let moved = scratch.path().join("moved");
    fs::rename(&first, &moved).expect("the directory moves");
    fs::create_dir_all(first.join("receipt.json.evidence")).expect("a replacement shelf");
    record(&stood.evidence(), &json!({"row": 1})).expect("a record");
    assert!(moved.join("receipt.json.evidence/record.json").is_file());
    assert!(!first.join("receipt.json.evidence/record.json").exists());
    publish(&stood, &json!({"key": 1})).expect("the receipt");
    assert!(moved.join("receipt.json").is_file());
}

#[test]
fn a_target_takes_one_publish_and_a_record_holds_what_a_replay_reads() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("once.json");
    let stood = target(&root, &file).expect("a target");
    fn failing(_: &File) -> io::Result<()> {
        Err(io::Error::other("a failed sync"))
    }
    let syncs = Syncs {
        dir: failing,
        ..SYNCS
    };
    assert!(published(&stood, &json!({"key": 1}), syncs).is_err());
    let verdict = publish(&stood, &json!({"key": 1})).expect_err("a second publish");
    assert_eq!(verdict.outcome, crate::Outcome::ToolFailure);
    assert!(
        verdict.detail.contains("took a publish already"),
        "{}",
        verdict.detail
    );
    assert!(!file.exists());
    let dir = scratch.path().join("evidence");
    fs::create_dir(&dir).expect("a directory");
    let wide = Value::Array(vec![Value::Null; crate::ledger::VALUE_LIMIT]);
    let detail = record(&dir, &wide)
        .expect_err("a record past the values")
        .detail;
    assert!(detail.contains("passes what a replay reads"), "{detail}");
    assert!(!dir.join("record.json").exists());
    record(&dir, &json!({"row": "a"})).expect("a record");
    assert!(crate::ledger::json(&dir.join("record.json")).is_ok());
}

fn failed(verdict: crate::Verdict) -> String {
    assert_eq!(
        verdict.outcome,
        crate::Outcome::ToolFailure,
        "{}",
        verdict.detail
    );
    verdict.detail
}

#[test]
fn a_file_size_limit_below_a_record_or_receipt_refuses_it() {
    assert!(fits(4096, libc::RLIM_INFINITY));
    assert!(fits(4096, 4096));
    assert!(!fits(4097, 4096));
    assert!(!fits(1, 0));
    room(1 << 20, "record").expect("this worker's file-size limit is infinite or large");
}

#[test]
fn each_rollback_names_what_became_of_the_receipt() {
    static REMOVED: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);
    fn removing(_: &File) -> io::Result<()> {
        let path = REMOVED
            .lock()
            .map_err(|_| io::Error::other("a poisoned lock"))?
            .clone();
        if let Some(path) = path {
            fs::remove_file(&path)?;
        }
        Err(io::Error::other("a failed sync"))
    }
    fn never(_: &File) -> io::Result<()> {
        Err(io::Error::other("a failed sync"))
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("removed.json");
    let stood = target(&root, &file).expect("a target");
    *REMOVED.lock().expect("the lock") = Some(file.clone());
    let syncs = Syncs {
        dir: removing,
        ..SYNCS
    };
    let detail = failed(published(&stood, &json!({"key": 1}), syncs).expect_err("a removal"));
    assert!(
        detail.ends_with("and another process removed it"),
        "{detail}"
    );
    let file = scratch.path().join("unsynced.json");
    let stood = target(&root, &file).expect("a target");
    let syncs = Syncs {
        dir: never,
        ..SYNCS
    };
    let detail = failed(published(&stood, &json!({"key": 1}), syncs).expect_err("no sync"));
    assert!(
        detail.ends_with("the judge removed it again, and that removal did not sync"),
        "{detail}"
    );
    assert!(!file.exists());
    assert_eq!(rollbacks(scratch.path()), 0);
}

#[test]
fn an_evidence_or_directory_sync_that_fails_before_the_link_leaves_no_receipt() {
    fn never(_: &File) -> io::Result<()> {
        Err(io::Error::other("a failed sync"))
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    for (name, syncs) in [
        (
            "evidence.json",
            Syncs {
                evidence: never,
                ..SYNCS
            },
        ),
        (
            "dir.json",
            Syncs {
                dir: never,
                ..SYNCS
            },
        ),
    ] {
        let file = scratch.path().join(name);
        let stood = target(&root, &file).expect("a target");
        reserve(&stood).expect("the evidence directory");
        let detail = failed(published(&stood, &json!({"key": 1}), syncs).expect_err("a sync"));
        assert!(
            detail.contains("the evidence directory: a failed sync"),
            "{name}: {detail}"
        );
        assert!(!file.exists(), "{name}");
    }
}

#[test]
fn a_link_at_the_receipt_or_its_evidence_name_is_refused() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let dangling = scratch.path().join("dangling.json");
    std::os::unix::fs::symlink(scratch.path().join("none"), &dangling).expect("a link");
    let detail = failed(target(&root, &dangling).err().expect("a link at FILE"));
    assert!(!detail.is_empty());
    let file = scratch.path().join("shelved.json");
    let stood = target(&root, &file).expect("a target");
    std::os::unix::fs::symlink(scratch.path(), scratch.path().join("shelved.json.evidence"))
        .expect("a link at FILE.evidence");
    let detail = failed(reserve(&stood).expect_err("a link at the evidence name"));
    assert!(detail.contains("File exists"), "{detail}");
}

#[test]
fn a_rollback_that_cannot_make_its_directory_names_the_error() {
    fn never(_: &File) -> io::Result<()> {
        Err(io::Error::other("a failed sync"))
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("taken.json");
    let stood = target(&root, &file).expect("a target");
    let hold = scratch
        .path()
        .join(format!(".taken.json.rollback.{}", std::process::id()));
    fs::write(&hold, "").expect("a file at the rollback name");
    let syncs = Syncs {
        dir: never,
        ..SYNCS
    };
    let detail = failed(published(&stood, &json!({"key": 1}), syncs).expect_err("no sync"));
    assert!(
        detail.contains("it stands, since the judge could not make")
            && detail.ends_with("File exists (os error 17)"),
        "{detail}"
    );
    assert!(file.exists());
}
