//! When `given` is absent or empty, [`revision`] uses the checkout's own `HEAD` as its default. An
//! unborn `HEAD` yields `None`; a failed Git lookup yields a `ToolFailure` refusal.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::command::{Declared, revision, run_declared};
use super::sources_tests::{Checkout, committed, unborn};
use crate::environ::{self, Environ};
use crate::fixtures::tests::script;
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

const REGISTRY: &str = "verification/quint/expected.json";

fn laid(scratch: &Path, text: &str) -> String {
    let directory = scratch.join("verification/quint");
    fs::create_dir_all(&directory).expect("the registry's directory is made");
    fs::write(directory.join("expected.json"), text).expect("the registry is written");
    hexdigest(text.as_bytes())
}

fn started(top: &Path, declared: Declared<'_>, words: &[&str]) -> (u8, String, String) {
    let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
    started_in(top, declared, &words, &Environ::new())
}

fn started_in(
    top: &Path,
    declared: Declared<'_>,
    words: &[&OsStr],
    environ: &Environ,
) -> (u8, String, String) {
    let args: Vec<OsString> = words.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_declared(top, &args, environ, declared, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the streams are UTF-8");
    (code, text(out), text(err))
}

fn kept() -> Environ {
    ["PATH", "HOME"]
        .into_iter()
        .filter_map(|name| std::env::var_os(name).map(|value| (name.into(), value)))
        .collect()
}

fn object<'a>(value: Option<&'a Value>, of: &str) -> &'a Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("{of} is {other:?}"),
    }
}

fn top() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[test]
fn blocked_cases_reads_the_registry_below_the_declared_directory() {
    let scratch = Scratch::new("judge-quint-declared");
    let digest = laid(&scratch.0, "{\"blocked\": {}}\n");
    let declared = Declared::new(&|_| true, &scratch.0);
    let (code, out, err) = started(top(), declared, &["blocked-cases"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
    let Value::Object(printed) = printed else {
        panic!("the document is an object");
    };
    assert_eq!(printed.get("sha256"), Some(&Value::String(digest.into())));
    let (code, checkout, err) = started(top(), Declared::checkout(top()), &["blocked-cases"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_ne!(checkout, out);
}

#[test]
fn trees_refuses_a_declared_registry_without_install_digests_by_its_path() {
    let scratch = Scratch::new("judge-quint-declared");
    laid(&scratch.0, "{}\n");
    let declared = Declared::new(&|_| true, &scratch.0);
    let words = ["trees", "--node", "node", "--modules", "modules"];
    let (code, out, err) = started(top(), declared, &words);
    let path = scratch.0.join("verification/quint/expected.json");
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.starts_with(&format!(
            "judge-quint: {} declares no node or quint install digest: ",
            path.display()
        )),
        "{err}"
    );
}

#[test]
fn outcomes_lists_the_admitted_cases_alone() {
    let declared = Declared::new(&|name| name == "typecheck", top());
    let (code, out, err) = started(top(), declared, &["outcomes"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
    let Value::Object(printed) = printed else {
        panic!("the document is an object");
    };
    let names: Vec<String> = printed.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(names, ["typecheck"]);
}

#[test]
fn properties_reads_the_admitted_cases_alone() {
    let listed = |declared: Declared<'_>| {
        let (code, out, err) = started(top(), declared, &["properties", "mint.qnt"]);
        assert_eq!((code, err.as_str()), (0, ""));
        let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
        let Value::Object(printed) = printed else {
            panic!("the document is an object");
        };
        match printed.get("properties") {
            Some(Value::Array(names)) => names.len(),
            other => panic!("the properties are {other:?}"),
        }
    };
    assert!(listed(Declared::checkout(top())) > 0);
    let without = Declared::new(&|name| !name.starts_with("mint-"), top());
    assert_eq!(listed(without), 0);
}

/// The family's own case of the property would list its name for a `safety` that lost the conjunct, so each search
/// is read with no other case admitted.
#[test]
fn each_safety_search_of_the_suffix_model_checks_the_damage_rule() {
    for search in [
        "suffix-safety",
        "suffix-fallback-safety",
        "suffix-handoff-safety",
    ] {
        let admits = |name: &str| name == search;
        let declared = Declared::new(&admits, top());
        let (code, out, err) = started(top(), declared, &["properties", "suffix.qnt"]);
        assert_eq!((code, err.as_str()), (0, ""), "{search}");
        assert!(
            out.contains("\"InstalledFollowsDamageRule\""),
            "{search}: {out}"
        );
    }
}

#[test]
fn derive_binds_the_declared_registry_where_its_first_turn_reads_none() {
    let derived = |registry: &Path| {
        let evidence = Scratch::new("judge-quint-declared-evidence");
        let words = ["derive", "--evidence"].map(OsStr::new);
        let words = [words[0], words[1], evidence.0.as_os_str()];
        let declared = Declared::new(&|_| true, registry);
        let (code, out, err) = started_in(top(), declared, &words, &kept());
        assert_eq!((code, err.as_str()), (0, ""));
        let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
        let printed = object(Some(&printed), "the document");
        let receipt = object(printed.get("receipt"), "the receipt");
        let inputs = object(receipt.get("inputs"), "the inputs").clone();
        let report = object(printed.get("report"), "the report");
        let reason = match report.get("reason") {
            Some(Value::String(reason)) => reason.to_string(),
            other => panic!("the reason is {other:?}"),
        };
        (inputs, reason)
    };
    let unread = Scratch::new("judge-quint-declared");
    let digest = laid(&unread.0, "no json\n");
    let path = unread.0.join(REGISTRY);
    let (inputs, reason) = derived(&unread.0);
    assert_eq!(
        reason,
        format!("unreadable {}: expected a value at byte 0", path.display())
    );
    assert_eq!(inputs.get(REGISTRY), Some(&Value::String(digest.into())));
    let bare = Scratch::new("judge-quint-declared");
    let path = bare.0.join(REGISTRY);
    let (inputs, reason) = derived(&bare.0);
    assert_eq!(
        reason,
        format!(
            "unreadable {}: No such file or directory (os error 2)",
            path.display()
        )
    );
    assert_eq!(inputs.get(REGISTRY), None);
    assert!(inputs.get("quint/mint.qnt").is_some(), "{inputs:?}");
}

#[test]
fn a_host_shard_s_identity_binds_the_registry_below_the_declared_directory() {
    let scratch = Scratch::new("judge-quint-declared-identity");
    let root = &scratch.0;
    let tools = [
        (
            "jdk/bin/java",
            "#!/bin/sh\necho 'openjdk version \"21\"' >&2\n",
        ),
        ("node/bin/node", "#!/bin/sh\necho v24\n"),
        ("npm/node_modules/.bin/quint", "#!/bin/sh\necho 0.33.0\n"),
    ];
    for (tool, text) in tools {
        let path = root.join(tool);
        fs::create_dir_all(path.parent().expect("a tool stands below a directory"))
            .expect("the tool's directory is made");
        script(&path, text);
    }
    let files = [
        ("apalache/lib/apalache.jar", "jar"),
        (
            "npm/node_modules/@informalsystems/quint/dist/src/apalache.js",
            "exports.DEFAULT_APALACHE_VERSION_TAG = '0.62.1';\n",
        ),
    ];
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().expect("a file stands below a directory"))
            .expect("the file's directory is made");
        fs::write(&path, text).expect("the file is written");
    }
    let digest = laid(&root.join("declared"), "{\"blocked\": {}}\n");
    let declared = root.join("declared");
    let declared = Declared::new(&|_| true, &declared);
    let at = |below: &str| root.join(below).into_os_string();
    let given = [
        ("--java", at("jdk/bin/java")),
        ("--node", at("node/bin/node")),
        ("--apalache", at("apalache")),
        ("--quint", at("npm/node_modules/.bin/quint")),
        ("--evidence", at("evidence")),
        ("--shard", "0".into()),
    ];
    let mut words = vec![OsStr::new("identity")];
    for (flag, value) in &given {
        words.extend([OsStr::new(flag), value.as_os_str()]);
    }
    let mut environ = kept();
    environ.push((
        "QUINT_HOST_RUN".into(),
        "host-20261204T112307Z-9f2c61ab".into(),
    ));
    let (code, out, err) = started_in(top(), declared, &words, &environ);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
    let record = fs::read_to_string(root.join("evidence/identity.json")).expect("the record reads");
    let record = json::parse_unique(&record).expect("the record is JSON");
    let shard = object(
        object(Some(&record), "the record").get("shard"),
        "the shard",
    );
    assert_eq!(shard.get("registry"), Some(&Value::String(digest.into())));
}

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

#[test]
fn the_unloaded_view_returns_its_refusal_from_the_two_list_methods() {
    use super::command::Unloaded;
    use super::result::RunnerView as _;
    let stored = crate::genmc::refusal::Refusal::new(Code::ToolFailure, "no cases".to_owned());
    let view = Unloaded(&stored);
    for found in [view.replay_actions(), view.witnesses()] {
        match found {
            Err(Error::Refusal(found)) => assert_eq!(found, stored),
            other => panic!("{other:?} for the stored refusal"),
        }
    }
}

/// A roster whose listing a read of a model ended for want of room is no word on the
/// registry or the runner's cases. The tree holds the checkout's models with one witness
/// model padded past the thread's limit: with room it gives the shard its cases at exit 0,
/// and under the limit `shard` ends at 2, the status of a tool failure, with the reader's
/// line, and prints no case. A roster that gives that end the error of a listing the runner
/// refuses ends `shard` at 1, the status of a value the judge rejects.
#[test]
fn a_roster_whose_model_read_finds_no_room_ends_shard_as_a_tool_failure() {
    const ROOM: usize = 1 << 23;
    let scratch = Scratch::new("judge-quint-roster-no-room");
    let models = scratch.0.join("quint");
    fs::create_dir(&models).expect("the models' directory is made");
    for entry in fs::read_dir(top().join("quint")).expect("the models list") {
        let entry = entry.expect("the models list");
        fs::copy(entry.path(), models.join(entry.file_name())).expect("a model is copied");
    }
    let padded = fs::read_to_string(models.join("mint.qnt")).expect("the model reads");
    fs::write(models.join("mint.qnt"), padded + &" ".repeat(ROOM)).expect("the model is written");
    let shard = || {
        started(
            &scratch.0,
            Declared::new(&|_| true, top()),
            &["shard", "--shard", "0"],
        )
    };
    let (code, out, err) = shard();
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(!out.is_empty(), "with room the shard lists its cases");
    let (code, out, err) = crate::heap::limited(ROOM, shard);
    assert_eq!((code, out.as_str()), (2, ""), "{err}");
    assert!(err.ends_with("mint.qnt: out of memory\n"), "{err}");
}
