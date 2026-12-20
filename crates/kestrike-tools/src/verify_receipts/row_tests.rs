//! The row command's unit cases: the inventory's hold on the name under which a lane's run
//! reports the target a judge names, the refusal of a commit that lists an entry the
//! comparison does not read, the refusal of a checkout that holds, among a package's
//! sources, an entry Git does not track or an entry of a kind that Git lists in no form, the
//! arms' list and the files each arm declares.

use std::fs;

use super::super::checker::{Checker, QUINT};
use super::super::pointer::WORKSPACE;
use super::{ARMS, commit, reported, unnamed};
use crate::json::{self, Value};
use crate::measurement_frame::tracked_tree::{self, environ, git, repository};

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

/// Each lane whose records a row links through the pointer rule has one arm, so a row of the
/// lane is judged by that lane's own judge and by no other. A job of another lane has none,
/// and the command refuses it with no fallback judge.
#[test]
fn each_lane_a_row_links_has_one_arm_and_a_job_of_another_lane_has_none() {
    for (job, arms) in [(WORKSPACE, 1), (QUINT, 1), ("loom", 0), ("", 0)] {
        let serving = ARMS.iter().filter(|arm| arm.jobs().contains(&job));
        assert_eq!(serving.count(), arms, "the arms of the job {job:?}");
    }
}

/// Beside the command's six declared inputs, the manifest at the commit's top and the census's
/// declaration, an arm names the files of the judged commit that
/// its lane's judge reads by their paths in the checkout, and the command holds each to that
/// commit as it holds those. The Quint arm names its lane's declaration of pins and blocked
/// cases, under the path by which the lane's checker reads it, so no other file stands for
/// the one the judge reads. The workspace arm names none: a row of the workspace lane is held
/// to the six, the manifest and the census's declaration alone, at a commit that holds no file
/// of the Quint lane as at any other.
#[test]
fn the_quint_arm_declares_its_lane_s_pins_and_the_workspace_arm_no_file() {
    let declared = |job: &str| {
        let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
        arm.expect("the job has an arm").declared()
    };
    assert_eq!(declared(QUINT), ["verification/quint/expected.json"]);
    let checker = Checker::of(QUINT).expect("the Quint lane has a checker");
    assert_eq!(
        declared(QUINT),
        [checker.declaration()],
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

/// An entry that Git does not track is refused where it stands among a package's sources, which
/// the admission reads by their paths in the checkout, and nowhere else. Among the sources
/// count a file under a package's `src` at any depth, under a name that Git prints quoted and
/// under a rule by which Git ignores it as under any other, and an entry that Git lists as
/// one name and that can stand for the sources below it: a link at a package's `src` or at
/// the package's own name, and a directory there with a repository of its own. A file beside
/// a package's `src`, in a directory of another name there or outside the packages refuses
/// nothing.
#[test]
fn an_entry_git_does_not_track_is_refused_among_a_package_s_sources_alone() {
    let scratch = repository(
        "row-unnamed",
        &[
            ("crates/a/src/lib.rs", b"pub fn a() {}\n"),
            ("crates/d/Cargo.toml", b"[package]\n"),
            (".gitignore", b"*.bk\n"),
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
        "crates/a/tests/later.rs",
        "crates/a/srcs/later.rs",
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
    ] {
        let written = file(among);
        let said = held().expect_err(among);
        let opening = format!("the checkout holds {printed}, which Git does not track");
        assert!(said.starts_with(&opening), "{among}: {said}");
        fs::remove_file(written).expect("the file is taken away");
        let _ = fs::remove_dir_all(top.join("crates/a/src/deep"));
        assert_eq!(held(), Ok(()), "{among}");
    }
    let elsewhere = top.join("crates/a/tests");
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
/// among a package's sources is refused by its kind, which the walk reads from the directory
/// that holds it. The FIFO has no mode bit and no writer, so an open of it would fail or
/// wait: the refusal names the entry, and the call returns. A FIFO beside a package's `src`
/// refuses nothing.
#[test]
fn a_fifo_among_a_package_s_sources_is_refused_by_its_kind_with_no_open() {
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
    assert_eq!(held(), Ok(()), "a FIFO beside the package's sources");
    fs::remove_file(beside).expect("the FIFO is taken away");
    let among = fifo("crates/a/src/deep/later.rs");
    let said = held().expect_err("a FIFO among the package's sources");
    let opening = "the checkout holds crates/a/src/deep/later.rs, which is neither a regular file, a directory nor a link";
    assert!(said.starts_with(opening), "{said}");
    fs::remove_file(among).expect("the FIFO is taken away");
    assert_eq!(held(), Ok(()));
}
