use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use super::{Guard, Reading, guard};
use crate::genmc::package_sources;
use crate::json::{self, Text, Value};
use crate::orderings::check::{CATALOG, GENMC, OBLIGATIONS, RC11, check};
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

fn refusals(report: &Value) -> Vec<(String, String)> {
    let Value::Object(report) = report else {
        panic!("the report is an object: {report:?}");
    };
    let Some(Value::Array(refusals)) = report.get("refusals") else {
        panic!("the report lists refusals: {report:?}");
    };
    refusals
        .iter()
        .map(|refusal| match refusal {
            Value::Object(refusal) => match (refusal.get("refusal"), refusal.get("message")) {
                (Some(Value::String(kind)), Some(Value::String(message))) => {
                    (kind.to_string(), message.to_string())
                }
                _ => panic!("a refusal holds a name and a message: {refusal:?}"),
            },
            _ => panic!("a refusal is an object: {refusal:?}"),
        })
        .collect()
}

fn scope(report: &Value) -> Vec<String> {
    refusals(report)
        .into_iter()
        .filter_map(|(kind, message)| (kind == "scope file").then_some(message))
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
    declared(|object| {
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
    })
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

const LONE: &str = "a carriage return with no line feed behind it";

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
    let (report, code) = checked(&scratch, vec![(GENMC, at_empty())]);
    assert_eq!(code, 1, "{report:?}");
    let Value::Object(declaration) = parsed(GENMC) else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = declaration.get("cases") else {
        panic!("the declaration holds cases");
    };
    let positive = Value::String(Text::from("positive"));
    let expected: Vec<String> = cases
        .iter()
        .filter_map(|(name, case)| match case {
            Value::Object(case) if case.get("expect") != Some(&positive) => {
                let Some(Value::String(file)) = case.get("file") else {
                    panic!("{name:?} names a file");
                };
                Some(format!(
                    "the GenMC case {} names the kernel file {}, which is no source the token comparison reads",
                    name.repr(),
                    file.repr()
                ))
            }
            _ => None,
        })
        .collect();
    assert!(expected.len() > 1, "{expected:?}");
    assert_eq!(
        guarded(&scope(&report)),
        expected.iter().collect::<Vec<_>>()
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
            "a line feed behind a line comment",
            "// note\ncheck!(a, c\"m\");\n",
            1,
        ),
        ("a negated condition", "if !(a) { check!(b, c\"m\"); }\n", 1),
        (
            "gen! among an attribute's tokens on the line of a check",
            "#[rustfmt::skip(gen!(x))] check!(a, c\"m\");\n",
            1,
        ),
        (
            "a check among the tokens of gen!",
            "gen!(check!(a, c\"x\"));\n",
            1,
        ),
        (
            "gen! on the line of a check",
            "check!(a(), c\"declared\"); gen!(b(), c\"other\");\n",
            1,
        ),
        (
            "a check among the tokens of try!",
            "try!(check!(a, c\"m\"));\n",
            1,
        ),
        (
            "a check among the tokens of async!",
            "async!(check!(a, c\"m\"));\n",
            1,
        ),
        (
            "a check among the tokens of await!",
            "await!(check!(a, c\"m\"));\n",
            1,
        ),
        (
            "a check among the tokens of dyn!",
            "dyn!(check!(a, c\"m\"));\n",
            1,
        ),
        (
            "a loop on a negated condition",
            "while !(a) { check!(b, c\"m\"); }\n",
            1,
        ),
        (
            "a site in a group ahead of one at the top",
            "fn f() { check!(a, c\"m\"); }\ncheck!(b, c\"n\");\n",
            2,
        ),
        (
            "an underscore before a bang inside an attribute",
            "#[allow(\n_ !(x))] fn f() { check!(a, c\"m\"); }\n",
            1,
        ),
        (
            "macro, a name and a bracket group inside a tool attribute on the line of a check",
            "#[rustfmt::skip(macro probe[x])] check!(a, c\"m\");\n",
            1,
        ),
        (
            "macro, a name and a parenthesis group inside a tool attribute on the line of a check",
            "#[rustfmt::skip(macro ghost())] check!(a, c\"m\");\n",
            1,
        ),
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
    let rows: [(&str, &str, Vec<String>, &str); 25] = [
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
            vec![pattern_credits(
                1,
                "m",
                "another invocation stands on line 1",
            )],
            "fn f() { macro m { () => {} }\n{ check!(a, c\"m\"); } }\n",
        ),
        (
            "a name before a bang inside an attribute",
            "#[allow(\nn !(x))] fn f() { check!(a, c\"m\"); }\n",
            vec![pattern_credits(
                2,
                "m",
                "another invocation stands on line 2",
            )],
            "#[allow(\n_ !(x))] fn f() { check!(a, c\"m\"); }\n",
        ),
        (
            "a check among the tokens of r#gen!",
            "r#gen!(check!(a, c\"x\"));\n",
            vec![counted(1, 1, 0, "x")],
            "check!(a, c\"x\");\n",
        ),
        (
            "r#gen! on the line of a check",
            "check!(a(), c\"declared\"); r#gen!(b(), c\"other\");\n",
            vec![pattern_credits(
                1,
                "declared",
                "another invocation stands on line 1",
            )],
            "check!(a(), c\"declared\");\nr#gen!(b(), c\"other\");\n",
        ),
        (
            "a lone C string",
            "check!(c\"m\");\n",
            vec![counted(1, 1, 0, "m")],
            "check!(true, c\"m\");\n",
        ),
        (
            "a lone C string with a trailing comma",
            "check!(c\"m\",);\n",
            vec![counted(1, 1, 0, "m")],
            "check!(true, c\"m\",);\n",
        ),
        (
            "an invocation that spans the line of a site",
            "glue!(\ncheck, !, (false, c\"other\")); check!(true, c\"m\");\n",
            vec![pattern_credits(
                2,
                "m",
                "the invocation on lines 1 to 2 spans line 2",
            )],
            "glue!(\ncheck, !, (false, c\"other\"));\ncheck!(true, c\"m\");\n",
        ),
        (
            "a keyword before a rooted path",
            "fn f(flag: bool) { if flag { return\n::core::line!(); } check!(true, c\"m\"); }\n",
            vec![pattern_credits(
                2,
                "m",
                "another invocation stands on line 2",
            )],
            "fn f(flag: bool) { if flag { return\n::core::line!(); }\ncheck!(true, c\"m\"); }\n",
        ),
        (
            "a leading :: on the line above",
            "::\ncheck!(a, c\"m\");\n",
            vec![counted(1, 0, 1, "m")],
            "::check!(a, c\"m\");\n",
        ),
        (
            "a raw keyword as a macro name",
            "r#match!(check!(a, c\"m\"));\n",
            vec![counted(1, 1, 0, "m")],
            "check!(a, c\"m\");\n",
        ),
        (
            "a second check head on the line",
            "fn f(x: bool) { 'check: loop { check!(b, c\"m\"); break 'check !(x); } }\n",
            vec![tokens_credit(1, "m", "line 1 holds another `check` head")],
            "fn f(x: bool) { 'check: loop { check!(b, c\"m\");\nbreak 'check !(x); } }\n",
        ),
        (
            "the first differing pair by line ahead of message",
            "check!(state == c\"b\");\ncheck!(state == c\"a\");\n",
            vec![counted(1, 1, 0, "b")],
            "check!(state, c\"b\");\ncheck!(state, c\"a\");\n",
        ),
        (
            "a condition alone behind a line comment",
            "// note\ncheck!(state == c\"wanted\");\n",
            vec![counted(2, 1, 0, "wanted")],
            "// note check!(state == c\"wanted\");\n",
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
    let rows: [(&str, Attributes); 18] = [
        (
            "#[cfg_attr(all(),\n cfg_attr(unix, path = \"a.rs\"),\n allow(x),\n cfg_attr(not(unix), path = \"b.rs\"), path = \"c.rs\")]\nmod s;\n",
            vec![(1, some("a.rs")), (1, some("b.rs")), (1, some("c.rs"))],
        ),
        ("#[path = \"x.rs\"]\nmod s;\n", vec![(1, some("x.rs"))]),
        ("#\u{200e}[path = \"x\"]\nmod s;\n", vec![(1, some("x"))]),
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
        let attributes: Attributes = Reading::of(text, &tokens)
            .attributes
            .into_iter()
            .map(|(line, _, path)| (line, path))
            .collect();
        assert_eq!(attributes, expected, "{text:?}");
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
    let depth = 20_000;
    let deep = format!(
        "#[{}path = \"spare.rs\"{}]\nmod m0;\n",
        "cfg_attr(a, ".repeat(depth),
        ")".repeat(depth)
    );
    let rows: [(&str, &str, Vec<String>, &str); 7] = [
        (
            "a raw string",
            "#[path = r\"spare.rs\"]\nmod m0;\n",
            vec![missed.clone(), attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "a conditional attribute inside another",
            "#[cfg_attr(a, cfg_attr(b, path = \"spare.rs\"))]\nmod m0;\n",
            vec![missed.clone(), attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "two on one line",
            "#[path = \"spare.rs\"] mod m0; #[path = \"spare.rs\"] mod m1;\n",
            vec![missed.clone(), attributes(key, 1, 1, 2, "spare.rs")],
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
        (
            "a value that is no string literal",
            "#[path = concat!(\"spare\", \".rs\")]\nmod m0;\n",
            vec![
                missed.clone(),
                "kernels/src/planted.rs:1: the tokens read 1 and the include scan reads 0 path attributes with the text no text on this line".to_owned(),
            ],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
        (
            "conditional attributes nested deeply",
            deep.as_str(),
            vec![missed, attributes(key, 1, 0, 1, "spare.rs")],
            "#[path = \"spare.rs\"]\nmod m0;\n",
        ),
    ];
    for (label, row, expected, control) in rows {
        let (report, code) = planted(row);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(scope(&report), expected, "{label}");
        let (report, code) = planted(control);
        assert_eq!(code, 0, "{label}'s control: {report:?}");
        assert!(scope(&report).is_empty(), "{label}'s control: {report:?}");
    }
    let refused = "---\n---\n#[path = \"spare.rs\"]\nmod m0;\n";
    let refusal = rust_tokens::read(refused).expect_err("the reader refuses a frontmatter block");
    assert_eq!(refusal.line(), 1);
    let (report, code) = planted(refused);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [format!(
            "kernels/src/planted.rs:{}: the token reader refuses the kernel source: {}",
            refusal.line(),
            refusal.reason()
        )]
    );
    let (report, code) = planted("\n\n#[path = \"spare.rs\"]\nmod m0;\n");
    assert_eq!(code, 0, "{report:?}");
    assert!(scope(&report).is_empty(), "{report:?}");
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
    let no_family: Vec<(String, String)> = [
        "fill-depart-release",
        "fill-observe",
        "row-observers",
        "row-detach",
    ]
    .into_iter()
    .map(|row| {
        (
            "reference".to_owned(),
            format!("{row}: join-production has no kernel file of its family"),
        )
    })
    .collect();
    let listed = |expected: &[String]| -> Vec<(String, String)> {
        expected
            .iter()
            .map(|message| ("scope file".to_owned(), message.clone()))
            .chain(no_family.iter().cloned())
            .collect()
    };
    assert_eq!(refusals(&report), listed(&expected));
    let (report, code) = planted("zz/join_kernel.rs");
    assert_eq!(code, 1, "{report:?}");
    let behind: Vec<String> = expected
        .iter()
        .map(|sentence| sentence.replace("'extra/join_kernel.rs'", "'zz/join_kernel.rs'"))
        .collect();
    assert_eq!(refusals(&report), listed(&behind));
    let (report, code) = planted("extra/join_other.rs");
    assert_eq!(code, 0, "{report:?}");
    assert!(refusals(&report).is_empty(), "{report:?}");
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
        vec![
            (
                GENMC,
                declared_with(Some(Value::String(Text::from("../k.rs")))),
            ),
            (CATALOG, with_null_row()),
        ],
    );
    assert_eq!(code, 1, "{report:?}");
    let (kinds, sentences): (Vec<String>, Vec<String>) = refusals(&report).into_iter().unzip();
    assert_eq!(
        kinds,
        [
            "scope file",
            "scope file",
            "scope file",
            "scope file",
            "row"
        ]
    );
    assert_eq!(
        sentences,
        [
            counted(1, 1, 0, "w"),
            format!(
                "the GenMC case '{CASE}' names the kernel file '../k.rs', which is no source the token comparison reads"
            ),
            "kernels/src/planted.rs:2: a path attribute the include scanner misses".to_owned(),
            attributes("src/planted.rs", 2, 0, 1, "spare.rs"),
            "row None is malformed: it is no object".to_owned(),
        ]
    );
}

fn with_null_row() -> Plant {
    let mut catalog = parsed(CATALOG);
    let Value::Object(object) = &mut catalog else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(rows)) = object.get_mut("rows") else {
        panic!("the catalog holds rows");
    };
    rows.push(Value::Null);
    Plant::Text(json::dump(&catalog))
}

#[test]
fn a_crlf_inside_a_path_literal_is_refused_by_its_text_where_a_line_feed_passes() {
    let key = "src/planted.rs";
    let planted = |text: &str| {
        let scratch = planted_package(&[], Some(text));
        write(&package_of(&scratch).join("src/spare\n.rs"), "");
        checked(&scratch, vec![])
    };
    let (report, code) = planted("#[path = \"spare\r\n.rs\"]\nmod m0;\n");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            attributes(key, 1, 1, 0, "spare\n.rs"),
            attributes(key, 1, 0, 1, "spare\r\n.rs"),
        ]
    );
    let (report, code) = planted("#[path = \"spare\n.rs\"]\nmod m0;\n");
    assert_eq!(code, 0, "{report:?}");
    assert!(scope(&report).is_empty(), "{report:?}");
}

#[test]
fn a_second_source_with_the_name_of_a_kernel_outside_any_family_draws_the_guard_alone() {
    let planted = |names: &[&str]| {
        let scratch = planted_package(&[], Some(""));
        for name in names {
            write(&package_of(&scratch).join(name), "");
        }
        checked(&scratch, vec![])
    };
    let Value::Object(declared) = parsed(GENMC) else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = declared.get("cases") else {
        panic!("the declaration holds cases");
    };
    let named_by = |file: &str| -> Vec<String> {
        let file = Value::String(Text::from(file));
        cases
            .iter()
            .filter(
                |(_, case)| matches!(case, Value::Object(case) if case.get("file") == Some(&file)),
            )
            .map(|(name, _)| name.to_string())
            .collect()
    };
    let sentences = |file: &str, other: &str| -> Vec<(String, String)> {
        named_by(file)
            .iter()
            .map(|name| {
                (
                    "scope file".to_owned(),
                    format!(
                        "the GenMC case '{name}' names the kernel file '{file}', and the compared source '{other}' has the same file name, by which the judge credits a failure"
                    ),
                )
            })
            .collect()
    };
    assert_eq!(named_by("src/qualification.rs").len(), 2);
    let (report, code) = planted(&["extra/qualification.rs"]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        refusals(&report),
        sentences("src/qualification.rs", "extra/qualification.rs")
    );
    let (report, code) = planted(&["zz/qualification.rs"]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        refusals(&report),
        sentences("src/qualification.rs", "zz/qualification.rs")
    );
    let (report, code) = planted(&["extra/qualifications.rs"]);
    assert_eq!(code, 0, "{report:?}");
    assert!(refusals(&report).is_empty(), "{report:?}");
    let (report, code) = planted(&[
        "extra/qualification.rs",
        "more/qualification.rs",
        "zz/qualification.rs",
    ]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        refusals(&report),
        sentences("src/qualification.rs", "extra/qualification.rs")
    );
}

#[test]
fn the_guard_sentences_stand_ahead_of_a_row_refusal() {
    let scratch = planted_package(&[], Some("check!(state == c\"w\");\n"));
    let (report, code) = checked(&scratch, vec![(CATALOG, with_null_row())]);
    assert_eq!(code, 1, "{report:?}");
    let found = refusals(&report);
    assert_eq!(
        found.first(),
        Some(&("scope file".to_owned(), counted(1, 1, 0, "w"))),
        "{found:?}"
    );
    assert!(found.len() > 1, "{found:?}");
    assert!(
        found[1..].iter().all(|(kind, _)| kind != "scope file"),
        "{found:?}"
    );
    assert_eq!(
        found.last().map(|(kind, _)| kind.as_str()),
        Some("row"),
        "{found:?}"
    );
}

#[test]
fn a_deep_conditional_path_attribute_reads_on_a_small_stack() {
    let depth = 4_000;
    let text = format!(
        "#[{}path = \"spare.rs\"{}]\nmod m0;\n",
        "cfg_attr(a, ".repeat(depth),
        ")".repeat(depth)
    );
    let sources = BTreeMap::from([("src/planted.rs".to_owned(), text)]);
    let found = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn_scoped(scope, || {
                guard(Path::new("kernels"), &sources, &sources, &[])
            })
            .expect("the thread starts")
            .join()
            .expect("the guard returns")
    });
    assert_eq!(
        found,
        Guard {
            checks: vec![],
            paths: vec![attributes("src/planted.rs", 1, 0, 1, "spare.rs")],
            refused: BTreeSet::new(),
        }
    );
}

#[test]
fn a_lone_carriage_return_in_a_cooked_c_or_byte_string_is_the_readers_refusal() {
    for (text, line) in [
        ("check!(a, c\"one\rtwo\");\n", 1),
        ("check!(a, c\"one\");\nlet _ = b\"x\ry\";\n", 2),
    ] {
        let refusal = rust_tokens::read(text).expect_err("the reader refuses the carriage return");
        assert_eq!(refusal.line(), line, "{text:?}");
        let (report, code) = planted_check(text);
        assert_eq!(code, 1, "{text:?}: {report:?}");
        assert_eq!(
            scope(&report),
            [format!(
                "{AT}:{}: the token reader refuses the kernel source: {}",
                refusal.line(),
                refusal.reason()
            )],
            "{text:?}"
        );
        let fed = text.replace('\r', "\n");
        assert!(rust_tokens::read(&fed).is_ok(), "{fed:?}");
        let (report, code) = planted_check(&fed);
        assert_eq!(code, 0, "{fed:?}: {report:?}");
        assert!(refusals(&report).is_empty(), "{fed:?}: {report:?}");
    }
}

#[test]
fn a_kernel_the_reader_refuses_reaches_no_include_scan() {
    let row = "#[path = \"a\u{0}b\"]\nmod m0;\n/*\n";
    let refusal = rust_tokens::read(row).expect_err("the reader refuses the unclosed comment");
    assert_eq!(refusal.line(), 3);
    let (report, code) = planted_check(row);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [format!(
            "{AT}:{}: the token reader refuses the kernel source: {}",
            refusal.line(),
            refusal.reason()
        )]
    );
    let (report, code) = planted_check("#[path = \"a\u{0}b\"]\nmod m0;\n");
    assert_eq!(code, 2, "{report:?}");
    let Value::Object(report) = report else {
        panic!("the report is an object");
    };
    assert_eq!(report.len(), 1, "{report:?}");
    assert_eq!(
        report.get("error"),
        Some(&Value::String(Text::from(
            "unreadable kernel package: the include path 'a\\x00b' holds a NUL byte"
        ))),
        "{report:?}"
    );
}

#[test]
fn each_further_disagreement_is_refused_beside_a_control_that_passes() {
    let spans = "the invocation on lines 1 to 2 spans line 2";
    let mut rows: Vec<(String, String, Vec<String>, String)> = [
        ("check!(, c\"m\");\n", "check!(true, c\"m\");\n"),
        ("check!(,, c\"m\");\n", "check!(true, c\"m\");\n"),
        ("check!(true,, c\"m\");\n", "check!(true, c\"m\");\n"),
        ("check!(a, state == c\"m\");\n", "check!(a, c\"m\");\n"),
    ]
    .into_iter()
    .map(|(row, control)| {
        (
            row.to_owned(),
            row.to_owned(),
            vec![counted(1, 1, 0, "m")],
            control.to_owned(),
        )
    })
    .collect();
    for head in ["crate", "r#return", "checks"] {
        rows.push((
            format!("{head} above its ::"),
            format!("{head}\n::check!(a, c\"m\");\n"),
            vec![counted(1, 0, 1, "m")],
            format!("{head}::check!(a, c\"m\");\n"),
        ));
    }
    for name in ["try", "async", "await", "dyn", "gen"] {
        rows.push((
            format!("a check among the tokens of r#{name}!"),
            format!("r#{name}!(check!(a, c\"m\"));\n"),
            vec![counted(1, 1, 0, "m")],
            "check!(a, c\"m\");\n".to_owned(),
        ));
    }
    rows.extend([
        (
            "r#gen! among an attribute's tokens on the line of a site".to_owned(),
            "#[rustfmt::skip(r#gen!(x))] check!(a, c\"m\");\n".to_owned(),
            vec![pattern_credits(
                1,
                "m",
                "another invocation stands on line 1",
            )],
            "#[rustfmt::skip(gen!(x))] check!(a, c\"m\");\n".to_owned(),
        ),
        (
            "a macro item on the line of a site".to_owned(),
            "check!(a, c\"m\"); macro probe($a:tt) { glue $a }\n".to_owned(),
            vec![pattern_credits(
                1,
                "m",
                "another invocation stands on line 1",
            )],
            "check!(a, c\"m\");\nmacro probe($a:tt) { glue $a }\n".to_owned(),
        ),
        (
            "a macro item that closes on the line of a site".to_owned(),
            "macro probe($a:tt) {\nglue $a } check!(a, c\"m\");\n".to_owned(),
            vec![pattern_credits(2, "m", spans)],
            "macro probe($a:tt) {\nglue $a }\ncheck!(a, c\"m\");\n".to_owned(),
        ),
        (
            "a macro item of rules alone on the line of a site".to_owned(),
            "check!(a, c\"m\"); macro probe { () => {} }\n".to_owned(),
            vec![pattern_credits(
                1,
                "m",
                "another invocation stands on line 1",
            )],
            "check!(a, c\"m\");\nmacro probe { () => {} }\n".to_owned(),
        ),
        (
            "a macro item of rules alone that closes on the line of a site".to_owned(),
            "macro probe {\n() => {} } check!(a, c\"m\");\n".to_owned(),
            vec![pattern_credits(2, "m", spans)],
            "macro probe {\n() => {} }\ncheck!(a, c\"m\");\n".to_owned(),
        ),
        (
            "a brace form of macro inside a tool attribute on the line of a site".to_owned(),
            "#[rustfmt::skip(macro probe { })] check!(a, c\"m\");\n".to_owned(),
            vec![pattern_credits(
                1,
                "m",
                "another invocation stands on line 1",
            )],
            "#[rustfmt::skip(macro probe { })]\ncheck!(a, c\"m\");\n".to_owned(),
        ),
        (
            "a check inside a bodyless form of macro in a tool attribute".to_owned(),
            "#[rustfmt::skip(macro ghost(check!(a, c\"m\")))]\n".to_owned(),
            vec![counted(1, 1, 0, "m")],
            "#[rustfmt::skip(macro ghost())]\ncheck!(a, c\"m\");\n".to_owned(),
        ),
        (
            "the first differing pair on one line by message".to_owned(),
            "check!(x, cr\"z\"); check!(y, cr\"a\");\n".to_owned(),
            vec![counted(1, 0, 1, "a")],
            "check!(x, c\"z\"); check!(y, c\"a\");\n".to_owned(),
        ),
        (
            "a token-only message ahead of a pattern-only one on one line".to_owned(),
            "stringify!(check!(true, c\"z\")); check!(true, cr\"a\");\n".to_owned(),
            vec![counted(1, 0, 1, "a")],
            "check!(true, c\"z\");\ncheck!(true, c\"a\");\n".to_owned(),
        ),
    ]);
    for (label, row, expected, control) in rows {
        let (report, code) = planted_check(&row);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(scope(&report), expected, "{label}");
        let (report, code) = planted_check(&control);
        assert_eq!(code, 0, "{label}'s control: {report:?}");
        assert!(
            refusals(&report).is_empty(),
            "{label}'s control: {report:?}"
        );
    }
}

#[test]
fn a_space_before_a_raw_string_reads_alike_where_its_absence_reads_apart() {
    for (prefix, built) in [("\"a\"", "other"), ("r#x\u{301}", "x")] {
        let adjacent = format!(
            "let _ = stringify!({prefix}r\"\\\" /* \");\ncheck!(false, c\"{built}\"); // */ ); check!(true, c\"m\");\ncheck!(true, c\"m\");\n"
        );
        let spaced = adjacent.replacen("r\"", " r\"", 1);
        assert!(rust_tokens::read(&spaced).is_ok(), "{spaced:?}");
        let (report, code) = planted_check(&adjacent);
        assert_eq!(code, 1, "{adjacent:?}: {report:?}");
        assert_eq!(scope(&report), [counted(2, 1, 0, "m")], "{adjacent:?}");
        let (report, code) = planted_check(&spaced);
        assert_eq!(code, 0, "{spaced:?}: {report:?}");
        assert!(refusals(&report).is_empty(), "{spaced:?}: {report:?}");
    }
}

#[test]
fn opposite_disagreements_in_two_sources_draw_a_sentence_for_each() {
    let scratch = planted_package(
        &[],
        Some("check!(a, cr\"m\"); check!(b, cr\"m\");\n\n#[r#path = \"spare.rs\"]\nmod s;\n"),
    );
    let src = package_of(&scratch).join("src");
    write(
        &src.join("other.rs"),
        "stringify!(check!(a, c\"m\"), check!(b, c\"m\"));\n/*\n#[path = \"spare.rs\"]\n*/\n",
    );
    write(&src.join("spare.rs"), "");
    let (report, code) = checked(&scratch, vec![]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            counted(1, 2, 0, "m").replace("planted.rs", "other.rs"),
            counted(1, 0, 2, "m"),
            "kernels/src/other.rs:3: the include scanner reads a path attribute outside live code"
                .to_owned(),
            attributes("src/other.rs", 3, 1, 0, "spare.rs"),
            attributes("src/planted.rs", 3, 0, 1, "spare.rs"),
        ]
    );
}

#[test]
fn a_conditional_attribute_with_two_paths_cancels_none() {
    let key = "src/planted.rs";
    let planted = |text: &str| {
        let scratch = planted_package(&[], Some(text));
        write(&package_of(&scratch).join("src/spare.rs"), "");
        checked(&scratch, vec![])
    };
    let (report, code) =
        planted("#[cfg_attr(a, cfg_attr(b, path = \"spare.rs\"), path = \"spare.rs\")]\nmod m0;\n");
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            "kernels/src/planted.rs:1: a path attribute the include scanner misses".to_owned(),
            attributes(key, 1, 0, 2, "spare.rs"),
        ]
    );
}

#[test]
fn a_path_attribute_cancels_no_include_match_at_another_place_of_its_line() {
    let key = "src/planted.rs";
    let planted = |text: &str| {
        let scratch = planted_package(&[], Some(text));
        write(&package_of(&scratch).join("src/spare.rs"), "");
        write(&package_of(&scratch).join("src/inner/spare.rs"), "");
        checked(&scratch, vec![])
    };
    let scanned = "const NOTE: &str = stringify!(\"a\"r\"\\\"\" /* \"\n#[path = \"spare.rs\"] */);";
    let read = " mod inner { #[r#path = \"spare.rs\"] mod spare; }\n";
    let by_scan = attributes(key, 2, 1, 0, "spare.rs");
    let by_tokens = attributes(key, 2, 0, 1, "spare.rs");
    let rows = [
        (format!("{scanned}{read}"), vec![&by_scan, &by_tokens]),
        (format!("{scanned}\n"), vec![&by_scan]),
        (format!("\n{read}"), vec![&by_tokens]),
    ];
    for (text, expected) in rows {
        let (report, code) = planted(&text);
        assert_eq!(code, 1, "{text:?}: {report:?}");
        assert_eq!(
            scope(&report).iter().collect::<Vec<_>>(),
            expected,
            "{text:?}"
        );
    }
    let controls = [
        "\nmod inner {\n#[path = \"spare.rs\"]\nmod spare; }\n",
        "mod a {}\r\nmod b {}\r\n#[path = \"spare.rs\"]\r\nmod m0;\r\n",
        "mod a {}\r\n#[path = \"spare.rs\"]\nmod m0; // a\r\n",
    ];
    for text in controls {
        let (report, code) = planted(text);
        assert_eq!(code, 0, "{text:?}: {report:?}");
        assert!(scope(&report).is_empty(), "{text:?}: {report:?}");
    }
    assert_eq!(super::returns_ahead("a\r\nb\nc\n\r\nd"), [0, 1, 1, 1, 2]);
}

#[test]
fn invocations_nested_deeply_read_their_nesting() {
    let depth = 20_000;
    let text = format!(
        "{}check!(x, c\"m\"){};\n",
        "a!(".repeat(depth),
        ")".repeat(depth)
    );
    let tokens = rust_tokens::read(&text).expect("the text reads");
    let reading = Reading::of(&text, &tokens);
    assert_eq!(reading.invocations.len(), depth + 1);
    assert!(reading.sites().is_empty());
    let holding = reading
        .invocations
        .iter()
        .filter(|found| found.holds)
        .count();
    let nested = reading
        .invocations
        .iter()
        .filter(|found| found.nested)
        .count();
    assert_eq!((holding, nested), (depth, depth));
    let sources = BTreeMap::from([("src/planted.rs".to_owned(), text)]);
    assert_eq!(
        guard(Path::new("kernels"), &sources, &sources, &[]).checks,
        [counted(1, 1, 0, "m")]
    );
}

#[test]
fn a_refused_kernel_beside_a_source_with_include_sentences_keeps_them() {
    let refused = "---\n---\n";
    let refusal = rust_tokens::read(refused).expect_err("the reader refuses a frontmatter block");
    assert_eq!(refusal.line(), 1);
    let scratch = planted_package(&[], Some(refused));
    write(
        &package_of(&scratch).join("src/other.rs"),
        "#[path = \"planted.rs\"]\nmod a;\n#[path = r\"planted.rs\"]\nmod b;\n",
    );
    let (report, code) = checked(&scratch, vec![]);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [
            format!(
                "{AT}:1: the token reader refuses the kernel source: {}",
                refusal.reason()
            ),
            "kernels/src/other.rs:3: a path attribute the include scanner misses".to_owned(),
            attributes("src/other.rs", 3, 0, 1, "planted.rs"),
        ]
    );
}

#[test]
fn a_refused_kernel_lists_the_package_files_without_its_includes() {
    let include = "#[path = \"{up}crates/kestrike/src/storage/slot.rs\"]\nmod s;\n";
    let refused = format!("{include}/*\n");
    let refusal = rust_tokens::read(&refused).expect_err("the reader refuses the unclosed comment");
    assert_eq!(refusal.line(), 3);
    let reader_sentence = format!(
        "{AT}:3: the token reader refuses the kernel source: {}",
        refusal.reason()
    );
    let (report, code) = planted_check(&refused);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(scope(&report), [reader_sentence]);
    let (report, code) = planted_check(include);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        scope(&report),
        [format!(
            "{SLOT} is a production file the kernel package includes and files lacks"
        )]
    );
    let linked = |text: &str, target: &Path| {
        let scratch = planted_package(&[], Some(text));
        let root = root_of(&scratch);
        write(&root.join(SLOT), "");
        std::os::unix::fs::symlink(target, package_of(&scratch).join("src/linked"))
            .expect("linked");
        checked(&scratch, vec![])
    };
    let slot = Path::new("../../../../../crates/kestrike/src/storage/slot.rs");
    let (accepted, code) = linked("", slot);
    assert_eq!(code, 1, "{accepted:?}");
    let from_accepted = scope(&accepted);
    assert!(!from_accepted.is_empty(), "{accepted:?}");
    let (report, code) = linked("/*\n", slot);
    assert_eq!(code, 1, "{report:?}");
    let from_refused = scope(&report);
    assert_eq!(
        from_refused.first(),
        Some(&format!(
            "{AT}:1: the token reader refuses the kernel source: {}",
            rust_tokens::read("/*\n")
                .expect_err("the reader refuses the unclosed comment")
                .reason()
        ))
    );
    assert_eq!(from_refused[1..], from_accepted[..]);
    let (accepted, code) = linked("", Path::new("/"));
    assert_eq!(code, 2, "{accepted:?}");
    let (report, code) = linked("/*\n", Path::new("/"));
    assert_eq!((report, code), (accepted, 2));
}

#[test]
fn the_package_files_are_the_listing_of_the_package_walk() {
    let scratch = planted_package(&["crates/kestrike/src/storage/slot.rs"], None);
    let root = root_of(&scratch);
    let package = package_of(&scratch);
    write(&package.join("target/debug/build.rs"), "");
    write(&package.join("notes.txt"), "");
    std::os::unix::fs::symlink("planted.rs", package.join("src/linked.rs")).expect("linked");
    let files = crate::orderings::check::package_files(&package, &root).expect("the files list");
    let walked = package_sources(&package, &root).expect("the package walks");
    assert!(files.contains(&package.join("src/linked.rs")), "{files:?}");
    assert!(files.contains(&package.join("notes.txt")), "{files:?}");
    assert!(
        !files
            .iter()
            .any(|path| path.starts_with(package.join("target"))),
        "{files:?}"
    );
    assert_eq!(walked[..files.len()], files[..]);
    assert!(
        walked[files.len()..]
            .iter()
            .all(|path| !files.contains(path))
    );
    assert!(walked.len() > files.len(), "{walked:?}");
}

#[test]
fn the_keyword_table_is_of_the_kernel_packages_edition() {
    for manifest in ["Cargo.toml", "ops/Cargo.toml"] {
        let text = committed(&format!("{PACKAGE}/{manifest}"));
        let editions: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix("edition = "))
            .collect();
        assert_eq!(editions, [format!("\"{}\"", super::EDITION)], "{manifest}");
    }
}

/// The model source lookup reads the module files of `crates/kestrike` by [`super::KEYWORDS`], so
/// the library target of that package has the edition `EDITION`: the `edition` of its `lib` table,
/// or of its `package` table where the `lib` table holds none.
#[test]
fn the_keyword_table_is_of_the_edition_of_the_crate_the_lookup_reads() {
    let edition = |manifest: &str| {
        let document = toml::de::DeTable::parse(manifest).expect("the manifest is TOML");
        let of = |table: &str| {
            let table = document.get_ref().get(table)?.get_ref();
            let edition = table.get("edition")?.get_ref();
            Some(edition.as_str().map(str::to_owned))
        };
        of("lib").or_else(|| of("package")).flatten()
    };
    assert_eq!(
        edition(&committed("crates/kestrike/Cargo.toml")).as_deref(),
        Some(super::EDITION)
    );
    let rows = [
        ("[package]\nedition = \"2021\"\n", Some("2021")),
        (
            "[package]\nedition = \"2024\"\n[lib]\nedition = \"2021\"\n",
            Some("2021"),
        ),
        ("[package]\nedition.workspace = true\n", None),
        ("[package]\nname = \"p\"\n", None),
    ];
    for (manifest, found) in rows {
        assert_eq!(edition(manifest).as_deref(), found, "{manifest}");
    }
}

#[test]
fn a_kernel_source_with_a_lone_carriage_return_is_refused_beside_its_crlf_control() {
    let planted = |text: &str| {
        let scratch = planted_package(&[], Some(text));
        write(&package_of(&scratch).join("src/spare.rs"), "");
        checked(&scratch, vec![])
    };
    let fed = |text: &str, end: &str| {
        text.replace("\r\n", "\u{1}")
            .replace('\r', end)
            .replace('\u{1}', "\r\n")
    };
    let rows = [
        (
            "an include behind a line comment",
            "// a\r/*\ninclude!(\"spare.rs\");\n// */\n",
            1,
        ),
        (
            "a check behind a line comment",
            "// note\rcheck!(a, c\"m\");\n",
            1,
        ),
        (
            "a path attribute behind a line comment",
            "// a\r#[path = \"spare.rs\"]\n#\u{200e}[path = \"spare.rs\"]\nmod s;\n",
            1,
        ),
        (
            "a path attribute behind a module item",
            "mod a {}\r#[path = \"spare.rs\"]\nmod m0;\n",
            1,
        ),
        (
            "between two tokens outside a comment",
            "check!(a,\rc\"m\");\n",
            1,
        ),
        ("the file's last byte", "check!(a, c\"m\");\n\r", 2),
        (
            "behind a line that ends in a carriage return and a line feed",
            "mod a {}\r\n#[path = \"spare.rs\"]\nmod m0; // a\rb\n",
            3,
        ),
    ];
    for (label, text, line) in rows {
        let (report, code) = planted(text);
        assert_eq!(code, 1, "{label}: {report:?}");
        assert_eq!(
            refusals(&report),
            [("scope file".to_owned(), format!("{AT}:{line}: {LONE}"))],
            "{label}"
        );
        assert_eq!(
            planted(&fed(text, "\r\n")),
            planted(&fed(text, "\n")),
            "{label}'s control"
        );
    }
    let (report, code) = planted(&fed(rows[0].1, "\n"));
    assert_eq!(code, 0, "{report:?}");
    assert!(refusals(&report).is_empty(), "{report:?}");
    let scanned = "#[path = \"a\u{0}b\"]\nmod m0; // a\rb\n";
    assert!(rust_tokens::read(scanned).is_ok());
    let (report, code) = planted(scanned);
    assert_eq!(code, 1, "{report:?}");
    assert_eq!(
        refusals(&report),
        [("scope file".to_owned(), format!("{AT}:2: {LONE}"))]
    );
    for end in ["\n", "\r\n"] {
        let (report, code) = planted(&fed(scanned, end));
        assert_eq!(code, 2, "{end:?}: {report:?}");
        let Value::Object(report) = report else {
            panic!("the report is an object");
        };
        assert_eq!(
            report.get("error"),
            Some(&Value::String(Text::from(
                "unreadable kernel package: the include path 'a\\x00b' holds a NUL byte"
            ))),
            "{end:?}"
        );
    }
}
