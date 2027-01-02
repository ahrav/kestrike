//! The receipt's unit cases: the four outcomes, the reading of an absolute path in a text of a
//! key, the place of a receipt and the receipt's two objects.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::row_receipt::{
    Outcome, Receipt, absolute, failed_write, identity, keyed, placed_by, written,
};
use crate::hit_gate;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

/// `placed` is the command's placing of a receipt with each directory above the place read as
/// the caller's alone, whoever owns the temporary directory of the host the cases run on and
/// the directories above it: a case's scratch directory stands there.
fn placed(receipt: &Path, closed: &[PathBuf]) -> Result<PathBuf, Fault> {
    placed_by(receipt, closed, &|_| Ok(Vec::new()), identity).map(|place| place.to_path_buf())
}

#[test]
fn each_outcome_has_its_exit_and_its_word() {
    let outcomes = [
        (Outcome::Credited, 0, "credited"),
        (Outcome::Mismatch, 1, "mismatch"),
        (Outcome::Failure, 2, "tool-failure"),
        (Outcome::Incomplete, 3, "incomplete"),
    ];
    for (outcome, exit, word) in outcomes {
        assert_eq!((outcome.exit(), outcome.word()), (exit, word));
    }
}

/// A word that opens with `/` and holds a character behind it names a place outside the tree,
/// at the text's start or behind white space or a mark that stands around a path, a URL's
/// `//host` among them; a `/` inside a word, whatever stands beside it, is part of a relative
/// path, and a `/` alone names nothing.
#[test]
fn a_text_names_a_place_outside_the_tree_by_a_slash_that_opens_a_name() {
    for text in [
        "/tmp/x",
        "saw \"/home/u\"",
        "at //host/x",
        "left: /a",
        "(/usr/lib)",
        "read /@cache/run.txt",
        "at https://example.org/x",
        "--out=/var/x",
    ] {
        assert!(absolute(text), "{text}");
    }
    for text in [
        "crates/kestrike/src/lib.rs:7:5",
        "unit::one ... ok",
        "a / b",
        "./a/b",
        "../a",
        "ends with /",
        "tests/c++/fixture.rs holds 2",
        "a+/b",
        "",
    ] {
        assert!(!absolute(text), "{text}");
    }
}

/// A receipt's place is a file in a directory that stands, outside each closed directory, and a
/// file that stands there is removed; a place inside a closed directory is refused with the file
/// left as it stood, through a link to that directory as by its own name.
#[test]
fn a_place_is_cleared_outside_the_closed_directories_alone() {
    let scratch = Scratch::new("row-receipt");
    let [open, closed] = ["open", "closed"].map(|name| scratch.0.join(name));
    for directory in [&open, &closed] {
        fs::create_dir(directory).expect("a directory is made");
        fs::write(directory.join("r.json"), "an earlier receipt").expect("a file is written");
    }
    std::os::unix::fs::symlink(&closed, scratch.0.join("link")).expect("a link is made");
    let shut = [closed.clone()];
    let place = placed(&open.join("r.json"), &shut).expect("an open place is taken");
    let resolved = open.canonicalize().expect("the open directory resolves");
    assert_eq!(place, resolved.join("r.json"));
    assert!(
        !open.join("r.json").exists(),
        "the earlier receipt is removed"
    );
    assert_eq!(
        placed(&open.join("new.json"), &shut).ok(),
        Some(resolved.join("new.json"))
    );
    // A closed directory that does not stand holds no place, and is no fault of the placement.
    let absent = [scratch.0.join("absent")];
    assert_eq!(
        placed(&open.join("new.json"), &absent).ok(),
        Some(resolved.join("new.json"))
    );
    for inside in [closed.join("r.json"), scratch.0.join("link/r.json")] {
        let refused = placed(&inside, &shut).expect_err("a closed place is refused");
        assert!(
            refused.reason().to_string().contains("lies inside"),
            "{refused}"
        );
    }
    let kept = fs::read_to_string(closed.join("r.json")).expect("the closed file stands");
    assert_eq!(kept, "an earlier receipt");
    for unplaced in [open.join("none/r.json"), PathBuf::from("/")] {
        let refused = placed(&unplaced, &shut).expect_err("no file in a directory");
        assert!(
            refused
                .reason()
                .to_string()
                .contains("names no file in a directory")
        );
    }
}

/// The receipt is the one write: a run removes a regular file at its receipt's place and no other kind of entry. A link
/// that stands there is refused and stays, with the file it names, and so is a directory.
#[test]
fn a_place_that_holds_no_regular_file_is_refused_and_left() {
    let scratch = Scratch::new("row-receipt-kind");
    let [open, kept] = ["open", "kept.json"].map(|name| scratch.0.join(name));
    fs::create_dir(&open).expect("a directory is made");
    fs::write(&kept, "a file outside the place").expect("a file is written");
    let link = open.join("link.json");
    std::os::unix::fs::symlink(&kept, &link).expect("a link is made");
    fs::create_dir(open.join("directory.json")).expect("a directory is made");
    for name in ["link.json", "directory.json"] {
        let refused = placed(&open.join(name), &[]).expect_err("no regular file");
        assert!(
            refused
                .reason()
                .to_string()
                .contains("names an entry that is no regular file"),
            "{refused}"
        );
    }
    let entry = fs::symlink_metadata(&link).expect("the link stands");
    assert!(entry.file_type().is_symlink());
    let read = fs::read_to_string(&kept).expect("the linked file stands");
    assert_eq!(read, "a file outside the place");
    assert!(open.join("directory.json").is_dir());
}

/// A path whose last component is empty, `.` or `..`, read of its bytes as given, is a
/// spelling the system opens as a directory alone. It names no file, and the regular file
/// whose name stands ahead of that ending is left as it stood.
#[test]
fn a_path_spelled_as_a_directory_names_no_file_and_removes_none() {
    let scratch = Scratch::new("row-receipt-spelled");
    let held = scratch.0.join("held.json");
    fs::write(&held, "a receipt of an earlier run").expect("a file is written");
    for ending in ["/", "/.", "/.//", "//", "/./", "/.."] {
        let mut spelled = held.clone().into_os_string();
        spelled.push(ending);
        let refused = placed(&PathBuf::from(spelled), &[]).expect_err("no file is named");
        assert!(
            refused
                .reason()
                .to_string()
                .contains("names no file in a directory"),
            "{ending}: {refused}"
        );
        let read = fs::read_to_string(&held).expect("the file stands");
        assert_eq!(read, "a receipt of an earlier run", "{ending}");
    }
}

/// The receipt is the one write: a receipt's directory is the caller's alone. Where the reading of the directories from
/// the place's resolved directory up to the root names one that another user owns or can
/// write, the place is refused with a sentence that names `--receipt` and that directory,
/// and a file that stands there is left as it stood: the refusal comes ahead of the removal.
/// The reading is asked of the resolved directory, so a link to it leads to the same refusal.
#[test]
fn a_place_under_a_directory_another_user_can_write_is_refused_and_left() {
    let scratch = Scratch::new("row-receipt-shared");
    let open = scratch.0.join("open");
    fs::create_dir(&open).expect("a directory is made");
    std::os::unix::fs::symlink(&open, scratch.0.join("link")).expect("a link is made");
    let held = open.join("r.json");
    fs::write(&held, "a receipt of an earlier run").expect("a file is written");
    let resolved = open.canonicalize().expect("the directory resolves");
    let above = resolved.parent().expect("the scratch directory").to_owned();
    let asked = std::cell::RefCell::new(Vec::new());
    let shared = |directory: &Path| {
        asked.borrow_mut().push(directory.to_owned());
        Ok(vec![above.clone()])
    };
    for place in [held.clone(), scratch.0.join("link/r.json")] {
        let refused =
            placed_by(&place, &[], &shared, identity).expect_err("a shared directory is refused");
        let reason = refused.reason().to_string();
        let names = format!(
            "--receipt {} names a file under {}",
            place.display(),
            above.display()
        );
        assert!(reason.starts_with(&names), "{reason}");
        assert!(
            reason.contains("which another user owns or can write"),
            "{reason}"
        );
        let read = fs::read_to_string(&held).expect("the file stands");
        assert_eq!(read, "a receipt of an earlier run");
    }
    assert_eq!(asked.into_inner(), [resolved.clone(), resolved]);
}

/// A receipt is one object of `key` and `run`: the key holds the row, the mode, the judge's
/// words, the inputs, the tool with the verifier's digest, the outcome and the detail, and the
/// run the start, the seconds, the commit, the word of the judged lane run and the digest of
/// its saved receipt, which is `null` where the judgment read none. A row's id or a detail
/// that holds an absolute path is refused ahead of the write.
#[test]
fn a_receipt_holds_its_key_and_its_run_and_no_absolute_path() {
    let scratch = Scratch::new("row-receipt");
    let place = placed_by(
        &scratch.0.join("r.json"),
        &[],
        &|_| Ok(Vec::new()),
        identity,
    );
    let place = place.expect("the place is taken");
    let inputs = [
        ("a/statement.md", "0".repeat(64)),
        ("a/lib.rs", "1".repeat(64)),
    ];
    let command = [
        "scripts/tool.sh",
        "verify-receipts",
        "row",
        "--ledger",
        "a/l.json",
    ];
    let receipt = Receipt {
        row: "a-row",
        mode: "live",
        command: &command,
        inputs: &inputs,
        outcome: Outcome::Credited,
        detail: "a-record: workspace credited at c; t ... ok",
        started: "s",
        seconds: 1.5,
        commit: "c",
        evidence: "clean-tree",
        lane_receipt: None,
    };
    written(&place, &receipt).expect("a receipt");
    let text = fs::read_to_string(&*place).expect("the receipt reads");
    let Ok(Value::Object(receipt)) = json::parse(&text) else {
        panic!("a receipt is a JSON object: {text}");
    };
    let key = json::line(receipt.get("key").expect("a key"));
    let digest = crate::judges::digest("verify_receipts").expect("the verifier's digest");
    let wanted = format!(
        r#"{{"row": "a-row", "mode": "live", "command": ["scripts/tool.sh", "verify-receipts", "row", "--ledger", "a/l.json"], "inputs": {{"a/statement.md": "{}", "a/lib.rs": "{}"}}, "tool": {{"name": "verify-receipts", "version": null, "sha256": "{digest}"}}, "outcome": "credited", "detail": "a-record: workspace credited at c; t ... ok"}}"#,
        "0".repeat(64),
        "1".repeat(64)
    );
    assert_eq!(key, wanted);
    let run = json::line(receipt.get("run").expect("a run"));
    assert_eq!(
        run,
        r#"{"started": "s", "seconds": 1.5, "commit": "c", "evidence": "clean-tree", "lane_receipt_sha256": null}"#
    );
    assert!(
        text.ends_with("}\n") && text.starts_with("{\n  \"key\": {"),
        "{text}"
    );
    keyed("a-row", "a-record: workspace credited at c; t ... ok").expect("no absolute path");
    for (row, detail) in [
        ("/tmp/a-row", "a detail"),
        ("a-row", "t FAILED: /tmp/x/tree/a.rs holds 2"),
    ] {
        let refused = keyed(row, detail).expect_err("an absolute path is refused");
        assert!(
            refused.reason().to_string().contains("absolute path"),
            "{refused}"
        );
    }
}

/// The receipt is the one write: the receipt's directory is held to the place that the
/// placement checked. A directory that is moved behind the placement, with a link to it left
/// at its old name, is still the held directory by the supplied words, one device and one
/// inode, and stands elsewhere: the write is refused ahead of the clearing, so the moved
/// directory gains no receipt and no staging directory, and a file that a child left there
/// under the receipt's name stays as it stood. Where nothing moved, the same place takes its
/// receipt.
#[test]
fn a_receipt_s_directory_that_moved_behind_a_link_at_its_old_name_takes_no_receipt() {
    let scratch = Scratch::new("row-receipt-moved");
    let (out, inside) = (scratch.0.join("out"), scratch.0.join("inside"));
    for directory in [&out, &inside] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let take = || {
        let place = placed_by(&out.join("r.json"), &[], &|_| Ok(Vec::new()), identity);
        place.expect("the place is taken")
    };
    written(&take(), &RECEIPT).expect("a receipt where nothing moved");
    assert!(out.join("r.json").is_file());

    let place = take();
    let moved = inside.join("out");
    fs::rename(&out, &moved).expect("the directory is moved");
    std::os::unix::fs::symlink(&moved, &out).expect("a link is left at the old name");
    fs::write(moved.join("r.json"), "a file of a child").expect("a child's file is written");
    let refused = written(&place, &RECEIPT).expect_err("a place that moved takes no receipt");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("names a place that moved during the run"),
        "{reason}"
    );
    let left: Vec<_> = fs::read_dir(&moved)
        .expect("the moved directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(
        left,
        ["r.json"],
        "the moved directory holds the child's file alone"
    );
    let kept = fs::read_to_string(moved.join("r.json")).expect("the child's file reads");
    assert_eq!(kept, "a file of a child");
}

/// The receipt is the one write, at a place outside the tree, its Git directories and the
/// lane's evidence: the closed directories are read again at the write, by the names under
/// which the placement read them. A closed directory whose name comes to lead, behind the
/// placement, to a directory that holds the receipt's place, as where a child puts a link to
/// the receipts' directory in the place of the evidence directory, makes the place one
/// inside it. The write is refused ahead of the clearing, so the receipt's directory gains no
/// receipt and no staging directory, and a file that a child left there under the receipt's
/// name stays as it stood.
#[test]
fn a_closed_directory_that_comes_to_hold_the_receipt_s_place_takes_no_receipt() {
    let scratch = Scratch::new("row-receipt-closed");
    let (out, evidence) = (scratch.0.join("out"), scratch.0.join("evidence"));
    for directory in [&out, &evidence] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let closed = [evidence.clone()];
    let place = placed_by(&out.join("r.json"), &closed, &|_| Ok(Vec::new()), identity);
    let place = place.expect("the place is taken");
    fs::remove_dir(&evidence).expect("the evidence directory is taken away");
    std::os::unix::fs::symlink(&out, &evidence).expect("a link stands in its place");
    fs::write(out.join("r.json"), "a file of a child").expect("a child's file is written");
    let refused = written(&place, &RECEIPT).expect_err("a place inside the evidence");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("lies inside") && reason.contains("at the run's end"),
        "{reason}"
    );
    let left: Vec<_> = fs::read_dir(&out)
        .expect("the receipts' directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(
        left,
        ["r.json"],
        "the directory holds the child's file alone"
    );
    let kept = fs::read_to_string(out.join("r.json")).expect("the child's file reads");
    assert_eq!(kept, "a file of a child");
}

/// The writer that the command shares names its file as the option `--output`, which no caller
/// of this command gave. A refusal of the command names the file by its own words in that place
/// and keeps the step that failed: here the writer makes no sibling in a directory that is not
/// there. The case fails where the writer comes to name its file in other words.
#[test]
fn a_failed_write_names_the_file_by_the_command_s_own_words() {
    let scratch = Scratch::new("row-receipt-unwritten");
    let file = scratch.0.join("absent/lib.rs");
    let refused = hit_gate::write_receipt(&file, "text").expect_err("no directory takes it");
    let refused = failed_write(&refused, &file, "the mutant's target src/lib.rs");
    assert_eq!(
        refused.reason().to_string(),
        "the mutant's target src/lib.rs is not written: the sibling's create: No such file or directory"
    );
}

/// The receipt of the cases of a receipt's place.
const RECEIPT: Receipt<'static> = Receipt {
    row: "a-row",
    mode: "live",
    command: &["scripts/tool.sh", "verify-receipts", "row"],
    inputs: &[],
    outcome: Outcome::Credited,
    detail: "a-record: workspace credited at c",
    started: "s",
    seconds: 1.5,
    commit: "c",
    evidence: "stored",
    lane_receipt: None,
};

/// `mounted` reads identities as a host does on which the closed tree of the case below is
/// mounted a second time: the directory named `mount` has the device and the inode of its
/// sibling `tree`, and every other entry its own. The second mount stands while the entry
/// `mounted` stands beside the two. It tells an entry by the last name of the path that the
/// one it is handed resolves to, as each reading of the cases does: the placement hands a
/// path through its open directory, which ends in no name of the entry.
fn mounted(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    let second = path.file_name().is_some_and(|name| name == "mount")
        && path.with_file_name("mounted").exists();
    match second {
        true => identity(&path.with_file_name("tree")),
        false => identity(path),
    }
}

/// `elsewhere` reads the directory named `mount` as one of another file system that happens to
/// bear the inode of its sibling `tree`: the tree's inode on another device.
fn elsewhere(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    match path.file_name().is_some_and(|name| name == "mount") {
        true => identity(&path.with_file_name("tree"))
            .map(|(device, inode)| (device.wrapping_add(1), inode)),
        false => identity(path),
    }
}

/// The receipt stands outside the tree, and the tree is told by what it is beside the name
/// that leads to it. A directory above the place that has the identity of a closed
/// directory under another name, as a second mount of a closed tree gives it, makes the place
/// one inside that tree: the placement refuses it and leaves the file that stands there. The
/// run's end tells the closed directories through the same reading: a place whose directory
/// comes to bear a closed directory's identity behind the placement takes no receipt and
/// keeps a child's file. The same place under the host's own reading, where no
/// name of it leads through the closed tree, is taken and its file removed, so the refusals
/// are the identity's, and so is a place under a directory that bears the tree's inode on
/// another device. A placement that compared the resolved names alone would take the
/// first place and remove its file, and write the receipt at the second; one that compared
/// the inode alone would refuse the place on the other device.
#[test]
fn a_place_below_a_closed_directory_under_another_name_is_refused_and_its_file_left() {
    let scratch = Scratch::new("row-receipt-mount");
    let [tree, mount] = ["tree", "mount"].map(|name| scratch.0.join(name));
    fs::create_dir(&tree).expect("the closed tree is made");
    fs::create_dir_all(mount.join("below")).expect("the second name is made");
    let (shut, place) = ([tree.clone()], mount.join("below/r.json"));
    let take = |read| placed_by(&place, &shut, &|_| Ok(Vec::new()), read);
    let receipt = RECEIPT;
    // The identity comes behind the placement: the place was taken, and takes no receipt.
    let taken = take(mounted).expect("a place outside the tree is taken");
    fs::write(scratch.0.join("mounted"), "").expect("the second mount stands");
    fs::write(&place, "a file of a child").expect("a child's file is written");
    let refused = written(&taken, &receipt).expect_err("a place inside the tree");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("lies inside") && reason.contains("at the run's end"),
        "{reason}"
    );
    let kept = fs::read_to_string(&place).expect("the child's file stands");
    assert_eq!(kept, "a file of a child");
    // The second mount stands at the placement: the place is refused and its file is left.
    let refused = take(mounted).expect_err("a place inside the tree");
    let reason = refused.reason().to_string();
    let inside = tree.canonicalize().expect("the tree resolves");
    let names = format!(
        "--receipt {} lies inside {}",
        place.display(),
        inside.display()
    );
    assert!(reason.starts_with(&names), "{reason}");
    let kept = fs::read_to_string(&place).expect("the file at the place stands");
    assert_eq!(kept, "a file of a child");
    take(elsewhere).expect("a place under the tree's inode on another device is taken");
    assert!(!place.exists(), "a place that is taken is cleared");
    fs::write(&place, "a file of a child").expect("a child's file is written");
    take(identity).expect("the same place by its name alone is taken");
    assert!(!place.exists(), "a place that is taken is cleared");
}

/// The library's entry names the checkout by the empty path, which resolves to the working
/// directory and of which no reading takes an identity. A closed directory is told by the
/// identity of the directory its name resolves to: a place below a second mount of the
/// working directory, which `mounted` reads where `tree` is a link to that directory, takes
/// no receipt at the run's end and is refused at the placement, and the file that stands
/// there is left. A placement that read a closed directory's identity by the name it was
/// given would find none for the empty path, write the receipt at the first place and remove
/// the file at the second.
#[test]
fn a_closed_directory_that_the_empty_path_names_is_told_by_the_directory_it_resolves_to() {
    let scratch = Scratch::new("row-receipt-empty-top");
    let [tree, mount] = ["tree", "mount"].map(|name| scratch.0.join(name));
    let top = std::env::current_dir().expect("the working directory reads");
    std::os::unix::fs::symlink(&top, &tree).expect("a link to the working directory is made");
    fs::create_dir_all(mount.join("below")).expect("the second name is made");
    let (shut, place) = ([PathBuf::new()], mount.join("below/r.json"));
    assert!(
        identity(&shut[0]).is_err(),
        "no reading takes the empty path"
    );
    let take = || placed_by(&place, &shut, &|_| Ok(Vec::new()), mounted);
    let taken = take().expect("a place outside the checkout is taken");
    fs::write(scratch.0.join("mounted"), "").expect("the second mount stands");
    fs::write(&place, "a file of the checkout").expect("a file is written");
    let refused = written(&taken, &RECEIPT).expect_err("a place inside the checkout");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("lies inside") && reason.contains("at the run's end"),
        "{reason}"
    );
    let refused = take().expect_err("a place inside the checkout");
    let reason = refused.reason().to_string();
    let inside = top.canonicalize().expect("the working directory resolves");
    let names = format!(
        "--receipt {} lies inside {}",
        place.display(),
        inside.display()
    );
    assert!(reason.starts_with(&names), "{reason}");
    let kept = fs::read_to_string(&place).expect("the file at the place stands");
    assert_eq!(kept, "a file of the checkout");
}

/// `published` reads identities as a host does on which the closed tree is mounted a second
/// time at the directory named `mount` from the moment a receipt stands at `below/r.json`
/// under it: until then that directory has its own identity, and from then its sibling
/// `tree`'s. Every other entry has its own.
fn published(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    let second =
        path.file_name().is_some_and(|name| name == "mount") && path.join("below/r.json").exists();
    match second {
        true => identity(&path.with_file_name("tree")),
        false => identity(path),
    }
}

/// The run reads the closed directories once more behind the receipt's move to its name, and
/// a receipt that stands inside a closed tree by then is taken away again: the write is
/// refused, and the receipt's directory holds neither the receipt nor the staging directory.
/// The place is open at the placement and at the write's first reading, and the second mount
/// comes with the move itself. A write that read the closed directories ahead of its staging
/// alone would leave the receipt inside the tree and report it written.
#[test]
fn a_receipt_that_a_closed_directory_holds_behind_its_move_is_taken_away_again() {
    let scratch = Scratch::new("row-receipt-published");
    let [tree, mount] = ["tree", "mount"].map(|name| scratch.0.join(name));
    fs::create_dir(&tree).expect("the closed tree is made");
    fs::create_dir_all(mount.join("below")).expect("the second name is made");
    let (shut, place) = ([tree.clone()], mount.join("below/r.json"));
    let taken = placed_by(&place, &shut, &|_| Ok(Vec::new()), published);
    let taken = taken.expect("a place outside the tree is taken");
    let refused = written(&taken, &RECEIPT).expect_err("a receipt inside the tree");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("lies inside") && reason.contains("at the run's end"),
        "{reason}"
    );
    let left = fs::read_dir(mount.join("below")).expect("the receipt's directory lists");
    assert_eq!(
        left.count(),
        0,
        "neither the receipt nor its staging stands"
    );
}

/// `unread` reads no identity of an entry named `closed` while the entry `unread` stands
/// beside it, as a host does on which that directory's status cannot be read, and every
/// other entry's own.
fn unread(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    let closed = path.file_name().is_some_and(|name| name == "closed")
        && path.with_file_name("unread").exists();
    match closed {
        true => Err(std::io::Error::from_raw_os_error(libc::EACCES)),
        false => identity(path),
    }
}

/// A closed directory holds a place by its resolved name as well as by its identity, and
/// each name is compared ahead of an identity: where no identity of it can be read, a place
/// under its name is refused at the placement and its file left, and a place that a closed
/// name comes to lead above, behind the placement, takes no receipt. The same place under no
/// closed name, where nothing tells what holds it, ends the placement as the system's fault
/// with the directory's path, and its file is left. A placement that told the closed
/// directories by their identity alone would remove the file at the first place and write
/// the receipt at the last; one that took an identity it cannot read for one that is not
/// above the place would remove the file at the second.
#[test]
fn a_closed_directory_whose_identity_cannot_be_read_holds_a_place_by_its_resolved_name() {
    let scratch = Scratch::new("row-receipt-unread");
    let [closed, evidence, mark] =
        ["closed", "evidence", "unread"].map(|name| scratch.0.join(name));
    for directory in [&closed, &evidence] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let place = closed.join("r.json");
    fs::write(&place, "a file of the tree").expect("a file is written");
    fs::write(&mark, "").expect("the directory's identity is read no more");
    let take = |shut: &[PathBuf]| placed_by(&place, shut, &|_| Ok(Vec::new()), unread);
    let refused = take(std::slice::from_ref(&closed)).expect_err("a closed place is refused");
    let reason = refused.reason().to_string();
    assert!(reason.contains("lies inside"), "{reason}");
    let kept = fs::read_to_string(&place).expect("the file at the place stands");
    assert_eq!(kept, "a file of the tree");
    // The same directory under no closed name: its identity says neither inside nor outside.
    let ended = take(std::slice::from_ref(&evidence));
    let kept = fs::read_to_string(&place).ok();
    assert_eq!(kept.as_deref(), Some("a file of the tree"));
    let fault = ended.expect_err("an identity that cannot be read ends the placement");
    let named = closed.canonicalize().expect("the directory resolves");
    assert_eq!(
        fault.to_string(),
        format!(
            "PermissionError: [Errno 13] Permission denied: '{}'",
            named.display()
        )
    );
    // The place is taken while the identity reads; the evidence's name then comes to lead
    // to it, and the identity is read no more.
    fs::remove_file(&mark).expect("the directory's identity is read again");
    let taken = take(std::slice::from_ref(&evidence)).expect("an open place is taken");
    assert!(!place.exists(), "a place that is taken is cleared");
    fs::write(&mark, "").expect("the directory's identity is read no more");
    fs::remove_dir(&evidence).expect("the evidence directory is taken away");
    std::os::unix::fs::symlink(&closed, &evidence).expect("a link stands in its place");
    fs::write(&place, "a file of a child").expect("a child's file is written");
    let refused = written(&taken, &RECEIPT).expect_err("a place inside the evidence");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("lies inside") && reason.contains("at the run's end"),
        "{reason}"
    );
    let kept = fs::read_to_string(&place).expect("the child's file stands");
    assert_eq!(kept, "a file of a child");
}

/// `failing` reads identities as [`mounted`] does, and none of the entry named `tree` while
/// the entry `tree-unread` stands beside it, nor of the entry named `mount` while
/// `mount-unread` does: the read fails as a status call does on a file system that answers
/// with an input/output error.
fn failing(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    let unread = ["tree", "mount"].into_iter().any(|name| {
        path.file_name().is_some_and(|last| last == name)
            && path.with_file_name(format!("{name}-unread")).exists()
    });
    match unread {
        true => Err(std::io::Error::from_raw_os_error(libc::EIO)),
        false => mounted(path),
    }
}

/// The fault of an identity of `directory` that [`failing`] does not read, as the command
/// prints it: the system's error with the directory's resolved path.
fn unread_identity(directory: &Path) -> String {
    let named = directory.canonicalize().expect("the directory resolves");
    format!(
        "OSError: [Errno 5] Input/output error: '{}'",
        named.display()
    )
}

/// `unread_at_the_placement` holds the three answers of an identity at the placement, where
/// the read of the directory named `unread` fails: the closed tree is mounted a second time
/// at `mount`, so the file at the place below it is a file of the tree, as one of the lane's
/// evidence is. The placement ends as the system's fault with that directory's path, and the
/// file keeps its bytes, which the case reads behind the placement and ahead of its result.
fn unread_at_the_placement(unread: &str) {
    let scratch = Scratch::new("row-receipt-unread-identity");
    let [tree, mount] = ["tree", "mount"].map(|name| scratch.0.join(name));
    fs::create_dir(&tree).expect("the closed tree is made");
    fs::create_dir_all(mount.join("below")).expect("the second name is made");
    for mark in ["mounted".to_owned(), format!("{unread}-unread")] {
        fs::write(scratch.0.join(mark), "").expect("a mark is set");
    }
    let place = mount.join("below/r.json");
    fs::write(&place, "a file of the lane's evidence").expect("a file is written");
    let shut = std::slice::from_ref(&tree);
    let ended = placed_by(&place, shut, &|_| Ok(Vec::new()), failing);
    let kept = fs::read_to_string(&place).ok();
    assert_eq!(kept.as_deref(), Some("a file of the lane's evidence"));
    let fault = ended.expect_err("an identity that cannot be read ends the placement");
    assert_eq!(fault.to_string(), unread_identity(&scratch.0.join(unread)));
}

/// An identity has three answers, and one that cannot be read is neither inside nor outside:
/// where the read of the closed directory's identity fails, the placement of a receipt below
/// a second mount of that directory ends as the system's fault and leaves the file. A
/// placement that took an unread closed directory for one that holds nothing would take the
/// place and remove the file.
#[test]
fn a_closed_directory_whose_identity_read_fails_ends_the_placement_and_leaves_the_file() {
    unread_at_the_placement("tree");
}

/// The read of a directory above the place can fail as well, and the directory that bears
/// the closed tree's identity is then not known for it: the placement ends as the system's
/// fault and leaves the file. A placement that passed an unread directory above the place
/// over would take the place and remove the file.
#[test]
fn a_directory_above_the_place_whose_identity_read_fails_ends_the_placement_and_leaves_the_file() {
    unread_at_the_placement("mount");
}

/// `unread_at_the_run_s_end` holds the same rule at the run's end, where the read of the
/// directory named `unread` fails by then. The place is taken while every identity reads and
/// no second mount stands; the mount then comes, a file of the tree stands at the place, and
/// the identity is read no more. The write ends as the system's fault with that directory's
/// path ahead of its clearing: the receipt's directory holds that file alone, with its
/// bytes, and no receipt.
fn unread_at_the_run_s_end(unread: &str) {
    let scratch = Scratch::new("row-receipt-unread-end");
    let [tree, mount] = ["tree", "mount"].map(|name| scratch.0.join(name));
    fs::create_dir(&tree).expect("the closed tree is made");
    fs::create_dir_all(mount.join("below")).expect("the second name is made");
    let place = mount.join("below/r.json");
    let shut = std::slice::from_ref(&tree);
    let taken = placed_by(&place, shut, &|_| Ok(Vec::new()), failing);
    let taken = taken.expect("a place outside the tree is taken");
    for mark in ["mounted".to_owned(), format!("{unread}-unread")] {
        fs::write(scratch.0.join(mark), "").expect("a mark is set");
    }
    fs::write(&place, "a file of the lane's evidence").expect("a file is written");
    let ended = written(&taken, &RECEIPT);
    let left: Vec<_> = fs::read_dir(mount.join("below"))
        .expect("the receipt's directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["r.json"], "the directory holds one file");
    let kept = fs::read_to_string(&place).ok();
    assert_eq!(kept.as_deref(), Some("a file of the lane's evidence"));
    let fault = ended.expect_err("an identity that cannot be read leaves no receipt");
    assert_eq!(fault.to_string(), unread_identity(&scratch.0.join(unread)));
}

/// At the run's end a closed directory whose identity read fails leaves no receipt. A write
/// that took the unread directory for one that holds nothing would remove the file at the
/// place and put the receipt there, inside the tree.
#[test]
fn a_closed_directory_whose_identity_read_fails_at_the_run_s_end_leaves_no_receipt() {
    unread_at_the_run_s_end("tree");
}

/// At the run's end a directory above the place whose identity read fails leaves no receipt.
/// A write that passed the unread directory over would remove the file at the place and put
/// the receipt there, inside the tree.
#[test]
fn a_directory_above_the_place_whose_identity_read_fails_at_the_run_s_end_leaves_no_receipt() {
    unread_at_the_run_s_end("mount");
}

/// The receipt's directory is opened ahead of the judgment of the place and judged as
/// opened. During the placement the lane's evidence directory comes to stand at the name of
/// the receipt's directory, with a link to it left at its own name; the case makes the change
/// in the reading of the directories that another user can write, a step of the placement.
/// The placement removes the earlier receipt in the directory it opened and judged, which
/// stands elsewhere by then, and the file of the evidence that bears the receipt's name keeps
/// its bytes; the write behind it finds the place moved and leaves the evidence as it stood.
/// A placement that judged the place by its name and opened the directory behind that would
/// open the evidence directory, find it the one the name leads to, and remove its file.
#[test]
fn a_tree_that_comes_to_stand_at_the_receipt_s_directory_loses_no_file() {
    let scratch = Scratch::new("row-receipt-swapped");
    let [out, tree, aside] = ["out", "tree", "aside"].map(|name| scratch.0.join(name));
    for directory in [&out, &tree] {
        fs::create_dir(directory).expect("a directory is made");
    }
    fs::write(out.join("r.json"), "a receipt of an earlier run").expect("a file is written");
    fs::write(tree.join("r.json"), "a file of the lane's evidence").expect("a file is written");
    let swapped = std::cell::Cell::new(false);
    let shared = |_: &Path| {
        if !swapped.replace(true) {
            fs::rename(&out, &aside).expect("the receipt's directory is moved away");
            fs::rename(&tree, &out).expect("the evidence comes to stand at its name");
            std::os::unix::fs::symlink(&out, &tree).expect("a link is left at the old name");
        }
        Ok(Vec::new())
    };
    let shut = std::slice::from_ref(&tree);
    let taken = placed_by(&out.join("r.json"), shut, &shared, identity);
    assert!(swapped.get(), "the change came during the placement");
    let evidence = || fs::read_to_string(out.join("r.json")).ok();
    assert_eq!(evidence().as_deref(), Some("a file of the lane's evidence"));
    let taken = taken.expect("the directory that was opened and judged is taken");
    assert!(
        !aside.join("r.json").exists(),
        "the earlier receipt is removed where its directory stands"
    );
    let refused = written(&taken, &RECEIPT).expect_err("a place that moved takes no receipt");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("names a place that moved during the run"),
        "{reason}"
    );
    let left: Vec<_> = fs::read_dir(&out)
        .expect("the evidence directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["r.json"], "the evidence holds its own file alone");
    assert_eq!(evidence().as_deref(), Some("a file of the lane's evidence"));
}

/// `sealed` reads identities as [`published`] does, and takes the write bits of the receipt's
/// directory away the moment it finds the receipt there: the second mount comes with the
/// move, and no entry of the directory can be removed behind it.
fn sealed(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    let below = path.join("below");
    if path.file_name().is_some_and(|name| name == "mount") && below.join("r.json").exists() {
        fs::set_permissions(&below, fs::Permissions::from_mode(0o500))?;
    }
    published(path)
}

/// A removal that fails is said. The run's last reading refuses a receipt that stands at its
/// name by then, and the directory lets no entry be removed: the refusal keeps its cause,
/// says that a receipt can stand at the place, which it names, and no longer says that the run
/// leaves no receipt. The receipt does stand there. A write that threw the removal's result
/// away would report that no receipt is left.
#[test]
fn a_receipt_that_cannot_be_removed_again_is_named_as_one_that_can_stand() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        println!("skipped: the superuser removes an entry of a directory of any mode");
        return;
    }
    let scratch = Scratch::new("row-receipt-kept");
    let [tree, mount] = ["tree", "mount"].map(|name| scratch.0.join(name));
    fs::create_dir(&tree).expect("the closed tree is made");
    fs::create_dir_all(mount.join("below")).expect("the second name is made");
    let (shut, place) = ([tree.clone()], mount.join("below/r.json"));
    let taken = placed_by(&place, &shut, &|_| Ok(Vec::new()), sealed);
    let taken = taken.expect("a place outside the tree is taken");
    let ended = written(&taken, &RECEIPT);
    let stands = place.is_file();
    fs::set_permissions(mount.join("below"), fs::Permissions::from_mode(0o700))
        .expect("the directory's mode is set back");
    assert!(stands, "the receipt stands where its removal failed");
    let refused = ended.expect_err("a receipt inside the tree");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("lies inside") && reason.contains("at the run's end"),
        "{reason}"
    );
    let resolved = mount.canonicalize().expect("the directory resolves");
    let said = format!(
        "; the file at the receipt's name was not removed ([Errno 13] Permission denied), so a receipt can stand at '{}'",
        resolved.join("below/r.json").display()
    );
    assert!(reason.ends_with(&said), "{reason}");
    assert!(!reason.contains("leaves no receipt"), "{reason}");
}

/// A closed directory's name that does not resolve says nothing of what it holds. The place
/// is taken beside an evidence directory; the evidence's name then comes to lead to the
/// receipt's directory through more links, one inside the other, than the resolution follows,
/// so the place stands inside what the name leads to and the resolution fails. The write ends
/// as that failure with the evidence's name, ahead of its clearing: the directory holds the
/// child's file alone, with its bytes, and no receipt. A write that took a name it cannot
/// resolve for a directory that holds nothing would remove the file and put the receipt
/// there, inside the evidence.
#[test]
fn a_closed_name_whose_resolution_fails_at_the_run_s_end_leaves_no_receipt() {
    let scratch = Scratch::new("row-receipt-unresolved");
    let [out, evidence, links] = ["out", "evidence", "links"].map(|name| scratch.0.join(name));
    for directory in [&out, &evidence, &links] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let closed = [evidence.clone()];
    let place = placed_by(&out.join("r.json"), &closed, &|_| Ok(Vec::new()), identity);
    let place = place.expect("the place is taken");
    fs::remove_dir(&evidence).expect("the evidence directory is taken away");
    let mut target = out.clone();
    for at in 0..=crate::paths::DEPTH {
        let link = links.join(at.to_string());
        std::os::unix::fs::symlink(&target, &link).expect("a link is made");
        target = link;
    }
    std::os::unix::fs::symlink(&target, &evidence).expect("a link stands in its place");
    fs::write(out.join("r.json"), "a file of a child").expect("a child's file is written");
    let ended = written(&place, &RECEIPT);
    let left: Vec<_> = fs::read_dir(&out)
        .expect("the receipts' directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["r.json"], "the directory holds one file");
    let kept = fs::read_to_string(out.join("r.json")).ok();
    assert_eq!(kept.as_deref(), Some("a file of a child"));
    let fault = ended.expect_err("a closed name that does not resolve leaves no receipt");
    let reason = fault.reason().to_string();
    let named = format!(": '{}'", evidence.display());
    assert!(
        reason.starts_with("links nest more than") && reason.ends_with(&named),
        "{reason}"
    );
}

thread_local! {
    /// The exchange that [`exchanging`] makes ahead of its next read: the directory to move
    /// aside, where it goes, and the directory that takes its name.
    static EXCHANGE: std::cell::RefCell<Option<[PathBuf; 3]>> =
        const { std::cell::RefCell::new(None) };
    /// The directory that [`mounted_above`] reads with the identity of the second one.
    static ABOVE: std::cell::RefCell<Option<[PathBuf; 2]>> =
        const { std::cell::RefCell::new(None) };
}

/// `exchanging` reads each entry's own identity. Ahead of its first read behind a case that
/// set [`EXCHANGE`] it moves the first directory to the second name and the third directory
/// to the first name: the placement's first read of an identity stands behind its open of the
/// receipt's directory and ahead of its judgment of the place.
fn exchanging(path: &Path) -> std::io::Result<(u64, u64)> {
    if let Some([out, aside, other]) = EXCHANGE.take() {
        fs::rename(&out, &aside)?;
        fs::rename(&other, &out)?;
    }
    identity(path)
}

/// The held directory decides. Another directory comes to stand at the name of the receipt's
/// directory between the placement's open and its judgment, and holds a file under the
/// receipt's name. The placement removes the earlier receipt in the directory it opened,
/// which stands under another name by then, and the file in the directory at the old name
/// keeps its bytes; the write behind it finds the place moved and leaves that directory as it
/// stood. A placement that reached the receipt's name by its path would remove the other
/// directory's file.
#[test]
fn a_directory_exchanged_between_the_open_and_the_judgment_keeps_its_file() {
    let scratch = Scratch::new("row-receipt-exchanged");
    let [out, aside, other] = ["out", "aside", "other"].map(|name| scratch.0.join(name));
    for (directory, text) in [
        (&out, "a receipt of an earlier run"),
        (&other, "a file of another directory"),
    ] {
        fs::create_dir(directory).expect("a directory is made");
        fs::write(directory.join("r.json"), text).expect("a file is written");
    }
    EXCHANGE.set(Some([out.clone(), aside.clone(), other.clone()]));
    let taken = placed_by(&out.join("r.json"), &[], &|_| Ok(Vec::new()), exchanging);
    assert!(
        EXCHANGE.take().is_none(),
        "the exchange came in the placement"
    );
    let standing = || fs::read_to_string(out.join("r.json")).ok();
    assert_eq!(standing().as_deref(), Some("a file of another directory"));
    let taken = taken.expect("the directory that was opened is taken");
    assert!(
        !aside.join("r.json").exists(),
        "the earlier receipt is removed in the directory that was opened"
    );
    let refused = written(&taken, &RECEIPT).expect_err("a place that moved takes no receipt");
    let reason = refused.reason().to_string();
    assert!(
        reason.contains("names a place that moved during the run"),
        "{reason}"
    );
    let left: Vec<_> = fs::read_dir(&out)
        .expect("the directory at the old name lists")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["r.json"], "the directory holds its own file alone");
    assert_eq!(standing().as_deref(), Some("a file of another directory"));
}

/// `mounted_above` reads identities as a host does on which the closed tree is mounted at the
/// first directory of [`ABOVE`]: that directory has the device and the inode of the second,
/// and every other entry its own.
fn mounted_above(path: &Path) -> std::io::Result<(u64, u64)> {
    let path = &fs::canonicalize(path)?;
    match ABOVE.with_borrow(Clone::clone) {
        Some([above, tree]) if *path == above => identity(&tree),
        _ => identity(path),
    }
}

/// The climb from the held directory passes a mount's root. The receipt's directory stands in
/// `/dev/shm`, a mount of its own below `/dev`, and the directory above that mount bears the
/// closed tree's identity, as where the tree is mounted there: the placement refuses the
/// place and leaves its file, so the `..` of the held directory leads from a mount's root to
/// the directory above it. Under the host's own reading the same place is taken. A climb that
/// ended at the root of the receipt's own mount would take the first place and remove its
/// file.
#[test]
fn the_climb_above_the_place_passes_the_root_of_the_place_s_mount() {
    let mount = Path::new("/dev/shm");
    let devices = [mount, Path::new("/dev")].map(|path| identity(path).map(|(device, _)| device));
    let scratch = match devices {
        [Ok(below), Ok(above)] if below != above => Scratch::made(mount, "row-receipt-climb").ok(),
        _ => None,
    };
    let Some(scratch) = scratch else {
        println!("skipped: /dev/shm is no mount of its own that takes a directory");
        return;
    };
    let [tree, below] = ["tree", "below"].map(|name| scratch.0.join(name));
    for directory in [&tree, &below] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let (shut, place) = ([tree.clone()], below.join("r.json"));
    fs::write(&place, "a file of the tree").expect("a file is written");
    ABOVE.set(Some([PathBuf::from("/dev"), tree.clone()]));
    let refused = placed_by(&place, &shut, &|_| Ok(Vec::new()), mounted_above);
    let kept = fs::read_to_string(&place).ok();
    assert_eq!(kept.as_deref(), Some("a file of the tree"));
    let refused = refused.expect_err("a place below a mount of the tree");
    let reason = refused.reason().to_string();
    assert!(reason.contains("lies inside"), "{reason}");
    placed_by(&place, &shut, &|_| Ok(Vec::new()), identity).expect("the place is taken");
    assert!(!place.exists(), "a place that is taken is cleared");
}
