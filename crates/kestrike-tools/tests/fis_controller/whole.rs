//! The whole-file write: each state of the name, a failure at steps 3, 5 and 6 and at step 8, and
//! the directories a write makes and syncs. The failures of step 4 and of the close are unit rows
//! beside the write. Each row's error text, the file's text and the
//! directory's entries after the write are the write's steps' on each arrangement.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use kestrike_tools::fis_controller::write_file;
use kestrike_tools::host_stop::{Delivered, Record};

use crate::fis_support::steps::{Steps, Write1};
use crate::fis_support::{Scratch, listing};

/// The outcome of one write: its error, the file's text where a regular file stands at the name, and
/// the directory's entries.
#[derive(Debug, PartialEq)]
struct Outcome {
    error: Option<String>,
    content: Option<String>,
    listing: Vec<String>,
}

fn outcome(directory: &Path, target: &Path, result: Result<(), String>) -> Outcome {
    let regular = fs::symlink_metadata(target).is_ok_and(|metadata| metadata.is_file());
    Outcome {
        error: result.err(),
        content: regular.then(|| fs::read_to_string(target).expect("the file reads")),
        listing: listing(directory),
    }
}

/// The outcome a row expects. `error` names the scratch directory as `<d>`, and [`Scratch::filled`]
/// fills it.
fn expected(
    scratch: &Scratch,
    error: Option<&str>,
    content: Option<&str>,
    listing: &[&str],
) -> Outcome {
    Outcome {
        error: error.map(|text| scratch.filled(text)),
        content: content.map(str::to_owned),
        listing: listing.iter().map(|name| (*name).to_owned()).collect(),
    }
}

/// A directory `write-<name>` under the scratch directory and the path `f.json` in it.
fn place(scratch: &Scratch, name: &str) -> (PathBuf, PathBuf) {
    let directory = scratch.path().join(format!("write-{name}"));
    fs::create_dir(&directory).expect("the directory is made");
    let target = directory.join("f.json");
    (directory, target)
}

fn written(files: &Steps, target: &Path) -> Result<(), String> {
    write_file(files, &mut Record::new(&Delivered::new()), target, "new\n")
        .map_err(|error| error.to_string())
}

#[test]
fn the_published_file_is_the_file_that_was_synced() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("write-identity");
    let entry = |path: &Path| {
        let found = fs::symlink_metadata(path).expect("the entry stands");
        assert!(found.is_file(), "a regular file stands at the name");
        (found.dev(), found.ino())
    };
    for previous in [false, true] {
        let (_, target) = place(&scratch, &format!("identity-{previous}"));
        let before = previous.then(|| {
            fs::write(&target, "old").expect("the file is written");
            entry(&target)
        });
        let files = Steps::default();
        written(&files, &target).expect("the write passes");
        let published = entry(&target);
        assert_eq!(
            *files.synced_files.borrow(),
            [published],
            "previous {previous}: one sync, of the file now at the name"
        );
        assert_ne!(Some(published), before, "the previous file is replaced");
        assert_eq!(fs::read_to_string(&target).expect("reads"), "new\n");
    }
}

/// An absent name, a present file and a partial file a killed write left each end with the new text
/// alone at the name.
#[test]
fn a_write_puts_the_new_text_whole_at_the_name() {
    let scratch = Scratch::new("write-states");
    for (name, prepare) in [
        ("absent", None),
        ("present", Some(("f.json", "old"))),
        ("partial", Some(("f.json.partial", "junk"))),
    ] {
        let (directory, target) = place(&scratch, name);
        if let Some((file, text)) = prepare {
            fs::write(directory.join(file), text).expect("the file is written");
        }
        let got = outcome(&directory, &target, written(&Steps::default(), &target));
        assert_eq!(
            got,
            expected(&scratch, None, Some("new\n"), &["f.json"]),
            "{name}"
        );
    }
}

/// A link at the name, to a file or to nothing, is the error `ELOOP`: the link and its target stay
/// and no partial file is made; a stale partial file beside it stays as it was.
#[test]
fn a_link_at_the_name_is_refused_and_left_as_it_stands() {
    let scratch = Scratch::new("write-link");
    let (directory, target) = place(&scratch, "link");
    fs::write(directory.join("target"), "kept").expect("the target is written");
    symlink(directory.join("target"), &target).expect("the link is made");
    let got = outcome(&directory, &target, written(&Steps::default(), &target));
    let refusal = "[Errno 40] Too many levels of symbolic links: '<d>/write-link/f.json'";
    assert_eq!(
        got,
        expected(&scratch, Some(refusal), None, &["f.json@", "target"])
    );
    assert_eq!(
        fs::read_to_string(directory.join("target")).expect("reads"),
        "kept"
    );
    let (directory, target) = place(&scratch, "dangling");
    symlink(directory.join("nowhere"), &target).expect("the link is made");
    let got = outcome(&directory, &target, written(&Steps::default(), &target));
    let refusal = "[Errno 40] Too many levels of symbolic links: '<d>/write-dangling/f.json'";
    assert_eq!(got, expected(&scratch, Some(refusal), None, &["f.json@"]));
    let (directory, target) = place(&scratch, "stale");
    fs::write(directory.join("target"), "kept").expect("the target is written");
    symlink(directory.join("target"), &target).expect("the link is made");
    let partial = directory.join("f.json.partial");
    fs::write(&partial, b"stale prefix").expect("the partial is planted");
    let got = outcome(&directory, &target, written(&Steps::default(), &target));
    let refusal = "[Errno 40] Too many levels of symbolic links: '<d>/write-stale/f.json'";
    assert_eq!(
        got,
        expected(
            &scratch,
            Some(refusal),
            None,
            &["f.json.partial", "f.json@", "target"]
        ),
        "the refusal comes before the stale partial file is removed"
    );
    assert_eq!(
        fs::read(&partial).expect("the partial remains").as_slice(),
        b"stale prefix"
    );
}

/// A failure at step 3 (a directory at the partial name), step 5 (the file's sync) or step 6 (a
/// directory at the name) returns the system's error and leaves the previous
/// version at the name; the partial file the write made is removed, and an entry it could not remove
/// stays.
#[test]
fn a_write_that_fails_leaves_the_previous_version_and_no_partial_file() {
    // The scratch directory's name holds a single quote, so each error's quoted path stands
    // between double quotes.
    let scratch = Scratch::new("write's-failures");
    let (directory, target) = place(&scratch, "step3");
    fs::write(&target, "old").expect("the file is written");
    fs::create_dir(directory.join("f.json.partial")).expect("the directory is made");
    let got = outcome(&directory, &target, written(&Steps::default(), &target));
    let error = "[Errno 21] Is a directory: '<d>/write-step3/f.json.partial'";
    assert_eq!(
        got,
        expected(
            &scratch,
            Some(error),
            Some("old"),
            &["f.json", "f.json.partial/"]
        )
    );

    let (directory, target) = place(&scratch, "step5");
    fs::write(&target, "old").expect("the file is written");
    let files = Steps {
        file_sync: true,
        probe: Some(directory.join("f.json.partial")),
        ..Steps::default()
    };
    let got = outcome(&directory, &target, written(&files, &target));
    assert_eq!(
        got,
        expected(
            &scratch,
            Some("[Errno 5] Input/output error"),
            Some("old"),
            &["f.json"]
        )
    );
    assert_eq!(
        *files.probed.borrow(),
        Some(true),
        "the partial file stood when its sync failed, and the failure removed it"
    );

    let (directory, target) = place(&scratch, "step6");
    fs::create_dir(&target).expect("the directory is made");
    fs::write(target.join("inner"), "x").expect("the file is written");
    let got = outcome(&directory, &target, written(&Steps::default(), &target));
    let error =
        "[Errno 21] Is a directory: '<d>/write-step6/f.json.partial' -> '<d>/write-step6/f.json'";
    assert_eq!(got, expected(&scratch, Some(error), None, &["f.json/"]));
    assert_eq!(
        listing(&target),
        ["inner"],
        "the directory at the name keeps its entry"
    );
}

/// A `mkdir` that fails because another maker's directory stands at the path goes on: the parent is
/// synced and the file written. Control: the same `EEXIST` with no directory there fails the write
/// with the `mkdir`'s error.
#[test]
fn a_directory_another_maker_made_first_is_taken() {
    let scratch = Scratch::new("write-raced");
    for made in [true, false] {
        let base = scratch.path().join(format!("raced-{made}"));
        fs::create_dir(&base).expect("the directory is made");
        let target = base.join("sub/f.json");
        let files = Steps {
            mkdir: Some((base.join("sub"), made)),
            ..Steps::default()
        };
        let result = written(&files, &target);
        if made {
            assert_eq!(result, Ok(()));
            let steps = files.steps(&scratch);
            let raced = "mkdir <d>/raced-true/sub";
            let synced = "sync <d>/raced-true";
            let after = steps
                .iter()
                .position(|step| *step == raced)
                .expect("the raced mkdir is logged");
            assert!(
                steps[after..].iter().any(|step| step == synced),
                "the parent is synced after the raced mkdir: {steps:?}"
            );
            assert_eq!(fs::read_to_string(&target).expect("reads"), "new\n");
        } else {
            let error = result.expect_err("the write fails");
            assert_eq!(
                error,
                scratch.filled("[Errno 17] File exists: '<d>/raced-false/sub'")
            );
        }
    }
}

/// A failed sync of the parent after the rename returns its error with the new file at the name: a
/// failed open names the directory, a failed sync names none.
#[test]
fn a_failed_sync_of_the_directory_returns_with_the_new_file_in_place() {
    let scratch = Scratch::new("write-step8");
    let (directory, target) = place(&scratch, "step8");
    fs::write(&target, "old").expect("the file is written");
    let files = Steps {
        directory_sync: Some(directory.clone()),
        at_sync: Some(target.clone()),
        ..Steps::default()
    };
    let got = outcome(&directory, &target, written(&files, &target));
    assert_eq!(
        got,
        expected(
            &scratch,
            Some("[Errno 5] Input/output error"),
            Some("new\n"),
            &["f.json"]
        )
    );
    assert_eq!(
        *files.seen_at_sync.borrow(),
        [Some(b"new\n".to_vec())],
        "the rename stood before the directory's sync"
    );
    let (directory, target) = place(&scratch, "step8-open");
    fs::write(&target, "old").expect("the file is written");
    let files = Steps {
        open: Some(directory.clone()),
        ..Steps::default()
    };
    let got = outcome(&directory, &target, written(&files, &target));
    let error = "[Errno 13] Permission denied: '<d>/write-step8-open'";
    assert_eq!(
        got,
        expected(&scratch, Some(error), Some("new\n"), &["f.json"])
    );
}

/// A write under missing directories makes each, from the highest, and syncs the parent of each
/// before the file's own directory; an ancestor that is a file stops the write at the `mkdir` under
/// it with nothing made.
#[test]
fn a_write_makes_each_missing_directory_and_syncs_its_parent() {
    let scratch = Scratch::new("write-deep");
    let base = scratch.path();
    let target = base.join("write-deep/a/b/f.json");
    let files = Steps {
        at_sync: Some(target.clone()),
        ..Steps::default()
    };
    assert_eq!(written(&files, &target), Ok(()));
    assert_eq!(fs::read_to_string(&target).expect("reads"), "new\n");
    assert_eq!(
        *files.seen_at_sync.borrow(),
        [Some(b"new\n".to_vec())],
        "the new text stood at the name when its directory was synced"
    );
    assert_eq!(
        files.steps(&scratch),
        [
            "mkdir <d>/write-deep",
            "open <d>",
            "sync <d>",
            "mkdir <d>/write-deep/a",
            "open <d>/write-deep",
            "sync <d>/write-deep",
            "mkdir <d>/write-deep/a/b",
            "open <d>/write-deep/a",
            "sync <d>/write-deep/a",
            "write 4",
            "fsync",
            "open <d>/write-deep/a/b",
            "sync <d>/write-deep/a/b",
        ],
        "each directory is made and its parent synced before the next, and the file is written and \
         synced before its directory"
    );

    let above = base.join("write-file-above");
    fs::create_dir(&above).expect("the directory is made");
    fs::write(above.join("plain"), "x").expect("the file is written");
    let blocked = above.join("plain/sub/f.json");
    let got = outcome(&above, &blocked, written(&Steps::default(), &blocked));
    let error = "[Errno 20] Not a directory: '<d>/write-file-above/plain/sub'";
    assert_eq!(got, expected(&scratch, Some(error), None, &["plain"]));
}

/// A failed sync of a made directory's parent ends the write before anything below it: the error
/// returns with the directory made and no file or partial file in it. Control: with the sync passing
/// the file is written.
#[test]
fn a_failed_sync_of_a_made_directory_s_parent_ends_the_write() {
    let scratch = Scratch::new("write-made-sync");
    for failing in [true, false] {
        let base = scratch.path().join(format!("made-{failing}"));
        fs::create_dir(&base).expect("the directory is made");
        let target = base.join("sub/f.json");
        let files = Steps {
            directory_sync: failing.then(|| base.clone()),
            ..Steps::default()
        };
        let result = written(&files, &target);
        if failing {
            assert_eq!(result, Err("[Errno 5] Input/output error".to_owned()));
            assert!(
                listing(&base.join("sub")).is_empty(),
                "nothing is written below it"
            );
        } else {
            assert_eq!(result, Ok(()));
            assert_eq!(listing(&base.join("sub")), ["f.json"]);
        }
    }
}

/// The write's loop takes each count the system gives: a write capped at one byte a call and a write
/// interrupted once each end with the text whole; a write that fails with `ENOSPC` after a prefix,
/// and one that gives a count of zero, end with the error, the previous version at the name and no
/// partial file.
#[test]
fn the_write_loop_takes_short_interrupted_failed_and_stalled_writes() {
    let scratch = Scratch::new("write-loop");
    let cap = std::iter::repeat_n(Write1::Cap(1), 8).collect();
    for (name, writes, error) in [
        ("short", cap, None),
        ("interrupted", vec![Write1::Fail(libc::EINTR)].into(), None),
        (
            "full",
            vec![Write1::Cap(2), Write1::Fail(libc::ENOSPC)].into(),
            Some("[Errno 28] No space left on device"),
        ),
        (
            "stalled",
            vec![Write1::Cap(1), Write1::Zero].into(),
            Some(
                "a write of the partial file made no progress: '<d>/write-stalled/f.json.partial'",
            ),
        ),
    ] {
        let (directory, target) = place(&scratch, name);
        fs::write(&target, "old").expect("the file is written");
        let files = Steps {
            writes: std::cell::RefCell::new(writes),
            ..Steps::default()
        };
        let got = outcome(&directory, &target, written(&files, &target));
        let content = if error.is_some() { "old" } else { "new\n" };
        assert_eq!(
            got,
            expected(&scratch, error, Some(content), &["f.json"]),
            "{name}"
        );
    }
}

/// A directory an earlier write made and whose parent's sync then failed stands as an ancestor that
/// exists, so the next write makes nothing and syncs that parent never again: its steps are the
/// file's write and sync and the sync of its own directory alone. The parent's entry stays as
/// durable as the failed sync left it.
#[test]
fn a_directory_an_earlier_write_left_gets_no_sync_of_its_parent() {
    let scratch = Scratch::new("write-left");
    let base = scratch.path().join("base");
    fs::create_dir(&base).expect("the directory is made");
    let target = base.join("sub/f.json");
    let failing = Steps {
        directory_sync: Some(base.clone()),
        ..Steps::default()
    };
    assert!(
        written(&failing, &target).is_err(),
        "the parent's sync fails"
    );
    let files = Steps::default();
    assert_eq!(written(&files, &target), Ok(()));
    assert_eq!(
        files.steps(&scratch),
        ["write 4", "fsync", "open <d>/base/sub", "sync <d>/base/sub"],
        "no sync of <d>/base follows"
    );
}
