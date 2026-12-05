//! The control cases compare `cells_of`, `linked_path`, `decision_cells` and the scans' states of a
//! row's members and guards and of a guide entry's `file` with the result recorded for each input.

use std::cell::Cell;

use kestrike_tools::json::{Integer, Value};
use kestrike_tools::readiness::RUNBOOKS;

use super::planted::{entry, found, object, text};
use super::scans::{
    Found, Read, STORE_ALARM, WARM_UP_FLAG, cells_of, decision_cells, journal_unread, linked_path,
    sealed_unmarked, still_counts, unheld, unrouted,
};

fn refused(path: &str) -> Result<String, String> {
    Err(format!("no page {path}"))
}

#[test]
fn cells_of_cuts_at_each_pipe_that_no_backslash_stands_before() {
    let recorded: [(&str, &[&str]); 11] = [
        (
            "| `a` | page | a \\| b | y | z |",
            &["`a`", "page", "a \\| b", "y", "z"],
        ),
        (
            "| `a` | page | a \\\\| b | y | z |",
            &["`a`", "page", "a \\\\| b", "y", "z"],
        ),
        (
            "| `a` | page | a \\\\\\| b | y | z |",
            &["`a`", "page", "a \\\\\\| b", "y", "z"],
        ),
        ("| `a` | `x | y` | z |", &["`a`", "`x", "y`", "z"]),
        ("||  `a` | b ||", &["`a`", "b"]),
        ("  | a | b |  ", &["a", "b"]),
        ("\\| a |", &["\\| a"]),
        ("|a|\u{a0}|b|", &["a", "", "b"]),
        ("| a | b \\|", &["a", "b \\"]),
        ("|", &[""]),
        ("", &[""]),
    ];
    for (line, cells) in recorded {
        assert_eq!(cells_of(line), cells, "{line:?}");
    }
}

#[test]
fn decision_cells_cuts_at_every_pipe_where_cells_of_keeps_an_escaped_one() {
    let recorded: [(&str, &[&str], &[&str]); 3] = [
        (
            "| `a` | page | x \\| y | first | z |\n",
            &["`a`", "page", "x \\", "y", "first", "z"],
            &["`a`", "page", "x \\| y", "first", "z"],
        ),
        (
            "| `a` | page | x | first | z | w |\n",
            &["`a`", "page", "x", "first", "z", "w"],
            &["`a`", "page", "x", "first", "z", "w"],
        ),
        (
            "| `a` | page | x | first |\n",
            &["`a`", "page", "x", "first"],
            &["`a`", "page", "x", "first"],
        ),
    ];
    for (line, plain, escaped) in recorded {
        let owned = |cells: &[&str]| cells.iter().map(|cell| (*cell).to_owned()).collect();
        assert_eq!(decision_cells(line, "a"), Some(owned(plain)), "{line:?}");
        assert_eq!(cells_of(line), escaped, "{line:?}");
    }
}

#[test]
fn linked_path_resolves_a_name_from_the_directory_of_its_holder() {
    let guide = "docs/runbooks/failover/RB-route-store.md";
    let recorded = [
        (guide, "RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, "./RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, "../RB-x.md", "docs/runbooks/RB-x.md"),
        (
            guide,
            "../failover/RB-x.md",
            "docs/runbooks/failover/RB-x.md",
        ),
        (guide, "../../agents/guide.md", "docs/agents/guide.md"),
        (guide, "a//b.md", "docs/runbooks/failover/a/b.md"),
        (guide, "../../../notes.md", "notes.md"),
        (guide, "../../../../notes.md", "../notes.md"),
        (guide, "../../../../../notes.md", "../../notes.md"),
        (guide, "/tmp/notes.md", "/tmp/notes.md"),
        (guide, "//x.md", "//x.md"),
        (guide, "///x.md", "/x.md"),
        (guide, "routes/../RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, ".", "docs/runbooks/failover"),
        (guide, "", "docs/runbooks/failover"),
        ("RB.md", "../x.md", "../x.md"),
        ("RB.md", "x.md", "x.md"),
        ("RB.md", ".", "."),
        ("a/RB.md", "..", "."),
        ("a/RB.md", "../../../x.md", "../../x.md"),
        ("/RB.md", "x.md", "/x.md"),
        ("//RB.md", "x.md", "//x.md"),
        ("///RB.md", "x.md", "/x.md"),
        ("/abs/RB.md", "../../../x.md", "/x.md"),
        ("a//b/RB.md", "./x.md", "a/b/x.md"),
        ("//a/b.md", "../../x.md", "//x.md"),
        (
            "docs/runbooks/failover/routes/RB-route-store.md",
            "../RB-x.md",
            "docs/runbooks/failover/RB-x.md",
        ),
    ];
    for (holder, name, path) in recorded {
        assert_eq!(linked_path(name, holder), path, "{holder:?} {name:?}");
    }
}

#[test]
fn still_counts_reports_a_guide_whose_step_g1_or_its_deviation_stands_twice() {
    let guide = format!("{RUNBOOKS}RB-route-telemetry.md");
    let entries = [entry("RB-route-telemetry", &guide, "investigation")];
    let rows = [object(vec![
        ("id", text("report-forged")),
        ("runbook", text("RB-route-telemetry")),
        ("condition", object(vec![("op", text("delta"))])),
    ])];
    let step = |deviation: &str| format!("### Step G1: Read\n\n- **Deviation:** {deviation}\n\n");
    for text in [
        format!("{}{}", step("`report-forged`"), step("none")),
        "### Step G1: Read\n\n- **Deviation:** `report-forged`\n- **Deviation:** none\n".to_owned(),
    ] {
        let read = |_: &str| Ok(text.clone());
        assert_eq!(
            still_counts(&rows, &entries, &read),
            Ok(found(&[("report-forged", &guide)])),
            "{text}"
        );
    }
}

#[test]
fn a_row_with_two_decision_lines_reads_an_empty_first_read_cell() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = [entry("RB-route-store", &guide, "investigation")];
    let journal = [object(vec![
        ("id", text("store-instance-change-reconciler")),
        ("runbook", text("RB-route-store")),
        ("signal", text(STORE_ALARM)),
    ])];
    let line = "| `store-instance-change-reconciler` | page | x | the journal's last `ClientWithdrawn` \
                line | y |\n";
    let twice = format!("{line}{line}");
    assert_eq!(
        journal_unread(&journal, &entries, &|_| Ok(line.to_owned())),
        Ok(Found::new())
    );
    assert_eq!(
        journal_unread(&journal, &entries, &|_| Ok(twice.clone())),
        Ok(found(&[("store-instance-change-reconciler", &guide)]))
    );
    let sealed = [object(vec![
        ("id", text("budget-attempts")),
        ("runbook", text("RB-route-store")),
    ])];
    let line = "| `budget-attempts` | ticket | x | `zones.budgets.attempts` | y |\n";
    let twice = format!("{line}{line}");
    assert_eq!(
        sealed_unmarked(&sealed, &entries, &|_| Ok(line.to_owned())),
        Ok(found(&[("budget-attempts", &guide)]))
    );
    assert_eq!(
        sealed_unmarked(&sealed, &entries, &|_| Ok(twice.clone())),
        Ok(Found::new())
    );
}

fn store_entries(guide: &str) -> [Value; 2] {
    [
        entry("RB-route-store", guide, "investigation"),
        entry(
            "RB-store-degraded",
            &format!("{RUNBOOKS}RB-store-degraded.md"),
            "procedure",
        ),
    ]
}

fn paging_row() -> Value {
    object(vec![
        ("id", text("store-regression")),
        ("severity", text("page")),
        ("runbook", text("RB-route-store")),
    ])
}

#[test]
fn unrouted_reads_a_linked_file_whose_read_fails_as_no_file() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = store_entries(&guide);
    let rows = [paging_row()];
    let table =
        "| `store-regression` | page | x | y | [RB-store-degraded](RB-store-degraded.md) |\n";
    let read = |path: &str| {
        if path == guide {
            Ok(table.to_owned())
        } else {
            Err("no UTF-8".to_owned())
        }
    };
    assert_eq!(
        unrouted(&rows, &entries, &read),
        Ok(found(&[(
            "store-regression",
            &format!("{guide} links RB-store-degraded.md, which is no file")
        )]))
    );
}

#[test]
fn unrouted_reports_an_empty_procedure_cell_and_a_line_of_four_or_six_cells() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = store_entries(&guide);
    let rows = [paging_row()];
    let unlinked = format!("{guide} links no procedure entry for it");
    let severity = format!("{guide} reads no severity page in a five-cell line");
    for (table, why) in [
        ("| `store-regression` | page | x | y | |\n", &unlinked),
        ("| `store-regression` | page | x | y |\n", &severity),
        ("| `store-regression` | page | x | y | z | w |\n", &severity),
    ] {
        assert_eq!(
            unrouted(&rows, &entries, &|_| Ok(table.to_owned())),
            Ok(found(&[("store-regression", why)])),
            "{table}"
        );
    }
}

#[test]
fn unheld_iterates_a_guard_as_its_json_value() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = store_entries(&guide);
    let row = |guard: Value| {
        [object(vec![
            ("id", text("store-regression")),
            ("runbook", text("RB-route-store")),
            ("guard", guard),
        ])]
    };
    for guard in [object(Vec::new()), text(""), Value::Array(Vec::new())] {
        assert_eq!(
            unheld(&row(guard.clone()), &entries, &refused),
            Ok(Found::new()),
            "{guard:?}"
        );
    }
    for guard in [
        Value::Array(vec![text("x")]),
        text("x"),
        object(vec![("field", Value::Null)]),
        Value::Null,
        Value::Bool(true),
    ] {
        let refusal = unheld(&row(guard.clone()), &entries, &refused).expect_err("a refusal");
        assert!(
            refusal.contains("\"guard\"") || refusal.contains("\"field\""),
            "{refusal}"
        );
    }
}

#[test]
fn a_scan_passes_a_scalar_runbook_by_and_refuses_a_list_or_an_object() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = store_entries(&guide);
    let row = |runbook: Value| {
        [object(vec![
            ("id", text("store-regression")),
            ("runbook", runbook),
            ("condition", object(vec![("op", text("delta"))])),
            ("signal", text(STORE_ALARM)),
            ("guard", Value::Array(Vec::new())),
        ])]
    };
    let scans = [still_counts, journal_unread, sealed_unmarked, unheld];
    for runbook in [
        Value::Integer(Integer::from(5_usize)),
        Value::Null,
        Value::Bool(true),
    ] {
        for scan in scans {
            assert_eq!(
                scan(&row(runbook.clone()), &entries, &refused),
                Ok(Found::new())
            );
        }
        let refusal = unrouted(&row(runbook.clone()), &entries, &refused).expect_err("a refusal");
        assert!(refusal.contains("\"runbook\""), "{refusal}");
    }
    for runbook in [Value::Array(Vec::new()), object(Vec::new())] {
        for scan in scans {
            let refusal = scan(&row(runbook.clone()), &entries, &refused).expect_err("a refusal");
            assert!(refusal.contains("\"runbook\""), "{refusal}");
        }
    }
    let compared = [object(vec![
        ("id", text("store-regression")),
        ("runbook", text("RB-route-store")),
        ("condition", object(vec![("op", Value::Null)])),
        ("signal", Value::Null),
    ])];
    assert_eq!(
        still_counts(&compared, &entries, &refused),
        Ok(Found::new())
    );
    assert_eq!(
        journal_unread(&compared, &entries, &refused),
        Ok(Found::new())
    );
    let mut kinds = entries.to_vec();
    kinds.push(object(vec![
        ("id", text("RB-x")),
        ("file", text("x.md")),
        ("kind", Value::Null),
    ]));
    assert_eq!(
        journal_unread(&compared, &kinds, &refused),
        Ok(Found::new())
    );
    let unnamed = [object(vec![("runbook", text("RB-missing"))])];
    let refusal = unrouted(&unnamed, &entries, &refused).expect_err("a refusal");
    assert!(refusal.contains("\"id\""), "{refusal}");
}

fn guide_g(file: Value) -> [Value; 1] {
    [object(vec![
        ("id", text("g")),
        ("kind", text("investigation")),
        ("file", file),
    ])]
}

/// The row names the guide `g` and satisfies all four scans' conditions for reading its guide.
fn row_of_g() -> [Value; 1] {
    [object(vec![
        ("id", text("a")),
        ("runbook", text("g")),
        ("severity", text("page")),
        ("condition", object(vec![("op", text("delta"))])),
        ("signal", text(STORE_ALARM)),
        (
            "guard",
            Value::Array(vec![object(vec![("field", text(WARM_UP_FLAG))])]),
        ),
    ])]
}

type Scan = fn(&[Value], &[Value], &Read) -> Result<Found, String>;

const SCANS: [Scan; 4] = [still_counts, journal_unread, sealed_unmarked, unheld];

/// The `g.md` case establishes that the row qualifies for every scan, so a skipped read tests the
/// null `file` rather than row eligibility.
#[test]
fn a_guide_whose_file_is_null_has_no_path_for_the_four_scans_and_refuses_unrouted() {
    let rows = row_of_g();
    let reads = Cell::new(0_usize);
    let read = |path: &str| -> Result<String, String> {
        reads.set(reads.get() + 1);
        Err(format!("the reader is called for {path}"))
    };
    for scan in SCANS {
        assert_eq!(
            scan(&rows, &guide_g(text("g.md")), &read),
            Err("g.md: the reader is called for g.md".to_owned())
        );
    }
    assert_eq!(reads.replace(0), SCANS.len());
    let unfiled = guide_g(Value::Null);
    let sparse = [object(vec![("runbook", text("g"))])];
    for scan in SCANS {
        assert_eq!(scan(&rows, &unfiled, &read), Ok(Found::new()));
        assert_eq!(scan(&sparse, &unfiled, &read), Ok(Found::new()));
    }
    let refusal = unrouted(&rows, &unfiled, &read).expect_err("a refusal");
    assert!(
        refusal.starts_with("the member \"file\" of ") && refusal.ends_with(" is no text"),
        "{refusal}"
    );
    assert_eq!(reads.get(), 0);
}

#[test]
fn a_guide_whose_file_is_neither_a_text_nor_null_refuses_the_four_scans_with_no_read() {
    let rows = row_of_g();
    let reads = Cell::new(0_usize);
    let read = |path: &str| -> Result<String, String> {
        reads.set(reads.get() + 1);
        Err(format!("the reader is called for {path}"))
    };
    for file in [
        Value::Integer(Integer::from(5_usize)),
        Value::Bool(true),
        Value::Array(Vec::new()),
        object(Vec::new()),
    ] {
        let entries = guide_g(file);
        for scan in SCANS {
            let refusal = scan(&rows, &entries, &read).expect_err("a refusal");
            assert!(
                refusal.starts_with("the member \"file\" of ") && refusal.ends_with(" is no text"),
                "{refusal}"
            );
        }
    }
    assert_eq!(reads.get(), 0);
}
