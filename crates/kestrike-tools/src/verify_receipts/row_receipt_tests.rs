//! The receipt's unit cases: the four outcomes, the reading of an absolute path in a text of a
//! key, the place of a receipt and the receipt's two objects.

use std::fs;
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
/// `mounted` stands beside the two.
fn mounted(path: &Path) -> std::io::Result<(u64, u64)> {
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

/// `unread` reads no identity of an entry named `closed`, as a host does on which that
/// directory cannot be read, and every other entry's own.
fn unread(path: &Path) -> std::io::Result<(u64, u64)> {
    match path.file_name().is_some_and(|name| name == "closed") {
        true => Err(std::io::ErrorKind::PermissionDenied.into()),
        false => identity(path),
    }
}

/// A closed directory holds a place by its resolved name as well as by its identity: where
/// no identity of it can be read, a place under its name is refused at the placement and its
/// file left, and a place that a closed name comes to lead above, behind the placement,
/// takes no receipt. A placement that told the closed directories by their identity alone
/// would remove the file at the first place and write the receipt at the second.
#[test]
fn a_closed_directory_whose_identity_cannot_be_read_holds_a_place_by_its_resolved_name() {
    let scratch = Scratch::new("row-receipt-unread");
    let [closed, evidence] = ["closed", "evidence"].map(|name| scratch.0.join(name));
    for directory in [&closed, &evidence] {
        fs::create_dir(directory).expect("a directory is made");
    }
    let place = closed.join("r.json");
    fs::write(&place, "a file of the tree").expect("a file is written");
    let take = |shut: &[PathBuf]| placed_by(&place, shut, &|_| Ok(Vec::new()), unread);
    let refused = take(std::slice::from_ref(&closed)).expect_err("a closed place is refused");
    let reason = refused.reason().to_string();
    assert!(reason.contains("lies inside"), "{reason}");
    let kept = fs::read_to_string(&place).expect("the file at the place stands");
    assert_eq!(kept, "a file of the tree");
    // The same directory under no closed name is taken; the evidence's name then comes to
    // lead to it.
    let taken = take(std::slice::from_ref(&evidence)).expect("an open place is taken");
    assert!(!place.exists(), "a place that is taken is cleared");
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
