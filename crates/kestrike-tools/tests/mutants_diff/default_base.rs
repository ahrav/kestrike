//! The tool uses the merge base of the head and `refs/remotes/origin/main` as its default base. If
//! several refs match `origin/main`, the tool selects `refs/remotes/origin/main`. If the clone lacks
//! `refs/remotes/origin/main`, the tool requires `--base`.

use std::ffi::OsStr;
use std::fs;

use super::fixture::{self, Fixture, Out, Plan, SOURCE, Start, lib_rs};
use super::{counts, get, one_mutant, only, run_files, string};

const FULL: &str = "refs/remotes/origin/main";
const REFUSED: &str =
    "mutants rejected: this clone holds no ref refs/remotes/origin/main; name --base\n";

/// The refs that Git's lookup of the full name reaches where the remote-tracking ref is absent, and a
/// ref below that name, which the listing of the name prints.
const ALIASES: [&str; 6] = [
    "refs/heads/refs/remotes/origin/main",
    "refs/tags/refs/remotes/origin/main",
    "refs/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main/HEAD",
    "refs/remotes/origin/main/child",
];

/// `start` prepares the tool on `head` with the fixture's artifacts directory and `cargo`, and with
/// `--base` only where `base` names one.
fn start<'a>(fx: &'a Fixture, base: Option<&str>, head: &str) -> Start<'a> {
    let mut args = vec![
        OsStr::new("--head"),
        OsStr::new(head),
        OsStr::new("--artifacts"),
        fx.artifacts.as_os_str(),
        OsStr::new("--cargo"),
        fx.cargo.as_os_str(),
    ];
    if let Some(base) = base {
        args.extend([OsStr::new("--base"), OsStr::new(base)]);
    }
    fx.start().raw().args(args)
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

/// Placing `shadow` at the head makes selection of the wrong ref observable: the range from the head
/// to itself is empty, so selecting `shadow` would produce an empty `diff.patch`.
fn shadowed(name: &str, shadow: &str) {
    let fx = Fixture::new(name);
    fx.git(&["update-ref", FULL, &fx.base]);
    fx.git(&["update-ref", shadow, &fx.head]);
    fx.plan(&Plan::caught(&one_mutant("2:1: replace two -> u32 with 0")));
    let out = start(&fx, None, &fx.head).run();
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

/// Without the remote-tracking ref, a run without `--base` exits 2, writes the refusal that names the
/// ref and `--base` to standard error, starts no `cargo` listing or run and leaves the fixture
/// unchanged, also where a ref of [`ALIASES`] stands at the fixture's base and would answer Git's
/// lookup of the full name or print a line in Git's ref listing. The control puts the remote-tracking
/// ref at the same commit, and the run completes.
#[test]
fn a_clone_without_the_remote_tracking_ref_is_refused_before_any_build() {
    let fx = Fixture::new("no-main-ref");
    fx.plan(&Plan::caught(&one_mutant("2:1: replace two -> u32 with 0")));
    let before = fx.snapshot();
    for alias in std::iter::once(None).chain(ALIASES.map(Some)) {
        if let Some(alias) = alias {
            fx.git(&["update-ref", alias, &fx.base]);
        }
        let out = start(&fx, None, &fx.head).run();
        assert_eq!(
            (out.code, out.stdout.as_str(), out.stderr.as_str()),
            (2, "", REFUSED),
            "{alias:?}"
        );
        assert!(fx.calls().is_empty(), "{alias:?}");
        assert!(!fx.artifacts.exists(), "{alias:?}");
        if let Some(alias) = alias {
            fx.git(&["update-ref", "-d", alias]);
        }
        assert_eq!(fx.snapshot(), before, "{alias:?}");
    }
    fx.git(&["update-ref", FULL, &fx.base]);
    let out = start(&fx, None, &fx.head).run();
    assert_ran(&fx, &out, &fx.base, &fx.head);
}

/// The fixture holds the remote-tracking ref, and the stand-in Git exits 128 for `for-each-ref`: the
/// refusal names the listing and carries the stand-in's standard error.
#[test]
fn a_failed_listing_of_the_remote_tracking_ref_is_refused_by_name() {
    let fx = Fixture::new("failed-listing");
    fx.git(&["update-ref", FULL, &fx.base]);
    fx.plan(&Plan::caught(&one_mutant("2:1: replace two -> u32 with 0")));
    let out = start(&fx, None, &fx.head)
        .env(fx.git_wrapper("fail-refs"))
        .run();
    let line =
        format!("mutants rejected: git for-each-ref --format=%(refname) {FULL}: fatal: refused\n");
    assert_eq!(
        (out.code, out.stdout.as_str(), out.stderr.as_str()),
        (2, "", line.as_str())
    );
    assert!(fx.calls().is_empty());
    assert!(!fx.artifacts.exists());
}

/// The remote-tracking ref stands at the fixture's head and the tag `origin/main` at a later head, so
/// a report naming the fixture's base distinguishes `--base` from both refs.
#[test]
fn a_named_base_is_used_beside_a_tag_named_origin_main() {
    let fx = Fixture::new("named-base");
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn two() -> u32 { 2 }\npub fn three() -> u32 { 3 }\n",
    );
    let later = fx.commit("a later head");
    fx.git(&["update-ref", FULL, &fx.head]);
    fx.git(&["update-ref", "refs/tags/origin/main", &later]);
    fx.plan(&Plan::caught(&one_mutant(
        "3:1: replace three -> u32 with 0",
    )));
    let out = start(&fx, Some(&fx.base), &later).run();
    assert_ran(&fx, &out, &fx.base, &later);
}
