//! The cases write `tlc.argv`, `tlc.exit` and `results.json` into a scratch evidence directory, or build
//! the identity record and the registry in memory, and call the run-level rules on them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use super::{Run, exit_rule, header, identity_rules, operands, recorded};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

fn evidence(scratch: &Scratch, files: &[(&str, &[u8])]) -> PathBuf {
    let evidence = scratch.0.join("evidence");
    DirBuilder::new()
        .mode(0o700)
        .create(&evidence)
        .expect("the directory is made");
    for (name, bytes) in files {
        fs::write(evidence.join(name), bytes).expect("the file is written");
    }
    evidence
}

fn exit_of(bytes: &[u8]) -> Result<Integer, String> {
    let scratch = Scratch::new("judge-tlc-exit");
    let evidence = evidence(&scratch, &[("tlc.argv", b"python3\n"), ("tlc.exit", bytes)]);
    let mut digests = BTreeMap::new();
    let read = recorded(&evidence, &mut digests);
    assert_eq!(
        digests.get("tlc.exit"),
        Some(&python::hexdigest(bytes)),
        "{bytes:?}"
    );
    read.map(|(_, exit)| exit)
}

#[test]
fn the_recorded_exit_reads_every_decimal_digit_of_unicode_13() {
    let integer = |negative: bool, digits: &str| {
        Integer::from_digits(negative, digits).expect("the digits spell an integer")
    };
    let rows: [(&str, bool, &str); 5] = [
        ("124\n", false, "124"),
        ("\u{661}\u{662}\u{664}\n", false, "124"),
        ("\u{ff11}\u{ff12}\u{ff14}", false, "124"),
        (" \u{ff10} \n", false, "0"),
        ("-\u{661}", true, "1"),
    ];
    for (spelled, negative, digits) in rows {
        assert_eq!(
            exit_of(spelled.as_bytes()),
            Ok(integer(negative, digits)),
            "{spelled:?}"
        );
    }
    let refused = |spelled: &str| {
        let quoted = crate::text::Text::from(spelled).repr();
        Err(format!("invalid literal for int() with base 10: {quoted}"))
    };
    for spelled in ["x", "\u{661}x", "\u{16ac1}"] {
        assert_eq!(exit_of(spelled.as_bytes()), refused(spelled), "{spelled:?}");
    }
    let Err(Error::Refusal(stopped)) = exit_rule(&integer(false, "124")) else {
        panic!("exit 124 is a refusal");
    };
    assert_eq!(
        (stopped.code(), stopped.completion()),
        (Code::Incomplete, "timeout")
    );
    assert!(exit_rule(&integer(false, "0")).is_ok());
}

const REGISTRY: &str = r#"{"java": {"version": "1.0"}, "jar": {"sha256": "s"}}"#;

fn headed(registry: &str, results: &str, cases: &[&str]) -> Result<Run, String> {
    let scratch = Scratch::new("judge-tlc-header");
    let evidence = evidence(&scratch, &[("results.json", results.as_bytes())]);
    let cases: BTreeSet<String> = cases.iter().map(|name| (*name).to_owned()).collect();
    header(&evidence, &value(registry), "pr", &cases, BTreeMap::new())
        .map_err(|error| error.to_string())
}

fn listed(run: &Run) -> Vec<String> {
    run.results.keys().map(ToString::to_string).collect()
}

#[test]
fn the_results_member_is_classified_before_any_result_is_read() {
    let head = r#""runtime": "java \"1.0\"", "jar_sha256": "s""#;
    let not_object = |kind: &str| format!("a result is a {kind}, not a JSON object");
    let no_loop = |kind: &str| format!("the results are a {kind}, which no loop walks");
    let rows = [
        ("", Ok(0)),
        (r#", "results": """#, Ok(0)),
        (r#", "results": {}"#, Ok(0)),
        (r#", "results": []"#, Ok(0)),
        (r#", "results": "ab""#, Err(not_object("str"))),
        (r#", "results": {"a": 1}"#, Err(not_object("str"))),
        (r#", "results": [1]"#, Err(not_object("int"))),
        (r#", "results": 5"#, Err(no_loop("int"))),
        (r#", "results": null"#, Err(no_loop("NoneType"))),
        (r#", "results": true"#, Err(no_loop("bool"))),
    ];
    for (member, wanted) in rows {
        let results = format!("{{{head}{member}}}");
        let found = headed(REGISTRY, &results, &[]).map(|run| run.results.len());
        assert_eq!(found, wanted, "{results}");
    }
    let other_jar = r#"{"runtime": "\"1.0\"", "jar_sha256": "t", "results": "ab"}"#;
    assert_eq!(
        headed(REGISTRY, other_jar, &[]).err(),
        Some(not_object("str"))
    );
    let other_jar = r#"{"runtime": "\"1.0\"", "jar_sha256": "t", "results": ""}"#;
    assert_eq!(
        headed(REGISTRY, other_jar, &[]).err().as_deref(),
        Some("the runner ran under a jar other than the declared one")
    );
    let once = format!(r#"{{{head}, "results": [{{"case": "a"}}]}}"#);
    let found = headed(REGISTRY, &once, &["a"]).map(|run| listed(&run));
    assert_eq!(found, Ok(vec!["a".to_owned()]));
    let twice = format!(r#"{{{head}, "results": [{{"case": "a"}}, {{"case": "a"}}]}}"#);
    assert_eq!(
        headed(REGISTRY, &twice, &["a"]).err().as_deref(),
        Some("the results for profile pr miss [], add [] or repeat a case")
    );
}

const SURROGATE: &str =
    r#"{"java": {"version": "\ud800", "install": "t"}, "jar": {"sha256": "s", "version": "2.19"}}"#;

/// The lone surrogate distinguishes a decoded code point from the six literal characters `\ud800`.
#[test]
fn the_declared_java_version_is_matched_by_its_code_points() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let record = |reported: &str| {
        value(&format!(
            r#"{{"jar": {{"sha256": "s", "version": "2.19"}}, "java": {{"version": "openjdk \"{reported}\"", "install": {{"sha256": "t"}}}}, "models": {{}}}}"#
        ))
    };
    let judged = |reported: &str| {
        identity_rules(&record(reported), &value(SURROGATE), &top)
            .map(drop)
            .map_err(|error| error.to_string())
    };
    assert_eq!(
        judged(r"\ud800").err().as_deref(),
        Some("the models changed since the identity was taken")
    );
    let literal = judged(r"\\ud800").err().unwrap_or_default();
    assert!(literal.starts_with("java reports "), "{literal}");
    let results = |runtime: &str| format!(r#"{{"runtime": "\"{runtime}\"", "jar_sha256": "s"}}"#);
    let found = headed(SURROGATE, &results(r"\ud800"), &[]).map(|run| run.results.len());
    assert_eq!(found, Ok(0));
    let literal = headed(SURROGATE, &results(r"\\ud800"), &[])
        .err()
        .unwrap_or_default();
    assert!(literal.starts_with("the runner ran under "), "{literal}");
}

#[test]
fn on_the_host_a_jar_spelled_by_the_escapes_of_its_utf_8_bytes_is_another_jar() {
    let scratch = Scratch::new("judge-tlc-jar-spelling");
    let output = evidence(&scratch, &[]).join("tlc");
    let jar = scratch.0.join("tla2tools-\u{e9}.jar");
    fs::write(&jar, b"").expect("the jar is written");
    let argv: Vec<Text> = [
        "bash",
        "scripts/tool.sh",
        "tla-check",
        "--jar",
        &jar.to_string_lossy(),
        "--workers",
        "1",
        "--tier",
        "pr",
        "--output",
        &output.to_string_lossy(),
    ]
    .into_iter()
    .map(Text::from)
    .collect();
    let named = |spelling: &str| {
        value(&format!(
            r#""{}/tla2tools-{spelling}.jar""#,
            scratch.0.display()
        ))
    };
    let output = Text::from(output.to_string_lossy().as_ref());
    let judged = |spelling: &str| {
        operands(&argv, &named(spelling), &output, true).map_err(|error| error.to_string())
    };
    assert_eq!(judged("\u{e9}"), Ok(true));
    assert_eq!(judged(r"\udcc3\udca9"), Ok(false));
}

/// The JDK tree of a record is the one that the registry declares for either architecture, and no third
/// one; a registry that declares none for aarch64 takes the one of x86-64 alone.
#[test]
fn a_record_s_jdk_tree_is_the_one_declared_for_either_architecture() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let both = r#"{"java": {"version": "21", "install": "t", "aarch64": {"install": "u"}}, "jar": {"sha256": "s", "version": "2.19"}}"#;
    let one = both.replace(r#", "aarch64": {"install": "u"}"#, "");
    let judged = |registry: &str, tree: &str| {
        let record = format!(
            r#"{{"jar": {{"sha256": "s", "version": "2.19"}}, "java": {{"version": "openjdk \"21\"", "install": {{"sha256": "{tree}"}}}}, "models": {{}}}}"#
        );
        let judged = identity_rules(&value(&record), &value(registry), &top);
        judged.err().map(|error| error.to_string())
    };
    let models = Some("the models changed since the identity was taken".to_owned());
    let tree = Some("the JDK install tree differs from the declared sha256 t".to_owned());
    let neither = "the JDK install tree is neither of the declared ones: sha256 t for x86_64 and u for aarch64";
    assert_eq!(judged(both, "t"), models);
    assert_eq!(judged(both, "u"), models);
    assert_eq!(judged(both, "v").as_deref(), Some(neither));
    assert_eq!(judged(&one, "t"), models);
    assert_eq!(judged(&one, "u"), tree);
}
