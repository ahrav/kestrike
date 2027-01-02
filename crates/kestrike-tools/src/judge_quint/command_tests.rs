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

/// The registry of the declared directory that [`installation`] lays.
const DECLARED: &str = "{\"blocked\": {}}\n";

/// Lays a made installation and the registry [`DECLARED`] of a declared directory below `root`,
/// and returns the words of `identity` for them, without `--shard`. Each tool of the installation
/// leaves a file at its own path with `.started` behind it when it starts.
fn installation(root: &Path) -> Vec<OsString> {
    let tools = [
        (
            "jdk/bin/java",
            "#!/bin/sh\n: > \"$0.started\"\necho 'openjdk version \"21\"' >&2\n",
        ),
        ("node/bin/node", "#!/bin/sh\n: > \"$0.started\"\necho v24\n"),
        (
            "npm/node_modules/.bin/quint",
            "#!/bin/sh\n: > \"$0.started\"\necho 0.33.0\n",
        ),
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
    laid(&root.join("declared"), DECLARED);
    let at = |below: &str| root.join(below).into_os_string();
    let given = [
        ("--java", at("jdk/bin/java")),
        ("--node", at("node/bin/node")),
        ("--apalache", at("apalache")),
        ("--quint", at("npm/node_modules/.bin/quint")),
        ("--evidence", at("evidence")),
    ];
    let mut words = vec![OsString::from("identity")];
    for (flag, value) in given {
        words.extend([OsString::from(flag), value]);
    }
    words
}

/// The outcome of `identity --shard index` over a made installation below `root`, under the
/// run `run`.
fn recorded(root: &Path, run: &[(&str, &str)], index: usize) -> (u8, String, String) {
    recorded_each(root, run, &[&index.to_string()])
}

/// The outcome of `identity` with one `--shard` for each of `indices`, in their order, over a
/// made installation below `root`, under the run `run`.
fn recorded_each(root: &Path, run: &[(&str, &str)], indices: &[&str]) -> (u8, String, String) {
    let mut words = installation(root);
    for index in indices {
        words.extend([OsString::from("--shard"), OsString::from(index)]);
    }
    let words: Vec<&OsStr> = words.iter().map(OsString::as_os_str).collect();
    let declared = root.join("declared");
    let mut environ = kept();
    for (name, value) in run {
        environ.push(((*name).into(), (*value).into()));
    }
    started_in(top(), Declared::new(&|_| true, &declared), &words, &environ)
}

#[test]
fn a_host_shard_s_identity_binds_the_registry_below_the_declared_directory() {
    let scratch = Scratch::new("judge-quint-declared-identity");
    let root = &scratch.0;
    let host = [("QUINT_HOST_RUN", "host-20261204T112307Z-9f2c61ab")];
    let digest = hexdigest(DECLARED.as_bytes());
    let (code, out, err) = recorded(root, &host, 0);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""));
    let record = fs::read_to_string(root.join("evidence/identity.json")).expect("the record reads");
    let record = json::parse_unique(&record).expect("the record is JSON");
    let shard = object(
        object(Some(&record), "the record").get("shard"),
        "the shard",
    );
    assert_eq!(shard.get("registry"), Some(&Value::String(digest.into())));
}

/// The tools of [`installation`] below `root` that left the file of their start.
fn tools_started(root: &Path) -> Vec<&'static str> {
    [
        "jdk/bin/java",
        "node/bin/node",
        "npm/node_modules/.bin/quint",
    ]
    .into_iter()
    .filter(|tool| root.join(format!("{tool}.started")).exists())
    .collect()
}

/// The identity record below `root`.
fn identity_record(root: &Path) -> Value {
    let record = fs::read_to_string(root.join("evidence/identity.json")).expect("the record reads");
    json::parse_unique(&record).expect("the record is JSON")
}

/// The member `shard` of the identity record `record`.
fn shard_member(record: &Value) -> &Object {
    object(object(Some(record), "the record").get("shard"), "the shard")
}

/// `identity` records the index it is given and the run that the environment names, for each
/// shard of its run's kind, and refuses the first index past them with one line, ahead of its
/// tools and of its record: each tool of the installation leaves a file when it starts, and a
/// refused index leaves none. A record that stated 0 or 1 for a further index of a host run
/// would be another shard's, and that shard's join refuses such a record.
#[test]
fn identity_records_each_index_of_its_run_s_kind_and_refuses_the_next() {
    let github = [("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")];
    let host = [("QUINT_HOST_RUN", "host-20261204T112307Z-9f2c61ab")];
    for (run, count, kind) in [(&github[..], 2, "GitHub"), (&host[..], 8, "host")] {
        for index in 0..count {
            let scratch = Scratch::new("judge-quint-identity-index");
            let (code, out, err) = recorded(&scratch.0, run, index);
            assert_eq!((code, out.as_str(), err.as_str()), (0, "", ""), "{index}");
            assert_eq!(tools_started(&scratch.0).len(), 3, "{index}");
            let record = identity_record(&scratch.0);
            let shard = shard_member(&record);
            let stated = shard.get("index").map(json::line);
            assert_eq!(stated, Some(index.to_string()), "a {kind} run's shard");
            let member = if kind == "host" { "host" } else { "ci" };
            let named = object(shard.get(member), "the shard's run");
            for (name, value) in run {
                let stated = named.get(name);
                assert_eq!(stated, Some(&Value::String((*value).into())), "{name}");
            }
            assert_eq!(named.len(), run.len(), "a {kind} run's shard");
        }
        let scratch = Scratch::new("judge-quint-identity-index");
        let (code, out, err) = recorded(&scratch.0, run, count);
        let line = format!(
            "judge-quint: Quint shard {count} is none of the {count} shards of a {kind} run\n"
        );
        assert_eq!((code, out.as_str(), err.as_str()), (2, "", line.as_str()));
        assert!(
            !scratch.0.join("evidence").exists(),
            "a refused index writes no evidence"
        );
        assert_eq!(
            tools_started(&scratch.0),
            [""; 0],
            "a refused index starts no tool"
        );
    }
}

/// The variables that name a run, each with its value.
type Named<'a> = &'a [(&'a str, &'a str)];

/// `identity` holds each `--shard` of its command line to the run, in the order given: an index
/// that the run's kind does not have is refused ahead of the tools and of the record, whichever
/// occurrence names it, and where the run has each, the record states the last. A reader that
/// kept the last occurrence alone would record shard 0 of a GitHub run for `--shard 2 --shard 0`.
#[test]
fn identity_holds_each_occurrence_of_shard_to_its_run_and_records_the_last() {
    let github = [("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")];
    let host = [("QUINT_HOST_RUN", "host-20261204T112307Z-9f2c61ab")];
    let rows: [(Named<'_>, [&str; 2], Result<&str, &str>); 6] = [
        (
            &github,
            ["2", "0"],
            Err("Quint shard 2 is none of the 2 shards of a GitHub run"),
        ),
        (
            &github,
            ["0", "2"],
            Err("Quint shard 2 is none of the 2 shards of a GitHub run"),
        ),
        (
            &host,
            ["8", "7"],
            Err("Quint shard 8 is none of the 8 shards of a host run"),
        ),
        (&github, ["0", "1"], Ok("1")),
        (&github, ["1", "0"], Ok("0")),
        (&host, ["7", "2"], Ok("2")),
    ];
    for (run, indices, recorded) in rows {
        let scratch = Scratch::new("judge-quint-identity-repeated");
        let (code, out, err) = recorded_each(&scratch.0, run, &indices);
        match recorded {
            Ok(index) => {
                assert_eq!(
                    (code, out.as_str(), err.as_str()),
                    (0, "", ""),
                    "{indices:?}"
                );
                let record = identity_record(&scratch.0);
                let stated = shard_member(&record).get("index").map(json::line);
                assert_eq!(stated.as_deref(), Some(index), "{indices:?}");
            }
            Err(line) => {
                let line = format!("judge-quint: {line}\n");
                assert_eq!(
                    (code, out.as_str(), err.as_str()),
                    (2, "", line.as_str()),
                    "{indices:?}"
                );
                assert!(!scratch.0.join("evidence").exists(), "{indices:?}");
                assert_eq!(tools_started(&scratch.0), [""; 0], "{indices:?}");
            }
        }
    }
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
    let github: Environ = vec![
        ("GITHUB_RUN_ID".into(), "42".into()),
        ("GITHUB_RUN_ATTEMPT".into(), "3".into()),
    ];
    let shard = || {
        started_in(
            &scratch.0,
            Declared::new(&|_| true, top()),
            &["shard", "--shard", "0"].map(OsStr::new),
            &github,
        )
    };
    let (code, out, err) = shard();
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(!out.is_empty(), "with room the shard lists its cases");
    let (code, out, err) = crate::heap::limited(ROOM, shard);
    assert_eq!((code, out.as_str()), (2, ""), "{err}");
    assert!(err.ends_with("mint.qnt: out of memory\n"), "{err}");
}
