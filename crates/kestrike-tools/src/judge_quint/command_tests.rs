//! When `given` is absent or empty, [`revision`] uses the checkout's own `HEAD` as its default. An
//! unborn `HEAD` yields `None`; a failed Git lookup yields a `ToolFailure` refusal.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::command::revision;
use super::sources_tests::{Checkout, committed, unborn};
use crate::environ;
use crate::genmc::refusal::{Code, Error};
use crate::text::Text;

fn read(checkout: &Checkout, given: Option<&str>) -> Result<Option<Text>, Error> {
    revision(&checkout.top, given.map(OsStr::new), &checkout.environ)
}

fn refusal(result: Result<Option<Text>, Error>) -> String {
    match result {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{refusal}");
            refusal.reason().to_owned()
        }
        other => panic!("{other:?} is no refusal"),
    }
}

/// Git's revision lookup resolves `HEAD` to `refs/tags/HEAD` while HEAD is unborn.
#[test]
fn an_unborn_head_gives_no_default_revision_beside_a_tag_named_head() {
    let checkout = unborn();
    assert_eq!(read(&checkout, None).unwrap(), None);
    let tree = checkout.git(&["hash-object", "-w", "-t", "tree", "/dev/null"]);
    let commit = checkout.git(&["commit-tree", &tree, "-m", "tagged"]);
    checkout.git(&["update-ref", "refs/tags/HEAD", &commit]);
    assert_eq!(checkout.git(&["rev-parse", "--verify", "HEAD"]), commit);
    assert_eq!(read(&checkout, None).unwrap(), None);
    assert_eq!(read(&checkout, Some("")).unwrap(), None);
    assert_eq!(
        read(&checkout, Some("given")).unwrap(),
        Some(Text::from("given"))
    );
}

#[test]
fn a_born_head_gives_its_commit_as_the_default_revision() {
    let mut checkout = committed();
    let head = checkout.head();
    assert_eq!(
        read(&checkout, None).unwrap(),
        Some(Text::from(head.as_str()))
    );
    assert_eq!(
        read(&checkout, Some("")).unwrap(),
        Some(Text::from(head.as_str()))
    );
    let other = unborn();
    let foreign = other.top.join(".git").into_os_string();
    environ::set(&mut checkout.environ, "GIT_DIR", foreign);
    assert_eq!(
        read(&checkout, None).unwrap(),
        Some(Text::from(head.as_str()))
    );
}

/// `verify-receipts credit` reads its default revision with `git rev-parse HEAD` in the caller's
/// environment, where an exported `GIT_DIR` names another repository.
#[test]
fn the_guide_s_host_join_gives_credit_the_revision_that_judge_reads_under_an_exported_git_dir() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guide = fs::read_to_string(top.join("quint/README.md")).expect("the Quint guide reads");
    let recipe = guide
        .split("```sh\n")
        .filter_map(|block| block.split_once("```"))
        .map(|(block, _)| block)
        .find(|block| block.contains("rust-lane.sh quint join"))
        .expect("the guide holds the host join's recipe");
    let (first, joined) = recipe
        .split_once(" &&\nQUINT_HOST_RUN=")
        .expect("the recipe reads the revision ahead of the join");
    assert!(first.starts_with("revision=$("), "{first}");
    assert!(
        joined.ends_with("--evidence JOIN --revision \"$revision\"\n"),
        "{joined}"
    );
    let mut checkout = committed();
    let head = checkout.head();
    let other = committed();
    other.git(&["commit", "--quiet", "--allow-empty", "-m", "two"]);
    let foreign = other.head();
    assert_ne!(foreign, head);
    let exported = other.top.join(".git").into_os_string();
    environ::set(&mut checkout.environ, "GIT_DIR", exported);
    let printed = |script: &str| {
        let output = Command::new("/bin/sh")
            .args(["-c", script])
            .current_dir(&checkout.top)
            .env_clear()
            .envs(checkout.environ.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .output()
            .expect("the shell starts");
        assert!(output.status.success(), "{script}: {output:?}");
        String::from_utf8(output.stdout).expect("the shell prints UTF-8")
    };
    assert_eq!(printed("git rev-parse HEAD").trim_end(), foreign);
    assert_eq!(printed(&format!("{first}\nprintf %s \"$revision\"")), head);
    assert_eq!(
        read(&checkout, None).unwrap(),
        Some(Text::from(head.as_str()))
    );
}

#[test]
fn a_failed_read_of_head_is_a_refusal_in_place_of_a_default_revision() {
    let lead = "git show-ref could not read the checkout's commit: ";
    let mut failing = committed();
    failing.stand_in("show-ref", "echo broken >&2; exit 1");
    assert_eq!(
        refusal(read(&failing, None)),
        format!("{lead}git exited 1: broken")
    );
    assert_eq!(
        read(&failing, Some("given")).unwrap(),
        Some(Text::from("given"))
    );
    let below = committed();
    let inner = below.top.join("crates");
    let refused = refusal(revision(&inner, None, &below.environ));
    assert_eq!(
        refused,
        format!(
            "{lead}{} is not the top level of its repository, {}",
            inner.display(),
            below.top.display()
        )
    );
    let plain = committed();
    fs::remove_dir_all(plain.top.join(".git")).expect("the Git directory is removed");
    let refused = refusal(read(&plain, None));
    assert!(
        refused.starts_with(&format!("{lead}git exited 128: ")),
        "{refused}"
    );
}
