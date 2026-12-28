//! Each case calls [`command`] with in-memory streams, the checkout as the top and an environment the
//! case builds. The cases that reach `git rev-parse HEAD` put a stand-in `git` first on that
//! environment's `PATH`.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{GIT_REVISION_SECONDS, HELP, command, revision, usage};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::Error;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

/// A stream whose every write fails.
struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("the stream is closed"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Ended {
    code: u8,
    out: String,
    err: String,
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn arguments(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn ran(words: &[&str], environ: &Environ, limit: Duration) -> Ended {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(
        &top(),
        &arguments(words),
        environ,
        limit,
        &mut out,
        &mut err,
    );
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    Ended {
        code,
        out: text(out),
        err: text(err),
    }
}

fn plain(words: &[&str]) -> Ended {
    ran(
        words,
        &Environ::new(),
        Duration::from_secs(GIT_REVISION_SECONDS),
    )
}

fn faulted(message: &str) -> String {
    format!("{}\njudge-tlc: error: {message}\n", usage(HELP))
}

fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .expect("the directory is made");
}

/// The judgment refuses an identity record with no member as malformed evidence after its reads, so
/// `judge` on this directory writes both documents.
fn evidence(scratch: &Scratch) -> PathBuf {
    let evidence = scratch.0.join("evidence");
    directory(&evidence);
    fs::write(evidence.join("identity.json"), "{}\n").expect("the record is written");
    evidence
}

fn git_on_path(scratch: &Scratch, body: &str) -> Environ {
    let bin = scratch.0.join("bin");
    directory(&bin);
    script(&bin.join("git"), &format!("#!/bin/sh\n{body}\n"));
    let mut path = bin.into_os_string();
    path.push(":/usr/bin:/bin");
    vec![(OsString::from("PATH"), path)]
}

fn revision_in(evidence: &Path) -> Value {
    let text = fs::read_to_string(evidence.join("receipt.json")).expect("the receipt reads");
    match json::parse(&text).expect("the receipt is JSON") {
        Value::Object(receipt) => receipt.get("revision").cloned().expect("a revision"),
        other => panic!("the receipt is an object, not {other:?}"),
    }
}

fn written(evidence: &Path) -> [bool; 2] {
    ["report.json", "receipt.json"].map(|name| evidence.join(name).exists())
}

#[test]
fn help_writes_the_help_to_standard_output_and_exits_0() {
    for words in [&["-h"][..], &["--help"], &["pins", "-h"]] {
        let ended = plain(words);
        assert_eq!(
            (ended.code, ended.out.as_str(), ended.err.as_str()),
            (0, HELP, ""),
            "{words:?}"
        );
    }
}

#[test]
fn each_word_without_a_needed_option_is_a_usage_fault_that_writes_nothing() {
    let scratch = Scratch::new("judge-tlc-needs");
    let evidence = evidence(&scratch);
    let at = evidence.to_str().expect("the scratch path is UTF-8");
    let rows: [(&str, &[(&str, &str)]); 6] = [
        ("installed", &[("--jdk", "jdk"), ("--jar", "tla.jar")]),
        (
            "identity",
            &[("--evidence", at), ("--java", "java"), ("--jar", "tla.jar")],
        ),
        ("judge", &[("--evidence", at), ("--profile", "pr")]),
        ("pins", &[("--evidence", at)]),
        (
            "derive",
            &[
                ("--evidence", at),
                ("--profile", "pr"),
                ("--revision", "abc"),
            ],
        ),
        ("profile-cases", &[("--profile", "pr")]),
    ];
    for (word, options) in rows {
        for dropped in 0..options.len() {
            for spelled in [None, Some(""), Some("--")] {
                if options[dropped].0 == "--profile" && spelled == Some("") {
                    continue;
                }
                let mut words = vec![word.to_owned()];
                for (at, (name, value)) in options.iter().enumerate() {
                    match (at == dropped, spelled) {
                        (false, _) => words.extend([(*name).to_owned(), (*value).to_owned()]),
                        (true, Some(spelled)) => words.push(format!("{name}={spelled}")),
                        (true, None) => {}
                    }
                }
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                let ended = plain(&words);
                let wanted = faulted(&format!("{word} needs its arguments; see the usage"));
                assert_eq!(
                    (ended.code, ended.out.as_str(), ended.err.as_str()),
                    (2, "", wanted.as_str()),
                    "{words:?}"
                );
                assert_eq!(written(&evidence), [false, false], "{words:?}");
            }
        }
    }
    let ended = plain(&[
        "judge",
        "--evidence",
        at,
        "--profile",
        "pr",
        "--revision",
        "abc",
    ]);
    assert_eq!(ended.code, 2, "{}", ended.err);
    assert_eq!(written(&evidence), [true, true]);
}

#[test]
fn derive_with_a_revision_prints_the_pair_and_writes_nothing() {
    let scratch = Scratch::new("judge-tlc-derive");
    let evidence = evidence(&scratch);
    let at = evidence.to_str().expect("the scratch path is UTF-8");
    let ended = plain(&[
        "derive",
        "--evidence",
        at,
        "--profile",
        "pr",
        "--revision",
        "abc",
    ]);
    assert_eq!((ended.code, ended.err.as_str()), (0, ""));
    let Value::Object(pair) = json::parse(&ended.out).expect("the pair is JSON") else {
        panic!("the pair is an object: {}", ended.out);
    };
    let Some(Value::Object(receipt)) = pair.get("receipt") else {
        panic!("the pair holds a receipt: {}", ended.out);
    };
    assert_eq!(
        receipt.get("revision"),
        Some(&Value::String(Text::from("abc")))
    );
    assert_eq!(written(&evidence), [false, false]);
}

#[test]
fn the_parser_refuses_a_choice_a_leftover_and_an_unknown_word_in_its_order() {
    let words =
        "'installed', 'identity', 'judge', 'pins', 'derive', 'profile-cases', 'model-files'";
    let rows: [(&[&str], String); 4] = [
        (
            &["pins", "--profile", "weekly", "--evidence", "e"],
            "argument --profile: invalid choice: 'weekly' (choose from 'pr', 'scheduled')"
                .to_owned(),
        ),
        (
            &["model-files", "extra"],
            "unrecognized arguments: extra".to_owned(),
        ),
        (
            &["verdict", "--evidence"],
            format!("argument command: invalid choice: 'verdict' (choose from {words})"),
        ),
        (
            &["--evidence"],
            "argument --evidence: expected one argument".to_owned(),
        ),
    ];
    for (words, message) in rows {
        let ended = plain(words);
        assert_eq!(
            (ended.code, ended.out.as_str(), ended.err.as_str()),
            (2, "", faulted(&message).as_str()),
            "{words:?}"
        );
    }
}

#[test]
fn an_attached_dashes_profile_is_absent_where_the_word_needs_none() {
    let scratch = Scratch::new("judge-tlc-dashes");
    let missing = scratch.0.join("missing");
    let at = missing.to_str().expect("the scratch path is UTF-8");
    let bare = plain(&["pins", "--evidence", at]);
    let dashes = plain(&["pins", "--profile=--", "--evidence", at]);
    assert!(!bare.err.starts_with("usage:"), "{}", bare.err);
    assert_eq!(
        (dashes.code, dashes.out, dashes.err),
        (bare.code, bare.out, bare.err)
    );
    let later = plain(&["profile-cases", "--profile=--", "--profile", "pr"]);
    assert_eq!((later.code, later.err.as_str()), (0, ""));
    assert_eq!(later.out, plain(&["profile-cases", "--profile", "pr"]).out);
}

#[test]
fn a_failed_write_of_a_standard_stream_ends_with_120() {
    let top = top();
    let limit = Duration::from_secs(GIT_REVISION_SECONDS);
    let environ = Environ::new();
    let mut err = Vec::new();
    let help = command(
        &top,
        &arguments(&["-h"]),
        &environ,
        limit,
        &mut Refusing,
        &mut err,
    );
    assert_eq!(help, 120);
    assert!(
        String::from_utf8_lossy(&err).starts_with("judge-tlc: standard output: "),
        "{}",
        String::from_utf8_lossy(&err)
    );
    let words = arguments(&["pins"]);
    let refused = command(
        &top,
        &words,
        &environ,
        limit,
        &mut Vec::new(),
        &mut Refusing,
    );
    assert_eq!(refused, 120);
    let mut out = Vec::new();
    let listed = command(
        &top,
        &arguments(&["model-files"]),
        &environ,
        limit,
        &mut out,
        &mut Refusing,
    );
    assert_eq!(listed, 0);
    assert!(!out.is_empty());
}

fn revised(body: &str, limit: Duration) -> Result<Option<Text>, Error> {
    let scratch = Scratch::new("judge-tlc-git");
    let environ = git_on_path(&scratch, body);
    revision(&top(), &environ, limit)
}

#[test]
fn a_copy_below_another_repository_has_no_revision() {
    let repository = Scratch::new("judge-tlc-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    let environ = crate::measurement_frame::tracked_tree::environ();
    let limit = Duration::from_secs(GIT_REVISION_SECONDS);
    assert_eq!(revision(&copy, &environ, limit).expect("git runs"), None);
    let named = revision(&repository.0, &environ, limit).expect("git runs");
    assert!(named.is_some());
}

#[test]
fn the_revision_is_what_a_successful_git_prints_stripped_with_newlines_translated() {
    let limit = Duration::from_secs(GIT_REVISION_SECONDS);
    let printed = |body: &str| match revised(body, limit) {
        Ok(found) => found.map(|text| text.to_string()),
        Err(error) => panic!("{body}: {error}"),
    };
    let top = top();
    let spelled = top.to_str().expect("the checkout's path is UTF-8");
    assert_eq!(
        printed(r#"printf ' \t%s \n\n' "$*""#),
        Some(format!(
            "-C {spelled} rev-parse --verify --quiet HEAD^{{commit}}"
        ))
    );
    for failed in ["printf 'HEAD\\n'; exit 128", "printf abc; exit 1"] {
        assert_eq!(printed(failed), None, "{failed}");
    }
    assert_eq!(
        printed(r"printf 'a\rb\r\nc\r\n'"),
        Some("a\nb\nc".to_owned())
    );
    assert_eq!(printed(r"printf ' \n\t'"), None);
    assert_eq!(
        printed("printf abc; printf warned >&2"),
        Some("abc".to_owned())
    );
    let refused = revised(r"printf abc; printf '\377' >&2", limit);
    assert!(
        matches!(&refused, Err(Error::Runtime(words)) if words == "git rev-parse wrote standard error that is not UTF-8"),
        "{refused:?}"
    );
    let refused = revised(r"printf '\377'", limit);
    assert!(
        matches!(&refused, Err(Error::Runtime(words)) if words == "git rev-parse printed bytes that are not UTF-8"),
        "{refused:?}"
    );
}

fn judged(body: &str, revision: &[&str], limit: Duration) -> (Ended, PathBuf, Scratch) {
    let scratch = Scratch::new("judge-tlc-judge");
    let evidence = evidence(&scratch);
    let environ = git_on_path(&scratch, body);
    let at = evidence.to_str().expect("the scratch path is UTF-8");
    let mut words = vec!["judge", "--profile", "pr", "--evidence", at];
    words.extend_from_slice(revision);
    (ran(&words, &environ, limit), evidence, scratch)
}

#[test]
fn judge_without_a_revision_records_what_git_prints() {
    let limit = Duration::from_secs(GIT_REVISION_SECONDS);
    let printed = "printf '  abc123 \\n'";
    for revision in [&[][..], &["--revision="], &["--revision=--"]] {
        let (ended, evidence, _scratch) = judged(printed, revision, limit);
        assert_eq!(ended.code, 2, "{revision:?}: {}", ended.err);
        assert_eq!(
            revision_in(&evidence),
            Value::String(Text::from("abc123")),
            "{revision:?}"
        );
    }
    let (_, evidence, _scratch) = judged(printed, &["--revision", "given"], limit);
    assert_eq!(revision_in(&evidence), Value::String(Text::from("given")));
    let (_, evidence, _scratch) = judged("printf ' \\n'", &[], limit);
    assert_eq!(revision_in(&evidence), Value::Null);
    let record = evidence.join("commit.txt");
    let at = evidence.to_str().expect("the scratch path is UTF-8");
    for (kept, body) in [
        ("abc123", "printf ' \\n'"),
        ("abc123", "printf 'abc123\\n'; exit 1"),
        ("HEAD", "printf 'HEAD\\n'; exit 128"),
    ] {
        fs::write(&record, format!("{kept}\n")).expect("the lane's record");
        let scratch = Scratch::new("judge-tlc-unrevised");
        let environ = git_on_path(&scratch, body);
        let words = ["judge", "--profile", "pr", "--evidence", at];
        let ended = ran(&words, &environ, limit);
        let unnamed =
            format!("commit.txt holds \"{kept}\\n\", and the receipt's revision is null: ");
        assert_eq!(ended.code, 2, "{body}");
        assert!(ended.err.contains(&unnamed), "{body}: {}", ended.err);
        assert_eq!(revision_in(&evidence), Value::Null, "{body}");
    }
}

#[test]
fn judge_ends_before_its_documents_where_git_fails() {
    let limit = Duration::from_secs(GIT_REVISION_SECONDS);
    let (ended, evidence, _scratch) = judged("printf abc; printf '\\377' >&2", &[], limit);
    assert_eq!(
        (ended.code, ended.out.as_str(), ended.err.as_str()),
        (
            1,
            "",
            "judge-tlc: git rev-parse wrote standard error that is not UTF-8\n"
        )
    );
    assert_eq!(written(&evidence), [false, false]);
    let (ended, evidence, _scratch) = judged("exec sleep 30", &[], Duration::from_secs(1));
    assert_eq!(
        (ended.code, ended.out.as_str(), ended.err.as_str()),
        (
            2,
            "",
            "judge-tlc: git rev-parse did not end within 1 seconds\n"
        )
    );
    assert_eq!(written(&evidence), [false, false]);
    let (ended, evidence, _scratch) = judged("printf abc", &[], Duration::from_secs(1));
    assert_eq!(ended.code, 2, "{}", ended.err);
    assert_eq!(written(&evidence), [true, true]);
}
