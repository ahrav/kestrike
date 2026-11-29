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

const AT: &str = "kernels/src/planted.rs";

type Attributes = Vec<(usize, Option<String>)>;

fn planted_check(text: &str) -> (Value, u8) {
    checked(&planted_package(&[], Some(text)), vec![])
}

fn counted(line: usize, by_pattern: usize, by_tokens: usize, message: &str) -> String {
    format!(
        "{AT}:{line}: the pattern scan reads {by_pattern} and the tokens read {by_tokens} check! sites of the message '{message}' on this line"
    )
}

fn pattern_credits(line: usize, message: &str, why: &str) -> String {
    format!(
        "{AT}:{line}: the pattern scan credits the check! message '{message}' at this line and the tokens do not: {why}"
    )
}

fn tokens_credit(line: usize, message: &str, why: &str) -> String {
    format!(
        "{AT}:{line}: the tokens credit the check! message '{message}' at this line and the pattern scan does not: {why}"
    )
}

fn attributes(key: &str, line: usize, by_scan: usize, by_tokens: usize, path: &str) -> String {
    format!(
        "kernels/{key}:{line}: the tokens read {by_tokens} and the include scan reads {by_scan} path attributes with the text {} on this line",
        Text::from(path).repr()
    )
}

fn declared(change: impl FnOnce(&mut json::Object)) -> Plant {
    let mut declared = parsed(GENMC);
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    change(object);
    Plant::Text(json::dump(&declared))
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
    let (report, code) = check(&reader(vec![]), &root, &root, EXTERNAL, &package_sources);
    assert_eq!(code, 0, "{report:?}");
    assert!(scope(&report).is_empty(), "{report:?}");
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
    let empty_package = "verification/genmc/packages/empty";
    let at_empty = || {
        declared(|object| {
            object.insert("package", Value::String(Text::from(empty_package)));
        })
    };
    let scratch = planted_package(&[], Some(""));
    fs::create_dir(root_of(&scratch).join(empty_package)).expect("the directory is made");
    let (report, _) = checked(&scratch, vec![(GENMC, at_empty())]);
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
    write(&root_of(&scratch).join(empty_package).join("src/x.rs"), "");
    let (report, _) = checked(&scratch, vec![(GENMC, at_empty())]);
    let found = scope(&report);
    let sentences = guarded(&found);
    assert!(!sentences.is_empty(), "{report:?}");
    assert!(
        sentences
            .iter()
            .all(|sentence| sentence.starts_with("the GenMC case '")),
        "{sentences:?}"
    );
    let surrogate = Text::from_code_points([0xd800]).expect("a code point");
    let (report, _) = checked(
        &scratch,
        vec![(
            GENMC,
            declared(|object| {
                object.insert("package", Value::String(surrogate));
            }),
        )],
    );
    assert!(guarded(&scope(&report)).is_empty(), "{report:?}");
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
        (
            "a line feed behind a line comment",
            "// note\ncheck!(a, c\"m\");\n",
            1,
        ),
        ("a negated condition", "if !(a) { check!(b, c\"m\"); }\n", 1),
    ];
    for (label, text, count) in shapes {
        let sites = token_sites(text);
        assert_eq!(sites, check_sites(text), "{label}");
        assert_eq!(sites.len(), count, "{label}");
        let (report, code) = planted_check(text);
        assert_eq!(code, 0, "{label}: {report:?}");
        assert!(scope(&report).is_empty(), "{label}: {report:?}");
    }
}

#[test]
fn a_suffixed_string_or_a_raw_identifier_before_a_raw_string_reads_apart() {
    let rows = [
        (
            "let _ = stringify!(\"a\"r\"\\\" /* \");\ncheck!(false, c\"other\"); // */ check!(true, c\"m\");\n",
            "other",
            "m",
        ),
        (
            "let _ = stringify!(r#x\u{301}r\"\\\" /* \");\ncheck!(false, c\"x\"); // */ check!(true, c\"declared\");\n",
            "x",
            "declared",
        ),
    ];
    for (text, built, scanned) in rows {
        assert_eq!(token_sites(text), [(built.to_owned(), 2)], "{text:?}");
        assert_eq!(check_sites(text), [(scanned.to_owned(), 2)], "{text:?}");
        let spaced = text.replacen("r\"", " r\"", 1);
        assert!(rust_tokens::read(&spaced).is_err(), "{spaced:?}");
    }
}

#[test]
fn each_disagreement_is_refused_beside_a_control_that_passes() {
    let inner = "an invocation stands inside its group";
    let first_line = "the text starts with `#!` and not with `#![`";
    let rows: [(&str, &str, Vec<String>, &str); 13] = [
        (
            "two pattern sites against one token site",
            "check!(a, c\"m\"); stringify!(check!(b, c\"m\"));\n",
            vec![counted(1, 2, 1, "m")],
            "check!(a, c\"m\"); check!(b, c\"m\");\n",
        ),
        (
            "the first differing pair alone",
            "check!(state == c\"a\");\ncheck!(state == c\"b\");\n",
            vec![counted(1, 1, 0, "a")],
            "check!(state, c\"a\");\ncheck!(state, c\"b\");\n",
        ),
        (
            "an invocation inside the site's group",
            "check!(f(\nstringify!(x)), c\"m\");\n",
            vec![pattern_credits(1, "m", inner)],
            "check!(f(\nx), c\"m\");\n",
        ),
        (
            "check under another name",
            "use crate::check::check as verify;\ncheck!(a, c\"m\");\n",
            vec![tokens_credit(2, "m", "line 1 gives `check` another name")],
            "use crate::check::check;\ncheck!(a, c\"m\");\n",
        ),
        (
            "an inner attribute spelled with a space",
            "#! [allow(unused)]\ncheck!(a, c\"m\");\n",
            vec![tokens_credit(2, "m", first_line)],
            "#![allow(unused)]\ncheck!(a, c\"m\");\n",
        ),
        (
            "a raw C string",
            "check!(a, cr\"m\");\n",
            vec![counted(1, 0, 1, "m")],
            "check!(a, c\"m\");\n",
        ),
        (
            "a raw C string with hashes",
            "check!(a, cr#\"m\"#);\n",
            vec![counted(1, 0, 1, "m")],
            "check!(a, c\"m\");\n",
        ),
        (
            "a check inside an attribute",
            "#[rustfmt::skip(check!(false, c\"m\"))]\nfn f() {}\n",
            vec![counted(1, 1, 0, "m")],
            "#[rustfmt::skip]\nfn f() { check!(false, c\"m\"); }\n",
        ),
        (
            "a byte order mark directly before check!",
            "\u{feff}check!(a, c\"one\");\n",
            vec![counted(1, 0, 1, "one")],
            "\u{feff}\ncheck!(a, c\"one\");\n",
        ),
        (
            "a macro_rules body",
            "macro_rules! verify { () => { check!(a, c\"m\") }; }\n",
            vec![counted(1, 1, 0, "m")],
            "macro_rules! verify { () => {}; }\ncheck!(a, c\"m\");\n",
        ),
        (
            "a macro item's body",
            "macro m() { check!(a, c\"m\") }\n",
            vec![counted(1, 1, 0, "m")],
            "macro m() {}\ncheck!(a, c\"m\");\n",
        ),
        (
            "a macro item's rules",
            "macro m { () => { check!(a, c\"m\") } }\n",
            vec![counted(1, 1, 0, "m")],
            "macro m { () => {} }\ncheck!(a, c\"m\");\n",
        ),
        (
            "a group behind a macro item's rules",
            "fn f() { macro m { () => {} } { check!(a, c\"m\"); } }\n",
            vec![],
            "",
        ),
    ];
    for (label, row, expected, control) in rows {
        let (report, code) = planted_check(row);
        assert_eq!(code, u8::from(!expected.is_empty()), "{label}: {report:?}");
        assert_eq!(scope(&report), expected, "{label}");
        let (report, code) = planted_check(control);
        assert_eq!(code, 0, "{label}'s control: {report:?}");
        assert!(scope(&report).is_empty(), "{label}'s control: {report:?}");
    }
}

#[test]
fn one_file_under_two_keys_is_compared_under_each() {
    let scratch = planted_package(&[], Some("check!(state == c\"wanted\");\n"));
    let (report, _) = checked(&scratch, vec![]);
    assert_eq!(scope(&report), [counted(1, 1, 0, "wanted")]);
    std::os::unix::fs::symlink("planted.rs", package_of(&scratch).join("src/linked.rs"))
        .expect("linked");
    let (report, code) = checked(&scratch, vec![]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            counted(1, 1, 0, "wanted").replace("planted.rs", "linked.rs"),
            counted(1, 1, 0, "wanted"),
        ]
    );
}

#[test]
fn each_path_attribute_shape_reads_its_line_and_text() {
    let some = |path: &str| Some(path.to_owned());
    let rows: [(&str, Attributes); 16] = [
        ("#[path = \"x.rs\"]\nmod s;\n", vec![(1, some("x.rs"))]),
        ("#[path=\"x.rs\"]\nmod s;\n", vec![(1, some("x.rs"))]),
        ("#[path = r\"x.rs\"]\nmod s;\n", vec![(1, some("x.rs"))]),
        ("#[path = r#\"x.rs\"#]\nmod s;\n", vec![(1, some("x.rs"))]),
        ("#![path = \"x.rs\"]\n", vec![(1, some("x.rs"))]),
        (
            "#[cfg_attr(a, cfg_attr(b, path = \"x.rs\"))]\nmod s;\n",
            vec![(1, some("x.rs"))],
        ),
        (
            "#[cfg_attr(a, allow(x), path = \"x.rs\")]\nmod s;\n",
            vec![(1, some("x.rs"))],
        ),
        ("#[cfg_attr(path = \"x.rs\", allow(x))]\nmod s;\n", vec![]),
        (
            "m! { #[path = \"x.rs\"] mod s; }\n",
            vec![(1, some("x.rs"))],
        ),
        ("#[r#path = \"x.rs\"]\nmod s;\n", vec![(1, some("x.rs"))]),
        (
            "#[r#cfg_attr(a, r#path = \"x.rs\")]\nmod s;\n",
            vec![(1, some("x.rs"))],
        ),
        ("#[path = concat!(\"x.rs\")]\nmod s;\n", vec![(1, None)]),
        ("#[path]\nmod s;\n", vec![(1, None)]),
        (
            "#[pathx = \"x.rs\"]\n#[doc = \"x.rs\"]\n/// #[path = \"x.rs\"]\nmod s;\n",
            vec![],
        ),
        ("\n\n#[path = \"x.rs\"]\nmod s;\n", vec![(3, some("x.rs"))]),
        (
            "#[path = \"a.rs\"] mod a; #[path = \"b.rs\"] mod b;\n",
            vec![(1, some("a.rs")), (1, some("b.rs"))],
        ),
    ];
    for (text, expected) in rows {
        let tokens = rust_tokens::read(text).expect("the text reads");
        assert_eq!(Reading::of(text, &tokens).attributes, expected, "{text:?}");
    }
}

#[test]
fn a_path_attribute_behind_a_mark_is_refused_where_the_unmarked_one_draws_the_files_refusal() {
    let target = format!("{}{SLOT}", up());
    let lacks = format!("{SLOT} is a production file the kernel package includes and files lacks");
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
        assert_eq!(
            scope(&report),
            [attributes("src/.rs", 1, 0, 1, &target)],
            "{label}"
        );
    }
    let scratch = planted_package(&[], Some(""));
    write(
        &package_of(&scratch).join("src/.rs"),
        &format!("#[path = \"{target}\"]\nmod s;\n"),
    );
    let (report, code) = checked(&scratch, vec![]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(scope(&report), [lacks]);
}

#[test]
fn a_path_attribute_the_two_readings_read_apart_is_refused_beside_a_control_that_passes() {
    let planted = |text: &str| {
        let scratch = planted_package(&[], Some(text));
        write(&package_of(&scratch).join("src/spare.rs"), "");
        checked(&scratch, vec![])
    };
    let key = "src/planted.rs";
    let missed = "kernels/src/planted.rs:1: a path attribute the include scanner misses".to_owned();
    let rows: [(&str, &str, Vec<String>, &str); 6] = [
        (
            "a lone carriage return ahead of it",
            "mod a {}\r#[path = \"spare.rs\"]\nmod m0;\n",
            vec![
                attributes(key, 1, 0, 1, "spare.rs"),
                attributes(key, 2, 1, 0, "spare.rs"),
            ],
            "mod a {}\r\n#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "a raw string",
            "#[path = r\"spare.rs\"]\nmod m0;\n",
            vec![missed.clone(), attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "a conditional attribute inside another",
            "#[cfg_attr(a, cfg_attr(b, path = \"spare.rs\"))]\nmod m0;\n",
            vec![missed, attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "two on one line",
            "#[path = \"spare.rs\"] mod m0; #[path = \"spare.rs\"] mod m1;\n",
            vec![attributes(key, 1, 1, 2, "spare.rs")],
            "#[path = \"spare.rs\"] mod m0;\n#[path = \"spare.rs\"] mod m1;\n",
        ),
        (
            "a raw name",
            "#[r#path = \"spare.rs\"]\nmod m0;\n",
            vec![attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "a raw conditional attribute",
            "#[r#cfg_attr(all(), path = \"spare.rs\")]\nmod m0;\n",
            vec![attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
    ];
    for (label, row, expected, control) in rows {
        let (report, code) = planted(row);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(
            guarded(&scope(&report)),
            expected
                .iter()
                .filter(|sentence| !sentence.contains("scanner misses"))
                .collect::<Vec<_>>(),
            "{label}"
        );
        assert!(
            expected
                .iter()
                .all(|sentence| scope(&report).contains(sentence)),
            "{label}: {report:?}"
        );
        let (report, code) = planted(control);
        assert_eq!(code, 0, "{label}'s control: {report:?}");
        assert!(scope(&report).is_empty(), "{label}'s control: {report:?}");
    }
    let (report, code) = planted("/*\n#[path = \"spare.rs\"]\n*/\n");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            "kernels/src/planted.rs:2: the include scanner reads a path attribute outside live code".to_owned(),
            attributes(key, 2, 1, 0, "spare.rs"),
        ]
    );
    let (report, code) = planted("/*\n*/\n");
    assert_eq!(code, 0, "{report:?}");
    assert!(scope(&report).is_empty(), "{report:?}");
}

#[test]
fn a_case_whose_file_no_compared_source_is_is_refused() {
    let text = |file: &str| Some(Value::String(Text::from(file)));
    let uncovered = |named: &str| {
        format!(
            "the GenMC case '{CASE}' names the kernel file {named}, which is no source the token comparison reads"
        )
    };
    let rows = [
        (
            "a parent component",
            text("../k.rs"),
            uncovered("'../k.rs'"),
        ),
        ("no .rs suffix", text("src/k"), uncovered("'src/k'")),
        (
            "a target component",
            text("target/src/join_kernel.rs"),
            uncovered("'target/src/join_kernel.rs'"),
        ),
        (
            "another spelling",
            text("./src/join_kernel.rs"),
            uncovered("'./src/join_kernel.rs'"),
        ),
        (
            "no file member",
            None,
            format!(
                "the GenMC case '{CASE}' holds no kernel file, so the token comparison reads none of its sources"
            ),
        ),
        (
            "a number",
            Some(Value::Integer(3_u64.into())),
            uncovered("3"),
        ),
    ];
    for (label, file, expected) in rows {
        let scratch = planted_package(&[], Some(""));
        let package = package_of(&scratch);
        write(&package.join("target/src/join_kernel.rs"), "");
        write(&package.join("../k.rs"), "");
        write(&package.join("src/k"), "");
        let (report, code) = checked(&scratch, vec![(GENMC, declared_with(file))]);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(scope(&report), [expected], "{label}");
    }
    let scratch = planted_package(&[], Some(""));
    let (report, code) = checked(
        &scratch,
        vec![(GENMC, declared_with(text("src/join_kernel.rs")))],
    );
    assert_eq!(code, 0, "{report:?}");
    assert!(scope(&report).is_empty(), "{report:?}");
    let with_case = |expect: &str| {
        let expect = Value::String(Text::from(expect));
        declared(move |object| {
            let Some(Value::Object(cases)) = object.get_mut("cases") else {
                panic!("the declaration holds cases");
            };
            let mut case = json::Object::new();
            case.insert("expect", expect);
            case.insert("file", Value::String(Text::from("../k.rs")));
            cases.insert("zz-extra", Value::Object(case));
        })
    };
    let (report, _) = checked(&scratch, vec![(GENMC, with_case("error"))]);
    assert_eq!(
        guarded(&scope(&report)),
        [
            "the GenMC case 'zz-extra' names the kernel file '../k.rs', which is no source the token comparison reads"
        ]
    );
    let (report, _) = checked(&scratch, vec![(GENMC, with_case("positive"))]);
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
    assert_eq!(scope(&report), expected);
    let no_family = |report: &Value| -> Vec<String> {
        let Value::Object(report) = report else {
            panic!("the report is an object");
        };
        let Some(Value::Array(refusals)) = report.get("refusals") else {
            panic!("the report lists refusals");
        };
        refusals
            .iter()
            .filter_map(|refusal| match refusal {
                Value::Object(refusal) => match refusal.get("message") {
                    Some(Value::String(message))
                        if message
                            .to_string()
                            .ends_with("has no kernel file of its family") =>
                    {
                        Some(message.to_string())
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    assert_eq!(no_family(&report).len(), 4, "{report:?}");
    let (report, code) = planted("extra/join_other.rs");
    assert_eq!(code, 0, "{report:?}");
    assert!(scope(&report).is_empty(), "{report:?}");
    assert!(no_family(&report).is_empty(), "{report:?}");
}

#[test]
fn the_refusals_list_the_check_and_case_sentences_first_and_the_path_sentences_behind_the_include_defects()
 {
    let scratch = planted_package(
        &[],
        Some("check!(state == c\"w\");\n#[path = r\"spare.rs\"]\nmod m0;\n"),
    );
    write(&package_of(&scratch).join("src/spare.rs"), "");
    let (report, code) = checked(
        &scratch,
        vec![(
            GENMC,
            declared_with(Some(Value::String(Text::from("../k.rs")))),
        )],
    );
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            counted(1, 1, 0, "w"),
            format!(
                "the GenMC case '{CASE}' names the kernel file '../k.rs', which is no source the token comparison reads"
            ),
            "kernels/src/planted.rs:2: a path attribute the include scanner misses".to_owned(),
            attributes("src/planted.rs", 2, 0, 1, "spare.rs"),
        ]
    );
}
