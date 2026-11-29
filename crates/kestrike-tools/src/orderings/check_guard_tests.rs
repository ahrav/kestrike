use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::{Guard, Reading, guard};
use crate::genmc::package_sources;
use crate::json::{self, Text, Value};
use crate::orderings::check::{GENMC, OBLIGATIONS, RC11, check};
use crate::orderings::sites::EXTERNAL;
use crate::orderings::sources::tests::{
    Plant, committed, package_of, planted_package, reader, root_of, top,
};
use crate::orderings::sources::{check_sites, kernel_sources, references};
use crate::paths::tests::Scratch;
use crate::rust_tokens;

const PACKAGE: &str = "verification/genmc/packages/kernels";
const SLOT: &str = "crates/kestrike/src/storage/slot.rs";
const CASE: &str = "join-earlydetach";

fn parsed(path: &str) -> Value {
    json::parse(&committed(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn checked(scratch: &Scratch, plants: Vec<(&str, Plant)>) -> (Value, u8) {
    check(
        &reader(plants),
        &root_of(scratch),
        &top(),
        EXTERNAL,
        &package_sources,
    )
}

fn scope(report: &Value) -> Vec<String> {
    let Value::Object(report) = report else {
        panic!("the report is an object: {report:?}");
    };
    let Some(Value::Array(refusals)) = report.get("refusals") else {
        panic!("the report lists refusals: {report:?}");
    };
    refusals
        .iter()
        .filter_map(|refusal| match refusal {
            Value::Object(refusal)
                if refusal.get("refusal") == Some(&Value::String(Text::from("scope file"))) =>
            {
                match refusal.get("message") {
                    Some(Value::String(message)) => Some(message.to_string()),
                    _ => panic!("a refusal holds a message: {refusal:?}"),
                }
            }
            _ => None,
        })
        .collect()
}

fn guarded(messages: &[String]) -> Vec<&String> {
    messages
        .iter()
        .filter(|message| {
            message.contains("the tokens")
                || message.contains("token ")
                || message.starts_with("the GenMC case '")
        })
        .collect()
}

fn token_sites(text: &str) -> Vec<(String, usize)> {
    let tokens = rust_tokens::read(text).expect("the text reads");
    let reading = Reading::of(text, &tokens);
    reading
        .sites()
        .into_iter()
        .map(|(message, index)| (message.to_owned(), reading.invocations[index].line))
        .collect()
}

fn declared_with(file: Option<Value>) -> Plant {
    let mut declared = parsed(GENMC);
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = object.get_mut("cases") else {
        panic!("the declaration holds cases");
    };
    let Some(Value::Object(case)) = cases.get_mut(CASE) else {
        panic!("the declaration holds {CASE}");
    };
    case.remove("file");
    if let Some(file) = file {
        case.insert("file", file);
    }
    Plant::Text(json::dump(&declared))
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    std::io::Write::write_all(&mut file, text.as_bytes()).expect("the file is written");
}

fn up() -> String {
    "../".repeat(Path::new(PACKAGE).join("src").iter().count())
}

#[test]
fn the_live_package_agrees_over_each_of_its_sources() {
    let root = top();
    let read = references(&parsed(GENMC), &parsed(RC11), &parsed(OBLIGATIONS), &root)
        .expect("the references read");
    let package = root.join(PACKAGE);
    let listed = kernel_sources(&package, &root).expect("the package reads");
    assert_eq!(read.sources, listed);
    assert_eq!(read.sources.len(), 12, "{:?}", read.sources.keys());
    for (key, text) in &read.sources {
        let bytes = fs::read(package.join(key)).expect("the source reads");
        assert_eq!(text.as_bytes(), bytes.as_slice(), "{key}");
        assert!(rust_tokens::read(text).is_ok(), "{key}");
    }
    assert!(!read.unproven.is_empty());
    assert_eq!(
        guard(&package, &read.sources, read.kernels(), &read.unproven),
        Guard::default()
    );
}

#[test]
fn an_empty_map_of_sources_gives_no_sentence() {
    let cases = vec![(
        Text::from(CASE),
        Some(Value::String(Text::from("src/k.rs"))),
    )];
    let empty = BTreeMap::new();
    assert_eq!(
        guard(Path::new("kernels"), &empty, &empty, &cases),
        Guard::default()
    );
    let one = BTreeMap::from([("src/other.rs".to_owned(), String::new())]);
    let found = guard(Path::new("kernels"), &one, &one, &cases);
    assert_eq!(
        found.checks,
        [format!(
            "the GenMC case '{CASE}' names the kernel file 'src/k.rs', which is no source the token comparison reads"
        )]
    );
}

#[test]
fn each_agreement_shape_reads_the_same_sites_and_passes() {
    let shapes = [
        (
            "a message on two lines",
            "check!(a, c\"m\");\ncheck!(b, c\"m\");\n",
            2,
        ),
        (
            "two checks on one line",
            "check!(a, c\"m\"); check!(b, c\"n\");\n",
            2,
        ),
        ("square brackets", "check![a, c\"m\"];\n", 1),
        ("braces", "check!{a, c\"m\"}\n", 1),
        ("a trailing comma", "check!(a, c\"m\",);\n", 1),
        ("a raw name", "r#check!(a, c\"m\");\n", 1),
        (
            "a lone carriage return behind a line comment",
            "// note\rcheck!(a, c\"m\");\n",
            0,
        ),
        ("a negated condition", "if !(a) { check!(b, c\"m\"); }\n", 1),
    ];
    for (label, text, count) in shapes {
        let sites = token_sites(text);
        assert_eq!(sites, check_sites(text), "{label}");
        assert_eq!(sites.len(), count, "{label}");
        let scratch = planted_package(&[], Some(text));
        let (report, code) = checked(&scratch, vec![]);
        assert_eq!(code, 0, "{label}: {report:?}");
        assert!(guarded(&scope(&report)).is_empty(), "{label}: {report:?}");
    }
}

#[test]
fn a_path_attribute_behind_a_mark_is_refused_where_the_unmarked_one_draws_the_files_refusal() {
    let target = format!("{}{SLOT}", up());
    let lacks = format!("{SLOT} is a production file the kernel package includes and files lacks");
    let sentence = format!(
        "kernels/src/.rs:1: the tokens read 1 and the include scan reads 0 path attributes with the text {} on this line",
        Text::from(target.as_str()).repr()
    );
    for (label, head) in [
        ("behind the #", "#\u{200e}["),
        ("inside the bracket", "#[\u{200e}"),
    ] {
        let scratch = planted_package(&[], Some(""));
        write(
            &package_of(&scratch).join("src/.rs"),
            &format!("{head}path = \"{target}\"]\nmod s;\n"),
        );
        let (report, code) = checked(&scratch, vec![]);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(guarded(&scope(&report)), [&sentence], "{label}");
        assert!(!scope(&report).contains(&lacks), "{label}: {report:?}");
    }
    let scratch = planted_package(&[], Some(""));
    write(
        &package_of(&scratch).join("src/.rs"),
        &format!("#[path = \"{target}\"]\nmod s;\n"),
    );
    let (report, code) = checked(&scratch, vec![]);
    assert_eq!(code, 1, "{report:?}");
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
    assert!(scope(&report).contains(&lacks), "{report:?}");
}

#[test]
fn a_lone_carriage_return_ahead_of_a_path_attribute_is_refused() {
    let planted = |ends: &str| {
        let scratch = planted_package(
            &[],
            Some(&format!(
                "mod a {{}}{ends}#[path = \"spare.rs\"]\nmod m0;\n"
            )),
        );
        write(&package_of(&scratch).join("src/spare.rs"), "");
        checked(&scratch, vec![])
    };
    let (report, code) = planted("\r");
    assert_eq!(code, 1, "{report:?}");
    let sentence = |line: usize, tokens: usize, scan: usize| {
        format!(
            "kernels/src/planted.rs:{line}: the tokens read {tokens} and the include scan reads {scan} path attributes with the text 'spare.rs' on this line"
        )
    };
    assert_eq!(
        guarded(&scope(&report)),
        [&sentence(1, 1, 0), &sentence(2, 0, 1)]
    );
    let (report, code) = planted("\r\n");
    assert_eq!(code, 0, "{report:?}");
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
}

#[test]
fn a_path_attribute_inside_a_block_comment_draws_the_guard_beside_the_include_refusal() {
    let planted = |comment: &str| {
        let scratch = planted_package(&[], Some(comment));
        write(&package_of(&scratch).join("src/spare.rs"), "");
        checked(&scratch, vec![])
    };
    let (report, code) = planted("/*\n#[path = \"spare.rs\"]\n*/\n");
    assert_eq!(code, 1, "{report:?}");
    let found = scope(&report);
    assert!(
        found.contains(&"kernels/src/planted.rs:2: the include scanner reads a path attribute outside live code".to_owned()),
        "{report:?}"
    );
    assert_eq!(
        guarded(&found),
        [
            "kernels/src/planted.rs:2: the tokens read 0 and the include scan reads 1 path attributes with the text 'spare.rs' on this line"
        ]
    );
    let (report, code) = planted("/*\n*/\n");
    assert_eq!(code, 0, "{report:?}");
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
}

#[test]
fn a_case_whose_file_no_compared_source_is_is_refused() {
    let text = |file: &str| Some(Value::String(Text::from(file)));
    let rows = [
        (
            "a parent component",
            text("../k.rs"),
            "the kernel file '../k.rs'",
        ),
        ("no .rs suffix", text("src/k"), "the kernel file 'src/k'"),
        (
            "a target component",
            text("target/src/join_kernel.rs"),
            "the kernel file 'target/src/join_kernel.rs'",
        ),
        (
            "another spelling",
            text("./src/join_kernel.rs"),
            "the kernel file './src/join_kernel.rs'",
        ),
        ("no file member", None, "no kernel file"),
        (
            "a number",
            Some(Value::Integer(3_u64.into())),
            "the kernel file 3",
        ),
    ];
    for (label, file, named) in rows {
        let scratch = planted_package(&[], Some(""));
        let package = package_of(&scratch);
        write(&package.join("target/src/join_kernel.rs"), "");
        let (report, code) = checked(&scratch, vec![(GENMC, declared_with(file))]);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(
            guarded(&scope(&report)),
            [&format!(
                "the GenMC case '{CASE}' names {named}, which is no source the token comparison reads"
            )],
            "{label}"
        );
    }
    let scratch = planted_package(&[], Some(""));
    let (report, code) = checked(
        &scratch,
        vec![(GENMC, declared_with(text("src/join_kernel.rs")))],
    );
    assert_eq!(code, 0, "{report:?}");
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
}

#[test]
fn a_second_source_with_the_file_name_of_a_case_is_refused() {
    let planted = |name: &str| {
        let scratch = planted_package(&[], Some(""));
        write(&package_of(&scratch).join(name), "");
        checked(&scratch, vec![])
    };
    let (report, code) = planted("extra/join_kernel.rs");
    assert_eq!(code, 1, "{report:?}");
    let Value::Object(declared) = parsed(GENMC) else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = declared.get("cases") else {
        panic!("the declaration holds cases");
    };
    let named = Value::String(Text::from("src/join_kernel.rs"));
    let cases: Vec<String> = cases
        .iter()
        .filter(|(_, case)| matches!(case, Value::Object(case) if case.get("file") == Some(&named)))
        .map(|(name, _)| name.to_string())
        .collect();
    assert_eq!(cases.len(), 4, "{cases:?}");
    let expected: Vec<String> = cases
        .iter()
        .map(|name| {
            format!(
                "the GenMC case '{name}' names the kernel file 'src/join_kernel.rs', and the compared source 'extra/join_kernel.rs' has the same file name, by which the judge credits a failure"
            )
        })
        .collect();
    let found = scope(&report);
    assert_eq!(guarded(&found), expected.iter().collect::<Vec<_>>());
    let (report, code) = planted("extra/join_other.rs");
    assert_eq!(code, 0, "{report:?}");
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
}
