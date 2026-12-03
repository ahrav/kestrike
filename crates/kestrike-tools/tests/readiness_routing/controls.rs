use kestrike_tools::json::{Object, Value};
use kestrike_tools::readiness::RUNBOOKS;
use kestrike_tools::text::Text;

use super::scans::{
    Found, STORE_ALARM, cells_of, journal_unread, linked_path, sealed_unmarked, still_counts,
    unrouted,
};

fn object(members: &[(&str, &str)]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(*key, Value::String(Text::from(*value)));
    }
    Value::Object(object)
}

fn pairs(found: &[(&str, &str)]) -> Found {
    found
        .iter()
        .map(|(alarm, why)| ((*alarm).to_owned(), (*why).to_owned()))
        .collect()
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
        (guide, "/tmp/notes.md", "/tmp/notes.md"),
        (guide, "//x.md", "//x.md"),
        (guide, "///x.md", "/x.md"),
        (guide, "routes/../RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, ".", "docs/runbooks/failover"),
        (guide, "", "docs/runbooks/failover"),
        ("RB.md", "../x.md", "../x.md"),
        ("RB.md", "x.md", "x.md"),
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
    let entries = [object(&[
        ("id", "RB-route-telemetry"),
        ("file", &guide),
        ("kind", "investigation"),
    ])];
    let mut row = Object::new();
    for (key, value) in [("id", "report-forged"), ("runbook", "RB-route-telemetry")] {
        row.insert(key, Value::String(Text::from(value)));
    }
    row.insert("condition", object(&[("op", "delta")]));
    let rows = [Value::Object(row)];
    let step = |deviation: &str| format!("### Step G1: Read\n\n- **Deviation:** {deviation}\n\n");
    for text in [
        format!("{}{}", step("`report-forged`"), step("none")),
        "### Step G1: Read\n\n- **Deviation:** `report-forged`\n- **Deviation:** none\n".to_owned(),
    ] {
        let read = |_: &str| Ok(text.clone());
        assert_eq!(
            still_counts(&rows, &entries, &read),
            Ok(pairs(&[("report-forged", &guide)])),
            "{text}"
        );
    }
}

#[test]
fn a_row_with_two_decision_lines_reads_an_empty_first_read_cell() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = [object(&[
        ("id", "RB-route-store"),
        ("file", &guide),
        ("kind", "investigation"),
    ])];
    let journal = [object(&[
        ("id", "store-instance-change-reconciler"),
        ("runbook", "RB-route-store"),
        ("signal", STORE_ALARM),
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
        Ok(pairs(&[("store-instance-change-reconciler", &guide)]))
    );
    let sealed = [object(&[
        ("id", "budget-attempts"),
        ("runbook", "RB-route-store"),
    ])];
    let line = "| `budget-attempts` | ticket | x | `zones.budgets.attempts` | y |\n";
    let twice = format!("{line}{line}");
    assert_eq!(
        sealed_unmarked(&sealed, &entries, &|_| Ok(line.to_owned())),
        Ok(pairs(&[("budget-attempts", &guide)]))
    );
    assert_eq!(
        sealed_unmarked(&sealed, &entries, &|_| Ok(twice.clone())),
        Ok(Found::new())
    );
}

#[test]
fn unrouted_reads_a_linked_file_whose_read_fails_as_no_file() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let degraded = format!("{RUNBOOKS}RB-store-degraded.md");
    let entries = [
        object(&[
            ("id", "RB-route-store"),
            ("file", &guide),
            ("kind", "investigation"),
        ]),
        object(&[
            ("id", "RB-store-degraded"),
            ("file", &degraded),
            ("kind", "procedure"),
        ]),
    ];
    let rows = [object(&[
        ("id", "store-regression"),
        ("severity", "page"),
        ("runbook", "RB-route-store"),
    ])];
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
        Ok(pairs(&[(
            "store-regression",
            &format!("{guide} links RB-store-degraded.md, which is no file")
        )]))
    );
}
