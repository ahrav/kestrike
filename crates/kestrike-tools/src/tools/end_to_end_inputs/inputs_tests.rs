//! The cases of the judge of the record's files, over a planted checkout and records written in
//! rustc's form. The cases under `end_to_end_inputs::` of the test target `tools` hold the same
//! refusals to the record that the host's compiler writes for a planted workspace.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

use super::{candidates, refusals};
use crate::paths::tests::Scratch;

const ROOT: &str = "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs";
const MODULE: &str = "crates/kestrike/benches/end_to_end/mod.rs";
const DRIVER: &str =
    "crates/kestrike/benches/end_to_end/../../../kestrike-tools/src/tools/measure_drive/driver.rs";
const WINDOW: &str = "crates/kestrike/src/failover/window.rs";

/// A checkout with the library's sources, the program's root and one module beside it, and one
/// file of the measuring driver, each file with a text of its own.
fn checkout(label: &str) -> Scratch {
    let scratch = Scratch::new(label);
    for file in [
        "crates/kestrike/src/lib.rs",
        WINDOW,
        "crates/kestrike/src/storage/credit_steps.rs",
        "crates/kestrike/src/storage/notes.txt",
        ROOT,
        MODULE,
        "crates/kestrike-tools/src/tools/measure_drive/driver.rs",
    ] {
        let at = scratch.0.join(file);
        fs::create_dir_all(at.parent().expect("a file below the top")).expect("made");
        fs::write(&at, format!("// {file}\n")).expect("written");
    }
    scratch
}

/// A record in rustc's form that lists `files`, written into the checkout at `top`: the rule
/// of the metadata, the rule of the record itself and one rule for each file.
fn recorded(top: &Path, files: &[&str]) -> std::path::PathBuf {
    let listed = files.join(" ");
    let mut text = format!(
        "/build/debug/deps/libkestrike_end_to_end-0123456789abcdef.rmeta: {listed}\n\n\
         /build/debug/deps/kestrike_end_to_end-0123456789abcdef.d: {listed}\n\n"
    );
    for file in files {
        text += &format!("{file}:\n");
    }
    let record = top.join("kestrike_end_to_end-0123456789abcdef.d");
    fs::write(&record, text).expect("the record is written");
    record
}

/// The program's own files and the driver's, which the program takes from the tools crate by a
/// path that climbs out of its directory, are judged and draw no line.
#[test]
fn the_program_s_files_and_the_driver_s_are_inputs_that_draw_no_line() {
    let scratch = checkout("end-to-end-inputs-pass");
    let record = recorded(&scratch.0, &[ROOT, MODULE, DRIVER]);
    assert_eq!(refusals(&scratch.0, &record), Ok(Vec::new()));
}

/// An input whose place stands under the library's sources is refused as the record lists it:
/// by a path that climbs into them, by a symbolic link beside the program's files, by a link
/// to a directory of them, and for a file there that is no Rust source. The judge follows the
/// link, so a rule that read the listed text for the sources' directory would pass the three
/// links.
#[test]
fn an_input_whose_place_stands_under_the_sources_is_refused_as_listed() {
    let scratch = checkout("end-to-end-inputs-place");
    let beside = scratch.0.join("crates/kestrike/benches/end_to_end");
    symlink("../../src/failover/window.rs", beside.join("linked.rs")).expect("linked");
    symlink("../../src/storage", beside.join("held")).expect("linked");
    symlink(scratch.0.join(WINDOW), beside.join("whole.rs")).expect("linked");
    let climbing = "crates/kestrike/benches/end_to_end/../../src/failover/window.rs";
    let linked = "crates/kestrike/benches/end_to_end/linked.rs";
    let held = "crates/kestrike/benches/end_to_end/held/notes.txt";
    let whole = "crates/kestrike/benches/end_to_end/whole.rs";
    let record = recorded(&scratch.0, &[ROOT, climbing, MODULE, linked, held, whole]);
    let lines = [climbing, linked, held, whole]
        .map(|input| format!("refused: an input under crates/kestrike/src: {input}"));
    assert_eq!(refusals(&scratch.0, &record), Ok(lines.to_vec()));
}

/// An input outside the sources that is the same file as one a name under them leads to is
/// refused by both names: a hard link beside the program's files, whose path and place hold
/// no word of the sources. A copy of the same text is another file and draws no line. A rule
/// of paths alone passes the hard link, and a rule of texts refuses the copy.
#[test]
fn an_input_that_is_the_same_file_as_a_candidate_is_refused_by_both_names() {
    let scratch = checkout("end-to-end-inputs-same");
    let beside = scratch.0.join("crates/kestrike/benches/end_to_end");
    fs::hard_link(scratch.0.join(WINDOW), beside.join("window.rs")).expect("linked");
    fs::copy(scratch.0.join(WINDOW), beside.join("copied.rs")).expect("copied");
    let window = "crates/kestrike/benches/end_to_end/window.rs";
    let copied = "crates/kestrike/benches/end_to_end/copied.rs";
    let record = recorded(&scratch.0, &[ROOT, window, copied]);
    let line = format!("refused: the input {window} is the same file as the candidate {WINDOW}");
    assert_eq!(refusals(&scratch.0, &record), Ok(vec![line]));
}

/// A record that is not a whole set of rules with the root among its files is a fault and
/// never an empty set of refusals: a record cut inside its first rule, one whose rules list no
/// file, one that lists files and not the root, an empty one and one that does not stand. A
/// judge that took what a cut record lists would pass a build it did not read.
#[test]
fn a_record_that_is_not_whole_or_does_not_list_the_root_is_a_fault() {
    let scratch = checkout("end-to-end-inputs-record-faults");
    let record = recorded(&scratch.0, &[ROOT, MODULE]);
    let whole = fs::read(&record).expect("the record reads");
    let named = "the record kestrike_end_to_end-0123456789abcdef.d";
    let fault = |reason: &str| Err(format!("{named} {reason}, so it is not read"));
    fs::write(&record, &whole[..40]).expect("cut");
    assert_eq!(
        refusals(&scratch.0, &record),
        fault("is no dependency file of one build: line 1 is no rule")
    );
    fs::write(
        &record,
        "/build/debug/deps/libkestrike_end_to_end-0123.rmeta: \n",
    )
    .expect("cut");
    assert_eq!(refusals(&scratch.0, &record), fault("lists no input"));
    fs::write(&record, "").expect("emptied");
    assert_eq!(refusals(&scratch.0, &record), fault("lists no input"));
    let rootless = recorded(&scratch.0, &[MODULE, DRIVER]);
    let root = format!("does not list the root {ROOT}");
    assert_eq!(refusals(&scratch.0, &rootless), fault(&root));
    fs::remove_file(&record).expect("removed");
    let unread = refusals(&scratch.0, &record).expect_err("no record stands");
    assert!(
        unread.starts_with(&format!("{named} cannot be read: "))
            && unread.ends_with(", so it is not read"),
        "{unread}"
    );
}

/// A listed path that leads to no regular file is a fault, whatever the other inputs are: a
/// name with no file, a link that leads back to itself, a link to a name with no file and a
/// directory. A judge that passed over an input it could not follow would pass a library
/// source behind such a path.
#[test]
fn a_listed_path_that_leads_to_no_regular_file_is_a_fault() {
    let scratch = checkout("end-to-end-inputs-unjudged");
    let beside = scratch.0.join("crates/kestrike/benches/end_to_end");
    symlink("looped.rs", beside.join("looped.rs")).expect("linked");
    symlink("absent.rs", beside.join("dangling.rs")).expect("linked");
    for name in ["gone.rs", "looped.rs", "dangling.rs", "."] {
        let input = format!("crates/kestrike/benches/end_to_end/{name}");
        let record = recorded(&scratch.0, &[ROOT, &input]);
        let fault = refusals(&scratch.0, &record).expect_err("the input is not judged");
        let opening = format!("the input {input} leads to no file, so it is not judged: ");
        assert!(fault.starts_with(&opening), "{fault}");
    }
}

/// The candidates are the files that the names under the sources lead to, each once and under
/// the first of its names: a Rust source, a file of another ending, the file behind a link
/// into the program's directory, and a hard-linked pair as one file. A link back to a
/// directory of the walk ends there and adds no file.
#[test]
fn the_candidates_are_the_files_the_names_under_the_sources_lead_to_each_once() {
    let scratch = checkout("end-to-end-inputs-candidates");
    let sources = scratch.0.join("crates/kestrike/src");
    fs::hard_link(scratch.0.join(WINDOW), sources.join("again.rs")).expect("linked");
    symlink("..", sources.join("storage/back")).expect("linked");
    symlink("../benches/end_to_end/mod.rs", sources.join("taken.rs")).expect("linked");
    let found = candidates(&scratch.0).expect("the sources are walked whole");
    let names: BTreeSet<&str> = found.values().map(String::as_str).collect();
    let expected = [
        "crates/kestrike/src/again.rs",
        "crates/kestrike/src/lib.rs",
        "crates/kestrike/src/storage/credit_steps.rs",
        "crates/kestrike/src/storage/notes.txt",
        "crates/kestrike/src/taken.rs",
    ];
    assert_eq!(names, BTreeSet::from(expected));
    let status = fs::metadata(scratch.0.join(MODULE)).expect("the module's status reads");
    assert_eq!(
        found.get(&(status.dev(), status.ino())).map(String::as_str),
        Some("crates/kestrike/src/taken.rs")
    );
    // The program's module is a candidate now, so it is refused as an input.
    let record = recorded(&scratch.0, &[ROOT, MODULE]);
    let line = format!(
        "refused: the input {MODULE} is the same file as the candidate crates/kestrike/src/taken.rs"
    );
    assert_eq!(refusals(&scratch.0, &record), Ok(vec![line]));
}

/// Sources that are not walked whole are a fault that names the entry, for the candidates and
/// for the judge alike: a link that leads back to itself, a link to a name with no file, and a
/// directory that does not list. The last is not planted for a user who lists every directory.
#[test]
fn sources_that_are_not_walked_whole_are_a_fault_that_names_the_entry() {
    let opening = |entry: &str| format!("crates/kestrike/src is not walked whole: {entry}: ");
    for target in ["looped.rs", "absent.rs"] {
        let scratch = checkout("end-to-end-inputs-unwalked");
        let link = scratch.0.join("crates/kestrike/src/failover/looped.rs");
        symlink(target, link).expect("linked");
        let fault = candidates(&scratch.0).expect_err("the walk stops at the link");
        let entry = "crates/kestrike/src/failover/looped.rs";
        assert!(fault.starts_with(&opening(entry)), "{fault}");
        let record = recorded(&scratch.0, &[ROOT, MODULE]);
        let judged = refusals(&scratch.0, &record).expect_err("the judge stops at the link");
        assert!(judged.starts_with(&opening(entry)), "{judged}");
    }
    let scratch = checkout("end-to-end-inputs-unlisted");
    let closed = scratch.0.join("crates/kestrike/src/storage");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("closed");
    let listed = fs::read_dir(&closed).is_ok();
    let fault = candidates(&scratch.0);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).expect("opened");
    if !listed {
        let fault = fault.expect_err("the walk stops at the directory");
        assert!(
            fault.starts_with(&opening("crates/kestrike/src/storage")),
            "{fault}"
        );
    }
    let absent = Scratch::new("end-to-end-inputs-no-sources");
    let fault = candidates(&absent.0).expect_err("no sources stand");
    assert!(
        fault.starts_with(&opening("crates/kestrike/src")),
        "{fault}"
    );
}
