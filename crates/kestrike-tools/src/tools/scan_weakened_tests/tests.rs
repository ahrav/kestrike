use super::digits::integer;
use super::hunks::{Hunk, hunks, paired};
use super::inventory::inventory_changes;
use super::patterns::*;
use super::tree::records;
use super::{Failure, Shown};
use crate::python::isdigit as is_digits;

type Cases = &'static [(
    &'static str,
    &'static [(&'static str, Option<&'static str>)],
)];

fn check(pattern: &Pattern, group: &str, cases: Cases) {
    for (text, expected) in cases {
        let found: Vec<(&str, Option<&str>)> = pattern
            .captures(text.as_bytes())
            .map(|found| {
                let whole = text_of(found.get(0).expect("group 0 is the match"));
                let value = if group == "1" {
                    found.get(1)
                } else {
                    found.name(group)
                };
                (whole, value.map(text_of))
            })
            .collect();
        assert_eq!(found, *expected, "{text:?}");
    }
}

#[test]
fn the_preemption_bound_pattern_matches_the_inputs_of_the_scan() {
    check(
        &PREEMPTION_BOUND,
        "value",
        &[
            (
                "    builder.preemption_bound = Some(3);",
                &[("preemption_bound = Some(3)", Some("3"))],
            ),
            (
                "    b.preemption_bound = Some(3 /* x */);",
                &[("preemption_bound = Some(3 /* x */)", Some("3"))],
            ),
            (
                "    builder.preemption_bound = Some(PREEMPTION_BOUND);",
                &[],
            ),
            (
                "x.preemption_bound=Some( 1_0 )",
                &[("preemption_bound=Some( 1_0 )", Some("1_0"))],
            ),
        ],
    );
}

#[test]
fn the_max_branches_pattern_matches_the_inputs_of_the_scan() {
    check(
        &MAX_BRANCHES,
        "value",
        &[
            (
                "    builder.max_branches = 10_000;",
                &[("max_branches = 10_000", Some("10_000"))],
            ),
            (
                "    b.max_branches = 10 /* cap */;",
                &[("max_branches = 10", Some("10"))],
            ),
            ("    max_branches = 5_000 * 4;", &[]),
            ("f(max_branches = 7, 2)", &[("max_branches = 7", Some("7"))]),
            ("max_branches = 9x;", &[]),
            (
                "max_branches = 9x; max_branches = 3;",
                &[("max_branches = 3", Some("3"))],
            ),
            (
                "max_branches\x1c=\x1c9;",
                &[("max_branches\x1c=\x1c9", Some("9"))],
            ),
        ],
    );
}

#[test]
fn the_const_budget_pattern_matches_the_inputs_of_the_scan() {
    check(
        &CONST_BUDGET,
        "value",
        &[
            (
                "const SEEDS: u64 = 48;",
                &[("const SEEDS: u64 = 48", Some("48"))],
            ),
            (
                "const ROOTS: [u64; 3] = [1, 2, 3];",
                &[("const ROOTS: [u64; 3", Some("3"))],
            ),
            (
                "const MOD_ROOTS: [&str; 4] = [\"a\", \"b\", \"c\", \"d\"];",
                &[],
            ),
            (
                "const S19_ROOTS: [u32; 3] = [",
                &[("const S19_ROOTS: [u32; 3", Some("3"))],
            ),
            (
                "const PREEMPTION_BOUND: usize = 9;",
                &[("const PREEMPTION_BOUND: usize = 9", Some("9"))],
            ),
            ("const SEEDS: u64 = 0x40;", &[]),
            ("const SEEDS: u64 = \u{b2};", &[]),
            ("const SEEDS: u64 = 4\u{b2};", &[]),
            (
                "const SEEDS: u64 = 48 /* x */ ;",
                &[("const SEEDS: u64 = 48", Some("48"))],
            ),
        ],
    );
}

#[test]
fn the_named_bound_pattern_matches_the_inputs_of_the_scan() {
    check(
        &NAMED_BOUND,
        "value",
        &[
            (
                "    builder.preemption_bound = Some(PREEMPTION_BOUND);",
                &[("preemption_bound = Some(PREEMPTION_BOUND", None)],
            ),
            (
                "    builder.preemption_bound = Some(bound);",
                &[("preemption_bound = Some(bound", None)],
            ),
            (
                "preemption_bound = Some(LOW) ;",
                &[("preemption_bound = Some(LOW", None)],
            ),
            ("preemption_bound = Some(LOW + 1)", &[]),
            ("preemption_bound = Some(3)", &[]),
            (
                "x.preemption_bound = Some(preemption_bound = Some(LOW));",
                &[("preemption_bound = Some(LOW", None)],
            ),
        ],
    );
}

#[test]
fn the_reason_pattern_matches_the_inputs_of_the_scan() {
    check(
        &REASON,
        "value",
        &[
            ("#[ignore = \"slow\"]", &[("ignore = \"slow\"", None)]),
            (
                concat!(
                    "#[cfg_attr(miri, ",
                    "ignore = \"a \\\"quoted\\\" ] reason\")]"
                ),
                &[("ignore = \"a \\\"quoted\\\" ] reason\"", None)],
            ),
            (concat!("#[cfg_attr(miri, ", "ignore)]"), &[]),
        ],
    );
}

#[test]
fn the_timeout_minutes_pattern_matches_the_inputs_of_the_scan() {
    check(
        &TIMEOUT_MINUTES,
        "value",
        &[
            (
                "    timeout-minutes: 15",
                &[("timeout-minutes: 15", Some("15"))],
            ),
            (
                "    timeout-minutes: 15 # fifteen",
                &[("timeout-minutes: 15", Some("15"))],
            ),
            ("timeout-minutes:20", &[("timeout-minutes:20", Some("20"))]),
        ],
    );
}

#[test]
fn the_deadline_pattern_matches_the_inputs_of_the_scan() {
    check(
        &DEADLINE,
        "value",
        &[
            (
                "  step check deadline 25m cargo check",
                &[("deadline 25m", Some("25"))],
            ),
            ("deadline 5ms", &[]),
            ("deadline  30m", &[("deadline  30m", Some("30"))]),
        ],
    );
}

#[test]
fn the_timeout_pattern_matches_the_inputs_of_the_scan() {
    check(
        &TIMEOUT,
        "value",
        &[
            (
                "    run: exec timeout --kill-after=30s 5m make",
                &[("timeout --kill-after=30s 5m", Some("5"))],
            ),
            ("timeout 5m", &[("timeout 5m", Some("5"))]),
            (
                "timeout --kill-after=30s 7m 9m",
                &[("timeout --kill-after=30s 7m", Some("7"))],
            ),
        ],
    );
}

#[test]
fn the_inventory_text_budget_pattern_matches_the_inputs_of_the_scan() {
    check(
        &INVENTORY_TEXT_BUDGET,
        "value",
        &[
            (
                "^a: depth: 6 actions 40$",
                &[("depth: 6", Some("6")), ("actions 40", Some("40"))],
            ),
            ("^f: cycles 9$", &[("cycles 9", Some("9"))]),
            ("^a: depth: 6 actions 40?$", &[("depth: 6", Some("6"))]),
            (
                "^a: depth: 5[0-9] actions 40$",
                &[("actions 40", Some("40"))],
            ),
            (
                "^a: depth: 3 depth: 5$",
                &[("depth: 3", Some("3")), ("depth: 5", Some("5"))],
            ),
            ("depth: 4", &[("depth: 4", Some("4"))]),
        ],
    );
}

#[test]
fn the_assert_pattern_matches_the_inputs_of_the_scan() {
    check(
        &ASSERT,
        "value",
        &[
            ("    assert!(true);", &[("assert!", None)]),
            ("    assert_eq!(1, 1);", &[("assert_eq!", None)]),
            ("debug_assert!(x)", &[]),
            ("reassert!(x)", &[]),
        ],
    );
}

#[test]
fn the_digits_pattern_matches_the_inputs_of_the_scan() {
    check(
        &DIGITS,
        "value",
        &[
            ("Some(10_000)", &[("10_000", None)]),
            ("x9_y", &[("9_", None)]),
            ("٣٤_1", &[("٣٤_1", None)]),
        ],
    );
}

#[test]
fn the_hunk_pattern_matches_the_inputs_of_the_scan() {
    check(
        &HUNK,
        "1",
        &[
            ("@@ -1 +1 @@", &[("@@ -1 +1 @@", Some("1"))]),
            ("@@ -3,2 +4,0 @@ fn f()", &[("@@ -3,2 +4,0 @@", Some("4"))]),
            ("@@ -1 +1,2 @@", &[("@@ -1 +1,2 @@", Some("1"))]),
            (" @@ -1 +1 @@", &[]),
        ],
    );
}

#[test]
fn the_aliasing_pattern_matches_the_inputs_of_the_scan() {
    check(
        &ALIASING,
        "value",
        &[
            ("qualified.lane", &[(".", None)]),
            ("rows[b]", &[("[", None), ("]", None)]),
            ("plain", &[]),
        ],
    );
}

#[test]
fn the_scope_pattern_matches_the_inputs_of_the_scan() {
    check(
        &SCOPE,
        "value",
        &[
            (
                "mod a {\nfn x() {}\n}",
                &[("mod a {", None), ("{", None), ("}", None), ("}", None)],
            ),
            ("mod r#kind {\n}", &[("mod r#kind {", None), ("}", None)]),
            ("impl H {\n}", &[("{", None), ("}", None)]),
            ("mod tests;", &[]),
        ],
    );
}

#[test]
fn a_digit_outside_ascii_counts_by_its_offset_in_its_run_modulo_ten() {
    let read = |digits: &str| integer(digits).expect("the digits read").to_string();
    assert_eq!(read("10_000"), "10000");
    assert_eq!(read("\u{663}\u{664}_1"), "341");
    assert_eq!(read("\u{1d7ce}\u{1d7d9}\u{1d7e2}"), "10");
    assert_eq!(read("\u{ff19}\u{966}"), "90");
}

#[test]
fn a_run_of_more_than_4300_digits_refuses_and_4300_reads() {
    assert!(integer(&"1".repeat(4300)).is_ok());
    let error = integer(&format!("{}_1", "0".repeat(4300))).expect_err("the run passes the limit");
    assert!(matches!(error, Failure::Digits(4301)), "{error:?}");
}

#[test]
fn a_run_with_a_digit_outside_nd_or_no_digit_is_refused() {
    use crate::python::{DigitsError, int_digits};
    assert_eq!(
        int_digits("1\u{b2}").map(|_| ()),
        Err(DigitsError::NotDecimal('\u{b2}'))
    );
    assert_eq!(int_digits("__").map(|_| ()), Err(DigitsError::Empty));
    assert!(matches!(integer("1\u{b2}"), Err(Failure::Refused(_))));
    assert!(matches!(integer("__"), Err(Failure::Refused(_))));
}

#[test]
fn an_id_is_digits_by_the_decimal_and_other_digit_code_points() {
    let digits = |text: &str| is_digits(text.chars().map(u32::from));
    assert!(digits("1") && digits("\u{663}") && digits("\u{b2}") && digits("\u{2460}\u{1f10a}"));
    assert!(!digits("") && !digits("1a") && !digits("\u{bc}") && !digits("\u{2469}"));
}

#[test]
fn a_diff_yields_each_hunk_with_its_removed_lines_and_numbered_added_lines() {
    let lines = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-a\n+b\n+c\n@@ -5 +6 @@\n-d\n\\ end\n";
    let found = hunks(lines.split('\n')).expect("the diff reads");
    assert_eq!(
        found,
        [hunk(&["a"], &[(1, "b"), (2, "c")]), hunk(&["d"], &[])]
    );
}

#[test]
fn a_new_item_pairs_with_the_earliest_unpaired_old_item_of_its_key() {
    let (pairs, unpaired) = paired(
        [("k", 1), ("j", 2), ("k", 3), ("k", 4)],
        [("k", 10), ("m", 11), ("k", 12)],
    );
    assert_eq!(pairs, [(1, 10), (3, 12)]);
    assert_eq!(unpaired, [("k", 4), ("j", 2)]);
}

#[test]
fn an_inventory_reports_falls_absences_and_rises_in_document_order() {
    let old = r#"{"rows": [{"id": "a", "seeds": 5, "bound": "depth: 4 cycles 2"}], "deadline_seconds": 3}"#;
    let new = r#"{"rows": [{"id": "a", "seeds": 4, "bound": "depth: 5"}], "deadline_seconds": 9}"#;
    let found: Vec<(String, String)> = inventory_changes(old, new)
        .expect("the inventories compare")
        .into_iter()
        .map(|change| {
            (
                format!("{} {}", change.class.as_str(), change.name),
                format!("{} -> {}", change.old, change.new),
            )
        })
        .collect();
    let row = |kind: &str, name: &str, values: &str| (format!("{kind} {name}"), values.to_owned());
    assert_eq!(
        found,
        [
            row("budget-lowered", "rows[a].seeds", "5 -> 4"),
            row("budget-lowered", "rows[a].bound cycles", "2 -> absent"),
            row("timeout-raised", "deadline_seconds", "3 -> 9"),
        ]
    );
    assert_eq!(Shown::absent().to_string(), "absent");
}

/// An integer budget or timeout whose new value is a text, a float, a boolean or null is refused, and so is a
/// `bound` or `member` text whose new value is no text. A budget that was a boolean or a float, and a field
/// outside the budgets, the timeouts and the texts, compares with no refusal whatever its new scalar: a new
/// integer after a boolean is no finding, and an object or a list in place of a count or a text reads as its
/// absence.
#[test]
fn a_count_or_a_bound_text_that_changes_its_type_is_refused() {
    for (field, old, new, kinds) in [
        ("executions", "3", "2.5", "an integer to a float"),
        ("seeds", "3", "\"3\"", "an integer to a text"),
        ("seconds", "3", "true", "an integer to a boolean"),
        ("deadline_seconds", "3", "null", "an integer to null"),
        ("bound", "\"depth: 4\"", "4", "a text to an integer"),
        ("member", "\"seeds 2\"", "false", "a text to a boolean"),
    ] {
        let old = format!(r#"{{"rows": [{{"id": "a", "{field}": {old}}}]}}"#);
        let new = format!(r#"{{"rows": [{{"id": "a", "{field}": {new}}}]}}"#);
        let error = inventory_changes(&old, &new).expect_err("the type changes");
        assert!(matches!(error, Failure::Refused(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!(
                "scripts/test-inventory.json: the value at rows[a].{field} changes from {kinds}"
            )
        );
    }
    let error = inventory_changes(
        r#"{"a\n::x": {"seeds": 4}}"#,
        r#"{"a\n::x": {"seeds": "4"}}"#,
    )
    .expect_err("the type changes");
    assert_eq!(
        error.to_string(),
        "scripts/test-inventory.json: the value at a\n::x.seeds changes from an integer to a text"
    );
    let old = r#"{"seeds": true, "seconds": 2.0, "executions": 3, "bound": "depth: 4"}"#;
    let new = r#"{"seeds": 1, "seconds": 1, "executions": {"x": 1}, "bound": ["depth: 1"]}"#;
    let found: Vec<String> = inventory_changes(old, new)
        .expect("the inventories compare")
        .into_iter()
        .map(|change| format!("{}: {} -> {}", change.name, change.old, change.new))
        .collect();
    assert_eq!(
        found,
        ["executions: 3 -> absent", "bound depth: 4 -> absent"]
    );
    let old = r#"{"seeds": true, "seconds": 2.0, "name": 3, "label": "depth: 4"}"#;
    let new = r#"{"seeds": false, "seconds": 1.0, "name": "3", "label": 4}"#;
    assert_eq!(
        inventory_changes(old, new).expect("the inventories compare"),
        []
    );
}

/// A record of `git ls-tree -z` is `<mode> <type> <id>`, a tab and a path, which keeps every byte after the
/// first tab; a record with no tab, with two or four words, or with an empty word is refused, naming the
/// commit's short id and the record.
#[test]
fn a_tree_record_of_another_form_is_refused() {
    let commit = "0123456789abcdef";
    assert_eq!(
        records(
            commit,
            "100644 blob 1111\ta\tb.rs\x00040000 tree 2222\tc\x00"
        )
        .expect("the records read"),
        [
            ("100644".to_owned(), "a\tb.rs".to_owned()),
            ("040000".to_owned(), "c".to_owned())
        ]
    );
    for record in [
        "100644 blob 1111 a.rs",
        "100644 1111\ta.rs",
        "100644 blob 1111 x\ta.rs",
        "100644  blob 1111\ta.rs",
        "100644\tblob 1111\ta.rs",
        "",
    ] {
        let listed = format!("100644 blob 1111\tz.rs\0{record}\0");
        let error = records(commit, &listed).expect_err("the record is refused");
        assert!(matches!(error, Failure::Refused(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!(
                "git ls-tree at 0123456789ab: the record {} has another form",
                crate::text::Text::from(record).repr()
            )
        );
    }
}

/// `git ls-tree -z` terminates every record with NUL, including the last.
#[test]
fn a_tree_listing_that_ends_inside_a_record_is_refused_and_an_empty_one_holds_no_record() {
    let commit = "0123456789abcdef";
    assert_eq!(
        records(commit, "").expect("an empty listing reads"),
        Vec::<(String, String)>::new()
    );
    for listed in [
        "100644 blob 1111\ta.rs",
        "100644 blob 1111\tz.rs\x00100644 blob 2222\ta.rs",
        "100644 blob 1111\tz.rs\x00100644 blob",
    ] {
        let error = records(commit, listed).expect_err("the listing is refused");
        assert!(matches!(error, Failure::Refused(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            "git ls-tree at 0123456789ab: the listing ends inside a record",
            "{listed:?}"
        );
    }
}

#[test]
fn duplicate_keys_keep_the_last_value_at_the_first_place() {
    let old = r#"{"seeds": 1, "seconds": 9, "seeds": 7}"#;
    let new = r#"{"seconds": 8, "seeds": 6}"#;
    let found: Vec<String> = inventory_changes(old, new)
        .expect("the inventories compare")
        .into_iter()
        .map(|change| format!("{}: {} -> {}", change.name, change.old, change.new))
        .collect();
    assert_eq!(found, ["seeds: 7 -> 6", "seconds: 9 -> 8"]);
}

#[test]
fn a_short_commit_name_takes_its_first_twelve_code_points() {
    use super::finding::short;
    assert_eq!(short("0123456789abcdef"), "0123456789ab");
    assert_eq!(short("\u{e9}".repeat(13).as_str()), "\u{e9}".repeat(12));
    assert_eq!(short("abc"), "abc");
}

fn hunk(removed: &[&str], added: &[(u64, &str)]) -> Hunk {
    Hunk {
        removed: removed.iter().map(|text| (*text).to_owned()).collect(),
        added: added
            .iter()
            .map(|&(number, text)| (number, text.to_owned()))
            .collect(),
    }
}

/// A line that starts with `diff --git ` closes the open hunk, so the header lines of a second file section
/// (a file that becomes a link) are neither removed nor added lines of the first section's last hunk.
#[test]
fn a_second_file_section_starts_no_line_of_the_first_sections_hunk() {
    let lines = "diff --git a/x b/x\ndeleted file mode 100644\n--- a/x\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n\
                 diff --git a/x b/x\nnew file mode 120000\n--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+y\n";
    let found = hunks(lines.split('\n')).expect("the diff reads");
    assert_eq!(found, [hunk(&["a"], &[]), hunk(&[], &[(1, "y")])]);
}

/// The diff Git writes for `src/assert!.rs` that becomes a link holds the path in its second section's
/// `+++ b/src/assert!.rs` line; read as an added line it would count as an added assertion.
#[test]
fn a_path_that_holds_an_assertion_adds_no_assertion_when_it_becomes_a_link() {
    let lines = "diff --git a/src/assert!.rs b/src/assert!.rs\ndeleted file mode 100644\nindex c2be321..0000000\n\
                 --- a/src/assert!.rs\n+++ /dev/null\n@@ -1,4 +0,0 @@\n-#[test]\n-fn t() {\n-    assert!(true);\n-}\n\
                 diff --git a/src/assert!.rs b/src/assert!.rs\nnew file mode 120000\nindex 0000000..ded5f29\n\
                 --- /dev/null\n+++ b/src/assert!.rs\n@@ -0,0 +1 @@\n+other.rs\n\\ No newline at end of file\n";
    let found = hunks(lines.split('\n')).expect("the diff reads");
    let holds = |text: &String| ASSERT.is_match(text.as_bytes());
    let removed = found
        .iter()
        .flat_map(|hunk| &hunk.removed)
        .filter(|text| holds(text));
    let added = found
        .iter()
        .flat_map(|hunk| &hunk.added)
        .filter(|(_, text)| holds(text));
    assert_eq!((removed.count(), added.count()), (1, 0));
}

/// A `fn` inside an attribute's token tree declares no test. Each text gives its one test the new ignore
/// that stands ahead of that attribute: a scan that took the inner `fn` for a header would give the ignore
/// to a name that the base does not hold, and report it as a new test's.
#[test]
fn an_ignore_ahead_of_an_attribute_that_holds_a_fn_belongs_to_the_test_behind_it() {
    use super::declarations::{declarations, functions};
    let ignore = concat!("#[", "ignore = \"slow\"]");
    for payload in [
        "#[cfg_attr(any(), template(fn ghost))]",
        "#[cfg_attr(any(), template([fn ghost() {}], fn other))]",
        "# [ cfg_attr(any(), template(fn ghost)) ]",
        "#[template { fn ghost() { [0; 1] } }]",
    ] {
        let text = format!(
            "mod held {{\n{ignore}\n{payload}\n#[test]\nfn real() {{}}\n}}\nfn next() {{}}\n"
        );
        let found = declarations(&text);
        let read: Vec<_> = found
            .iter()
            .map(|(name, each)| (name.as_str(), each.iter().map(Vec::len).collect::<Vec<_>>()))
            .collect();
        assert_eq!(
            read,
            [("held::real", vec![1]), ("next", vec![0])],
            "{payload}"
        );
        let read: Vec<_> = functions(&text)
            .into_iter()
            .map(|function| (function.name, function.test))
            .collect();
        assert_eq!(
            read,
            [("held::real".to_owned(), true), ("next".to_owned(), false)],
            "{payload}"
        );
    }
}

/// What an attribute's brackets hold stays there, and an ignore counts for the test that it marks: one in a
/// token tree of the attribute marks none, one in a `cfg_attr` list marks the fn behind it, and brackets that
/// follow a `#` and a literal are no attribute, so the tests in them are read.
#[test]
fn an_ignore_counts_where_its_own_attribute_marks_a_test() {
    use super::declarations::declarations;
    let ignore = concat!("#[", "ignore = \"slow\"]");
    let arm = "ignore = \"slow\"";
    for (text, want) in [
        (
            format!("#[cfg_attr(any(), template({ignore} fn ghost))]\n#[test]\nfn real() {{}}\n"),
            ("real", 0),
        ),
        (
            format!("#[template {{ {ignore} fn ghost() {{}} }}]\n#[test]\nfn real() {{}}\n"),
            ("real", 0),
        ),
        (
            format!(
                "#[cfg_attr(any(), template({ignore} fn ghost), {arm})]\n#[test]\nfn real() {{}}\n"
            ),
            ("real", 1),
        ),
        (
            format!("#[cfg_attr(miri, cfg_attr(unix, {arm}))]\n#[test]\nfn real() {{}}\n"),
            ("real", 1),
        ),
        (
            format!("#[cfg_attr(miri, doc = concat!([1], [2]), {arm})]\n#[test]\nfn real() {{}}\n"),
            ("real", 1),
        ),
        (
            "#[cfg_attr(miri, doc(rows = [1, ignore, 2]))]\n#[test]\nfn real() {}\n".to_owned(),
            ("real", 0),
        ),
        (
            "#[cfg_attr(ignore, doc(hidden))]\n#[test]\nfn real() {}\n".to_owned(),
            ("real", 0),
        ),
        (
            "#[cfg_attr(any(miri, ignore), doc(hidden))]\n#[test]\nfn real() {}\n".to_owned(),
            ("real", 0),
        ),
        (
            "#[cfg_attr(ignore, cfg_attr(any(unix, ignore), ignore))]\n#[test]\nfn real() {}\n"
                .to_owned(),
            ("real", 1),
        ),
        (
            format!("# /* slow */ [{arm}]\n#[test]\nfn real() {{}}\n"),
            ("real", 1),
        ),
        (
            format!("#[r#{arm}]\n#[test]\nfn real() {{}}\n"),
            ("real", 1),
        ),
        (
            format!("#[r#cfg_attr(miri, r#{arm})]\n#[test]\nfn real() {{}}\n"),
            ("real", 1),
        ),
        (
            format!(
                "#[cfg_attr(test, cfg_attr(unix, {arm}), cfg_attr(windows, ignore))]\n#[test]\nfn real() {{}}\n"
            ),
            ("real", 2),
        ),
        (
            concat!("#[", "ignore::x]\n#[test]\nfn real() {}\n").to_owned(),
            ("real", 0),
        ),
        (
            format!("#[cfg_attr(any(), {arm}, ignore\u{301})]\n#[test]\nfn real() {{}}\n"),
            ("real", 1),
        ),
        (
            "held!($ignore:meta => #[$ignore] #[test] fn real() {});\n".to_owned(),
            ("real", 0),
        ),
        (
            format!("held!(# \"said\" [ #[test] {ignore} fn real() {{}} ]);\n"),
            ("real", 1),
        ),
        (
            format!("held!(# /* said */ [ {ignore} fn ghost() {{}} ] #[test] fn real() {{}});\n"),
            ("real", 0),
        ),
    ] {
        let found = declarations(&text);
        let read: Vec<_> = (found.iter())
            .map(|(name, each)| (name.as_str(), each.iter().map(Vec::len).sum::<usize>()))
            .collect();
        assert_eq!(read, [want], "{text}");
    }
}

/// The text that stands for an ignore holds its own arm and each predicate on the way to it. A change of an arm beside
/// it, with brackets in an argument or not, leaves it as it was, and a change of its reason or a predicate does not.
#[test]
fn an_ignore_is_written_with_its_predicates_and_without_the_arms_beside_it() {
    use super::declarations::declarations;
    let written = |attribute: &str| {
        let found = declarations(&format!("{attribute}\n#[test]\nfn real() {{}}\n"));
        found[0].1.concat()
    };
    let arm = concat!("ignore", " = \"slow, [1]\"");
    let plain = format!("#[{arm}]");
    assert_eq!(written(&plain), std::slice::from_ref(&plain));
    assert_eq!(written(&format!("#[\n    {arm}\n]")), [plain]);
    let under = format!("#[cfg_attr(any(miri, x = \"y\"), {arm})]");
    for beside in ["", "doc = concat!([1], [2]), ", "doc = concat!([1], [3]), "] {
        let one = format!("#[cfg_attr(any(miri, x = \"y\"), {beside}{arm}, doc(hidden),)]");
        assert_eq!(written(&one), std::slice::from_ref(&under), "{one}");
    }
    let nested = format!("#[cfg_attr(miri, doc(a), cfg_attr(unix, doc(b), {arm}))]");
    assert_eq!(
        written(&nested),
        [format!("#[cfg_attr(miri, cfg_attr(unix, {arm}))]")]
    );
    let raw = format!("#[r#cfg_attr(miri, r#{arm})]");
    assert_eq!(written(&raw), [format!("#[cfg_attr(miri, {arm})]")]);
    let (unix, windows) = (
        format!("cfg_attr(unix, {arm})"),
        "cfg_attr(windows, ignore)",
    );
    let each = [
        format!("#[cfg_attr(a, {unix})]"),
        format!("#[cfg_attr(a, {windows})]"),
    ];
    assert_eq!(written(&format!("#[cfg_attr(a, {unix}, {windows})]")), each);
    let turned = written(&format!("#[cfg_attr(a, {windows}, {unix})]"));
    assert_eq!(turned, [each[1].clone(), each[0].clone()]);
    let said = format!("#[cfg_attr(/* as said */ miri, {arm} // and here\n)]");
    assert_eq!(written(&said), [format!("#[cfg_attr(miri, {arm})]")]);
}
