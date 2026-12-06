//! The tool uses the merge base of the head and `refs/remotes/origin/main` as its default base. If
//! several refs match `origin/main`, the tool selects `refs/remotes/origin/main`. If the clone lacks
//! `refs/remotes/origin/main`, the tool requires `--base`.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::fixture::{self, Fixture, Out, Plan, RUN_LIMIT, SOURCE, Start, lib_rs};
use super::{counts, get, one_mutant, only, run_files, string};
use crate::main_ref_support::{
    CARRIERS, LOOKALIKES, MAIN, READS, calls_of, link_main, other_width, tag_fifo,
};

const REFUSED: &str =
    "mutants rejected: Git reads no ref refs/remotes/origin/main in this clone; name --base\n";

const NO_ID: &str = "mutants rejected: git show-ref --verify --hash -- refs/remotes/origin/main printed \
                     no object ID\n";

const FAILED_READ: &str =
    "mutants rejected: git show-ref --verify --hash -- refs/remotes/origin/main: fatal: refused\n";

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
    planned_in(name, "sha1")
}

fn planned_in(name: &str, format: &str) -> Fixture {
    let fx = Fixture::hashed(name, format);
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
/// the ref and `--base` to standard error before invoking `cargo`. Each refusal must leave the refs,
/// the worktree and the index unchanged, even when a ref in [`LOOKALIKES`] points to the fixture's
/// base. Cleanup supplies the lookalike's original object ID, so Git refuses deletion if the ID has
/// changed. The control puts the remote-tracking ref at the same commit, and the run completes.
#[test]
fn a_clone_without_the_remote_tracking_ref_is_refused_before_any_build() {
    let fx = planned("no-main-ref");
    for lookalike in LOOKALIKES.map(Some).into_iter().chain([None]) {
        let row = lookalike.unwrap_or("no ref");
        if let Some(lookalike) = lookalike {
            fx.git(&["update-ref", lookalike, &fx.base]);
        }
        let before = fx.snapshot();
        let out = start(&fx).run();
        assert_refused(&fx, &out, REFUSED, row);
        assert_eq!(fx.snapshot(), before, "{row}");
        if let Some(lookalike) = lookalike {
            fx.git(&["update-ref", "-d", lookalike, &fx.base]);
        }
    }
    fx.git(&["update-ref", MAIN, &fx.base]);
    let out = start(&fx).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
    assert!(
        fx.state.join("started").exists(),
        "the stand-in marks its start"
    );
}

/// The test requires Git to read the remote-tracking ref from its loose file. Git treats `text` as a
/// missing ref, so the tool reports the ref name and `--base` before starting `cargo`. If Git
/// resolves the ref elsewhere, the run succeeds and the refusal assertion fails.
#[test]
fn a_remote_tracking_ref_file_that_holds_no_id_is_refused_before_any_build() {
    let fx = planned("malformed-ref");
    fx.git(&["update-ref", MAIN, &fx.base]);
    let file = fx.repo.join(".git").join(MAIN);
    fs::create_dir_all(file.parent().expect("a ref file has a directory"))
        .expect("the directory is made");
    fs::write(&file, "text\n").expect("the ref file is written");
    let out = start(&fx).run();
    assert_refused(&fx, &out, REFUSED, "malformed");
    let kept = fs::symlink_metadata(&file).expect("the ref file stands");
    assert!(kept.is_file(), "the ref file is a regular file");
    assert_eq!(fs::read(&file).expect("the ref file reads"), b"text\n");
}

/// `failed_read` runs the default base under the stand-in mode `mode`, which exits 128 for the
/// `show-ref` read with `--hash`. The refusal names that read and carries its standard error, and the
/// stand-in's record holds that read and then the quiet read of the same ref, once each.
fn failed_read(name: &str, mode: &str) {
    let fx = planned(name);
    fx.git(&["update-ref", MAIN, &fx.base]);
    fs::write(fx.state.join("record_git"), "").expect("the record is switched on");
    let out = start(&fx).env(fx.git_wrapper(mode)).run();
    assert_refused(&fx, &out, FAILED_READ, mode);
    let calls = fs::read_to_string(fx.state.join("git_calls")).expect("the calls are recorded");
    assert_eq!(calls_of(&calls, "show-ref"), READS, "{calls}");
}

/// The stand-in Git exits 128 for both `show-ref` reads, each with its own standard error.
#[test]
fn a_failed_read_of_the_remote_tracking_ref_is_refused_by_name() {
    failed_read("failed-read", "fail-main");
}

/// The tool reports a missing ref only when the quiet read exits 1.
#[test]
fn a_failed_read_behind_which_the_quiet_read_exits_0_is_refused_by_name() {
    failed_read("failed-hash", "fail-hash");
}

/// The remote-tracking ref is a symbolic link to an absent branch, and then one of two symbolic refs
/// that name each other, a chain longer than any depth Git follows. Git reads no ref in either state,
/// so the tool reports the ref name and `--base` before starting `cargo`.
#[test]
fn a_symbolic_ref_that_reaches_no_object_is_refused_before_any_build() {
    let fx = planned("unresolved-ref");
    let git_dir = fx.repo.join(".git");
    link_main(&git_dir, "refs/heads/absent");
    assert_refused(&fx, &start(&fx).run(), REFUSED, "an absent target");
    fs::remove_file(git_dir.join(MAIN)).expect("the link is removed");
    link_main(&git_dir, "refs/heads/back");
    fs::write(git_dir.join("refs/heads/back"), format!("ref: {MAIN}\n"))
        .expect("the symbolic ref is written");
    assert_refused(&fx, &start(&fx).run(), REFUSED, "a cycle");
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
    assert_refused(&fx, &out, NO_ID, "name-main");
}

/// `misended` answers the read with the fixture's base ID followed by `end`, where Git prints one
/// line feed, and asserts the refusal. The remote-tracking ref stands at the head, so the control,
/// the same ID with its line feed, can obtain the fixture's base only from the stand-in's answer.
fn misended(name: &str, end: &str) {
    let fx = planned(name);
    fx.git(&["update-ref", MAIN, &fx.head]);
    let reply = fx.state.join("main_reply");
    fs::write(&reply, format!("{}{end}", fx.base)).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-main")).run();
    assert_refused(&fx, &out, NO_ID, name);
    fs::write(&reply, format!("{}\n", fx.base)).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-main")).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

#[test]
fn a_reply_to_the_read_that_lacks_its_line_feed_is_refused() {
    misended("bare-reply", "");
}

#[test]
fn a_reply_to_the_read_with_a_carriage_return_ahead_of_its_line_feed_is_refused() {
    misended("cr-reply", "\r\n");
}

fn unresolved(rev: &str) -> String {
    format!(
        "mutants rejected: git rev-parse --verify --quiet --end-of-options {rev}^{{commit}} printed \
         no object ID\n"
    )
}

/// `answered` runs the fixture's call, which names its head and its base, under a stand-in Git that
/// answers the `rev-parse --verify` of `rev` with `reply`.
fn answered(fx: &Fixture, rev: &str, reply: &str) -> Out {
    fs::write(fx.state.join("rev_name"), rev).expect("the revision is named");
    fs::write(fx.state.join("rev_reply"), reply).expect("the reply is written");
    fx.start().env(fx.git_wrapper("reply-rev")).run()
}

/// The run names its head and its base. The stand-in Git answers the `rev-parse --verify` of one of
/// them with that commit's first 12 digits, which Git resolves to the same commit. The tool requires
/// a full object ID from each of the two calls, so it rejects the reply and names the call before
/// `cargo` starts. In the control the stand-in returns both full IDs, and the run completes.
#[test]
fn a_short_reply_for_the_head_or_a_named_base_is_refused() {
    let fx = planned("short-rev");
    for rev in [&fx.head, &fx.base] {
        let out = answered(&fx, rev, &format!("{}\n", &rev[..12]));
        assert_refused(&fx, &out, &unresolved(rev), rev);
    }
    let out = answered(&fx, "neither", "");
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// The stand-in Git answers the named base's `rev-parse --verify` with a full object ID of the other
/// hash width, and a tag of that spelling stands at the fixture's base, so each later Git call
/// resolves the reply. The tool requires the head's length from the named base's reply, so it rejects
/// the reply and names the call before `cargo` starts. The control answers with the base's own ID.
#[test]
fn a_named_base_of_the_other_hash_width_is_refused() {
    let fx = planned("wide-base");
    let other = other_width(&fx.head);
    fx.git(&["update-ref", &format!("refs/tags/{other}"), &fx.base]);
    let out = answered(&fx, &fx.base, &format!("{other}\n"));
    assert_refused(&fx, &out, &unresolved(&fx.base), "the other width");
    let out = answered(&fx, &fx.base, &format!("{}\n", fx.base));
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// Git answers `rev-parse --verify` for a negated revision with a caret ahead of the full object
/// ID. The tool requires a full object ID alone from that call, so it rejects `--base ^ID` and
/// `--head ^ID` under the real Git and names the call before `cargo` starts.
#[test]
fn a_negated_revision_is_refused() {
    let fx = planned("negated");
    let (base, head) = (format!("^{}", fx.base), format!("^{}", fx.head));
    let out = fx.start().base(&base).run();
    assert_refused(&fx, &out, &unresolved(&base), "the base");
    let out = fx.start().head(&head).run();
    assert_refused(&fx, &out, &unresolved(&head), "the head");
}

/// The stand-in Git answers `show-ref` with an object ID of the other Git hash width, and a tag of
/// that spelling stands at the head. Git reads an ID of the other width as a name, so the tool
/// requires the length of the head's ID before calling `git merge-base`. When the stand-in returns
/// a name for the head, the tool rejects the reply and reports the head's `rev-parse` command. The
/// remote-tracking ref stands at the head, so the control can obtain the fixture's base only from
/// the stand-in's answer.
fn other_width_refused(name: &str, format: &str, width: usize) {
    let fx = planned_in(name, format);
    assert_eq!(fx.head.len(), width, "the repository's object format");
    let other = other_width(&fx.head);
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", &format!("refs/tags/{other}"), &fx.head]);
    let reply = fx.state.join("main_reply");
    fs::write(&reply, format!("{other}\n")).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-main")).run();
    assert_refused(&fx, &out, NO_ID, "the other width");
    let out = start(&fx).env(fx.git_wrapper("name-rev")).run();
    assert_refused(&fx, &out, &unresolved(&fx.head), "a head that is a name");
    fs::write(&reply, format!("{}\n", fx.base)).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-main")).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

#[test]
fn a_reply_to_the_read_of_the_other_hash_width_is_refused() {
    other_width_refused("wide-reply", "sha1", 40);
}

#[test]
fn a_reply_to_the_read_of_the_other_hash_width_is_refused_in_a_sha256_repository() {
    other_width_refused("narrow-reply", "sha256", 64);
}

/// The stand-in Git answers the `merge-base` call with the bytes of `base_reply`: a tag's name, the
/// byte 0xff followed by LF, the fixture's base ID alone, the base ID followed by CRLF, and an ID of
/// the other hash width that names a tag pointing to `fx.base`. The tool requires one full object ID
/// of the head's length and one line feed, so it rejects each reply and names the call before `cargo`
/// starts. The remote-tracking ref stands at the head, so the control, the base ID with its line
/// feed, can obtain the fixture's base only from the stand-in's answer.
#[test]
fn a_reply_to_the_merge_base_that_is_no_object_id_is_refused() {
    let fx = planned("merge-base-reply");
    let other = other_width(&fx.head);
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", "refs/tags/origin/main", &fx.base]);
    fx.git(&["update-ref", &format!("refs/tags/{other}"), &fx.base]);
    let line = format!(
        "mutants rejected: git merge-base {} {} printed no object ID\n",
        fx.head, fx.head
    );
    let reply = fx.state.join("base_reply");
    let replies = [
        ("a name", b"origin/main\n".to_vec()),
        ("no UTF-8", b"\xff\n".to_vec()),
        ("no line feed", fx.base.clone().into_bytes()),
        ("a carriage return", format!("{}\r\n", fx.base).into_bytes()),
        ("the other width", format!("{other}\n").into_bytes()),
    ];
    for (row, bytes) in replies {
        fs::write(&reply, bytes).expect("the reply is written");
        let out = start(&fx).env(fx.git_wrapper("reply-base")).run();
        assert_refused(&fx, &out, &line, row);
    }
    fs::write(&reply, format!("{}\n", fx.base)).expect("the reply is written");
    let out = start(&fx).env(fx.git_wrapper("reply-base")).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// The stand-in Git records each call. The default run confirms that the recorder captures the
/// failing `show-ref --verify --hash` call. With `--base`, the tool resolves the named base directly
/// with `rev-parse` and completes.
#[test]
fn a_named_base_starts_no_read_of_the_remote_tracking_ref() {
    let fx = planned("named-no-read");
    fx.git(&["update-ref", MAIN, &fx.base]);
    fs::write(fx.state.join("record_git"), "").expect("the record is switched on");
    let record = fx.state.join("git_calls");
    let out = start(&fx).env(fx.git_wrapper("fail-main")).run();
    assert_refused(&fx, &out, FAILED_READ, "the default base");
    let calls = fs::read_to_string(&record).expect("the stand-in recorded the calls");
    assert_eq!(calls_of(&calls, "show-ref"), READS, "{calls}");
    fs::remove_file(&record).expect("the record is cleared");
    let out = fx.start().env(fx.git_wrapper("fail-main")).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
    let calls = fs::read_to_string(&record).expect("the stand-in recorded the calls");
    let resolved = format!(
        "rev-parse --verify --quiet --end-of-options {}^{{commit}}",
        fx.base
    );
    assert!(
        calls_of(&calls, "rev-parse").contains(&resolved.as_str()),
        "{calls}"
    );
    assert_eq!(calls_of(&calls, "show-ref"), [""; 0], "{calls}");
    assert_eq!(calls_of(&calls, "merge-base"), [""; 0], "{calls}");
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

/// The remote-tracking ref is a symbolic link whose text names the branch at the fixture's base, the
/// form Git writes under `core.preferSymlinkRefs`. A listing of refs can leave the link out, and a
/// read by the exact name follows it to that branch.
#[test]
fn a_remote_tracking_ref_stored_as_a_symbolic_link_names_the_default_base() {
    let fx = planned("symlink-ref");
    fx.git(&["update-ref", "refs/heads/early", &fx.base]);
    link_main(&fx.repo.join(".git"), "refs/heads/early");
    let out = start(&fx).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// The remote-tracking ref stands at a commit beside the head, and a FIFO stands at the loose path
/// of a tag named by that commit's ID. A lookup of a ref spelled as the ID opens the FIFO, and its
/// read waits while the case holds the FIFO open. The tool's `git merge-base` call skips that lookup,
/// so the run completes from the fixture's base. The merge base is the fixture's base, another ID
/// than the FIFO's name, because the tool's later Git calls take the base's ID with that lookup in
/// place. At [`RUN_LIMIT`], the test harness kills the run's entire process group, which holds the
/// blocked Git child, and fails the case.
#[test]
fn a_fifo_at_the_tag_path_of_the_ref_s_id_leaves_the_merge_base_call_to_return() {
    let fx = planned("id-fifo");
    let tree = format!("{}^{{tree}}", fx.base);
    let tip = fx.git(&["commit-tree", &tree, "-p", &fx.base, "-m", "main moves on"]);
    fx.git(&["update-ref", MAIN, tip.trim()]);
    let _held = tag_fifo(&fx.repo.join(".git"), tip.trim());
    let out = start(&fx).own_group().spawn().communicate(RUN_LIMIT);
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
/// call and its two object IDs and carries a nonempty reason behind them.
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
    let reason = out.stderr.strip_prefix(&call);
    assert!(
        reason.is_some_and(|reason| !reason.trim().is_empty()),
        "{}",
        out.all()
    );
    assert_eq!((out.code, out.stdout.as_str()), (2, ""), "{}", out.all());
    assert!(!fx.state.join("started").exists());
    assert!(!fx.artifacts.exists());
}

/// The named base is a commit on a side branch, where its merge base with the head is the fixture's
/// base. The report and the diff name the side commit, so the tool took the named commit itself.
#[test]
fn a_named_base_on_a_side_branch_is_taken_as_named() {
    let fx = planned("side-base");
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    fx.write(&lib_rs(), "pub fn side() -> u32 { 5 }\n");
    let side = fx.commit("a side branch");
    fx.git(&["checkout", "-q", "main"]);
    assert_eq!(fx.git(&["merge-base", &side, &fx.head]).trim(), fx.base);
    let out = fx.start().base(&side).run();
    assert_ran(&fx, &out, &side, &fx.head);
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
