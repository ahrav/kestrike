//! Each expected value is the script's at the commit `admit_recorded.json` names, under Python 3.9.25:
//! an admitted repeat's record, bound set and identity, a refusal's sentence, or the class of a fault,
//! with the scratch directory as `{dir}`. Where the script's sentence holds the interpreter's reason
//! behind `is unreadable: ` or `is not JSON: `, a case holds the sentence up to that point. A row
//! differs from the admitted repeat of its package in the one input it names, and a row of
//! [`ordered`] in two, so its sentence shows which check runs first.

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
    MANIFEST, MAPPINGS, RECORDED, REVISION, Run, SUMMARY, Written, base, campaign, entry, object,
    package, rewrite, row, run_id, stand_in, string, table, text, write_run,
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
fn digest(path: &Path) -> Value {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_symlink() => string("link"),
        Ok(_) => string(&crate::python::hexdigest(
            &std::fs::read(path).expect("the file reads"),
        )),
        Err(_) => Value::Null,
    }
}

fn admitted(case: &Case, name: &str) -> (Result<Repeat, Refusal>, String) {
    let scratch = Scratch::new("recovery-admit");
    let mut document = MANIFEST.clone();
    (case.manifest)(&mut document);
    let mut run = Run::new(case.package);
    (case.build)(&mut run);
    if case.built {
        run.document = Some(document.clone());
    }
    let written = write_run(&scratch.0, campaign(case.package), 1, &run);
    (case.after)(&written);
    let files = object([
        ("receipt", digest(&written.receipt)),
        ("stdout", digest(&written.stdout)),
        ("stderr", digest(&written.stderr)),
    ]);
    let recorded = member(row(name), "files").expect("the row records its files");
    assert_eq!(
        json::line(&files),
        json::line(recorded),
        "{name}: the written files"
    );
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
    for tabled in rows {
        let case = Case {
            name: tabled.name,
            package: tabled.package,
            build: tabled.build,
            after: tabled.after,
            ..case_of(tabled.name)
        };
        let name = format!("table/{}", case.name);
        let (outcome, directory) = admitted(&case, &name);
        assert!(member(row(&name), "refused").is_some(), "{name}");
        agrees(&name, &outcome, &directory);
    }
}

#[test]
fn the_repeat_of_each_package_is_admitted_with_the_recorded_record_set_and_identity() {
    for package in ["CR-1", "PK-1"] {
        let name = format!("admit/admitted {package}");
        let (outcome, directory) = admitted(
            &Case {
                package,
                ..case_of(package)
            },
            &name,
        );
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
        assert_eq!(*repeat.authority(), digest(["measurements", "authority"]));
        assert_eq!(*repeat.coverage(), digest(["measurements", "coverage"]));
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
        ("controller-reset", base("controller-reset")),
        ("persisted", base("persisted")),
        (
            "retained",
            base("retained").replace("{run}", &run_id("CR-1")),
        ),
        ("residual", base("residual")),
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
                    entry(section).insert("summary", string(SUMMARY));
                });
            },
            ..case_of("a summary that is a text")
        },
        Case {
            build: |run| {
                let residual = base("residual");
                run.line(
                    "residual",
                    residual.replace("filling +0 ", "filling +0\x0c"),
                );
            },
            ..case_of("a form feed in a detail")
        },
        Case {
            build: |run| {
                let detail = base("controller-reset");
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
        .chain(further_bindings())
        .chain(ordered())
        .collect();
    let Some(Value::Object(recorded)) = member(&RECORDED, "rows") else {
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
        let name = format!("admit/{}", case.name);
        let (outcome, directory) = admitted(case, &name);
        agrees(&name, &outcome, &directory);
        let faulted = FAULTS.iter().find(|(row, _)| *row == case.name);
        assert_eq!(
            faulted.is_some(),
            member(row(&name), "fault").is_some(),
            "{name}"
        );
        if let Some((_, sentence)) = faulted {
            let refusal = outcome.expect_err(&name);
            let found = refusal.to_string().replace(&directory, "{dir}");
            assert_eq!(found, *sentence, "{name}");
        }
    }
}

#[test]
fn a_receipt_in_utf16_is_refused_where_the_script_admits_it() {
    let (outcome, directory) = admitted(
        &Case {
            after: |written| {
                let receipt = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
                let mut data = vec![0xff, 0xfe];
                data.extend(receipt.encode_utf16().flat_map(u16::to_le_bytes));
                rewrite(&written.receipt, &data);
            },
            ..case_of("a receipt in UTF-16")
        },
        "admit/a receipt in UTF-16",
    );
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
        let (outcome, _) = admitted(&case_of("admitted CR-1"), "admit/admitted CR-1");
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
    let Some(Value::Object(rows)) = member(&RECORDED, "rows") else {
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

fn text_of(value: &Value) -> &Text {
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
        let (path, case) = (text_of(&input[0]), text_of(&input[1]));
        let mut formed = stem(path, &artifact_name(case));
        formed.push_str(".stdout");
        assert_eq!(
            &formed,
            text_of(member(recorded, "value").expect("a value")),
            "{name}"
        );
    }
}

#[test]
fn each_case_id_gives_the_lanes_artifact_name() {
    for (name, recorded) in recorded_rows("artifact_name/") {
        let input = text_of(member(recorded, "input").expect("an input"));
        let value = text_of(member(recorded, "value").expect("a value"));
        assert_eq!(&artifact_name(input), value, "{name}");
    }
}

#[test]
fn each_text_gives_the_scripts_complete_lines() {
    for (name, recorded) in recorded_rows("complete_lines/") {
        let input = text_of(member(recorded, "input").expect("an input"));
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
            text_of(field("stdout")),
            text_of(field("stderr")),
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

/// The byte offset in each `is not JSON: ` error includes any leading byte order mark.
const REASONED: [(&str, &str); 3] = [
    (
        "two byte order marks",
        "x is not JSON: expected a value at byte 3",
    ),
    (
        "bytes that are no UTF-8",
        "x is not JSON: the bytes are not UTF-8 from byte 7",
    ),
    ("no bytes", "x is not JSON: expected a value at byte 0"),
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
        if let Some((_, sentence)) = REASONED.iter().find(|(row, _)| *row == name) {
            let refusal = found.as_ref().expect_err(name);
            assert_eq!(refusal.to_string(), *sentence, "{name}");
        }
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

fn host(section: &mut Object, instance: Value) {
    section.insert("host", object([("instance", instance)]));
}

fn further_bindings() -> Vec<Case> {
    vec![
        Case {
            manifest: |document| {
                witnesses(document).push(string("1.00s\nobserve: controller-reset "));
            },
            built: true,
            ..case_of("a declared witness across the join of the two artifacts")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| section.insert("revision", string(&"e".repeat(40))))
            },
            ..case_of("a receipt of another revision")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| match entry(section).get_mut("start") {
                    Some(Value::Object(start)) => start.insert("role", string("other")),
                    other => panic!("the start event is an object, not {other:?}"),
                });
            },
            ..case_of("a start of another role")
        },
        Case {
            manifest: |document| witnesses(document).push(string("")),
            built: true,
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("", Value::Integer(0_u64.into()));
                });
            },
            after: |written| {
                appended(&written.stdout, b"\xff\xc3\xa9");
                appended(&written.stderr, b"\xed\xa0\x80 \xe2\x82\n");
            },
            ..case_of("an empty declared witness counted as zero over bytes outside UTF-8")
        },
        Case {
            spec: |spec| spec.insert("role", string("absent")),
            ..case_of("a role the profile lacks")
        },
        Case {
            after: |written| unreadable(&written.stderr),
            ..case_of("a raw stderr artifact whose read fails")
        },
        Case {
            build: |run| run.edit = Some(|section| section.insert("host", Value::Null)),
            ..case_of("a null host")
        },
        Case {
            build: |run| run.edit = Some(|section| host(section, string(""))),
            ..case_of("an empty host instance")
        },
        Case {
            build: |run| run.edit = Some(|section| host(section, string("vol-1"))),
            ..case_of("a host instance equal to the volume")
        },
        Case {
            build: |run| run.edit = Some(|section| section.insert("platform", string(""))),
            ..case_of("an empty platform")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let mappings = Value::Array(vec![string("vol-1"), string(MAPPINGS)]);
                    entry(section).insert("mappings", mappings);
                });
            },
            ..case_of("mappings that are a list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let digest = string(&"A".repeat(64));
                    let entry = entry(section);
                    if let Some(Value::Object(mappings)) = entry.get_mut("mappings") {
                        mappings.insert("sha256", digest.clone());
                    }
                    entry.insert("mappings_after", digest);
                });
            },
            ..case_of("a mappings digest off its shape on both sides")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let counts = Value::Array(vec![Value::Integer(1_u64.into())]);
                    entry(section).insert("witness_counts", counts);
                });
            },
            ..case_of("witness counts that are a list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).remove("restoration");
                });
            },
            ..case_of("an entry without a restoration")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    for key in ["toolchain", "dependencies", "build_environment"] {
                        section.remove(key);
                    }
                });
            },
            ..case_of("a section without its build identity")
        },
    ]
}

fn ordered() -> Vec<Case> {
    vec![
        Case {
            build: |run| {
                run.episode = Some("other");
                run.edit = Some(|section| section.insert("host", object([])));
            },
            ..case_of("another episode and no host instance")
        },
        Case {
            build: |run| run.edit = Some(|section| entry(section).insert("start", Value::Null)),
            spec: |spec| {
                spec.remove("case");
            },
            ..case_of("no observer log and a package without a case")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| match entry(section).get_mut("start") {
                    Some(Value::Object(start)) => {
                        start.insert("profile", string("fis-read"));
                        start.insert("ordinal", Value::Integer(3_u64.into()));
                    }
                    other => panic!("the start event is an object, not {other:?}"),
                });
            },
            ..case_of("a start of another profile past the first event")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("mappings_after", string(&"b".repeat(64)));
                    section.insert("host", object([]));
                });
            },
            ..case_of("a changed mappings file and no host instance")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    if let Some(Value::Object(mappings)) = entry(section).get_mut("mappings") {
                        mappings.remove("volume");
                    }
                    section.insert("host", object([]));
                });
            },
            ..case_of("no host instance and no bound volume")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("summary", Value::Array(Vec::new()));
                    counts(section).insert("observe: residual ", Value::Integer(2_u64.into()));
                });
            },
            ..case_of("a summary and a witness count off the raw artifacts")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("observe: residual ", Value::Integer(2_u64.into()));
                });
            },
            spec: |spec| spec.insert("injection", string("power-loss")),
            ..case_of("an unknown injection and a witness count off the raw artifacts")
        },
        Case {
            build: |run| {
                run.line("residual", "filling 0");
                run.line("retained", base("retained").replace("{run}", "other"));
            },
            ..case_of("a line off its shape and a retained line of another episode")
        },
    ]
}

/// `FAULTS` maps each case name to the expected library error message when the script raises an
/// exception other than its refusal.
const FAULTS: [(&str, &str); 23] = [
    (
        "a receipt that is a list",
        "the receipt has no item 'hardware': list",
    ),
    (
        "a receipt without its hardware section",
        "the receipt has no item 'hardware': dict",
    ),
    (
        "a hardware section that is a list",
        "the receipt's hardware section is no object: list",
    ),
    (
        "a section without cases",
        "the receipt's hardware section.cases is missing",
    ),
    (
        "an empty cases list",
        "the receipt's cases has no item 0: list",
    ),
    (
        "a case entry that is a number",
        "the receipt's first case is no object: 5",
    ),
    (
        "a host that is a text",
        "the receipt's host is no object: str",
    ),
    (
        "a platform that is a list",
        "the receipt's platform is no object: list",
    ),
    (
        "observed events that are null",
        "the receipt's case entry holds observed events that are no list: None",
    ),
    ("a lane that raises", "the lane cannot judge the receipt"),
    (
        "a receipt whose read fails",
        "receipt '{dir}/receipt.json' cannot be read: Input/output error",
    ),
    (
        "a raw stdout artifact whose read fails",
        "raw stdout artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stdout' cannot be read: Input/output error",
    ),
    (
        "a raw stderr artifact whose read fails",
        "raw stderr artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stderr' cannot be read: Input/output error",
    ),
    (
        "a package without a profile",
        "the package.profile is missing",
    ),
    (
        "a profile the manifest lacks",
        "the manifest's profiles has no item 'absent': dict",
    ),
    ("a package without a role", "the package.role is missing"),
    (
        "a role the profile lacks",
        "the profile's roles has no item 'absent': dict",
    ),
    ("a package without a case", "the package.case is missing"),
    (
        "a role without cases",
        "the role's cases has no item 0: list",
    ),
    (
        "a case without witnesses",
        "the package's case has no item 'witnesses': dict",
    ),
    (
        "a case without a restoration",
        "the package's case has no item 'restoration': dict",
    ),
    (
        "a declared witness that is a number",
        "a declared witness is no text: 5",
    ),
    (
        "an unknown injection",
        "the package names no known injection: 'power-loss'",
    ),
];

#[test]
fn the_lane_judges_the_one_receipt_under_the_manifest_digest_and_revision_once() {
    let calls = std::cell::RefCell::new(Vec::new());
    let answer = std::cell::Cell::new(vec![Text::from("first"), Text::from("second")]);
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        calls.borrow_mut().push((
            platforms.clone(),
            name.clone(),
            profile.clone(),
            receipts.to_vec(),
            digest.clone(),
            revision.clone(),
        ));
        Ok(answer.take())
    };
    let scratch = Scratch::new("recovery-admit");
    let written = write_run(&scratch.0, campaign("CR-1"), 1, &Run::new("CR-1"));
    let spec = package(&MANIFEST, "CR-1");
    let refusal = admit(
        &lane,
        &MANIFEST,
        &Text::from(DIGEST),
        &spec,
        &Text::from(run_id("CR-1")),
        &Text::from(written.receipt.display().to_string()),
        &Text::from(REVISION),
    )
    .expect_err("the lane's first reason refuses");
    assert_eq!(refusal.to_string(), "uncredited: first");
    let admission = admit(
        &lane,
        &MANIFEST,
        &Text::from(DIGEST),
        &spec,
        &Text::from(run_id("CR-1")),
        &Text::from(written.receipt.display().to_string()),
        &Text::from(REVISION),
    );
    assert!(admission.is_ok(), "{admission:?}");
    assert_eq!(
        calls.borrow().len(),
        2,
        "each admission calls the lane once"
    );
    let data = std::fs::read(&written.receipt).expect("the receipt reads");
    let receipt = json::parse(std::str::from_utf8(&data).expect("UTF-8")).expect("JSON");
    let calls = calls.into_inner();
    let [(platforms, name, profile, receipts, digest, revision), _] = &calls[..] else {
        panic!(
            "the lane is called once by each admission, not {} times",
            calls.len()
        );
    };
    let manifest = |key: &str| member(&MANIFEST, key).expect("the manifest holds it");
    assert_eq!(json::line(platforms), json::line(manifest("platforms")));
    assert_eq!(*name, "cr1-controller-reset");
    let declared = member(manifest("profiles"), "cr1-controller-reset").expect("the profile");
    assert_eq!(json::line(profile), json::line(declared));
    assert_eq!(
        json::line(&Value::Array(receipts.clone())),
        json::line(&Value::Array(vec![receipt]))
    );
    assert_eq!(
        (digest.clone(), revision.clone()),
        (Text::from(DIGEST), Text::from(REVISION))
    );
}
