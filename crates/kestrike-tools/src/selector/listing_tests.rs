//! These tests check `parse_listing` against the rows `parse_listing` of `listing_recorded.json`, whose
//! first member names the commit, the interpreter, the machine, the recorder's command with its program,
//! and each file the recorder loaded with its blob. A row holds a listing's text and source, the Python
//! case it comes from or `composed`, and the script's result: the targets with their names, a refusal's
//! code and reason, or the class of the exception raised. The `stated` member names the difference between
//! the result of `parse_listing` and the script's.

use std::sync::LazyLock;

use super::{line_at, parse_listing};
use crate::heap;
use crate::json::{self, Integer, Object, Value};
use crate::selector::{Error, INVENTORY_MISMATCH, TOOL_FAILURE};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("listing_recorded.json"))
        .expect("the recorded document is JSON")
});

/// `RULES` names, for each rule of `parse_listing`, the rows that hold it; each row stands under one rule.
const RULES: [(&str, &[&str]); 10] = [
    (
        "names",
        &[
            "a bench line",
            "a name behind blanks",
            "the suffix alone",
            "the suffix behind one character",
            "a name that holds a header",
            "a name that holds a footer",
            "a line break of splitlines inside a name",
            "returns as line ends",
            "a test line with text behind the suffix",
        ],
    ),
    (
        "footers",
        &[
            "a footer with a non-ASCII digit",
            "a footer with a digit assigned after Unicode 13.0",
            "a footer with a superscript",
            "a footer behind blanks",
            "a footer with a blank behind it",
            "footers of each number",
            "a footer with leading zeros",
            "a footer whose benchmark count is no decimal",
            "a footer whose benchmark count passes 4300 digits",
            "a footer whose benchmark count is a digit assigned after Unicode 13.0",
            "a footer of 4300 digits",
            "two doc-tests footers that sum to 4300 digits",
        ],
    ),
    (
        "two footers",
        &[
            "two footers before any header",
            "a header met twice with two footers",
            "a second footer of 4301 digits",
            "a doc-tests target with three footers",
            "a doc-tests target with two footers",
            "a sum past 4300 digits, then two footers",
            "a doubled footer of the supervisor",
        ],
    ),
    (
        "headers",
        &[
            "a header met twice with one footer",
            "a Running header with blanks around it",
            "a malformed Running line",
            "a doc-tests header with no crate",
            "the asan listing",
            "the asan ignored listing",
            "an earlier target met again behind another",
        ],
    ),
    (
        "headerless",
        &[
            "a headerless loom listing",
            "a headerless loom ignored listing",
            "a headerless ordinary ignored listing",
            "a footer alone",
            "another source",
            "an unassigned code point in a headerless listing",
        ],
    ),
    (
        "missing footer",
        &[
            "a listing cut by a kill",
            "a header alone",
            "the first target decides",
            "a sum past 4300 digits behind a target that lacks its footer",
        ],
    ),
    (
        "miscount",
        &[
            "a footer one short",
            "a header met twice",
            "a miscount ahead of a repeat",
            "a doc-tests target with a miscounted sum",
        ],
    ),
    (
        "repeats",
        &[
            "a name twice in a loom listing",
            "a name twice in a miri listing",
            "a native chain judge id twice in the asan listing: native::chain_tests::real::the_real_case_inventory_is_frozen",
            "a native chain judge id twice in the asan listing: native::chain_tests::real::the_native_judge_accepts_exact_boundaries_and_rejects_changed_custody",
            "a native chain judge id twice in the asan listing: native::chain_tests::real::the_native_judge_refuses_aggregate_completion_missing_boundaries_and_duplicates",
            "a native chain judge id twice in the asan listing: native::chain_tests::the_invalid_contract_judge_requires_a_fatal_asan_report_and_the_free_shim_frame",
            "names twice and thrice",
            "a repeat in a second target",
            "an assigned nonprintable code point in a name listed twice",
            "an unassigned code point in a name listed twice",
        ],
    ),
    (
        "targets",
        &[
            "an empty text",
            "a loom ignored listing",
            "a miri listing that omits a test",
            "an empty miri listing",
            "a headed loom listing",
            "a publication listing",
            "an empty loom ignored listing",
            "the doc-tests part of a listing",
            "an ignored listing with a doc-tests target",
            "an ignored listing of the supervisor",
            "the ignored listing of a build without a module",
            "a loom ignored listing of one name",
            "the ordinary ignored listing of the registry cases",
            "one name once in each of two targets",
            "an empty miri ignored listing",
            "the miri listing",
            "the miri ignored listing",
            "a miri ignored listing with a selected id",
            "the asan listing without native::chain_tests::real::the_real_case_inventory_is_frozen",
            "the asan listing with native::chain_tests::real::the_real_case_inventory_is_frozen ignored",
            "the asan ignored listing with native::chain_tests::real::the_real_case_inventory_is_frozen",
            "the asan listing without native::chain_tests::real::the_native_judge_accepts_exact_boundaries_and_rejects_changed_custody",
            "the asan listing with native::chain_tests::real::the_native_judge_accepts_exact_boundaries_and_rejects_changed_custody ignored",
            "the asan ignored listing with native::chain_tests::real::the_native_judge_accepts_exact_boundaries_and_rejects_changed_custody",
            "the asan listing without native::chain_tests::real::the_native_judge_refuses_aggregate_completion_missing_boundaries_and_duplicates",
            "the asan listing with native::chain_tests::real::the_native_judge_refuses_aggregate_completion_missing_boundaries_and_duplicates ignored",
            "the asan ignored listing with native::chain_tests::real::the_native_judge_refuses_aggregate_completion_missing_boundaries_and_duplicates",
            "the asan listing without native::chain_tests::the_invalid_contract_judge_requires_a_fatal_asan_report_and_the_free_shim_frame",
            "the asan listing with native::chain_tests::the_invalid_contract_judge_requires_a_fatal_asan_report_and_the_free_shim_frame ignored",
            "the asan ignored listing with native::chain_tests::the_invalid_contract_judge_requires_a_fatal_asan_report_and_the_free_shim_frame",
            "a loom listing of one name",
        ],
    ),
    (
        "faults",
        &[
            "a footer of 4301 digits",
            "a footer of 4301 digits that open with zeros",
            "two doc-tests footers that sum past 4300 digits",
            "a lone surrogate in a name",
            "a lone surrogate in a header",
            "a lone surrogate in a line no rule takes",
            "a lone surrogate behind characters of each width",
        ],
    ),
];

type Parsed = Result<Vec<(String, Vec<String>)>, Error>;

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    member(value, key).unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object.get(key)
}

fn text_of(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text
}

fn str_of(value: &Value) -> &str {
    text_of(value).to_str().expect("a text of scalar values")
}

fn rows() -> &'static [Value] {
    let Value::Array(rows) = at(&RECORDED, "parse_listing") else {
        panic!("the recorded document holds the rows parse_listing");
    };
    rows
}

fn row(name: &str) -> &'static Value {
    rows()
        .iter()
        .find(|row| str_of(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the recorded document holds the row {name}"))
}

fn rule(name: &str) -> &'static [&'static str] {
    RULES
        .iter()
        .find(|(rule, _)| *rule == name)
        .map(|(_, rows)| *rows)
        .unwrap_or_else(|| panic!("the rule {name}"))
}

fn parsed(name: &str) -> Parsed {
    let row = row(name);
    parse_listing(text_of(at(row, "text")), str_of(at(row, "source")))
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn written(result: &Parsed) -> Value {
    let mut out = Object::new();
    match result {
        Ok(targets) => out.insert(
            "targets",
            Value::Array(
                targets
                    .iter()
                    .map(|(target, names)| {
                        Value::Array(vec![
                            string(target),
                            Value::Array(names.iter().map(|name| string(name)).collect()),
                        ])
                    })
                    .collect(),
            ),
        ),
        Err(Error::Refused(refusal)) => {
            let mut refused = Object::new();
            let code =
                u64::try_from(refusal.code()).expect("a refusal's code is no negative number");
            refused.insert("code", Value::Integer(Integer::from(code)));
            refused.insert("reason", Value::String(refusal.reason().clone()));
            out.insert("refused", Value::Object(refused));
        }
        Err(Error::Fault(sentence)) => out.insert("fault", Value::String(sentence.clone())),
    }
    Value::Object(out)
}

/// For each row of the rule `name`, `holds` calls `shape` on the row's `script` value. Where the row
/// lacks `stated`, `holds` then asserts that the written result of `parse_listing` equals `script`. It
/// returns the count of rows compared.
fn holds(name: &str, shape: impl Fn(&Value)) -> usize {
    let mut compared = 0;
    for row_name in rule(name) {
        let row = row(row_name);
        let script = at(row, "script");
        shape(script);
        if member(row, "stated").is_none() {
            assert_eq!(written(&parsed(row_name)), *script, "the row {row_name}");
            compared += 1;
        }
    }
    compared
}

fn targets(script: &Value) {
    assert!(member(script, "targets").is_some(), "{script:?}");
}

fn refused_with(code: i32, words: &'static str) -> impl Fn(&Value) {
    move |script| {
        let refused = at(script, "refused");
        assert_eq!(
            *at(refused, "code"),
            Value::Integer(Integer::from(u64::try_from(code).expect("a code")))
        );
        let reason = str_of(at(refused, "reason"));
        assert!(reason.contains(words), "{reason:?} holds {words:?}");
    }
}

/// The head's `loaded` names the blob of `scripts/select-tests.py` that the rows were recorded from, as
/// 40 lowercase hexadecimal digits; the file at that path holds the cut library, so the rows stand for
/// the recorded blob.
#[test]
fn the_tree_s_script_is_the_blob_the_rows_were_recorded_from() {
    let Value::Array(loaded) = at(at(&RECORDED, "recorded"), "loaded") else {
        panic!("the head names the loaded files");
    };
    let named = loaded
        .iter()
        .find(|file| str_of(at(file, "path")) == "scripts/select-tests.py")
        .expect("the head names the script's blob");
    let blob = str_of(at(named, "blob"));
    assert!(
        blob.len() == 40
            && blob
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "{blob}"
    );
}

#[test]
fn each_recorded_listing_stands_under_one_rule() {
    let named: Vec<&str> = RULES
        .iter()
        .flat_map(|(_, rows)| rows.iter().copied())
        .collect();
    let recorded: Vec<&str> = rows().iter().map(|row| str_of(at(row, "name"))).collect();
    for name in &recorded {
        let count = named.iter().filter(|listed| *listed == name).count();
        assert_eq!(count, 1, "the row {name} stands under {count} rules");
    }
    assert_eq!(named.len(), recorded.len());
}

#[test]
fn a_line_that_ends_with_the_suffix_names_a_test_as_it_stands() {
    assert_eq!(holds("names", targets), rule("names").len());
}

#[test]
fn a_footer_of_unicode_digits_counts_its_target_s_tests() {
    let shape = |script: &Value| {
        if member(script, "targets").is_none() {
            let reason = str_of(at(at(script, "refused"), "reason"));
            assert!(
                reason.contains(" lacks ") || reason.contains(" counts "),
                "{reason}"
            );
        }
    };
    assert_eq!(holds("footers", shape), rule("footers").len());
}

#[test]
fn a_second_footer_is_refused_outside_a_doc_tests_target() {
    let shape = |script: &Value| {
        if member(script, "targets").is_none() {
            refused_with(TOOL_FAILURE, " prints two test count footers for ")(script);
        }
    };
    assert_eq!(holds("two footers", shape), rule("two footers").len());
}

#[test]
fn a_header_makes_its_target_current() {
    assert_eq!(holds("headers", |_: &Value| {}), rule("headers").len());
    let Ok(found) = parsed("the asan listing") else {
        panic!("the asan listing parses");
    };
    let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["spdk_sys", "kestrike", "net_unit", "failover_unit"]);
}

#[test]
fn a_line_ahead_of_every_header_is_refused() {
    let shape = refused_with(TOOL_FAILURE, " before any Running header");
    assert_eq!(holds("headerless", shape), rule("headerless").len() - 1);
}

#[test]
fn a_target_without_a_footer_is_refused() {
    let shape = refused_with(TOOL_FAILURE, " lacks the test count footer for ");
    assert_eq!(holds("missing footer", shape), rule("missing footer").len());
}

#[test]
fn a_footer_count_other_than_the_count_of_names_is_refused() {
    let shape = refused_with(TOOL_FAILURE, " but lists ");
    assert_eq!(holds("miscount", shape), rule("miscount").len());
}

#[test]
fn a_name_listed_twice_in_a_target_is_an_inventory_mismatch() {
    let shape = refused_with(INVENTORY_MISMATCH, " twice in ");
    assert_eq!(holds("repeats", shape), rule("repeats").len() - 1);
}

#[test]
fn each_listing_returns_its_targets_in_order() {
    assert_eq!(holds("targets", targets), rule("targets").len());
}

fn fault(sentence: &str) -> Parsed {
    Err(Error::Fault(Text::from(sentence)))
}

fn raised(name: &str) -> &'static str {
    str_of(at(at(row(name), "script"), "raised"))
}

/// The script raises `ValueError` at `int` for a footer count of 4,301 digits, and at the reason's
/// formatting for a summed count of that many; `parse_listing` faults in its own words at the same points.
#[test]
fn a_count_past_4300_digits_is_a_fault_where_the_script_raises() {
    let integer = "--list counts the tests of kestrike in no integer: a string of 4301 digits passes the limit of 4300 for integer conversion";
    for name in [
        "a footer of 4301 digits",
        "a footer of 4301 digits that open with zeros",
    ] {
        assert_eq!(raised(name), "ValueError");
        assert_eq!(parsed(name), fault(integer), "{name}");
    }
    let sum = "two doc-tests footers that sum past 4300 digits";
    assert_eq!(raised(sum), "ValueError");
    assert_eq!(
        parsed(sum),
        fault("--list counts the tests of doc:kestrike in a sum past 4300 digits")
    );
}

/// The script returns targets for a text that holds a lone surrogate; `parse_listing` faults at the
/// first line that holds one.
#[test]
fn a_line_that_holds_a_lone_surrogate_is_a_fault() {
    for (name, sentence) in [
        (
            "a lone surrogate in a name",
            r"--list holds a lone surrogate in kestrike: '\ud800: test'",
        ),
        (
            "a lone surrogate in a header",
            r"--list holds a lone surrogate in <listing>: '     Running unittests src/lib.rs (target/debug/deps/\udc80-01)'",
        ),
        (
            "a lone surrogate in a line no rule takes",
            r"--list holds a lone surrogate in kestrike: '\udfff'",
        ),
        (
            "a lone surrogate behind characters of each width",
            "--list holds a lone surrogate in kestrike: 'bad\u{e9}\u{6c34}\u{1f600}\\udfff!'",
        ),
    ] {
        targets(at(row(name), "script"));
        assert_eq!(parsed(name), fault(sentence), "{name}");
    }
}

/// U+0378 is unassigned in Unicode 13.0: the script's reason escapes it, and `python::repr` writes it as
/// it is.
#[test]
fn an_unassigned_code_point_is_written_as_it_is_in_a_list_of_names() {
    for (name, code, reason) in [
        (
            "an unassigned code point in a name listed twice",
            INVENTORY_MISMATCH,
            "--list lists [{}] twice in kestrike",
        ),
        (
            "an unassigned code point in a headerless listing",
            TOOL_FAILURE,
            "--list lists [{}] before any Running header",
        ),
    ] {
        let script = reason.replace("{}", r"'\u0378'");
        refused_with(code, "")(at(row(name), "script"));
        assert_eq!(
            str_of(at(at(at(row(name), "script"), "refused"), "reason")),
            script
        );
        let Err(Error::Refused(refusal)) = parsed(name) else {
            panic!("{name} is refused");
        };
        assert_eq!(refusal.code(), code);
        assert_eq!(
            *refusal.reason(),
            reason.replace("{}", "'\u{378}'").as_str()
        );
    }
}

/// `SLACK` holds up to two fresh search caches of `FOOTER`, which a thread makes where another thread holds
/// the shared one.
const SLACK: usize = 64 << 10;

#[test]
fn four_mib_behind_an_early_refusal_ask_at_most_a_slack_and_behind_a_fault_nothing() {
    let texts = |suffix: &str| {
        let mut refused = Text::from("a: test\n1 test, 0 benchmarks\n1 test, 0 benchmarks\n");
        refused.push_str(suffix);
        let mut faulted = Text::from("a: test\nb");
        faulted
            .push_code_point(0xdfff)
            .expect("a surrogate is a code point");
        faulted.push_str("\n");
        faulted.push_str(suffix);
        [refused, faulted]
    };
    let short = texts(&"x\n".repeat(10));
    let long = texts(&"x\n".repeat(2 << 20));
    for (arm, (short, long)) in short.iter().zip(&long).enumerate() {
        let warmed = parse_listing(short, "--list");
        let (found_short, asked_short) = heap::asked(|| parse_listing(short, "--list"));
        let (found_long, asked_long) = heap::asked(|| parse_listing(long, "--list"));
        assert!(found_short.is_err(), "{found_short:?}");
        assert_eq!(found_short, warmed);
        assert_eq!(found_short, found_long);
        if arm == 0 {
            assert!(
                asked_long <= asked_short + SLACK,
                "{asked_long} > {asked_short} + {SLACK}"
            );
        } else {
            assert_eq!(asked_short, asked_long);
        }
    }
}

#[test]
fn line_at_reads_no_code_point_past_its_line() {
    let codes = "ab\u{e9}\n"
        .chars()
        .map(u32::from)
        .chain(std::iter::from_fn(|| {
            panic!("line_at reads a code point past the line")
        }));
    assert_eq!(line_at(codes, 0..4), Text::from("ab\u{e9}"));
}

const HEAD: &str = "{\"commit\": \"d53aec6deb7cc7561e47ce2677a48df2c5399f05\", \
    \"interpreter\": \"CPython 3.9.25\", \"architecture\": \"aarch64\", \
    \"command\": [\"python3\", \"-I\", \"-B\", \"-c\", \"<program>\", \
    \"d53aec6deb7cc7561e47ce2677a48df2c5399f05\"], \
    \"loaded\": [{\"path\": \"scripts/rust-lane.sh\", \
    \"blob\": \"6317962a640b27c4fd9409834ab7e61f0e76aa01\"}, \
    {\"path\": \"scripts/select-tests.py\", \
    \"blob\": \"84629a5c5fe63e1706d18a49f043febe83d628e3\"}, \
    {\"path\": \"scripts/test-inventory.json\", \
    \"blob\": \"1f2cbda455125d9f6ae4ee1ec1dea054e6effdb6\"}, \
    {\"path\": \"scripts/test-registry.json\", \
    \"blob\": \"ebb4c627ebae623cd59336bcc70fc7532ed17f5a\"}, \
    {\"path\": \"scripts/test-select-tests.py\", \
    \"blob\": \"90f8d3d03a5f3b6c3329306b9ad2fe54a11a14ab\"}, \
    {\"path\": \"scripts/verify-receipts.py\", \
    \"blob\": \"8fff930e2d2b78ac0d9b951514e846dfb4b4e927\"}, \
    {\"path\": \"verification/obligations.json\", \
    \"blob\": \"ed65450863e9f17837dd5171281cbec33f544023\"}], \
    \"program\": \"d9cce9c996b607d62c0fa8219b762aed20259caea05c847de7c75e89c5b0c024\"}";

#[test]
fn the_head_pins_the_commit_the_interpreter_the_machine_each_blob_and_the_program() {
    use sha2::{Digest, Sha256};
    let Value::Object(head) = at(&RECORDED, "recorded") else {
        panic!("the head is a map");
    };
    let program = Sha256::digest(str_of(at(at(&RECORDED, "recorded"), "program")).as_bytes());
    let mut pinned = head.clone();
    pinned.insert(
        "program",
        Value::String(Text::from(crate::python::hex(&program))),
    );
    assert_eq!(json::line(&Value::Object(pinned)), HEAD);
}
