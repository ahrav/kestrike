//! Each qualified lane writes its Cargo logs and evidence under its own fixture root.

#![cfg(target_os = "linux")]

mod fixture;

use std::collections::BTreeSet;

use kestrike_tools::json::Value;
use kestrike_tools::text::Text;

use self::fixture::{Fixture, Output, witness_lines};
use crate::restart::executable;
use crate::rust_lane::cancel::cancel;
use crate::rust_lane::receipt::{credit, items, member, parsed, string, words};
use crate::rust_lane_workflows::workflow::checkout_lane_commands;

const LANES: [&str; 4] = ["long-run", "campaigns", "search", "search-nightly"];

fn refusals(result: &Value) -> BTreeSet<String> {
    items(member(result, "refusals"))
        .iter()
        .map(|row| string(member(row, "code")))
        .collect()
}

#[test]
fn each_qualified_lane_credits_only_its_rows_passed_by_exact_id() {
    for job in LANES {
        let fixture = Fixture::new(job);
        let lane = &fixture.lane;
        let selection = &fixture.selection;
        let (step, credit) = fixture.run(Output::Passing, 0);
        assert_eq!(step.code, Some(0), "{job}: {step:?}");
        assert_eq!(
            member(&credit, "code"),
            &Value::Integer(0_u64.into()),
            "{job}: {credit:?}"
        );
        assert!(
            items(member(&credit, "refusals")).is_empty(),
            "{job}: {credit:?}"
        );
        assert_eq!(
            member(&credit, "executions"),
            &Value::Integer(selection.len().into()),
            "{job}: {credit:?}"
        );
        // The credit lists the lane's records in the catalog's order, so both lists are compared
        // in the order of their ids' bytes.
        let in_byte_order = |mut ids: Vec<String>| {
            ids.sort_unstable();
            ids
        };
        assert_eq!(
            in_byte_order(words(member(&credit, "obligations"))),
            in_byte_order(fixture.obligations()),
            "{job}"
        );
        let calls = lane.read("cargo-calls.txt");
        let exact: Vec<_> = calls
            .lines()
            .filter(|call| call.contains(" --exact "))
            .collect();
        assert_eq!(exact.len(), 1, "{job}: {calls}");
        let command = fixture.command();
        let expected = format!(
            "+1.99.0 test --locked -p kestrike {command} {}",
            selection.join(" ")
        );
        assert!(exact[0].ends_with(&expected), "{job}: {exact:?}");
        assert!(
            calls.lines().all(|call| call.starts_with("encoded unset ")),
            "{job}: {calls}"
        );
        let dumped = lane.read("cargo-env.txt");
        for line in [
            "CARGO_PROFILE_DEV_OPT_LEVEL=1",
            "CARGO_PROFILE_DEV_DEBUG=line-tables-only",
        ] {
            assert!(
                dumped.lines().any(|found| found == line),
                "{job}: missing {line}"
            );
        }
        assert!(
            lane.read("evidence/pins.txt")
                .contains("SPDK 25.5.1 at spdk-commit"),
            "{job}"
        );
        assert!(
            lane.read("evidence/replay.txt")
                .contains(&format!("{command} {}", selection[0])),
            "{job}"
        );
        let receipt = parsed(&lane.read("evidence/receipt.json"));
        assert_eq!(string(member(&receipt, "completion")), "completed", "{job}");
        let mut sorted = selection.clone();
        sorted.sort_unstable();
        assert_eq!(words(member(&receipt, "executed")), sorted, "{job}");
        let selected = member(&receipt, "selection");
        assert_eq!(string(member(selected, "cfg")), "qualified", "{job}");
        assert_eq!(string(member(selected, "module")), job);
        let summary = fixture.summary();
        assert!(
            summary.contains(&format!("### {}: selection credited", fixture.title())),
            "{job}: {summary}"
        );
        let n = selection.len();
        let side = if matches!(job, "long-run" | "search-nightly") {
            "among the ignored cases of"
        } else {
            "in"
        };
        assert!(
            summary.contains(&format!(
                "- {n} of {n} selected cases executed by exact ID {side} "
            )),
            "{job}: {summary}"
        );
        let report = parsed(&lane.read("evidence/report.json"));
        for row in items(member(&report, "rows")) {
            let (id, kind) = (string(member(row, "id")), string(member(row, "kind")));
            assert!(
                summary.contains(&format!("- row {id} ({kind}): credited")),
                "{job}: {summary}"
            );
        }
        if job == "long-run" {
            assert_eq!(lane.read("evidence/quintversion.txt"), "stand-in\n");
            let tree = fixture.quint.as_ref().expect("the lane's Quint tree");
            let path = dumped.lines().find_map(|line| line.strip_prefix("PATH="));
            let path = path.expect("the suite's search path").split(':');
            let led = ["npm/node_modules/.bin", "node/bin"].map(|at| tree.join(at));
            assert!(
                path.take(2).eq(led.iter().map(|at| at.to_str().unwrap())),
                "the suite's search path opens otherwise than with {led:?}"
            );
            assert!(
                !dumped.contains("KESTRIKE_REPLAY_TOOLS="),
                "the suite inherits the caller's trace writer"
            );
            assert!(
                summary.contains("- long-run: marks: device_commands 3/4, device_growth 0/0"),
                "{summary}"
            );
        }
    }
}

fn refused(example: &str, job: &str, output: Output, exit: u32, expected: &[&str], blocked: bool) {
    let fixture = Fixture::new(job);
    let (step, credit) = fixture.run(output, exit);
    assert_ne!(step.code, Some(0), "{example}: {step:?}");
    assert_eq!(
        member(&credit, "code"),
        &Value::Integer(1_u64.into()),
        "{example}: {credit:?}"
    );
    assert_eq!(
        refusals(&credit),
        expected.iter().map(|code| (*code).to_owned()).collect(),
        "{example}: {credit:?}"
    );
    let report = parsed(&fixture.lane.read("evidence/report.json"));
    assert_eq!(
        member(&report, "credited"),
        &Value::Bool(false),
        "{example}: {report:?}"
    );
    if blocked {
        assert!(
            string(member(&report, "reason")).contains("blocked rows: "),
            "{example}: {report:?}"
        );
        let summary = fixture.summary();
        let rows: Vec<_> = items(member(&report, "rows"))
            .iter()
            .filter(|row| member(row, "credited") == &Value::Bool(false))
            .collect();
        assert!(!rows.is_empty(), "{example}: {report:?}");
        if matches!(output, Output::BoundOnly) {
            let [row] = rows.as_slice() else {
                panic!("the search bound blocks one row: {rows:?}");
            };
            assert_eq!(string(member(row, "id")), "serve-search-shallow");
            let reasons = words(member(row, "reasons"));
            assert!(
                matches!(reasons.as_slice(), [reason] if reason.starts_with("bound incomplete: 0 lines match")),
                "{reasons:?}"
            );
        }
        if let Output::Skipped(root) = output {
            let [row] = rows.as_slice() else {
                panic!("the skipped root blocks one row: {rows:?}");
            };
            assert_eq!(string(member(row, "id")), "fleet-scheduled-roots");
            let skipped = format!("skipped members ['{root}']");
            assert_eq!(words(member(row, "reasons")), [skipped]);
        }
        for row in rows {
            let (id, kind) = (string(member(row, "id")), string(member(row, "kind")));
            let reasons = words(member(row, "reasons")).join("; ");
            assert!(
                summary.contains(&format!("- row {id} ({kind}): blocked: {reasons}")),
                "{example}: {summary}"
            );
        }
    }
}

#[test]
fn a_qualified_lane_refuses_a_zero_selection() {
    let expected = ["selection-refused", "zero-executions", "missing-result"];
    refused(
        "zero selection",
        "long-run",
        Output::Zero,
        0,
        &expected,
        false,
    );
}

#[test]
fn a_qualified_lane_refuses_an_interruption() {
    let expected = ["timeout", "zero-executions", "missing-result"];
    refused(
        "interruption",
        "long-run",
        Output::Cut,
        124,
        &expected,
        false,
    );
}

#[test]
fn a_qualified_lane_refuses_a_missing_summary() {
    let expected = ["selection-refused", "zero-executions", "missing-result"];
    refused(
        "missing summary",
        "long-run",
        Output::Cut,
        0,
        &expected,
        false,
    );
}

#[test]
fn a_qualified_lane_refuses_a_failed_case() {
    let expected = ["selection-refused", "raw-failed", "missing-result"];
    refused(
        "failed case",
        "long-run",
        Output::Failed,
        101,
        &expected,
        false,
    );
}

/// The lane stores its own run, in which each case passed and each summary line stands, and one root of the
/// fleet's scheduled row prints no line. The selection's judge names that root, and the lane credits nothing.
#[test]
fn a_qualified_lane_blocks_a_run_that_skipped_a_scheduled_root() {
    let expected = ["selection-refused"];
    refused(
        "a skipped root",
        "search-nightly",
        Output::Skipped("repair-and-host isolated-old-owner root 2"),
        0,
        &expected,
        true,
    );
}

#[test]
fn a_qualified_lane_blocks_a_row_whose_witnesses_are_missing() {
    let expected = ["selection-refused"];
    refused(
        "missing witnesses",
        "campaigns",
        Output::Bare,
        0,
        &expected,
        true,
    );
}

#[test]
fn a_qualified_lane_blocks_a_capped_search() {
    let expected = ["selection-refused"];
    refused(
        "capped search",
        "search",
        Output::Capped,
        0,
        &expected,
        true,
    );
}

#[test]
fn a_qualified_lane_blocks_an_incomplete_search_that_prints_its_witness() {
    let expected = ["selection-refused"];
    let example = "incomplete search with its witness";
    refused(example, "search", Output::BoundOnly, 0, &expected, true);
}

/// Each row's `HOME` is spelled in a way that no entry of a search path can hold for every child. The
/// lane refuses the spelling ahead of its first read of a declaration, and no declaration stands here.
#[test]
fn the_long_run_lane_refuses_a_home_no_search_path_entry_can_hold_ahead_of_its_first_quint_step() {
    for home in [Some("/ho:me"), Some("home"), Some(""), None] {
        let mut fixture = Fixture::new("long-run");
        fixture.home = home.map(Into::into);
        std::fs::remove_file(fixture.lane.path("verification")).expect("the declarations go");
        let (step, _) = fixture.run(Output::Passing, 0);
        assert_eq!(step.code, Some(1), "{home:?}: {step:?}");
        let failure = fixture.lane.read("evidence/failure.txt");
        let refusal = "HOME is no absolute path without a colon";
        assert!(failure.starts_with(refusal), "{home:?}: {failure}");
        assert!(
            !fixture.lane.path("evidence/quinttools.txt").exists(),
            "{home:?}: {step:?}"
        );
    }
}

/// A search path passes over a file that its user cannot execute, so another `node` behind the pinned
/// one would start the pinned Quint. The mode keeps an execute bit, as the comparison of the installed
/// tree asks, and denies it to the file's owner. A process that may pass over modes, as root mostly may,
/// executes the file all the same, and the case holds nothing there. The case asks it of a shell that it
/// starts as it starts the lane, since an `exec` can take that right away. The stand-in answers a start
/// with no word by the exit 1 and says nothing.
#[test]
fn the_long_run_lane_refuses_a_pinned_node_that_it_cannot_execute() {
    let fixture = Fixture::new("long-run");
    let tree = fixture.quint.as_ref().expect("the lane's Quint tree");
    let node = tree.join("node/bin/node");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o610);
    std::fs::set_permissions(&node, mode).expect("the pinned node's mode");
    let mut probe = fixture.lane.command("bash");
    probe.args(["-c", "\"$1\"", "bash"]).arg(&node);
    probe.env("LC_ALL", "C");
    let probed = fixture.lane.run(probe);
    if (probed.code, probed.stderr.as_str()) == (Some(1), "") {
        eprintln!("skipped: a child of this process executes a file of mode 0610 that it owns");
        return;
    }
    let denied = format!("{}: Permission denied\n", node.display());
    assert!(
        probed.code == Some(126) && probed.stderr.ends_with(&denied),
        "the child shell is denied the node: {probed:?}"
    );
    executable(
        &fixture.lane.bin().join("node"),
        "#!/bin/bash\necho another\n",
    );
    let (step, _) = fixture.run(Output::Passing, 0);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = fixture.lane.read("evidence/failure.txt");
    let refusal = "the lane cannot execute the pinned Quint or its Node.js";
    assert!(failure.starts_with(refusal), "{failure}");
}

/// Each row's stand-in `node` changes the lane's checkout during the version step: `HEAD` moves, or a
/// tracked change goes, so a lane that started at no one commit stands at one for its suite.
#[test]
fn the_long_run_lane_refuses_a_checkout_that_changes_during_its_quint_steps() {
    const GIT: [&str; 4] = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
    ];
    for (change, started) in [
        ("commit --quiet --allow-empty -m moved", "kept\n"),
        ("checkout --quiet -- tracked", "changed\n"),
    ] {
        let fixture = Fixture::new("long-run");
        let lane = &fixture.lane;
        let tracked = lane.path("tracked");
        std::fs::write(&tracked, "kept\n").expect("the tracked file");
        for words in [
            &["init", "--quiet", "--template="][..],
            &["add", "Cargo.lock", "crates", "tracked"],
            &["commit", "--quiet", "-m", "start"],
        ] {
            let mut git = lane.command("git");
            git.args(GIT).args(words).current_dir(lane.dir());
            let made = lane.run(git);
            assert_eq!(made.code, Some(0), "{made:?}");
        }
        std::fs::write(&tracked, started).expect("the tracked file");
        let tree = fixture.quint.as_ref().expect("the lane's Quint tree");
        executable(
            &tree.join("node/bin/node"),
            &format!("#!/bin/bash\ngit {} {change}\n", GIT.join(" ")),
        );
        let (step, _) = fixture.run(Output::Passing, 0);
        assert_eq!(step.code, Some(1), "{change}: {step:?}");
        let failure = lane.read("evidence/failure.txt");
        let refusal = "the run's evidence is of no one commit\n";
        assert!(failure.ends_with(refusal), "{change}: {failure}");
        assert!(
            !lane.path("evidence/report.json").exists(),
            "{change}: {step:?}"
        );
    }
}

#[test]
fn a_cancelled_qualified_step_leaves_no_process_and_keeps_its_first_artifacts() {
    let commands = checkout_lane_commands();
    for job in LANES {
        let fixture = Fixture::new(job);
        let lane = &fixture.lane;
        assert!(
            cancel(
                lane,
                job,
                commands.get(job),
                lane.dir(),
                &[("HOME", fixture.home.as_ref().expect("a home").as_os_str())]
            )
            .is_empty(),
            "{job}"
        );
        assert_eq!(lane.read("evidence/exit.txt"), "143\n", "{job}");
        let pins = lane.read("evidence/pins.txt");
        assert!(pins.contains("rustc 1.99.0"), "{job}: {pins}");
        assert!(pins.contains("SPDK 25.5.1 at spdk-commit"), "{job}: {pins}");
        let credit = credit(lane, job);
        assert!(refusals(&credit).contains("timeout"), "{job}: {credit:?}");
    }
}

/// What the fixture's reader makes of an entry whose one item is a literal line. `escaped` is the literal as
/// the fixture's file would hold it, between the quotes of a JSON string. The first value is the literal as the
/// JSON reader holds it; the second is the reader's lines, or the text of its panic where it refuses the entry.
fn literal_read(escaped: &str) -> (Text, Result<Vec<String>, String>) {
    let entry = parsed(&format!("[\"{escaped}\"]"));
    let [Value::String(literal)] = items(&entry) else {
        panic!("one literal: {entry:?}")
    };
    let read = std::panic::catch_unwind(|| {
        witness_lines(&entry)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    })
    .map_err(|panic| {
        *panic
            .downcast::<String>()
            .expect("the reader refuses with a formatted text")
    });
    (literal.clone(), read)
}

/// The judge splits a run's output into lines by the rule of `Text::splitlines`, so a literal that the rule
/// splits, or reads as no line, is not the one line its entry claims: the reader refuses it, by its own
/// assertion, at each code point that ends a line under the rule, and takes as written a literal that the rule
/// reads as one line.
#[test]
fn the_fixture_reader_takes_a_literal_line_only_where_the_judge_reads_it_as_that_one_line() {
    const REFUSAL: &str = "a literal witness line is one line as the judge splits lines";
    for code in [0x2028, 0x2029, 0x85, 0x1c, 0x1d, 0x1e, 0xa, 0xb, 0xc, 0xd] {
        let (literal, read) = literal_read(&format!("a\\u{code:04x}b"));
        assert_eq!(
            literal.splitlines(),
            [Text::from("a"), Text::from("b")],
            "U+{code:04X}"
        );
        assert!(
            matches!(&read, Err(refusal) if refusal.contains(REFUSAL)),
            "U+{code:04X} between two lines: {read:?}"
        );
    }
    for (example, escaped, judged) in [
        ("an empty literal", "", vec![]),
        ("a terminator at the end", "a\\n", vec![Text::from("a")]),
    ] {
        let (literal, read) = literal_read(escaped);
        assert_eq!(literal.splitlines(), judged, "{example}");
        assert!(
            matches!(&read, Err(refusal) if refusal.contains(REFUSAL)),
            "{example}: {read:?}"
        );
    }
    // A tab and U+001F are spaces to the judge and end no line.
    let (literal, read) = literal_read("a\\tb\\u001fc");
    assert_eq!(literal.splitlines(), [literal]);
    assert_eq!(read, Ok(vec!["a\tb\u{1f}c".to_owned()]));
}
