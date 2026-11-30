use kestrike_tools::json::{self, Text, Value};
use kestrike_tools::orderings::check::GENMC;
use kestrike_tools::rust_tokens;

use super::fixture::{Fixture, get, read_json, replace_entry, restore_entry};
use super::tool;

const PLANTED: &str = "verification/genmc/packages/kernels/src/planted.rs";
const CHECK: &str = "verification/genmc/packages/kernels/src/check.rs";
const AT: &str = "kernels/src/planted.rs";

fn ran(fixture: &Fixture) -> (Option<i32>, Vec<String>) {
    let run = tool(&fixture.repo, &["check"], &fixture.base);
    let printed = String::from_utf8(run.stdout).expect("UTF-8");
    let report = json::parse(&printed).expect("one JSON report");
    let Value::Array(refusals) = get(&report, "refusals") else {
        panic!("the report lists refusals: {printed}");
    };
    let messages = refusals
        .iter()
        .filter(|refusal| *get(refusal, "refusal") == Value::String(Text::from("scope file")))
        .map(|refusal| match get(refusal, "message") {
            Value::String(message) => message.to_string(),
            _ => panic!("a refusal holds a message: {printed}"),
        })
        .collect();
    (run.status.code(), messages)
}

fn planted(fixture: &Fixture, text: &str) -> (Option<i32>, Vec<String>) {
    replace_entry(&fixture.repo, PLANTED, text.as_bytes());
    ran(fixture)
}

fn read(by_pattern: usize, by_tokens: usize, message: &str, line: usize) -> String {
    format!(
        "{AT}:{line}: the pattern scan reads {by_pattern} and the tokens read {by_tokens} check! sites of the message '{message}' on this line"
    )
}

fn assert_refused(fixture: &Fixture, label: &str, row: &str, expected: &[String], control: &str) {
    let (code, messages) = planted(fixture, row);
    assert_eq!(code, Some(1), "{label}: {messages:?}");
    assert_eq!(messages, expected, "{label}");
    let (code, messages) = planted(fixture, control);
    assert_eq!(code, Some(0), "{label}'s control: {messages:?}");
    assert!(messages.is_empty(), "{label}'s control: {messages:?}");
}

#[test]
fn a_kernel_the_two_scans_read_apart_exits_1_beside_a_control_that_exits_0() {
    let fixture = Fixture::new("check-guard-rows");
    let (code, messages) = ran(&fixture);
    assert_eq!((code, messages.len()), (Some(0), 0), "{messages:?}");
    assert_refused(
        &fixture,
        "7",
        "let _ = stringify!(\"a\"r\"\\\" /* \");\ncheck!(false, c\"other\"); // */ check!(true, c\"m\");\n",
        &[read(1, 0, "m", 2)],
        "let _ = stringify!(\"a\" \"\\\" /* \");\ncheck!(false, c\"other\"); // */ check!(true, c\"m\");\n",
    );
    assert_refused(
        &fixture,
        "8",
        "let _ = stringify!(r#x\u{301}r\"\\\" /* \");\ncheck!(false, c\"x\"); // */ check!(true, c\"declared\");\n",
        &[read(1, 0, "declared", 2)],
        "let _ = stringify!(r#x\u{301} \"\\\" /* \");\ncheck!(false, c\"x\"); // */ check!(true, c\"declared\");\n",
    );
    let verify = "macro_rules! verify { ($c:expr, $m:literal) => { check!($c, $m) }; }\n";
    let shared = format!(
        "{AT}:2: the pattern scan credits the check! message 'declared' at this line and the tokens do not: another invocation stands on line 2"
    );
    assert_refused(
        &fixture,
        "12",
        &format!("{verify}check!(a(), c\"declared\"); verify!(b(), c\"other\");\n"),
        std::slice::from_ref(&shared),
        &format!("{verify}check!(a(), c\"declared\");\nverify!(b(), c\"other\");\n"),
    );
    let check =
        String::from_utf8(std::fs::read(fixture.repo.join(CHECK)).expect("reads")).expect("UTF-8");
    replace_entry(
        &fixture.repo,
        CHECK,
        format!("{check}pub(crate) use check as verify;\n").as_bytes(),
    );
    let import = "use crate::check::verify;\n";
    assert_refused(
        &fixture,
        "12 by an alias",
        &format!("{import}check!(a(), c\"declared\"); verify!(b(), c\"other\");\n"),
        std::slice::from_ref(&shared),
        &format!("{import}check!(a(), c\"declared\");\nverify!(b(), c\"other\");\n"),
    );
    restore_entry(&fixture.repo, CHECK);
    for (label, row, line) in [
        ("13", "stringify!(check!(a, c\"x\"));\n", 1),
        ("13 across lines", "stringify!(\ncheck!(a, c\"x\"));\n", 2),
    ] {
        assert_refused(
            &fixture,
            label,
            row,
            &[read(1, 0, "x", line)],
            "check!(a, c\"x\");\n",
        );
    }
    assert_refused(
        &fixture,
        "14",
        "check!(true, c\"first\"); crate::check::\ncheck!(false, c\"second\");\n",
        &[read(0, 1, "second", 1)],
        "check!(true, c\"first\");\ncrate::check::check!(false, c\"second\");\n",
    );
    assert_refused(
        &fixture,
        "15",
        "check!(state == c\"wanted\");\n",
        &[read(1, 0, "wanted", 1)],
        "check!(state, c\"wanted\");\n",
    );
}

#[test]
fn a_frontmatter_block_exits_1_with_the_readers_refusal() {
    let fixture = Fixture::new("check-guard-frontmatter");
    let checks = "check!(a, c\"one\");\ncheck!(b, c\"two\");\n";
    let block = "---\n/*\n---\n";
    for (label, lead, line) in [
        ("at the start", "", 1),
        ("behind a byte order mark", "\u{feff}", 1),
        ("behind a dropped first line", "#!/usr/bin/env kernel\n", 2),
    ] {
        let text = format!("{lead}{block}{checks}");
        let refusal = rust_tokens::read(&text).expect_err("the reader refuses the block");
        assert_eq!(refusal.line(), line, "{label}");
        let (code, messages) = planted(&fixture, &text);
        assert_eq!(code, Some(1), "{label}: {messages:?}");
        assert_eq!(
            messages,
            [format!(
                "{AT}:{line}: the token reader refuses the kernel source: {}",
                refusal.reason()
            )],
            "{label}"
        );
    }
    let blank = "\n\n\n";
    for (label, lead) in [
        ("at the start", ""),
        ("behind a byte order mark", "\u{feff}"),
    ] {
        let (code, messages) = planted(&fixture, &format!("{lead}{blank}{checks}"));
        assert_eq!(code, Some(0), "{label}'s control: {messages:?}");
        assert!(messages.is_empty(), "{label}'s control: {messages:?}");
    }
    let (code, messages) = planted(&fixture, &format!("#!/usr/bin/env kernel\n{blank}{checks}"));
    assert_eq!(code, Some(1), "{messages:?}");
    let first_line = |message: &str, line: usize| {
        format!(
            "{AT}:{line}: the tokens credit the check! message '{message}' at this line and the pattern scan does not: the text starts with `#!` and not with `#![`"
        )
    };
    assert_eq!(messages, [first_line("one", 5), first_line("two", 6)]);
    let (code, messages) = planted(&fixture, &format!("\u{feff}{checks}"));
    assert_eq!(code, Some(1), "{messages:?}");
    assert_eq!(messages, [read(0, 1, "one", 1)]);
    let repeated = "check!(a, c\"one\");\ncheck!(b, c\"one\");\n";
    let shebang = "#!/usr/bin/env kernel\n";
    let text = format!("{shebang}{block}{repeated}");
    let refusal = rust_tokens::read(&text).expect_err("the reader refuses the block");
    assert_eq!(refusal.line(), 2);
    let (code, messages) = planted(&fixture, &text);
    assert_eq!(code, Some(1), "{messages:?}");
    assert_eq!(
        messages,
        [format!(
            "{AT}:2: the token reader refuses the kernel source: {}",
            refusal.reason()
        )]
    );
    let (code, messages) = planted(&fixture, &format!("{shebang}{blank}{repeated}"));
    assert_eq!(code, Some(0), "{messages:?}");
    assert!(messages.is_empty(), "{messages:?}");
}

#[test]
fn a_case_whose_kernel_file_is_no_compared_source_exits_1() {
    let fixture = Fixture::new("check-guard-coverage");
    let mut declared = read_json(&fixture.repo.join(GENMC));
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = object.get_mut("cases") else {
        panic!("the declaration holds cases");
    };
    let Some(Value::Object(case)) = cases.get_mut("join-earlydetach") else {
        panic!("the declaration holds join-earlydetach");
    };
    case.insert("file", Value::String(Text::from("../k.rs")));
    replace_entry(&fixture.repo, GENMC, json::line(&declared).as_bytes());
    let (code, messages) = ran(&fixture);
    assert_eq!(code, Some(1), "{messages:?}");
    assert_eq!(
        messages,
        [
            "the GenMC case 'join-earlydetach' names the kernel file '../k.rs', which is no source the token comparison reads"
        ]
    );
    restore_entry(&fixture.repo, GENMC);
    let (code, messages) = ran(&fixture);
    assert_eq!((code, messages.len()), (Some(0), 0), "{messages:?}");
}
