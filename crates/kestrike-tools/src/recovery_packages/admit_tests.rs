//! Each expected value is the script's at the commit `admit_recorded.json` names, under Python 3.9.25:
//! an admitted repeat's record, bound set and identity, a refusal's sentence, or the class of a fault,
//! with the scratch directory as `{dir}`. Where the script's sentence holds the interpreter's reason
//! behind `is unreadable: ` or `is not JSON: `, a case holds the sentence up to that point. Each row
//! differs from the admitted repeat of its package in the one input it names.

use std::path::Path;

use super::{Repeat, admit, complete_lines, lines, parse, stem};
use crate::hardware_lane::artifact_name;
use crate::hit_gate::statistics::GRANTS;
use crate::hit_gate::test_support::DIGEST;
use crate::hit_gate::{Kind, Lane, Refusal};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::recovery_packages::Injection;
use crate::recovery_packages::repeat_support::{
    MANIFEST, REVISION, Run, Written, campaign, entry, object, package, rewrite, row, run_id,
    stand_in, string, table, text, write_run,
};
use crate::text::Text;

/// The texts behind which the script's sentence holds the interpreter's reason.
const REASONS: [&str; 2] = ["is unreadable: ", "is not JSON: "];

fn credits(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Ok(Vec::new())
}

fn raises(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Err(Text::from("the lane cannot judge the receipt"))
}

/// One repeat the builder writes, changed in the one input the row names: the run, the files behind
/// the write, the manifest (also handed to the builder where `built` holds), the package, the lane, or
/// the receipt's path as given.
struct Case {
    name: &'static str,
    package: &'static str,
    build: fn(&mut Run),
    after: fn(&Written),
    manifest: fn(&mut Value),
    built: bool,
    spec: fn(&mut Object),
    lane: &'static Lane<'static>,
    path: fn(&Path) -> String,
}

fn receipt_path(directory: &Path) -> String {
    format!("{}/receipt.json", directory.display())
}

fn case_of(name: &'static str) -> Case {
    Case {
        name,
        package: "CR-1",
        build: |_| {},
        after: |_| {},
        manifest: |_| {},
        built: false,
        spec: |_| {},
        lane: &stand_in,
        path: receipt_path,
    }
}

/// The admission of the repeat `case` writes, and the scratch directory's path as text.
fn admitted(case: &Case) -> (Result<Repeat, Refusal>, String) {
    let scratch = Scratch::new("recovery-admit");
    let mut document = MANIFEST.clone();
    (case.manifest)(&mut document);
    let mut run = Run::new(case.package);
    (case.build)(&mut run);
    if case.built {
        run.document = Some(document.clone());
    }
    let written = write_run(&scratch.0, campaign(case.package), &run);
    (case.after)(&written);
    let mut spec = package(&document, case.package);
    (case.spec)(&mut spec);
    let path = Text::from((case.path)(&scratch.0));
    let outcome = admit(
        case.lane,
        &document,
        &Text::from(DIGEST),
        &spec,
        &Text::from(run_id(case.package)),
        &path,
        &Text::from(REVISION),
    );
    (outcome, scratch.0.display().to_string())
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

fn written(value: &Value, directory: &str) -> String {
    json::line(value).replace(directory, "{dir}")
}

fn agrees(name: &str, outcome: &Result<Repeat, Refusal>, directory: &str) {
    let recorded = row(name);
    match (
        outcome,
        member(recorded, "admitted"),
        member(recorded, "refused"),
    ) {
        (Ok(repeat), Some(expected), _) => {
            let record = Value::Object(repeat.record().clone());
            let field =
                |key| json::line(member(expected, key).expect("an admission holds its key"));
            assert_eq!(written(&record, directory), field("record"), "{name}");
            let bound: Vec<Value> = repeat.bound().iter().cloned().map(Value::String).collect();
            assert_eq!(json::line(&Value::Array(bound)), field("bound"), "{name}");
            let identity = Value::Object(repeat.identity().clone());
            assert_eq!(json::line(&identity), field("identity"), "{name}");
        }
        (Err(refusal), _, Some(expected)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            let sentence = refusal.to_string().replace(directory, "{dir}");
            let expected = text(expected);
            match REASONS.iter().find_map(|reason| {
                expected
                    .find(reason)
                    .map(|at| &expected[..at + reason.len()])
            }) {
                Some(head) => {
                    assert!(sentence.starts_with(head), "{name}: {sentence}");
                    assert!(sentence.len() > head.len(), "{name}: {sentence}");
                }
                None => assert_eq!(sentence, expected, "{name}"),
            }
        }
        (Err(refusal), None, None) => {
            assert!(member(recorded, "fault").is_some(), "{name}: {recorded:?}");
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (outcome, ..) => panic!("{name}: {outcome:?} against the recorded {recorded:?}"),
    }
}

#[test]
fn each_row_of_the_table_is_refused_with_its_recorded_sentence() {
    let rows = table();
    assert_eq!(rows.len(), 40);
    let Some(Value::Object(recorded)) =
        member(&crate::recovery_packages::repeat_support::RECORDED, "rows")
    else {
        panic!("the recorded document holds its rows");
    };
    let names: Vec<String> = rows
        .iter()
        .map(|row| format!("table/{}", row.name))
        .collect();
    let tabled: Vec<String> = recorded
        .iter()
        .filter_map(|(name, _)| name.to_str().filter(|name| name.starts_with("table/")))
        .map(str::to_owned)
        .collect();
    assert_eq!(names, tabled);
    for row in rows {
        let case = Case {
            name: row.name,
            package: row.package,
            build: row.build,
            after: row.after,
            ..case_of(row.name)
        };
        let (outcome, directory) = admitted(&case);
        let name = format!("table/{}", case.name);
        assert!(
            member(super::super::repeat_support::row(&name), "refused").is_some(),
            "{name}"
        );
        agrees(&name, &outcome, &directory);
    }
}

#[test]
fn the_repeat_of_each_package_is_admitted_with_the_recorded_record_set_and_identity() {
    for package in ["CR-1", "PK-1"] {
        let (outcome, directory) = admitted(&Case {
            package,
            ..case_of(package)
        });
        let name = format!("admit/admitted {package}");
        agrees(&name, &outcome, &directory);
        let repeat = outcome.expect("the repeat is admitted");
        let record = Value::Object(repeat.record().clone());
        let digest = |path: [&str; 2]| {
            let found = member(
                member(&record, path[0]).expect("the record holds it"),
                path[1],
            );
            Text::from(text(found.expect("the record holds the digest")))
        };
        assert_eq!(*repeat.receipt_digest(), digest(["receipt", "sha256"]));
        assert_eq!(*repeat.stderr_digest(), digest(["artifacts", "stderr"]));
        assert_eq!(*repeat.authority(), "restart");
        assert_eq!(*repeat.coverage(), "fenced");
    }
}

fn witnesses(document: &mut Value) -> &mut Vec<Value> {
    let found = manifest_case(document).get_mut("witnesses");
    let Some(Value::Array(witnesses)) = found else {
        panic!("the case declares its witnesses");
    };
    witnesses
}

fn manifest_case(document: &mut Value) -> &mut Object {
    let spec = package(document, "CR-1");
    let field = |key: &str| text(spec.get(key).expect("the package names it")).to_owned();
    let mut value = document;
    for key in [
        "profiles",
        &field("profile"),
        "roles",
        &field("role"),
        "cases",
    ] {
        let Value::Object(object) = value else {
            panic!("{key} is read from an object");
        };
        value = object.get_mut(key).expect("the manifest holds the key");
    }
    match value {
        Value::Array(cases) => match &mut cases[0] {
            Value::Object(case) => case,
            other => panic!("a case is an object, not {other:?}"),
        },
        other => panic!("cases are a list, not {other:?}"),
    }
}

fn counts(section: &mut Object) -> &mut Object {
    match entry(section).get_mut("witness_counts") {
        Some(Value::Object(counts)) => counts,
        other => panic!("the witness counts are an object, not {other:?}"),
    }
}

fn appended(path: &Path, bytes: &[u8]) {
    let mut data = std::fs::read(path).expect("the artifact reads");
    data.extend_from_slice(bytes);
    rewrite(path, &data);
}

fn unreadable(path: &Path) {
    std::fs::remove_file(path).expect("the file is removed");
    std::os::unix::fs::symlink("/proc/self/mem", path).expect("the link is made");
}

fn doubled(directory: &Path) -> String {
    format!("{}//./receipt.json", directory.display())
}

fn crlf_stderr(run: &mut Run) {
    let printed = [
        (
            "controller-reset",
            super::super::repeat_support::base("controller-reset"),
        ),
        ("persisted", super::super::repeat_support::base("persisted")),
        (
            "retained",
            super::super::repeat_support::base("retained").replace("{run}", &run_id("CR-1")),
        ),
        ("residual", super::super::repeat_support::base("residual")),
    ];
    run.raw = Some(
        printed
            .iter()
            .map(|(name, detail)| format!("observe: {name} {detail}\r\n"))
            .collect(),
    );
}

fn further() -> Vec<Case> {
    vec![
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("observe: residual ", Value::Bool(true));
                });
            },
            ..case_of("a witness count of true")
        },
        Case {
            manifest: |document| witnesses(document).push(string("")),
            built: true,
            ..case_of("an empty declared witness")
        },
        Case {
            manifest: |document| witnesses(document).push(string("")),
            built: true,
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("", Value::Integer(0_u64.into()));
                });
            },
            ..case_of("an empty declared witness counted as zero")
        },
        Case {
            build: crlf_stderr,
            ..case_of("CR LF line ends")
        },
        Case {
            after: |written| {
                appended(&written.stdout, b"\xff");
                appended(&written.stderr, b"noise \xed\xa0\x80 \xe2\x82\n");
            },
            ..case_of("bytes outside UTF-8 in both artifacts")
        },
        Case {
            after: |written| {
                let data = std::fs::read(&written.receipt).expect("the receipt reads");
                rewrite(
                    &written.receipt,
                    &[b"\xef\xbb\xbf".as_slice(), &data].concat(),
                );
            },
            ..case_of("a receipt with a byte order mark")
        },
        Case {
            path: doubled,
            ..case_of("a receipt path with a doubled slash and a dot")
        },
        Case {
            path: doubled,
            after: |written| std::fs::remove_file(&written.stdout).expect("stdout is removed"),
            ..case_of("the absent artifacts of a doubled-slash path")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("summary", string(super::super::repeat_support::SUMMARY));
                });
            },
            ..case_of("a summary that is a text")
        },
        Case {
            build: |run| {
                let residual = super::super::repeat_support::base("residual");
                run.line(
                    "residual",
                    residual.replace("filling +0 ", "filling +0\x0c"),
                );
            },
            ..case_of("a form feed in a detail")
        },
        Case {
            build: |run| {
                let detail = super::super::repeat_support::base("controller-reset");
                run.stdout_extra = format!("observe: controller-reset {detail}\n");
            },
            ..case_of("a stdout line of the injection's name")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let Some(Value::Array(events)) = entry(section).get_mut("observed") else {
                        panic!("the observed events are a list");
                    };
                    let last = events.last().cloned().expect("an event is observed");
                    events.push(last);
                });
            },
            ..case_of("two receipt events of one name")
        },
    ]
}

fn faults() -> Vec<Case> {
    vec![
        Case {
            after: |written| {
                std::fs::remove_file(&written.receipt).expect("the receipt is removed")
            },
            ..case_of("an absent receipt")
        },
        Case {
            after: |written| rewrite(&written.receipt, b"{"),
            ..case_of("a receipt that is no JSON")
        },
        Case {
            lane: &credits,
            after: |written| rewrite(&written.receipt, b"[]"),
            ..case_of("a receipt that is a list")
        },
        Case {
            lane: &credits,
            after: |written| rewrite(&written.receipt, b"{\"envelope\": {}}"),
            ..case_of("a receipt without its hardware section")
        },
        Case {
            lane: &credits,
            after: |written| rewrite(&written.receipt, b"{\"hardware\": []}"),
            ..case_of("a hardware section that is a list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    section.remove("cases");
                });
            },
            ..case_of("a section without cases")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| section.insert("cases", Value::Array(Vec::new())))
            },
            ..case_of("an empty cases list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    section.insert("cases", Value::Array(vec![Value::Integer(5_u64.into())]));
                });
            },
            ..case_of("a case entry that is a number")
        },
        Case {
            build: |run| run.edit = Some(|section| section.insert("host", string("i-1"))),
            ..case_of("a host that is a text")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    section.insert("platform", Value::Array(vec![string("x86_64-nitro-ebs")]));
                });
            },
            ..case_of("a platform that is a list")
        },
        Case {
            build: |run| run.edit = Some(|section| entry(section).insert("observed", Value::Null)),
            ..case_of("observed events that are null")
        },
        Case {
            lane: &raises,
            ..case_of("a lane that raises")
        },
        Case {
            after: |written| unreadable(&written.receipt),
            ..case_of("a receipt whose read fails")
        },
        Case {
            after: |written| unreadable(&written.stdout),
            ..case_of("a raw stdout artifact whose read fails")
        },
        Case {
            spec: |spec| {
                spec.remove("profile");
            },
            ..case_of("a package without a profile")
        },
        Case {
            spec: |spec| spec.insert("profile", string("absent")),
            ..case_of("a profile the manifest lacks")
        },
        Case {
            spec: |spec| {
                spec.remove("role");
            },
            ..case_of("a package without a role")
        },
        Case {
            spec: |spec| {
                spec.remove("case");
            },
            ..case_of("a package without a case")
        },
    ]
}

fn manifest_faults() -> Vec<Case> {
    vec![
        Case {
            manifest: |document| {
                let spec = package(document, "CR-1");
                let role = text(spec.get("role").expect("the package names its role")).to_owned();
                let mut value = &mut *document;
                for key in [
                    "profiles",
                    text(spec.get("profile").expect("a profile")),
                    "roles",
                    &role,
                ] {
                    let Value::Object(object) = value else {
                        panic!("{key} is read from an object");
                    };
                    value = object.get_mut(key).expect("the manifest holds the key");
                }
                let Value::Object(role) = value else {
                    panic!("the role is an object");
                };
                role.insert("cases", Value::Array(Vec::new()));
            },
            ..case_of("a role without cases")
        },
        Case {
            manifest: |document| {
                manifest_case(document).remove("witnesses");
            },
            ..case_of("a case without witnesses")
        },
        Case {
            manifest: |document| {
                manifest_case(document).remove("restoration");
            },
            ..case_of("a case without a restoration")
        },
        Case {
            manifest: |document| witnesses(document).push(Value::Integer(5_u64.into())),
            ..case_of("a declared witness that is a number")
        },
        Case {
            spec: |spec| spec.insert("injection", string("power-loss")),
            ..case_of("an unknown injection")
        },
    ]
}

/// Each further row of the recorded document under `admit/` gives the script's outcome: the
/// admissions, the refusals the self-test leaves unfired, and each fault, whose recorded value is the
/// class of the script's exception.
#[test]
fn each_further_row_gives_the_scripts_outcome() {
    let cases: Vec<Case> = further()
        .into_iter()
        .chain(faults())
        .chain(manifest_faults())
        .collect();
    let Some(Value::Object(recorded)) = member(&super::super::repeat_support::RECORDED, "rows")
    else {
        panic!("the recorded document holds its rows");
    };
    let mut expected: Vec<String> = recorded
        .iter()
        .filter_map(|(name, _)| name.to_str()?.strip_prefix("admit/").map(str::to_owned))
        .filter(|name| !name.starts_with("admitted ") && name != "a receipt in UTF-16")
        .collect();
    let mut named: Vec<String> = cases.iter().map(|case| case.name.to_owned()).collect();
    expected.sort();
    named.sort();
    assert_eq!(named, expected);
    for case in &cases {
        let (outcome, directory) = admitted(case);
        agrees(&format!("admit/{}", case.name), &outcome, &directory);
    }
}

#[test]
fn a_receipt_in_utf16_is_refused_where_the_script_admits_it() {
    let (outcome, directory) = admitted(&Case {
        after: |written| {
            let receipt = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
            let mut data = vec![0xff, 0xfe];
            data.extend(receipt.encode_utf16().flat_map(u16::to_le_bytes));
            rewrite(&written.receipt, &data);
        },
        ..case_of("a receipt in UTF-16")
    });
    assert!(member(row("admit/a receipt in UTF-16"), "admitted").is_some());
    let refusal = outcome.expect_err("the library reads UTF-8 alone");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.to_string().replace(&directory, "{dir}"),
        "receipt {dir}/receipt.json is not JSON: the bytes are not UTF-8 from byte 0"
    );
}

/// The decoded standard output, the decoded standard error and their joined text are the admission's
/// three reservations through `room`, in that order: a refusal of each in turn is a fault that names
/// it, and three grants admit the repeat.
#[test]
fn a_refused_reservation_is_a_fault_that_names_its_text() {
    let refused = [
        "the decoded raw stdout artifact do not fit in memory",
        "the decoded raw stderr artifact do not fit in memory",
        "the joined raw artifacts do not fit in memory",
    ];
    for grants in 0..=3 {
        GRANTS.with(|cell| cell.set(Some(grants)));
        let (outcome, _) = admitted(&case_of("admitted CR-1"));
        GRANTS.with(|cell| cell.set(None));
        match refused.get(grants) {
            Some(sentence) => {
                let refusal = outcome.expect_err("the refused reservation ends the admission");
                assert_eq!(refusal.kind(), Kind::Fault, "{grants}");
                assert_eq!(refusal.to_string(), *sentence);
            }
            None => assert!(outcome.is_ok(), "{outcome:?}"),
        }
    }
}

fn recorded_rows(prefix: &str) -> Vec<(&'static str, &'static Value)> {
    let Some(Value::Object(rows)) = member(&super::super::repeat_support::RECORDED, "rows") else {
        panic!("the recorded document holds its rows");
    };
    let rows: Vec<_> = rows
        .iter()
        .filter_map(|(name, value)| {
            name.to_str()?
                .strip_prefix(prefix)
                .map(|name| (name, value))
        })
        .collect();
    assert!(!rows.is_empty(), "{prefix}");
    rows
}

fn decoded(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

#[test]
fn each_artifact_path_is_the_one_the_script_forms() {
    for (name, recorded) in recorded_rows("stem/") {
        let Some(Value::Array(input)) = member(recorded, "input") else {
            panic!("{name} holds its path and case");
        };
        let (path, case) = (decoded(&input[0]), decoded(&input[1]));
        let mut formed = stem(path, &artifact_name(case));
        formed.push_str(".stdout");
        assert_eq!(
            &formed,
            decoded(member(recorded, "value").expect("a value")),
            "{name}"
        );
    }
}

#[test]
fn each_case_id_gives_the_lanes_artifact_name() {
    for (name, recorded) in recorded_rows("artifact_name/") {
        let input = decoded(member(recorded, "input").expect("an input"));
        let value = decoded(member(recorded, "value").expect("a value"));
        assert_eq!(&artifact_name(input), value, "{name}");
    }
}

#[test]
fn each_text_gives_the_scripts_complete_lines() {
    for (name, recorded) in recorded_rows("complete_lines/") {
        let input = decoded(member(recorded, "input").expect("an input"));
        let found: Vec<Value> = complete_lines(input)
            .into_iter()
            .map(Value::String)
            .collect();
        let expected = member(recorded, "value").expect("a value");
        assert_eq!(
            json::line(&Value::Array(found)),
            json::line(expected),
            "{name}"
        );
    }
}

/// The outcome of a row whose value the script returned: the value written as `json.dumps` writes it,
/// or the sentence of the refusal, or `fault` for a fault.
fn outcome_of(name: &str, recorded: &Value, found: Result<Value, Refusal>) {
    match (
        found,
        member(recorded, "value"),
        member(recorded, "refused"),
    ) {
        (Ok(value), Some(expected), _) => {
            assert_eq!(json::line(&value), json::line(expected), "{name}")
        }
        (Err(refusal), _, Some(expected)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            let (sentence, expected) = (refusal.to_string(), text(expected));
            match expected.find("is not JSON: ") {
                Some(at) => {
                    let head = &expected[..at + "is not JSON: ".len()];
                    assert!(
                        sentence.starts_with(head) && sentence.len() > head.len(),
                        "{name}: {sentence}"
                    );
                }
                None => assert_eq!(sentence, expected, "{name}"),
            }
        }
        (Err(refusal), None, None) => {
            assert!(member(recorded, "fault").is_some(), "{name}");
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (found, ..) => panic!("{name}: {found:?} against the recorded {recorded:?}"),
    }
}

#[test]
fn each_row_of_lines_gives_the_scripts_lines_or_refusal() {
    for (name, recorded) in recorded_rows("lines/") {
        let input = member(recorded, "input").expect("an input");
        let field = |key| member(input, key).expect("the input holds its key");
        let Value::Object(entry) = field("entry") else {
            panic!("{name}: the entry is an object");
        };
        let injection = match text(field("label")) {
            "controller-reset" => Injection::ControllerDisable,
            _ => Injection::Sigkill,
        };
        let found = lines(
            entry,
            decoded(field("stdout")),
            decoded(field("stderr")),
            injection,
        )
        .map(|found| {
            let pair = |line: &super::Line| {
                Value::Array(vec![
                    Value::String(line.detail.clone()),
                    Value::Integer(line.position.into()),
                ])
            };
            object([
                ("retained", pair(&found.retained)),
                ("residual", pair(&found.residual)),
                ("persisted", pair(&found.persisted)),
                (injection.label(), pair(&found.injection)),
            ])
        });
        outcome_of(name, recorded, found);
    }
}

/// The library reads UTF-8 alone: where the script decodes UTF-16, UTF-32 or the UTF-8 bytes of a lone
/// surrogate, the library refuses at the first byte its UTF-8 check stops at.
const READ_AS_UTF8: [(&str, &str); 3] = [
    (
        "UTF-16",
        "x is not JSON: the bytes are not UTF-8 from byte 0",
    ),
    (
        "UTF-32",
        "x is not JSON: the bytes are not UTF-8 from byte 0",
    ),
    (
        "a surrogate in UTF-8",
        "x is not JSON: the bytes are not UTF-8 from byte 1",
    ),
];

#[test]
fn each_row_of_parse_gives_the_scripts_value_or_refusal() {
    for (name, recorded) in recorded_rows("parse/") {
        let hex = text(member(recorded, "input").expect("an input"));
        let data: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("two hex digits"))
            .collect();
        let found = parse(&data, &Text::from("x"));
        match READ_AS_UTF8.iter().find(|(row, _)| *row == name) {
            Some((_, sentence)) => {
                assert!(member(recorded, "value").is_some(), "{name}");
                assert_eq!(found.expect_err(name).to_string(), *sentence, "{name}");
            }
            None => outcome_of(
                name,
                recorded,
                found.map(|value| string(&json::line(&value))),
            ),
        }
    }
}
