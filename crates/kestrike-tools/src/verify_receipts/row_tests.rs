//! The row command's unit cases: the inventory's hold on the name under which a lane's run
//! reports the target a judge names, the refusal of a commit that lists an entry the
//! comparison does not read, the refusal of a checkout that holds, among a package's
//! inputs, an entry Git does not track or an entry of a kind that Git lists in no form, the
//! lane script's hold on the same inputs, the
//! arms' list and the files each arm declares, the module that the command's words name for a
//! keyed job and for no other, and the hand-over of the judge's module to the read-only path
//! of `credit`.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::super::admit::{Checkout, INVENTORY, WORKFLOW};
use super::super::arguments::{KEYED, parse};
use super::super::checker::{Checker, QUINT};
use super::super::command::judged;
use super::super::credit::Refused;
use super::super::evidence::named;
use super::super::pointer::WORKSPACE;
use super::super::pointer_links::{Judge, Selection, judge_of};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::receipt::COMMITTED;
use super::super::row_copy::Scratch as Copy;
use super::super::row_copy_tests::Temporary;
use super::super::row_long_run::LONG_RUN;
use super::super::row_loom::LOOM;
use super::super::row_receipt::Outcome;
use super::super::row_search_nightly::SEARCH_NIGHTLY;
use super::super::row_tlc::{TLC, Tlc};
use super::super::row_workspace::Workspace;
use super::super::starts::Starts;
use super::super::unheld::LANE_SCRIPT;
use super::super::values::said;
use super::{
    ARMS, Arm, Fault, INPUTS, Mutant, Run, Verdict, asked, commit, live, ran_on, refusal, reported,
    searched, stated, unnamed,
};
use crate::args::{Parsed, Values};
use crate::environ::{self as environment, Environ};
use crate::json::{self, Text, Value};
use crate::measurement_frame::tracked_tree::{self, environ, git, repository};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

/// An inventory of three packages: one with a library, a binary and an integration test, one
/// whose name holds a `-`, and one that lists an integration test of the first one's name.
fn inventory() -> Value {
    json::parse(
        r#"{"ordinary": {
            "replay": {"targets": ["replay", "replay_tool", "replay_it", "shared_it"]},
            "replay-aws": {"targets": ["replay_aws", "doc:replay_aws", "owner-cli"]},
            "other": {"targets": ["other", "shared_it"]}
        }, "asan": {"unlisted": {"targets": ["unlisted"]}}}"#,
    )
    .expect("the inventory is JSON")
}

/// A judge's target is asked under the name the lane's run gives its test executable, as the
/// arm's plan reads it of the judged commit, where the inventory lists that name for the
/// judge's package and for no other.
#[test]
fn a_judge_s_target_is_the_one_the_inventory_lists_for_its_package_alone() {
    let inventory = inventory();
    for (package, target, own) in [
        ("replay", "lib", "replay"),
        ("replay", "replay_it", "replay_it"),
        ("replay", "replay-tool", "replay_tool"),
        ("replay-aws", "lib", "replay_aws"),
        ("other", "lib", "other"),
    ] {
        let held = reported(&inventory, package, target, own);
        let held = held.map_err(|refused| refused.reason().to_string());
        assert_eq!(held, Ok(()), "{package} {target}");
    }
}

/// An unknown mapping is refused: a package the inventory's section lacks, a target it does
/// not list for the package, one it lists for another package alone, and one it lists by
/// another spelling. An ambiguous one is refused: a name that two packages list. Each refusal
/// names the judge's package and target.
#[test]
fn an_unknown_or_ambiguous_target_is_refused() {
    let inventory = inventory();
    for (package, target, own, why) in [
        (
            "unlisted",
            "lib",
            "unlisted",
            "lists no target unlisted for the package unlisted",
        ),
        (
            "replay",
            "none_it",
            "none_it",
            "lists no target none_it for the package replay",
        ),
        (
            "replay",
            "other",
            "other",
            "lists no target other for the package replay",
        ),
        (
            "replay-aws",
            "owner-cli",
            "owner_cli",
            "lists no target owner_cli for the package replay-aws",
        ),
        (
            "replay",
            "shared_it",
            "shared_it",
            "lists a target shared_it for 2 packages",
        ),
        (
            "other",
            "shared_it",
            "shared_it",
            "lists a target shared_it for 2 packages",
        ),
    ] {
        let refused = reported(&inventory, package, target, own).expect_err("no one target");
        let reason = refused.reason().to_string();
        let names =
            format!("the lane's run names no one target for the judge's {package} {target}: ");
        assert!(
            reason.starts_with(&names) && reason.contains(why),
            "{reason}"
        );
    }
    let formless = json::parse(r#"{"ordinary": ["replay"]}"#).expect("JSON");
    for inventory in [&formless, &Value::Null] {
        let refused = reported(inventory, "replay", "lib", "replay").expect_err("no listing");
        let reason = refused.reason().to_string();
        assert!(
            reason.contains("lists no target replay for the package replay"),
            "{reason}"
        );
    }
}

/// Each arm routes a pointer-linked row to its lane's judge. The command refuses jobs
/// outside all arms.
#[test]
fn each_lane_a_row_links_has_one_arm_and_a_job_of_another_lane_has_none() {
    let served = [
        (WORKSPACE, 1),
        (LONG_RUN, 1),
        (SEARCH_NIGHTLY, 1),
        (QUINT, 1),
        (LOOM, 1),
        (TLC, 1),
        ("campaigns", 0),
        ("", 0),
    ];
    let unserved = KEYED.into_iter().filter(|job| ![LOOM, TLC].contains(job));
    for (job, arms) in served.into_iter().chain(unserved.map(|job| (job, 0))) {
        let serving = ARMS.iter().filter(|arm| arm.jobs().contains(&job));
        assert_eq!(serving.count(), arms, "the arms of the job {job:?}");
    }
}

#[test]
fn a_stored_run_is_held_to_the_commit_its_lane_recorded_ahead_of_its_first_build() {
    let scratch = Scratch::new("row-bound");
    let evidence = scratch.0.as_path();
    let ran = "89abcdef0123456789abcdef0123456789abcdef";
    let judged = "0123456789abcdef0123456789abcdef01234567";
    let unbound = "the stored lane run is held to no commit that its tests ran on: ";
    let digest = "3d51eb31d2eaa0c0163e0e6e240f4370d06d484c91f4db87d14778c6140c67e3";
    let held = |job: &str, record: Option<&str>, ends: Result<(), String>| {
        if let Some(text) = record {
            fs::write(evidence.join("commit.txt"), text).expect("the lane's record");
        }
        let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
        let bound = arm.expect("the lane's arm").bound(judged, evidence);
        let bound = bound.map_err(|refused| refused.reason().to_string());
        let ends = ends.map(|()| Some(digest.to_owned()));
        let ends = ends.map_err(|why| format!("{unbound}{why}"));
        assert_eq!(bound, ends, "{job}: {record:?}");
    };
    let absent = "its evidence holds no commit.txt, which the lane writes ahead of its first build in a checkout at one commit";
    let other = |stated: &str| {
        format!("its commit.txt holds \"{stated}\", and the judged commit is {judged}")
    };
    for job in [WORKSPACE, LONG_RUN, SEARCH_NIGHTLY, LOOM, TLC] {
        held(job, None, Err(absent.to_owned()));
    }
    for job in [WORKSPACE, LONG_RUN, SEARCH_NIGHTLY, LOOM, TLC] {
        held(
            job,
            Some(&format!("{ran}\n")),
            Err(other(&format!("{ran}\\n"))),
        );
        held(job, Some(judged), Err(other(judged)));
        let twice = format!("{judged}\n{judged}\n");
        let shown = format!("{judged}\\n{}", &judged[..39]);
        held(job, Some(&twice), Err(other(&shown)));
        let spaced = format!(" {judged}\n");
        held(job, Some(&spaced), Err(other(&format!(" {judged}\\n"))));
        held(job, Some(""), Err(other("")));
        held(job, Some(&format!("{judged}\n")), Ok(()));
        let record = evidence.join("commit.txt");
        fs::rename(&record, evidence.join("elsewhere")).expect("the record moves");
        std::os::unix::fs::symlink("elsewhere", &record).expect("the record is a link");
        let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
        let linked = arm.expect("the lane's arm").bound(judged, evidence);
        let linked = linked.expect_err("a linked record").to_string();
        assert!(
            linked.contains("'commit.txt' is a symbolic link"),
            "{job}: {linked}"
        );
        fs::remove_file(&record).expect("the link leaves");
    }
}

/// Beside the command's six declared inputs, the manifest at the commit's top and the census's
/// declaration, an arm names the files of the judged commit that
/// its lane's judge reads by their paths in the checkout, and the command holds each to that
/// commit as it holds those. The Quint arm names its lane's declaration of pins and blocked
/// cases, under the path by which the lane's checker reads it, so no other file stands for
/// the one the judge reads, and the TLC registry, which declares the jar that the judge holds a
/// temporal case to. The workspace arm names none: a row of the workspace lane is held
/// to the six, the manifest and the census's declaration alone, at a commit that holds no file
/// of the Quint lane as at any other.
#[test]
fn the_quint_arm_declares_its_lane_s_pins_and_the_workspace_arm_no_file() {
    let declared = |job: &str| {
        let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
        arm.expect("the job has an arm").declared()
    };
    assert_eq!(
        declared(QUINT),
        [
            "verification/quint/expected.json",
            "verification/tlc/expected.json"
        ]
    );
    let checker = Checker::of(QUINT).expect("the Quint lane has a checker");
    assert_eq!(
        declared(QUINT)[0],
        checker.declaration(),
        "the path under which the lane's checker reads its declaration"
    );
    assert!(
        declared(WORKSPACE).is_empty(),
        "the workspace arm declares {:?}",
        declared(WORKSPACE)
    );
}

/// A commit that lists a submodule's entry is one the command compares nothing of at that
/// name: the entry's files stand in a repository of their own, and Git's status of the
/// checkout shows no change there. The checkout is refused by the entry's name, as one whose
/// entry the command has not compared and in no words of a file that differs; the commit
/// ahead of the entry is the checkout's.
#[test]
fn a_commit_that_lists_a_submodule_s_entry_is_refused_as_not_compared() {
    let scratch = repository("row-commit-submodule", &[("plain.txt", b"text\n")]);
    let (top, environ) = (scratch.0.as_path(), environ());
    let judged = || commit(top, &environ).map_err(|refused| refused.reason().to_string());
    let plain = tracked_tree::commit(top, "a file");
    assert_eq!(judged(), Ok(plain.clone()));

    fs::create_dir(top.join("sub")).expect("the submodule's directory is made");
    let entry = format!("160000,{plain},sub");
    git(top, &["update-index", "--add", "--cacheinfo", &entry]);
    let listed = tracked_tree::commit(top, "a submodule's entry");
    let entries = git(top, &["ls-tree", &listed, "sub"]).stdout;
    assert!(entries.starts_with(b"160000 commit "), "{entries:?}");
    assert_eq!(
        judged(),
        Err("the commit lists \"sub\", which is a submodule's entry, whose files no comparison reads: the command has not compared the entry with the checkout, so the checkout's files are not known to be the commit's".to_owned())
    );
}

/// An entry that Git does not track is refused where it stands among a package's inputs, which
/// a lane builds from and the admission reads by their paths in the checkout, and nowhere else.
/// Among the inputs count a file under a package's `src` or `tests` at any depth, its
/// `Cargo.toml` and its `build.rs`, under a name that Git prints quoted and under a rule by
/// which Git ignores it as under any other, and an entry that Git lists as one name and that
/// can stand for the inputs below it: a link at a package's `src` or at the package's own
/// name, and a directory there with a repository of its own. A file beside a package's inputs,
/// ignored or not, in a directory of another name there or outside the packages refuses
/// nothing.
#[test]
fn an_entry_git_does_not_track_is_refused_among_a_package_s_inputs_alone() {
    let scratch = repository(
        "row-unnamed",
        &[
            ("crates/a/src/lib.rs", b"pub fn a() {}\n"),
            ("crates/d/Cargo.toml", b"[package]\n"),
            (
                ".gitignore",
                b"*.bk\n/crates/a/tests/hidden.rs\n/crates/b/\n",
            ),
        ],
    );
    let (top, environ) = (scratch.0.as_path(), environ());
    tracked_tree::commit(top, "a package");
    let held = || unnamed(top, &environ).map_err(|refused| refused.reason().to_string());
    assert_eq!(held(), Ok(()));
    let file = |path: &str| {
        let path = top.join(path);
        fs::create_dir_all(path.parent().expect("a file's directory")).expect("the directory");
        fs::write(&path, "pub fn later() {}\n").expect("the file is written");
        path
    };
    for beside in [
        "notes.md",
        "crates/a/later.rs",
        "crates/a/later.rs.bk",
        "crates/a/srcs/later.rs",
        "crates/a/Cargo.toml.bk",
        "crates/a/fuzz/target/src/later.rs",
    ] {
        file(beside);
        assert_eq!(held(), Ok(()), "{beside}");
    }
    for (among, printed) in [
        ("crates/a/src/later.rs", "crates/a/src/later.rs"),
        (
            "crates/a/src/deep/er/later.rs",
            "crates/a/src/deep/er/later.rs",
        ),
        ("crates/a/src/a\tb.rs", "\"crates/a/src/a\\tb.rs\""),
        ("crates/a/src/lib.rs.bk", "crates/a/src/lib.rs.bk"),
        ("crates/a/tests/later.rs", "crates/a/tests/later.rs"),
        ("crates/a/tests/hidden.rs", "crates/a/tests/hidden.rs"),
        ("crates/b/Cargo.toml", "crates/b/Cargo.toml"),
        ("crates/b/build.rs", "crates/b/build.rs"),
    ] {
        let written = file(among);
        let said = held().expect_err(among);
        let opening = format!("the checkout holds {printed}, which Git does not track");
        assert!(said.starts_with(&opening), "{among}: {said}");
        fs::remove_file(written).expect("the file is taken away");
        let _ = fs::remove_dir_all(top.join("crates/a/src/deep"));
        let _ = fs::remove_dir(top.join("crates/b"));
        assert_eq!(held(), Ok(()), "{among}");
    }
    let elsewhere = top.join("crates/a/srcs");
    for (link, printed) in [("crates/d/src", "crates/d/src"), ("crates/b", "crates/b")] {
        std::os::unix::fs::symlink(&elsewhere, top.join(link)).expect("the link is made");
        let said = held().expect_err(link);
        let opening = format!("the checkout holds {printed}, which Git does not track");
        assert!(said.starts_with(&opening), "{link}: {said}");
        fs::remove_file(top.join(link)).expect("the link is taken away");
    }
    let own = top.join("crates/c");
    fs::create_dir(&own).expect("the directory is made");
    git(&own, &["init", "--quiet"]);
    fs::create_dir(own.join("src")).expect("its sources' directory is made");
    fs::write(own.join("src/lib.rs"), "pub fn c() {}\n").expect("its source is written");
    tracked_tree::commit(&own, "a repository of its own");
    let said = held().expect_err("a directory with a repository of its own");
    let opening = "the checkout holds crates/c/, which Git does not track";
    assert!(said.starts_with(opening), "{said}");
}

/// A repository that folds the case of names hides from Git's listing a file whose name
/// differs from a tracked one's by case alone. The system holds it as a second file, and the
/// admission opens it by its own name, so the listing tells names apart by their case
/// whatever the repository's setting says, and such a file among a package's sources is
/// refused. On a file system that folds case itself the two names are one file, and the
/// case holds nothing there.
#[test]
fn a_source_git_does_not_track_is_refused_in_a_repository_that_folds_the_case_of_names() {
    let scratch = repository(
        "row-unnamed-case",
        &[("crates/a/src/Later.rs", b"pub fn a() {}\n")],
    );
    let (top, environ) = (scratch.0.as_path(), environ());
    tracked_tree::commit(top, "a package");
    git(top, &["config", "core.ignoreCase", "true"]);
    let held = || unnamed(top, &environ).map_err(|refused| refused.reason().to_string());
    assert_eq!(held(), Ok(()));
    let second = top.join("crates/a/src/later.rs");
    if second.exists() {
        return;
    }
    fs::write(&second, "pub fn later() {}\n").expect("the file is written");
    let said = held().expect_err("a second file under the tracked one's name in another case");
    let opening = "the checkout holds crates/a/src/later.rs, which Git does not track";
    assert!(said.starts_with(opening), "{said}");
}

/// A listing that ends well and warns of a directory it could not open is no whole one: its
/// silence shows no file. A directory among a package's sources that its owner may search
/// and not read hides its entries from Git, and a reader that is given a file's name there
/// still opens the file, so the checkout is refused by the warning's own line. A user whom
/// the directory's mode does not bind reads it all the same, and the case holds nothing
/// there.
#[test]
fn a_listing_that_warns_of_a_directory_it_could_not_open_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = repository(
        "row-unnamed-closed",
        &[("crates/a/src/lib.rs", b"pub fn a() {}\n")],
    );
    let (top, environ) = (scratch.0.as_path(), environ());
    tracked_tree::commit(top, "a package");
    let held = || unnamed(top, &environ).map_err(|refused| refused.reason().to_string());
    let closed = top.join("crates/a/src/closed");
    fs::create_dir(&closed).expect("the directory is made");
    fs::write(closed.join("later.rs"), "pub fn later() {}\n").expect("the file is written");
    let mode = |mode: u32| {
        fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o311);
    if fs::read_dir(&closed).is_ok() {
        mode(0o755);
        return;
    }
    let said = held();
    mode(0o755);
    let said = said.expect_err("a directory that Git could not open");
    let opening = "git lists no whole set of the entries it does not track under crates: ";
    assert!(
        said.starts_with(opening) && said.contains("crates/a/src/closed"),
        "{said}"
    );
    let said = held().expect_err("the directory's file, once Git can list it");
    let opening = "the checkout holds crates/a/src/closed/later.rs, which Git does not track";
    assert!(said.starts_with(opening), "{said}");
}

/// An entry that is neither a regular file, a directory nor a link stands in no listing of
/// Git, tracked or not, and a reader that is given its name opens it all the same. A FIFO
/// among a package's inputs is refused by its kind, which the walk reads from the directory
/// that holds it. The FIFO has no mode bit and no writer, so an open of it would fail or
/// wait: the refusal names the entry, and the call returns. A FIFO beside a package's inputs
/// refuses nothing.
#[test]
fn a_fifo_among_a_package_s_inputs_is_refused_by_its_kind_with_no_open() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStringExt;

    let scratch = repository(
        "row-unnamed-kind",
        &[("crates/a/src/deep/lib.rs", b"pub fn a() {}\n")],
    );
    let (top, environ) = (scratch.0.as_path(), environ());
    tracked_tree::commit(top, "a package");
    let held = || unnamed(top, &environ).map_err(|refused| refused.reason().to_string());
    let fifo = |path: &str| {
        let path = top.join(path);
        let named = CString::new(path.clone().into_os_string().into_vec());
        let named = named.expect("a path without NUL");
        // SAFETY: `named` is a NUL-terminated path that outlives the call, and the call reads
        // nothing else.
        assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o000) }, 0);
        path
    };
    let beside = fifo("crates/a/later.rs");
    assert_eq!(held(), Ok(()), "a FIFO beside the package's inputs");
    fs::remove_file(beside).expect("the FIFO is taken away");
    for among in ["crates/a/src/deep/later.rs", "crates/a/build.rs"] {
        let made = fifo(among);
        let said = held().expect_err(among);
        let opening = format!(
            "the checkout holds {among}, which is neither a regular file, a directory nor a link"
        );
        assert!(said.starts_with(&opening), "{said}");
        fs::remove_file(made).expect("the FIFO is taken away");
        assert_eq!(held(), Ok(()), "{among}");
    }
}

/// Two entries of which Git's listing says nothing are refused among a package's inputs: one named
/// `.git`, and a tracked link to a directory. An ignored file stands behind the link, and Git lists
/// it at its own path, outside the inputs. So is a tracked link to a directory at a package's name
/// and at the packages' own. A link to a file passes, and so does a link to a
/// directory that stands beside the inputs.
#[test]
fn a_link_to_a_directory_and_an_entry_named_git_among_a_package_s_inputs_are_refused() {
    let scratch = repository(
        "row-unnamed-behind",
        &[
            ("crates/a/tests/data/held", b"held\n"),
            ("notes/held", b"held\n"),
            (".gitignore", b"/notes/later\n"),
        ],
    );
    let (top, environ) = (scratch.0.as_path(), environ());
    let link = |to: &str, at: &str| {
        std::os::unix::fs::symlink(to, top.join(at)).expect("the link is made");
        tracked_tree::commit(top, "a link");
    };
    link("held", "crates/a/tests/data/file");
    link("data/held", "crates/a/tests/beside");
    link("../../notes", "crates/a/notes");
    let held = || unnamed(top, &environ).map_err(|refused| refused.reason().to_string());
    assert_eq!(held(), Ok(()), "links to files, and one beside the inputs");

    let git = top.join("crates/a/tests/data/.git");
    fs::write(&git, "no repository\n").expect("the file is written");
    let said = held().expect_err("a file named .git");
    let opening = "the checkout holds crates/a/tests/data/.git, which is named .git, at a path of";
    assert!(said.starts_with(opening), "{said}");
    fs::remove_file(git).expect("the file is taken away");

    link("../../../notes", "crates/a/tests/notes");
    fs::write(top.join("notes/later"), "later\n").expect("the ignored file is written");
    let linked = |at: &str| {
        let said = held().expect_err(at);
        let opening =
            format!("the checkout holds {at}, which is a link to a directory, at a path of");
        assert!(said.starts_with(&opening), "{said}");
    };
    linked("crates/a/tests/notes");
    fs::remove_file(top.join("crates/a/tests/notes")).expect("the link is taken away");
    link("../notes", "crates/b");
    linked("crates/b");
    fs::rename(top.join("crates"), top.join("packages")).expect("the packages move");
    link("packages", "crates");
    linked("crates");
}

/// The lane script's function `commit_changes` holds a checkout to the names that the row
/// command holds it to, in one array on one line.
#[test]
fn the_lane_script_s_inputs_of_a_package_are_the_row_command_s() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/rust-lane.sh");
    let text = fs::read_to_string(script).expect("the lane script reads");
    let listed: Vec<Vec<&str>> = text
        .lines()
        .filter_map(|line| line.split_once(" package_inputs=(")?.1.strip_suffix(')'))
        .map(|names| names.split(' ').collect())
        .collect();
    assert_eq!(listed, [INPUTS]);
}

/// `values` is the command line `words` as the tool's reader takes it.
fn values(words: &[&str]) -> Values {
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    match parse(&words) {
        Parsed::Run(values) => values,
        other => panic!("the reader refuses {words:?}: {other:?}"),
    }
}

/// The command takes one module for a keyed job and none for another, ahead of the ledger's
/// read: for
/// each keyed job, words with no module, with an empty one and with two are refused, each by
/// a line that names `--module`, the first two with the job; the words with one module are
/// the judge, the module behind the job in the judge's one order, for a record and for exact
/// tests; a module that is an absolute path is refused as each word of the judge that is
/// one; and a row whose judge names another module is refused by the standing line on a
/// judge that differs from the command's words, where the words with the row's own module
/// are the row's judge. For a job that no module keys, a record's judge and one of exact
/// tests of a lane an arm serves, a record's of a lane none serves and one of a job whose
/// name only opens with a keyed job's, a module is refused by a line that names `--module`
/// and the job, an empty one and one that is an absolute path among them: the module's
/// refusal stands ahead of the path's.
#[test]
fn the_command_takes_one_module_for_a_keyed_job_and_none_for_another() {
    const OPENING: [&str; 5] = ["row", "--ledger", "l.json", "--row", "r"];
    const EXACT: [&str; 6] = ["--package", "p", "--target", "lib", "--test", "a"];
    let read = |words: &[&[&str]]| {
        let values = values(&[&OPENING[..], &words.concat()].concat());
        let judge = asked(&values).map(|judge| judge.words()[3..].join(" "));
        judge.map_err(|refused| refused.reason().to_string())
    };
    let record = ["--record", "m"];
    for job in KEYED {
        let lacked = format!(
            "row takes --module by the job: the job {job:?} takes --module with a value, the module that keys its records, and the command's words name none"
        );
        let named = ["--job", job];
        assert_eq!(read(&[&named, &record]), Err(lacked.clone()), "{job}");
        let empty = ["--module", ""];
        assert_eq!(read(&[&named, &empty, &record]), Err(lacked), "{job}");
        let (one, other) = (["--module", "a_model"], ["--module", "b_model"]);
        let twice = Err("row takes --module once".to_owned());
        assert_eq!(read(&[&named, &one, &other, &record]), twice, "{job}");
        let own = format!("--ledger l.json --row r --job {job} --module a_model");
        // The command line names the module ahead of the job: the judge holds its one order.
        let judge = read(&[&one, &named, &record]);
        assert_eq!(judge, Ok(format!("{own} --record m")), "{job}");
        let exact = read(&[&named, &one, &EXACT]);
        let tests = format!("{own} --package p --target lib --test a");
        assert_eq!(exact, Ok(tests), "{job}");
        let rooted = read(&[&named, &["--module", "/a_model"], &record]);
        let path =
            "the command's words hold an absolute path, /a_model, which no receipt's key holds";
        assert_eq!(rooted, Err(path.to_owned()), "{job}");
        // The command's own words are read whole, as a judge's value is: a value that is a
        // slash alone, or holds one directly behind a colon, is an absolute path, which the
        // reading of a detail line passes; a slash behind no colon and at no start is none.
        for value in ["/", "/:x", "a:/"] {
            let refused = read(&[&named, &one, &["--record", value]]);
            let path = format!(
                "the command's words hold an absolute path, {value}, which no receipt's key holds"
            );
            assert_eq!(refused, Err(path), "{job} {value}");
        }
        let plain = read(&[&named, &one, &["--record", "a/b:c"]]);
        assert_eq!(plain, Ok(format!("{own} --record a/b:c")), "{job}");
        let ledger = format!(
            r#"{{"rows": [{{"id": "r", "judge": "scripts/tool.sh verify-receipts row {own} --record m",
                "statement": {{"path": "s.md"}},
                "mutant": {{"path": "m.rs", "old": "a", "new": "b", "expect": "c"}}}}]}}"#
        );
        let ledger = json::parse(&ledger).expect("the ledger is JSON");
        let held = |module: [&str; 2]| {
            let values = values(&[&OPENING[..], &named, &module, &record].concat());
            let asked = asked(&values).expect("the words are a judge");
            let stated = stated(&ledger, &asked).map(|_| ());
            stated.map_err(|refused| refused.reason().to_string())
        };
        let differs = format!(
            "the judge of the row r is `scripts/tool.sh verify-receipts row {own} --record m`, not the command's words"
        );
        assert_eq!(held(other), Err(differs), "{job}");
        assert_eq!(held(one), Ok(()), "{job}");
    }
    for (job, selection) in [
        (WORKSPACE, &record[..]),
        (WORKSPACE, &EXACT[..]),
        (QUINT, &record[..]),
        ("miri", &record[..]),
        ("loom-nightly", &record[..]),
    ] {
        let named = ["--job", job];
        for module in ["a_model", "", "/a_model"] {
            let spare = format!(
                "row takes --module by the job: the job {job:?} takes no --module, which keys the records of another job, and the command's words name the module {module:?}"
            );
            let refused = read(&[&named, &["--module", module], selection]);
            assert_eq!(refused, Err(spare), "{job} {selection:?}");
        }
        assert!(read(&[&named, selection]).is_ok(), "{job} {selection:?}");
    }
    // A job and a module of the command's words may hold any text, since the misfit is said
    // ahead of the words' form: each stands in the refusal quoted on one line and cut behind
    // 256 characters with the count of the bytes left out. A refusal that printed the job as
    // it is written would hold the line feed, and one that printed either whole would grow by
    // the 44 bytes each leaves out here.
    let long = format!("a\nb{}", "c".repeat(297));
    let cut = format!("\"a\\nb{}\" and 44 more bytes", "c".repeat(253));
    let spare = format!(
        "row takes --module by the job: the job {cut} takes no --module, which keys the records of another job, and the command's words name the module {cut}"
    );
    let refused = read(&[&["--job", &long], &["--module", &long], &record]);
    assert_eq!(refused, Err(spare));
}

/// The judge's module reaches the read-only path of `credit`. Over a stored run of a Loom
/// module with its saved receipt and no report, the judgment of a row whose judge names that
/// module ends at the run's own refusal: a run with no report was not judged. The same
/// judgment handed no module reads `unbound-input`: the receipt derived from the evidence
/// for no module differs from the saved one. So the first verdict fails where the command
/// hands the module on to no one. A judge of another module reads `unbound-input` as well,
/// so a row is judged on a run of its own module alone. The run holds its output, its exit
/// and, among its pins, the line of the judged commit, by which the workspace arm takes a
/// stored run, and the lane's receipt step, `receipt` under the module, saves its receipt
/// beside them; no step of the judgment reads the record the judge names, so the case names
/// one of no catalog. Whether the job and the module cover the record stays `credit`'s rule,
/// which its own cases hold. Each verdict is a tool failure, and no incomplete run, which
/// gives the same two texts. Over a stored run whose directory is absent the judgment fails
/// and makes no directory: the arm's binding of a stored run refuses it ahead of `credit`.
#[test]
fn the_judge_s_module_reaches_the_read_only_path_of_credit() {
    const MODEL: &str = "credit_model";
    const JUDGED: &str = "0123456789abcdef0123456789abcdef01234567";
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let scratch = Scratch::new("row-module-hand-over");
    let evidence = scratch.0.as_path();
    let ran_on = format!("{JUDGED}\n");
    for (name, text) in [
        ("run.txt", "running 0 tests\n"),
        ("exit.txt", "0\n"),
        ("commit.txt", &ran_on),
    ] {
        fs::write(evidence.join(name), text).expect("the run's file is written");
    }
    let environ = Environ::new();
    let (job, module, revision) = (Text::from("loom"), Text::from(MODEL), Text::from(JUDGED));
    let step = ("receipt", &job, Some(&module), evidence, None, false);
    let saved = judged(&checkout, step, Vec::new(), &revision, &environ);
    saved.expect("the lane's receipt step saves the run's receipt");
    let judge = |module| Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "r",
        job: "loom",
        module: Some(module),
        selection: Selection::Record("a-record"),
    };
    let judged_on = |arm: &dyn Arm, judge: &Judge<'_>, stored: &Path| {
        let run = Run {
            top: &top,
            environ: &environ,
            checkout: &checkout,
            commit: JUDGED,
            side: Tree::new(&top, &environ).at(JUDGED),
            judge,
            mutant: Mutant {
                path: "",
                old: "",
                new: "",
                expect: "",
            },
            reported: None,
        };
        live(&run, arm, Some(stored), &[], false).map(|(verdict, _)| verdict)
    };
    let absent = evidence.join("absent");
    let accepting = Between(|_, _| Ok(None));
    let unread = judged_on(&accepting, &judge(MODEL), &absent);
    let unread = unread.err().expect("an absent run is no judged one");
    let unread = unread.reason().to_string();
    assert!(!unread.contains("commit.txt"), "{unread}");
    assert!(!absent.exists(), "the judgment made its evidence directory");
    let verdict = |judge: &Judge<'_>| {
        let verdict = judged_on(&Workspace, judge, evidence).expect("the run is judged");
        assert!(verdict.outcome == Outcome::Failure, "{}", verdict.detail);
        format!("{}: {}", verdict.detail, verdict.said)
    };
    assert_eq!(
        verdict(&judge(MODEL)),
        "a-record: loom tool-failure: the run was not judged"
    );
    let differs = "the imported receipt differs from the receipt derived from the evidence";
    assert_eq!(
        verdict(&judge("another_model")),
        format!("a-record: loom unbound-input: {differs}")
    );
    let saved = named(evidence, "receipt.json");
    let unhanded = (
        "credit",
        &job,
        None,
        evidence,
        Some(saved.as_os_str()),
        true,
    );
    let lane = judged(&checkout, unhanded, Vec::new(), &revision, &environ);
    let lane = lane.expect("the run is judged");
    let first = lane.refusals.first();
    let first = first.map(|refused| (refused.code, said(&refused.reason).to_string()));
    assert_eq!(first, Some(("unbound-input", differs.to_owned())));
}

struct Between(fn(&str, &Path) -> Result<Option<String>, Fault>);

impl Arm for Between {
    fn jobs(&self) -> &'static [&'static str] {
        &[LOOM]
    }

    fn bound(&self, commit: &str, evidence: &Path) -> Result<Option<String>, Fault> {
        (self.0)(commit, evidence)
    }

    fn entry(&self, _checkout: &Checkout<'_>, _name: &str) -> Result<String, Fault> {
        Err(refusal("no case credits a test"))
    }

    fn recipe(
        &self,
        _run: &Run<'_>,
        _copy: &Copy<'_>,
        _evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        Err(refusal("no case runs a lane"))
    }

    fn planned(
        &self,
        _run: &Run<'_>,
        _mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        Ok(Ok(None))
    }

    fn mutant(&self, _run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        Err(refusal("no case applies a mutant"))
    }
}

#[test]
fn a_verdict_of_a_stored_run_is_held_to_the_digest_of_the_record_that_row_read() {
    const JUDGED: &str = "0123456789abcdef0123456789abcdef01234567";
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let scratch = Scratch::new("row-record-digest");
    let evidence = scratch.0.as_path();
    let environ = Environ::new();
    let (job, module) = (Text::from(LOOM), Text::from("credit_model"));
    let revision = Text::from(JUDGED);
    let record = evidence.join("commit.txt");
    let recorded = || fs::write(&record, format!("{JUDGED}\n")).expect("the lane's record");
    let saved = || {
        let step = ("receipt", &job, Some(&module), evidence, None, false);
        let saved = judged(&checkout, step, Vec::new(), &revision, &environ);
        saved.expect("the lane's receipt step saves the run's receipt");
    };
    let judge = Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "r",
        job: LOOM,
        module: Some("credit_model"),
        selection: Selection::Record("a-record"),
    };
    let run = Run {
        top: &top,
        environ: &environ,
        checkout: &checkout,
        commit: JUDGED,
        side: Tree::new(&top, &environ).at(JUDGED),
        judge: &judge,
        mutant: Mutant {
            path: "",
            old: "",
            new: "",
            expect: "",
        },
        reported: None,
    };
    let ended = |bound: fn(&str, &Path) -> Result<Option<String>, Fault>, mutated: bool| {
        live(&run, &Between(bound), Some(evidence), &[], mutated)
            .map(|(verdict, _)| (verdict.outcome.exit(), verdict.detail))
            .map_err(|refused| refused.reason().to_string())
    };
    let leaves = |commit: &str, evidence: &Path| {
        let read = ran_on(commit, evidence)?;
        fs::remove_file(evidence.join("commit.txt")).expect("the record leaves");
        Ok(Some(read))
    };
    let another = |_: &str, _: &Path| {
        let digest = "f115fcdc49d923ceceba36368c9987e8f5c898adbd9e4dd139d33968bed4ce46";
        Ok(Some(digest.to_owned()))
    };
    let standing = |commit: &str, evidence: &Path| ran_on(commit, evidence).map(Some);
    fs::write(evidence.join("run.txt"), "running 0 tests\n").expect("the run's output");
    fs::write(evidence.join("exit.txt"), "124\n").expect("the run's exit");
    let stopped = Ok((3, "a-record: loom timeout".to_owned()));
    let unheld = |why: &str| {
        Err(format!(
            "the stored lane run is held to no commit that its tests ran on: the lane's receipt binds {why}"
        ))
    };
    for mutated in [false, true] {
        let _ = fs::remove_file(&record);
        saved();
        recorded();
        assert_eq!(
            ended(leaves, mutated),
            unheld("no digest of commit.txt, which the evidence held where row read it"),
            "under --mutant: {mutated}"
        );
        assert!(!record.exists(), "the derivation read no record");
        recorded();
        saved();
        assert_eq!(
            ended(another, mutated),
            unheld("another digest of commit.txt than the record that row read gives"),
            "under --mutant: {mutated}"
        );
        assert_eq!(
            ended(standing, mutated),
            stopped,
            "under --mutant: {mutated}"
        );
    }
    fs::write(evidence.join("exit.txt"), "0\n").expect("the run's exit");
    let _ = fs::remove_file(&record);
    saved();
    recorded();
    let unjudged = Ok((2, "a-record: loom tool-failure".to_owned()));
    assert_eq!(
        ended(leaves, false),
        unjudged,
        "a tool failure keeps its reason"
    );
    fs::write(&record, "89abcdef0123456789abcdef0123456789abcdef\n").expect("another record");
    let beside = Scratch::new("row-record-linked");
    let link = beside.0.join("linked");
    std::os::unix::fs::symlink(evidence, &link).expect("the evidence is a link");
    let refused = live(&run, &Between(standing), Some(&link), &[], false).err();
    let refused = refused.expect("a linked evidence directory is refused");
    let refused = refused.reason().to_string();
    assert!(
        refused.contains("row-record-linked") && !refused.contains("89abcdef"),
        "the refusal names the link and quotes nothing behind it: {refused}"
    );
}
#[test]
fn a_credited_or_mismatched_verdict_states_the_arm_s_search_and_no_other_outcome_asks_for_it() {
    let verdict = |outcome, detail: &str| Verdict {
        outcome,
        detail: detail.to_owned(),
        said: String::new(),
    };
    let stated = |outcome, detail: &str, assumed: &[&str]| {
        let judged = searched(verdict(outcome, detail), assumed, || {
            Ok(Some("search s".into()))
        });
        judged
            .map(|judged| judged.detail)
            .map_err(|fault| fault.reason().to_string())
    };
    let credited = "r: loom credited at c; t ... ok";
    assert_eq!(
        stated(
            Outcome::Credited,
            &format!("{credited}; assumes a; assumes b"),
            &["a", "b"]
        ),
        Ok(format!("{credited}; search s; assumes a; assumes b"))
    );
    assert_eq!(
        stated(Outcome::Credited, credited, &[]),
        Ok(format!("{credited}; search s"))
    );
    assert_eq!(
        stated(
            Outcome::Mismatch,
            "r: loom missing-result: t has no ok outcome; assumes a",
            &["a"]
        ),
        Ok("r: loom missing-result: t has no ok outcome; assumes a; search s".to_owned())
    );
    for outcome in [Outcome::Incomplete, Outcome::Failure] {
        let unasked = || -> Result<Option<String>, Fault> { panic!("the search is not asked") };
        let judged = searched(verdict(outcome, "r: loom timeout"), &[], unasked);
        assert_eq!(
            judged.ok().map(|judged| judged.detail).as_deref(),
            Some("r: loom timeout")
        );
    }
    let silent = searched(verdict(Outcome::Credited, credited), &[], || Ok(None));
    assert_eq!(
        silent.ok().map(|judged| judged.detail).as_deref(),
        Some(credited)
    );
    for outcome in [Outcome::Credited, Outcome::Mismatch] {
        let unstated = || Err(refusal("the lane run states no effective search"));
        let refused = searched(verdict(outcome, credited), &[], unstated);
        let reason = refused.err().expect("no verdict").reason().to_string();
        assert_eq!(reason, "the lane run states no effective search");
    }
}

/// The refusal names the missing row member or identifies `mutant.old` or `mutant.new` as
/// the field containing a line feed.
#[test]
fn a_row_is_refused_with_the_name_of_each_member_it_lacks_or_that_holds_two_lines() {
    let judge = "scripts/tool.sh verify-receipts row --ledger l.json --row r --job workspace --record unit-one";
    let asked = judge_of(judge).expect("a judge of the form");
    let row = |members: &str| {
        let doc = format!(r#"{{"rows": [{{"id": "r", "judge": "{judge}"{members}}}]}}"#);
        json::parse(&doc).expect("the ledger is JSON")
    };
    let refused = |members: &str| match stated(&row(members), &asked) {
        Ok(_) => panic!("a row with the members `{members}` was read"),
        Err(refused) => refused.reason().to_string(),
    };
    let mutant = r#""mutant": {"path": "t.rs", "old": "a", "new": "b", "expect": "c"}"#;
    let whole = format!(r#", "statement": {{"path": "s.md"}}, {mutant}"#);
    let form = "a row holds statement.path and mutant.path, each a path below the top with no white space in it, and the texts mutant.old, mutant.new and mutant.expect";
    for (members, lacked) in [
        (
            String::new(),
            "statement.path, mutant.path, mutant.old, mutant.new, mutant.expect",
        ),
        (
            r#", "statement": {"path": "s.md"}"#.to_owned(),
            "mutant.path, mutant.old, mutant.new, mutant.expect",
        ),
        (
            format!(r#", "statement": "s.md", {mutant}"#),
            "statement.path",
        ),
        (
            format!(r#", "statement": {{"path": "/s.md"}}, {mutant}"#),
            "statement.path",
        ),
        (
            format!(r#", "statement": {{"path": "my s.md"}}, {mutant}"#),
            "statement.path",
        ),
        (whole.replace(r#""t.rs""#, r#""../t.rs""#), "mutant.path"),
        (
            whole.replace(r#""expect""#, r#""expected""#),
            "mutant.expect",
        ),
        (whole.replace(r#""c""#, "7"), "mutant.expect"),
        (
            whole.replace(r#""old": "a", "new": "b""#, r#""old": 1"#),
            "mutant.old, mutant.new",
        ),
    ] {
        assert_eq!(
            refused(&members),
            format!("the row r lacks {lacked}: {form}")
        );
    }
    for (member, two_lines) in [
        ("mutant.old", whole.replace(r#""a""#, r#""a\nA""#)),
        ("mutant.new", whole.replace(r#""b""#, r#""b\n""#)),
    ] {
        assert_eq!(
            refused(&two_lines),
            format!(
                "the row r holds a mutant whose {member} holds a line feed: a mutant is one line"
            )
        );
    }
    for (slip, said) in [
        (
            whole.replace(r#""a""#, r#""""#),
            "mutant.old is empty, which stands once in no file",
        ),
        (
            whole.replace(r#""b""#, r#""a""#),
            "mutant.new is its mutant.old, so it changes nothing",
        ),
    ] {
        assert_eq!(
            refused(&slip),
            format!("the row r holds a mutant whose {said}")
        );
    }
    let doc = row(&whole);
    let Ok((statement, mutant, assumed)) = stated(&doc, &asked) else {
        panic!("a row that holds the five members was refused");
    };
    let read = (
        statement,
        mutant.path,
        mutant.old,
        mutant.new,
        mutant.expect,
    );
    assert_eq!(read, ("s.md", "t.rs", "a", "b", "c"));
    assert!(assumed.is_empty(), "{assumed:?}");
}

#[test]
fn a_tlc_run_with_no_receipt_and_no_report_says_how_its_first_step_ended() {
    const PINS: &[u8] = b"env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: \"nightly-2026-07-27\"\n";
    const LANE: &[u8] =
        b"mkdir -p \"$EVIDENCE\"\necho 'tlc: the cache holds no tla2tools.jar' >&2\nexit 1\n";
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let inventory = fs::read(own.join(INVENTORY)).expect("the checkout's inventory reads");
    let files: [(&str, &[u8]); 3] = [
        (WORKFLOW, PINS),
        (LANE_SCRIPT, LANE),
        (INVENTORY, &inventory),
    ];
    let repository = repository("row-tlc-no-receipt", &files);
    let top = repository.0.as_path();
    let head = tracked_tree::commit(top, "a commit");
    let Some(scratch) = Temporary::private("row-tlc-tmp-") else {
        return;
    };
    let programs = Scratch::new("row-tlc-programs");
    let cargo = programs.0.join("cargo");
    fs::write(&cargo, "#!/bin/sh\necho '{}'\n").expect("the stand-in Cargo is written");
    let run_by_all = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(&cargo, run_by_all).expect("the stand-in Cargo is executable");
    let mut environ = environ();
    let mut path = programs.0.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    environment::set(&mut environ, "PATH", path);
    environment::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let checkout = Checkout {
        top,
        quint: Runner::new(Starts::own(top)),
        declaration: QuintDeclaration::new(top),
        catalog: Value::Null,
        committed: Value::Null,
        inventory: Value::Null,
        fuzz: Vec::new(),
        qualified: Vec::new(),
    };
    let judge = Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "r",
        job: TLC,
        module: Some("pr"),
        selection: Selection::Record("a-record"),
    };
    let run = Run {
        top,
        environ: &environ,
        checkout: &checkout,
        commit: &head,
        side: Tree::new(top, &environ).at(&head),
        judge: &judge,
        mutant: Mutant {
            path: "",
            old: "",
            new: "",
            expect: "",
        },
        reported: None,
    };
    let Err(fault) = live(&run, &Tlc, None, &[], false) else {
        panic!("a run that left no receipt was judged");
    };
    let reason = fault.reason().to_string();
    let first = "receipt.json'; the lane's first step ended its error stream with: \"tlc: the cache holds no tla2tools.jar\"";
    assert!(
        fault.class() == "Crash" && reason.starts_with("unreadable ") && reason.ends_with(first),
        "{fault}"
    );
    let copies = fs::read_dir(&scratch.0).expect("the temporary directory lists");
    assert_eq!(copies.count(), 0, "the run leaves no scratch copy");
}

const STORED: &str = "search of a stored run";
const CLEAN: &str = "search of a run in a clean copy";

struct Stating;

fn lane_run(run: &Run<'_>, evidence: &Path) -> Result<(), Fault> {
    fs::create_dir_all(evidence).expect("the evidence directory is made");
    let ran_on = format!("{}\n", run.commit);
    for (name, text) in [
        ("run.txt", "running 0 tests\n"),
        ("exit.txt", "0\n"),
        ("commit.txt", &ran_on),
    ] {
        fs::write(evidence.join(name), text).expect("the run's file is written");
    }
    let (job, revision) = (Text::from(run.judge.job), Text::from(run.commit));
    let module = run.judge.module.map(Text::from);
    let step = ("receipt", &job, module.as_ref(), evidence, None, false);
    judged(run.checkout, step, Vec::new(), &revision, run.environ).map(|_| ())
}

impl Arm for Stating {
    fn jobs(&self) -> &'static [&'static str] {
        &[LOOM]
    }

    fn passed_over(&self, _refused: &Refused, _receipt: &Value) -> bool {
        true
    }

    /// The search stands behind the read of the saved receipt, and here it puts another
    /// receipt in that one's place.
    fn search(
        &self,
        evidence: &Path,
        _receipt: &Value,
        clean_tree: bool,
    ) -> Result<Option<String>, Fault> {
        let saved = evidence.join("receipt.json");
        fs::write(saved, "a receipt of another run").expect("the receipt is replaced");
        let road = match clean_tree {
            true => CLEAN,
            false => STORED,
        };
        Ok(Some(road.to_owned()))
    }

    fn entry(&self, _checkout: &Checkout<'_>, _name: &str) -> Result<String, Fault> {
        Err(refusal("no case credits a test"))
    }

    fn recipe(
        &self,
        run: &Run<'_>,
        _copy: &Copy<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        lane_run(run, evidence).map(|()| None)
    }

    fn planned(
        &self,
        _run: &Run<'_>,
        _mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        Ok(Ok(None))
    }

    fn mutant(&self, _run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        Err(refusal("no case applies a mutant"))
    }
}

/// `live` asks the arm's search and tells it whether the run stood in a clean copy. Beside the
/// verdict it gives the digest of the saved receipt that it judged, of a stored run and of one
/// from a clean tree, whose evidence goes with its copy: the two lane runs of the case leave equal receipts, and
/// the search replaces each behind its read. The case refuses a digest taken behind the arm's
/// search and one that a clean-tree run takes of anything else than its receipt; that the import
/// itself reads the file once shows here in nothing.
#[test]
fn a_judgment_asks_the_arm_s_search_and_says_whether_the_run_stood_in_a_clean_copy() {
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let committed = COMMITTED.map(|name| {
        let bytes = fs::read(own.join(name)).expect("the checkout's committed file reads");
        (name, bytes)
    });
    let files = committed
        .each_ref()
        .map(|(name, bytes)| (*name, bytes.as_slice()));
    let repository = repository("row-search-live", &files);
    let top = repository.0.as_path();
    let head = tracked_tree::commit(top, "a commit");
    let scratch = Temporary::private("row-search-tmp-");
    let mut environ = environ();
    if let Some(scratch) = &scratch {
        environment::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    }
    let checkout = Checkout::read(top).expect("the fixture's committed files are read");
    let judge = Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "r",
        job: LOOM,
        module: Some("credit_model"),
        selection: Selection::Exact {
            package: "kestrike",
            target: "lib",
            tests: vec!["a::test_the_run_lacks"],
        },
    };
    let run = Run {
        top,
        environ: &environ,
        checkout: &checkout,
        commit: &head,
        side: Tree::new(top, &environ).at(&head),
        judge: &judge,
        mutant: Mutant {
            path: "",
            old: "",
            new: "",
            expect: "",
        },
        reported: Some("kestrike".to_owned()),
    };
    let stated = |stored: Option<&Path>| {
        live(&run, &Stating, stored, &[], false)
            .map(|(verdict, saved)| (verdict.outcome.exit(), verdict.detail, saved))
            .map_err(|refused| refused.reason().to_string())
    };
    let stored = Scratch::new("row-search-stored");
    lane_run(&run, &stored.0).expect("the lane's receipt step saves the run's receipt");
    let saved = fs::read(stored.0.join("receipt.json")).expect("the saved receipt reads");
    let saved = Some(hexdigest(&saved));
    let unmet = "kestrike lib: loom missing-result: a::test_the_run_lacks has no ok outcome under the target \
                 kestrike of the lane's run";
    assert_eq!(
        stated(Some(&stored.0)),
        Ok((1, format!("{unmet}; {STORED}"), saved.clone()))
    );
    let Some(scratch) = scratch else {
        return;
    };
    assert_eq!(stated(None), Ok((1, format!("{unmet}; {CLEAN}"), saved)));
    let copies = fs::read_dir(&scratch.0).expect("the temporary directory lists");
    assert_eq!(copies.count(), 0, "the run leaves no scratch copy");
}
