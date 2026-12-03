//! The tool uses the merge base of the head and `refs/remotes/origin/main` as its default base. If
//! several refs match `origin/main`, the tool selects `refs/remotes/origin/main`. If the clone lacks
//! `refs/remotes/origin/main`, the tool requires `--base`.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::fixture::{self, Fixture, Out, Plan, SOURCE, Start, lib_rs};
use super::{counts, get, one_mutant, only, run_files, string};
use crate::main_ref_support::{CARRIERS, LOOKALIKES, MAIN, other_width};

const REFUSED: &str =
    "mutants rejected: Git reads no ref refs/remotes/origin/main in this clone; name --base\n";

/// `start` uses the fixture's head, artifacts directory and `cargo` to exercise default base
/// selection.
fn start(fx: &Fixture) -> Start<'_> {
    let args = [
        OsStr::new("--head"),
        OsStr::new(&fx.head),
        OsStr::new("--artifacts"),
        fx.artifacts.as_os_str(),
        OsStr::new("--cargo"),
        fx.cargo.as_os_str(),
    ];
    fx.start().raw().args(args)
}

fn planned(name: &str) -> Fixture {
    let fx = Fixture::new(name);
    fx.plan(&Plan::caught(&one_mutant("2:1: replace two -> u32 with 0")));
    fx
}

/// The `cargo` stand-in lists the plan's mutant whatever the diff holds, so the report's `base` and
/// the bytes of `diff.patch` show which range the run took.
fn assert_ran(fx: &Fixture, out: &Out, base: &str, head: &str) {
    assert_eq!(out.code, 0, "{}", out.all());
    let report = fx.report(Some(out));
    assert_eq!(string(get(&report, "base")), base, "{}", out.all());
    let diff = only(run_files(&fx.artifacts, "diff.patch"));
    let range = [fixture::DIFF[0], fixture::DIFF[1], base, head, "--", SOURCE];
    assert_eq!(fs::read_to_string(&diff).expect("UTF-8"), fx.git(&range));
    assert_eq!(counts(&report)[0], "1", "{}", out.all());
    assert_eq!((fx.listings().len(), fx.builds().len()), (1, 1));
}

/// `assert_refused` asserts exit 2 with `line` alone on standard error, and that the run started no
/// `cargo` and made no artifacts directory.
fn assert_refused(fx: &Fixture, out: &Out, line: &str, row: &str) {
    assert_eq!(
        (out.code, out.stdout.as_str(), out.stderr.as_str()),
        (2, "", line),
        "{row}"
    );
    assert!(!fx.state.join("started").exists(), "{row}");
    assert!(!fx.artifacts.exists(), "{row}");
}

/// Placing `shadow` at the head makes selection of the wrong ref observable: the range from the head
/// to itself is empty, so selecting `shadow` would produce an empty `diff.patch`.
fn shadowed(name: &str, shadow: &str) {
    let fx = planned(name);
    fx.git(&["update-ref", MAIN, &fx.base]);
    fx.git(&["update-ref", shadow, &fx.head]);
    let out = start(&fx).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// A tag `origin/main` at the head, which Git reads ahead of the remote-tracking ref for the short
/// name, leaves the default base at the commit the remote-tracking ref names.
#[test]
fn a_tag_named_origin_main_at_the_head_leaves_the_default_base_at_the_remote_tracking_ref() {
    shadowed("tag-shadow", "refs/tags/origin/main");
}

#[test]
fn a_branch_named_origin_main_at_the_head_leaves_the_default_base_at_the_remote_tracking_ref() {
    shadowed("branch-shadow", "refs/heads/origin/main");
}

/// A branch and a tag whose own name is the full name answer Git's revision lookup of that name only
/// in a clone without the remote-tracking ref.
#[test]
fn a_ref_that_carries_the_full_name_at_the_head_leaves_the_default_base_at_the_remote_tracking_ref()
{
    for carrier in CARRIERS {
        shadowed("carrier", carrier);
    }
}

/// When the remote-tracking ref is missing, default base selection exits 2 and writes a refusal naming
/// the ref and `--base` to standard error before invoking `cargo`. The fixture remains unchanged even
/// where a ref of [`LOOKALIKES`] stands at the fixture's base. The control puts the remote-tracking
/// ref at the same commit, and the run completes.
#[test]
fn a_clone_without_the_remote_tracking_ref_is_refused_before_any_build() {
    let fx = planned("no-main-ref");
    let before = fx.snapshot();
    for lookalike in LOOKALIKES.map(Some).into_iter().chain([None]) {
        let row = lookalike.unwrap_or("no ref");
        if let Some(lookalike) = lookalike {
            fx.git(&["update-ref", lookalike, &fx.base]);
        }
        let out = start(&fx).run();
        assert_refused(&fx, &out, REFUSED, row);
        if let Some(lookalike) = lookalike {
            fx.git(&["update-ref", "-d", lookalike]);
        }
        assert_eq!(fx.snapshot(), before, "{row}");
    }
    fx.git(&["update-ref", MAIN, &fx.base]);
    let out = start(&fx).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
    assert!(
        fx.state.join("started").exists(),
        "the stand-in marks its start"
    );
}

/// Git reads no ref from a loose ref file that holds `text` in place of an object ID, so the tool
/// reports that Git reads no such ref and names `--base` before starting `cargo`.
#[test]
fn a_remote_tracking_ref_file_that_holds_no_id_is_refused_before_any_build() {
    let fx = planned("malformed-ref");
    let file = fx.repo.join(".git").join(MAIN);
    fs::create_dir_all(file.parent().expect("a ref file has a directory"))
        .expect("the directory is made");
    fs::write(&file, "text\n").expect("the ref file is written");
    let out = start(&fx).run();
    assert_refused(&fx, &out, REFUSED, "malformed");
}

/// The fixture holds the remote-tracking ref, and the stand-in Git exits 128 for `show-ref`: the
/// refusal names the read and carries the stand-in's standard error.
#[test]
fn a_failed_read_of_the_remote_tracking_ref_is_refused_by_name() {
    let fx = planned("failed-read");
    fx.git(&["update-ref", MAIN, &fx.base]);
    let out = start(&fx).env(fx.git_wrapper("fail-main")).run();
    let line =
        format!("mutants rejected: git show-ref --verify --hash -- {MAIN}: fatal: refused\n");
    assert_refused(&fx, &out, &line, "fail-main");
}

/// The stand-in Git answers `show-ref` with the line `origin/main`, and a tag of that name stands at
/// the head. The tool requires a full object ID before calling `git merge-base`, so the tag name
/// triggers refusal.
#[test]
fn a_reply_to_the_read_that_is_no_object_id_is_refused() {
    let fx = planned("named-reply");
    fx.git(&["update-ref", MAIN, &fx.base]);
    fx.git(&["update-ref", "refs/tags/origin/main", &fx.head]);
    let out = start(&fx).env(fx.git_wrapper("name-main")).run();
    let line =
        format!("mutants rejected: git show-ref --verify --hash -- {MAIN} printed no object ID\n");
    assert_refused(&fx, &out, &line, "name-main");
}

/// The stand-in Git answers `show-ref` with an object ID of the other Git hash width, and a tag of
/// that spelling stands at the head. Git reads an ID of the other width as a name, so the tool
/// requires the length of the head's ID before calling `git merge-base`. A head for which the
/// stand-in prints a name fails head validation before the tool checks the reply's width. The
/// remote-tracking ref stands at the head, so the control can obtain the fixture's base only from
/// the stand-in's answer.
#[test]
fn a_reply_to_the_read_of_the_other_hash_width_is_refused() {
    let fx = planned("wide-reply");
    let wide = other_width(&fx.head);
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", &format!("refs/tags/{wide}"), &fx.head]);
    let reply = fx.state.join("main_reply");
    fs::write(&reply, format!("{wide}\n")).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-main")).run();
    let line =
        format!("mutants rejected: git show-ref --verify --hash -- {MAIN} printed no object ID\n");
    assert_refused(&fx, &out, &line, "the other width");
    let out = start(&fx).env(fx.git_wrapper("name-rev")).run();
    let line = "mutants rejected: git rev-parse --verify printed no object ID for the head\n";
    assert_refused(&fx, &out, line, "a head that is a name");
    fs::write(&reply, format!("{}\n", fx.base)).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-main")).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// Deleting the remote-tracking ref behind its read exposes a second lookup: Git would resolve the
/// same name to the branch at the head and produce an empty diff.
#[test]
fn a_ref_deleted_behind_its_read_leaves_the_base_the_read_named() {
    let fx = planned("dropped");
    fx.git(&["update-ref", MAIN, &fx.base]);
    fx.git(&["update-ref", CARRIERS[0], &fx.head]);
    let out = start(&fx).env(fx.git_wrapper("drop-main")).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
    assert_eq!(
        fx.git(&["for-each-ref", MAIN]),
        "",
        "the stand-in deleted the ref"
    );
}

/// Git stores a symbolic ref made under `core.preferSymlinkRefs` as a symbolic link, which a listing
/// of refs can leave out and a read by the exact name follows to the branch at the fixture's base.
#[test]
fn a_remote_tracking_ref_stored_as_a_symbolic_link_names_the_default_base() {
    let fx = planned("symlink-ref");
    fx.git(&["update-ref", "refs/heads/early", &fx.base]);
    let link = ["-c", "core.preferSymlinkRefs=true", "symbolic-ref"];
    fx.git(&[&link[..], &[MAIN, "refs/heads/early"]].concat());
    let stored = fs::symlink_metadata(fx.repo.join(".git").join(MAIN)).expect("the ref is stored");
    assert!(stored.file_type().is_symlink());
    let out = start(&fx).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// A loose ref in a directory of mode 0300 opens by its name while the directory's entries stay
/// hidden from a listing. A user who can list such a directory, as root can, ends the case early.
#[test]
fn a_remote_tracking_ref_in_a_directory_that_cannot_be_listed_names_the_default_base() {
    let fx = planned("unlisted-ref");
    fx.git(&["update-ref", MAIN, &fx.base]);
    let directory = fx.repo.join(".git/refs/remotes/origin");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o300)).expect("the mode is set");
    if fs::read_dir(&directory).is_ok() {
        return;
    }
    assert!(fs::read(directory.join("main")).is_ok());
    let out = start(&fx).run();
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// With the remote-tracking ref at a commit that shares no history with the head, the refusal names
/// the head, the ref and `--base`. With the ref at a blob, the refusal names the `git merge-base`
/// call and its two object IDs.
#[test]
fn a_default_base_without_a_merge_base_is_refused_before_any_build() {
    let fx = planned("no-merge-base");
    let tree = fx.git(&["rev-parse", &format!("{}^{{tree}}", fx.base)]);
    let orphan = fx.git(&["commit-tree", tree.trim(), "-m", "an unrelated root"]);
    fx.git(&["update-ref", MAIN, orphan.trim()]);
    let line = format!(
        "mutants rejected: the head {} has no merge base with {MAIN}; name --base\n",
        fx.head
    );
    assert_refused(&fx, &start(&fx).run(), &line, "unrelated");
    let blob = fx.git(&["rev-parse", &format!("{}:README.md", fx.base)]);
    fx.git(&["update-ref", MAIN, blob.trim()]);
    let out = start(&fx).run();
    let call = format!(
        "mutants rejected: git merge-base {} {}: ",
        fx.head,
        blob.trim()
    );
    assert!(out.stderr.starts_with(&call), "{}", out.all());
    assert_eq!((out.code, out.stdout.as_str()), (2, ""), "{}", out.all());
    assert!(!fx.state.join("started").exists());
    assert!(!fx.artifacts.exists());
}

/// The tag `origin/main` stands at the fixture's base and the remote-tracking ref at its head, below
/// a later head, so a report naming the fixture's base shows that `--base origin/main` reached Git
/// for tag resolution.
#[test]
fn a_named_base_is_used_beside_a_tag_named_origin_main() {
    let fx = Fixture::new("named-base");
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn two() -> u32 { 2 }\npub fn three() -> u32 { 3 }\n",
    );
    let later = fx.commit("a later head");
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", "refs/tags/origin/main", &fx.base]);
    fx.plan(&Plan::caught(&one_mutant(
        "3:1: replace three -> u32 with 0",
    )));
    let out = fx.start().base("origin/main").head(&later).run();
    assert_ran(&fx, &out, &fx.base, &later);
}
