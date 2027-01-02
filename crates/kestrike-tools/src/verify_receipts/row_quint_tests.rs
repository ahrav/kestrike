//! The Quint arm's unit cases, each over a stand-in of the Quint runner's listing of its cases:
//! the entry of a case in a detail line, the control that is a row's mutant with each refusal
//! of a row that has none or two, the arm's refusal to run a recipe, and one case for each
//! outcome of a row over a record of the lane, from a judgment of the lane's run built as a
//! value.
//!
//! The listing holds a model `m` with a type check, a sampled run, a passing property, a check
//! of what the model reaches, which declares no replacement, and the model's controls: one
//! that drops what the model keeps, a second case of the same replacement, one that makes a
//! further replacement beside it, one whose declared outcome is a check that passes, a sampled
//! one whose name holds its outcome's word, and one that the listing holds twice. A model `n`
//! and the joined model hold a control of the first replacement each.

use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::admit::Checkout;
use super::super::command::Judged;
use super::super::credit::Refused;
use super::super::credit_tests::{World, credited, honest, planted};
use super::super::pointer_links::{Judge, Selection};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_cases_tests::{case, listing, start, starts};
use super::super::quint_declaration::QuintDeclaration;
use super::super::row::{Arm, Mutant, Run, verdict};
use super::super::row_copy::Scratch as Worktree;
use super::super::row_copy_tests::Temporary;
use super::super::row_receipt::{Outcome, Receipt, identity, placed_by, written};
use super::super::row_workspace::Workspace;
use super::{Quint, rejection};
use crate::environ::{self, Environ};
use crate::json::{self, Value};
use crate::measurement_frame::tracked_tree::{self, commit, repository};
use crate::ownership::foreign_toolchain_paths;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::listing::listed_fields;
use crate::temp_dir::make_temp_dir;

/// The commit the cases' runs name as the judged one.
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const MODEL: &str = "quint/m.qnt";
/// The replacement of the fixture's first control, and the line by which the lane rejects it.
const DROP: [&str; 2] = ["keep(x)", "drop(x)"];
const REJECTION: &str = "control m-mutant-drop: violation Safe";

/// `cases` is the listing the stand-in prints.
fn cases() -> String {
    let mutant = |old: &str, new: &str| {
        format!(
            r#""expected": "violation", "invariant": "Safe", "mutations": [["{old}", "{new}"]]"#
        )
    };
    let drop = mutant(DROP[0], DROP[1]);
    let listed = [
        case("m-typecheck", "m", r#""command": "typecheck""#),
        case(
            "m-sampled",
            "m",
            r#""command": "simulate", "invariant": "Safe""#,
        ),
        case("m-safe", "m", r#""invariant": "Safe""#),
        case(
            "m-reach",
            "m",
            r#""expected": "violation", "invariant": "Unreached""#,
        ),
        case("m-mutant-drop", "m", &drop),
        case("m-mutant-drop-again", "m", &drop),
        case(
            "m-mutant-two",
            "m",
            r#""expected": "violation", "invariant": "Safe", "mutations": [["keep(x)", "drop(x)"], ["first", "last"]]"#,
        ),
        case("n-mutant-drop", "n", &drop),
        case(
            "m-mutant-kept",
            "m",
            r#""invariant": "Safe", "mutations": [["hold(x)", "held(x)"]]"#,
        ),
        case("join-mutant-drop", "join", &drop),
        case(
            "m-token-kept",
            "m",
            r#""command": "simulate", "mutations": [["tick(x)", "tock(x)"]]"#,
        ),
        case("m-mutant-twice", "m", &mutant("once(x)", "twice(x)")),
        case("m-mutant-twice", "m", &mutant("once(x)", "twice(x)")),
    ];
    format!("[{}]", listed.join(", "))
}

/// `catalog` is the fixture's catalog: one record for each control of the listing, each with
/// the model's passing cases as its tests, and records whose controls name a control twice,
/// two controls of one replacement, a control that declares no replacement alone and ahead of
/// the controls of other replacements and of the first one, a case the listing lacks and no
/// case.
fn catalog() -> Value {
    let record = |id: &str, controls: &[&str]| {
        let controls: Vec<String> = controls
            .iter()
            .map(|control| format!(r#"{{"test": "{control}", "violation": "violation Safe"}}"#))
            .collect();
        format!(
            r#"{{"id": "{id}", "job": "quint", "tests": ["m-typecheck", "m-safe"], "controls": [{}]}}"#,
            controls.join(", ")
        )
    };
    let records = [
        record("m-model", &["m-mutant-drop"]),
        record("m-bare", &[]),
        record("m-doubled", &["m-mutant-drop", "m-mutant-drop-again"]),
        record("m-named-twice", &["m-mutant-drop", "m-mutant-drop"]),
        record("m-two", &["m-mutant-two"]),
        record("n-model", &["n-mutant-drop"]),
        record("m-kept", &["m-mutant-kept"]),
        record("m-token", &["m-token-kept"]),
        record("m-reached", &["m-reach"]),
        record(
            "m-later",
            &["m-reach", "m-mutant-two", "m-mutant-kept", "m-mutant-drop"],
        ),
        record("join-model", &["join-mutant-drop"]),
        record("m-unlisted", &["m-mutant-gone"]),
        record("m-listed-twice", &["m-mutant-twice"]),
        record("m-unnamed", &[]).replace(
            r#""controls": []"#,
            r#""controls": [{"violation": "violation Safe"}]"#,
        ),
    ];
    json::parse(&format!(r#"{{"records": [{}]}}"#, records.join(", "))).expect("a catalog")
}

/// `checkout` is a checkout at `top` whose Quint runner is `quint`, with the fixture's
/// catalog.
fn checkout(top: &Path, quint: Runner) -> Checkout<'_> {
    Checkout {
        top,
        quint,
        declaration: QuintDeclaration::new(top),
        catalog: catalog(),
        committed: Value::Null,
        inventory: Value::Null,
        fuzz: Vec::new(),
        qualified: Vec::new(),
    }
}

/// `judge` is the judge of a row of the Quint lane over `selection`.
fn judge(selection: Selection<'static>) -> Judge<'static> {
    Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "e-m-keeps",
        job: "quint",
        module: None,
        selection,
    }
}

/// `run` is a run of the command over `checkout` for `judge`, with the mutant `[path, old,
/// new, expect]`.
fn run<'a>(
    checkout: &'a Checkout<'a>,
    environ: &'a Environ,
    judge: &'a Judge<'a>,
    mutant: [&'a str; 4],
) -> Run<'a> {
    let [path, old, new, expect] = mutant;
    Run {
        top: checkout.top,
        environ,
        checkout,
        commit: COMMIT,
        side: Tree::new(checkout.top, environ).at(COMMIT),
        judge,
        mutant: Mutant {
            path,
            old,
            new,
            expect,
        },
        reported: None,
    }
}

/// The arm serves the Quint job and judges records alone, so the command refuses a judge of
/// the lane that selects exact tests.
#[test]
fn the_arm_serves_the_quint_job_and_judges_records_alone() {
    assert_eq!(Quint.jobs(), ["quint"]);
    assert!(!Quint.exact());
}

/// A case's entry is its name with the outcome of the one case that the listing holds under
/// the name: the expected word, and for a case that TLC checks that word with the case's
/// property, so a type check and a sampled run read `ok` and no more. A name the runner does
/// not list has no entry, and
/// neither has a name it lists twice, so no detail holds a case that the command's image
/// does not list once over the checkout's models.
#[test]
fn a_case_s_entry_is_its_name_with_its_declared_outcome() {
    let scratch = Scratch::new("row-quint-entry");
    let checkout = checkout(&scratch.0, listing(&scratch, &cases()));
    for (name, entry) in [
        ("m-typecheck", "m-typecheck: ok"),
        ("m-sampled", "m-sampled: ok"),
        ("m-safe", "m-safe: ok Safe"),
        ("m-reach", "m-reach: violation Unreached"),
        ("m-mutant-drop", "m-mutant-drop: violation Safe"),
        ("m-mutant-kept", "m-mutant-kept: ok Safe"),
    ] {
        let read = Quint.entry(&checkout, name);
        let read = read.map_err(|refused| refused.reason().to_string());
        assert_eq!(read.as_deref(), Ok(entry));
    }
    for (name, how) in [
        (
            "m-mutant-twice",
            "which the Quint runner lists more than once",
        ),
        ("m-mutant-gone", "which the Quint runner does not list"),
    ] {
        let refused = Quint.entry(&checkout, name).expect_err("no entry");
        let reason = refused.reason().to_string();
        assert!(
            reason.starts_with("a detail holds no declared outcome of a case of the row's record")
                && reason.ends_with(how),
            "{name}: {reason}"
        );
    }
    assert_eq!(starts(&scratch), [start("--fields")], "one listing");
}

/// One row of the table of a mutant's control: what the case shows, the record the row's judge
/// names, the mutant's path, old text, new text and expected text, and the line by which the
/// lane rejects the mutant or a part of the refusal.
type Row = (
    &'static str,
    &'static str,
    [&'static str; 4],
    Result<&'static str, &'static str>,
);

/// The table of a mutant's control. A row's mutant is the one control of its record whose case
/// declares the row's one replacement in the model at the mutant's path; with no such control,
/// or with two, the arm refuses the row. The control's declared outcome is the rejection
/// whatever its word, and the row's expected text stands in the control's line and holds that
/// outcome whole.
#[rustfmt::skip]
const CONTROLS: &[Row] = &[
    ("the control selected: the one control of the record that declares the replacement",
        "m-model", [MODEL, DROP[0], DROP[1], "violation Safe"], Ok(REJECTION)),
    ("an expected text that is the whole line",
        "m-model", [MODEL, DROP[0], DROP[1], REJECTION], Ok(REJECTION)),
    ("an expected text that runs from the control's name through its outcome",
        "m-model", [MODEL, DROP[0], DROP[1], "drop: violation Safe"], Ok(REJECTION)),
    ("a control that the record names twice is one control",
        "m-named-twice", [MODEL, DROP[0], DROP[1], "violation Safe"], Ok(REJECTION)),
    ("the control selected behind a control of no replacement and controls of other replacements",
        "m-later", [MODEL, DROP[0], DROP[1], "violation Safe"], Ok(REJECTION)),
    ("a control of another model, at that model's path",
        "n-model", ["quint/n.qnt", DROP[0], DROP[1], "violation Safe"], Ok("control n-mutant-drop: violation Safe")),
    ("a control of a projection, at the joined model's path",
        "join-model", ["quint/joins.qnt", DROP[0], DROP[1], "violation Safe"], Ok("control join-mutant-drop: violation Safe")),
    ("a control whose declared outcome is a check that passes: that outcome is the rejection",
        "m-kept", [MODEL, "hold(x)", "held(x)", "ok Safe"], Ok("control m-mutant-kept: ok Safe")),
    ("a sampled control, whose declared outcome is its one word",
        "m-token", [MODEL, "tick(x)", "tock(x)", "ok"], Ok("control m-token-kept: ok")),
    ("the control missing: no control declares the mutant's old text",
        "m-model", [MODEL, "keep(y)", DROP[1], "violation Safe"], Err("no control of the record m-model declares the replacement")),
    ("the control missing: the control declares another new text",
        "m-model", [MODEL, DROP[0], "lose(x)", "violation Safe"], Err("no control of the record m-model declares the replacement")),
    ("the control missing: the replacement the other way round",
        "m-model", [MODEL, DROP[1], DROP[0], "violation Safe"], Err("no control of the record m-model declares the replacement")),
    ("the control missing: a record with no control",
        "m-bare", [MODEL, DROP[0], DROP[1], "violation Safe"], Err("no control of the record m-bare declares the replacement")),
    ("the control missing: the one control makes a further replacement, another mutant than the row's line",
        "m-two", [MODEL, DROP[0], DROP[1], "violation Safe"], Err("no control of the record m-two declares the replacement")),
    ("the control missing: the one control declares no replacement",
        "m-reached", [MODEL, DROP[0], DROP[1], "violation Unreached"], Err("no control of the record m-reached declares the replacement")),
    ("the control missing: the control's model is another file than the mutant's path",
        "n-model", [MODEL, DROP[0], DROP[1], "violation Safe"], Err("and no other, in quint/m.qnt")),
    ("the control missing: a projection's control is no control of a file of its family's name",
        "join-model", ["quint/join.qnt", DROP[0], DROP[1], "violation Safe"], Err("and no other, in quint/join.qnt")),
    ("the control missing: a file of the model's name in another directory is not the control's model",
        "m-model", ["models/m.qnt", DROP[0], DROP[1], "violation Safe"], Err("and no other, in models/m.qnt")),
    ("the control missing: the mutant's old text with a space behind it is another text",
        "m-model", [MODEL, "keep(x) ", DROP[1], "violation Safe"], Err("no control of the record m-model declares the replacement")),
    ("the control missing: the mutant's new text with a space ahead of it is another text",
        "m-model", [MODEL, DROP[0], " drop(x)", "violation Safe"], Err("no control of the record m-model declares the replacement")),
    ("the control doubled: two controls of the record declare the replacement",
        "m-doubled", [MODEL, DROP[0], DROP[1], "violation Safe"],
        Err("2 controls of the record m-doubled declare the mutant's replacement in quint/m.qnt, m-mutant-drop and m-mutant-drop-again among them")),
    ("a control whose declared outcome is a check that passes, under a row that expects a violation",
        "m-kept", [MODEL, "hold(x)", "held(x)", "violation Safe"], Err("does not stand in the line by which the lane's run rejects the mutant: control m-mutant-kept: ok Safe")),
    ("a control whose case the runner does not list",
        "m-unlisted", [MODEL, DROP[0], DROP[1], "violation Safe"], Err("which the Quint runner does not list")),
    ("a control whose case the runner lists twice",
        "m-listed-twice", [MODEL, "once(x)", "twice(x)", "violation Safe"], Err("which the Quint runner lists more than once")),
    ("a control that names no case",
        "m-unnamed", [MODEL, DROP[0], DROP[1], "violation Safe"], Err("a control of the record m-unnamed names no case")),
    ("an expected text that the rejection's line does not hold",
        "m-model", [MODEL, DROP[0], DROP[1], "violation Order"], Err("does not stand in the line by which the lane's run rejects the mutant: control m-mutant-drop: violation Safe")),
    ("an expected text that differs from the rejection's line in a letter's case",
        "m-model", [MODEL, DROP[0], DROP[1], "Violation Safe"], Err("does not stand in the line by which the lane's run rejects the mutant: control m-mutant-drop: violation Safe")),
    ("an expected text that the control's name alone holds",
        "m-model", [MODEL, DROP[0], DROP[1], "m-mutant-drop"], Err("does not hold the declared outcome of the mutant's control whole, so it does not state the outcome by which the lane's run rejects the mutant: control m-mutant-drop: violation Safe")),
    ("an expected text that is the word ahead of the control's name",
        "m-model", [MODEL, DROP[0], DROP[1], "control"], Err("does not hold the declared outcome of the mutant's control whole")),
    ("an expected text that is the outcome's word without its property",
        "m-model", [MODEL, DROP[0], DROP[1], "violation"], Err("does not hold the declared outcome of the mutant's control whole")),
    ("an expected text that is the property without the outcome's word",
        "m-model", [MODEL, DROP[0], DROP[1], "Safe"], Err("does not hold the declared outcome of the mutant's control whole")),
    ("an expected text that ends inside the property",
        "m-model", [MODEL, DROP[0], DROP[1], "drop: violation Saf"], Err("does not hold the declared outcome of the mutant's control whole")),
    ("an expected text that the control's name holds, with the outcome's word inside it",
        "m-token", [MODEL, "tick(x)", "tock(x)", "token"], Err("does not hold the declared outcome of the mutant's control whole, so it does not state the outcome by which the lane's run rejects the mutant: control m-token-kept: ok")),
    ("a record the catalog lacks",
        "m-gone", [MODEL, DROP[0], DROP[1], "violation Safe"], Err("holds no record m-gone")),
];

/// Each row of the table ends as it states, by the plan and by the mutant's verdict alike: a
/// plan that stands is a mismatch with the control's line and nothing said beside it, and a
/// refused plan is the same refusal of the mutant's run, so no rejection stands where the plan
/// refuses. The plan of a run that is asked for no mutant reads no control, so it stands for
/// each row of the table. A judge that selects exact tests names no record, so the arm
/// refuses it. The
/// whole table reads one listing of the runner's cases and starts nothing else.
#[test]
fn a_mutant_s_control_is_the_one_that_declares_the_row_s_replacement() {
    let scratch = Scratch::new("row-quint-controls");
    let checkout = checkout(&scratch.0, listing(&scratch, &cases()));
    let environ = Environ::new();
    let mut differing = Vec::new();
    for (shows, record, mutant, ends) in CONTROLS {
        let judge = judge(Selection::Record(record));
        let run = run(&checkout, &environ, &judge, *mutant);
        let said = |fault: super::Fault| fault.reason().to_string();
        let line = rejection(&run).map_err(said);
        let planned = Quint.planned(&run, true).map_err(said);
        let unasked = Quint.planned(&run, false).map_err(said);
        let judged = Quint.mutant(&run).map_err(said);
        let holds = match (ends, &line, &planned, &judged) {
            (Ok(ends), Ok(line), Ok(Ok(None)), Ok(Ok(verdict))) => {
                line == ends
                    && verdict.outcome == Outcome::Mismatch
                    && verdict.detail == *ends
                    && verdict.said.is_empty()
            }
            (Err(part), Err(line), Err(planned), Err(judged)) => {
                line.contains(part) && planned == line && judged == line
            }
            _ => false,
        };
        if !holds || unasked != Ok(Ok(None)) {
            let judged = judged.map(|verdict| verdict.map(|verdict| verdict.detail));
            differing.push(format!(
                "{shows}: {line:?}, {planned:?}, {judged:?}, with no mutant asked {unasked:?}"
            ));
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
    let exact = Selection::Exact {
        package: "m",
        target: "lib",
        tests: vec!["m-safe"],
    };
    let judge = judge(exact);
    let run = run(
        &checkout,
        &environ,
        &judge,
        [MODEL, DROP[0], DROP[1], "Safe"],
    );
    let refused = rejection(&run).expect_err("exact tests name no record");
    let reason = refused.reason().to_string();
    assert!(reason.contains("judges a record"), "{reason}");
    assert_eq!(starts(&scratch), [start("--fields")], "one listing");
}

/// The arm runs no recipe of its lane: asked for one in a scratch copy, it refuses, names
/// `EVIDENCE`, starts no listing and leaves no evidence directory, and the copy's removal
/// leaves the temporary directory empty. The temporary directory stands beside the test
/// executable, since a copy is made only under a directory the caller alone controls; where
/// the build's directory is one another user can write, no copy is made there, which the case
/// holds the copy's own refusal to.
#[test]
fn the_arm_runs_no_recipe_and_names_the_stored_lane_run_a_row_needs() {
    let repository = repository("row-quint-recipe", &[("a.txt", b"a\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let beside = std::env::current_exe().expect("the test executable's path");
    let beside = beside.parent().expect("the executable's directory");
    let scratch =
        Temporary(make_temp_dir("row-quint-tmp-", beside).expect("a directory beside it"));
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let shared = foreign_toolchain_paths(&scratch.0).expect("the directory's owners read");
    let ahead = Quint.unstored().expect_err("no recipe");
    let ahead = ahead.reason().to_string();
    assert!(
        ahead.starts_with("the arm of the job quint runs no recipe of its lane")
            && ahead.ends_with("with EVIDENCE"),
        "{ahead}"
    );
    if !shared.is_empty() {
        let refused = Worktree::within(top, &environ, &head, |_| Ok(()));
        let reason = refused.expect_err("no copy").reason().to_string();
        assert!(
            reason.starts_with("no scratch copy: another user owns or can write "),
            "{reason}"
        );
        return;
    }
    let listed = Scratch::new("row-quint-recipe-listing");
    let checkout = checkout(top, listing(&listed, &cases()));
    let judge = judge(Selection::Record("m-model"));
    let mut run = run(
        &checkout,
        &environ,
        &judge,
        [MODEL, DROP[0], DROP[1], "Safe"],
    );
    run.commit = &head;
    let ended = Worktree::within(top, &environ, &head, |copy| {
        let evidence = copy.beside("evidence");
        let refused = Quint.recipe(&run, copy, &evidence);
        assert!(!evidence.exists(), "the arm writes no evidence");
        refused.map(drop)
    });
    let reason = ended.expect_err("no recipe").reason().to_string();
    assert!(
        reason.starts_with("the arm of the job quint runs no recipe of its lane")
            && reason.ends_with("with EVIDENCE"),
        "{reason}"
    );
    assert!(starts(&listed).is_empty(), "the refusal starts no listing");
    let held = fs::read_dir(&scratch.0).expect("the directory lists");
    assert_eq!(held.count(), 0, "the copy is removed behind the refusal");
}

/// One case for each outcome of a row over a record of the lane, each from a judgment built
/// as a value of the kind `credit` returns, with the refusals the case states: the command's
/// one judgment reads them for every lane alike. A run that judged the record with no refusal
/// credits the row, its detail the record's cases with their declared outcomes, each control
/// behind the word `control`, and each record the row assumes. A case of the record with no `ok`
/// outcome is a mismatch, behind the refusals the judgment passes over; a lane that timed out
/// is an incomplete run; and a run that did not judge the
/// record, one with passed-over refusals alone and one with refusals under another record
/// alone are tool failures, so no credit rests on a record the run refused or did not judge.
/// The detail of an incomplete run and of a tool failure ends at the code, and the reason
/// stands in what the run says beside it.
/// When a first-shard mismatch ends a join, the receipt omits shard tool provenance, and the
/// judgment reports the mismatch. A run of one job with an empty tool provenance is a tool
/// failure, and a join whose receipt lists a shard's tools is a tool failure.
/// A credited detail names each record the row assumes, in the row's order, and holds one
/// entry for a control that the record names twice. Under `--mutant` a case of the record with
/// no `ok` outcome is a tool failure and no mismatch, so exit 1 of a mutant run is the
/// mutant's rejection alone, and a credited judgment stays credited, behind which the arm
/// gives the mutant its verdict.
/// A credited record with a case that the command's image does not list has no detail.
#[test]
fn a_row_over_a_quint_record_ends_in_each_outcome_by_the_lane_s_judgment() {
    let scratch = Scratch::new("row-quint-outcomes");
    let checkout = checkout(&scratch.0, listing(&scratch, &cases()));
    let environ = Environ::new();
    let held = |id: &str| {
        let found = super::record(&checkout.catalog, id);
        found.ok().flatten().expect("the fixture's record").clone()
    };
    let refused = |code: &'static str, record: Option<&str>, reason: &str| Refused {
        code,
        record: record.map_or(Value::Null, |record| Value::String(record.into())),
        reason: Value::String(reason.into()),
    };
    let lane = |records: &[&str], refusals: Vec<Refused>| Judged {
        records: records.iter().map(|id| held(id)).collect(),
        refusals,
        receipt: Value::Null,
        imported_sha256: None,
        passed: Vec::new(),
        failed: Vec::new(),
        evidence: std::path::PathBuf::new(),
    };
    let missing = "the control m-mutant-drop has no ok outcome";
    let credited = format!(
        "m-model: quint credited at {COMMIT}; m-typecheck: ok; m-safe: ok Safe; {REJECTION}"
    );
    let passed_over = || {
        vec![
            refused("selection-refused", None, "the lane's selection"),
            refused("raw-failed", None, "the raw run failed"),
        ]
    };
    let under = |mut refusals: Vec<Refused>, last: Refused| {
        refusals.push(last);
        refusals
    };
    let mutant = [MODEL, DROP[0], DROP[1], "Safe"];
    let own = judge(Selection::Record("m-model"));
    let own = run(&checkout, &environ, &own, mutant);
    let ends = |shows: &str, lane: Judged, assumed: &[&str], ends: (Outcome, &str, &str)| {
        let ended = verdict(&own, &Quint, &lane, assumed, false);
        let ended = ended.unwrap_or_else(|fault| panic!("{shows}: {}", fault.reason()));
        let ended = (ended.outcome, ended.detail.as_str(), ended.said.as_str());
        assert_eq!(ended, ends, "{shows}");
    };
    let none = "no refusal names the row's selection, and a run with a refusal credits none";
    let judged = lane(&["m-model"], Vec::new());
    ends("credited", judged, &[], (Outcome::Credited, &credited, ""));
    ends(
        "credited, with an assumed record",
        lane(&["m-bare", "m-model"], Vec::new()),
        &["m-bare"],
        (
            Outcome::Credited,
            &format!("{credited}; assumes m-bare"),
            "",
        ),
    );
    ends(
        "credited, with two assumed records in the row's order",
        lane(&["m-bare", "m-model", "n-model"], Vec::new()),
        &["n-model", "m-bare"],
        (
            Outcome::Credited,
            &format!("{credited}; assumes n-model; assumes m-bare"),
            "",
        ),
    );
    let failed = refused("missing-result", Some("m-model"), missing);
    let detail = format!("m-model: quint missing-result: {missing}");
    ends(
        "mismatch, behind the refusals the judgment passes over",
        lane(&[], under(passed_over(), failed)),
        &[],
        (Outcome::Mismatch, &detail, ""),
    );
    let unnamed = "the receipt names no tool provenance; the lane wrote no pins";
    let receipt = |completion: &str, inputs: &str, provenance: &str| {
        let tool = format!(r#"{{"name": "quint", "provenance": [{provenance}]}}"#);
        let text =
            format!(r#"{{"completion": "{completion}", "inputs": {{{inputs}}}, "tool": {tool}}}"#);
        json::parse(&text).expect("a receipt")
    };
    let ended_by_a_mismatch = |receipt: Value| {
        let refusals = vec![
            refused("selection-refused", None, "the lane's selection"),
            refused("missing-provenance", None, unnamed),
            refused("zero-executions", None, "the receipt counts no executions"),
            refused("missing-result", Some("m-model"), missing),
        ];
        Judged {
            receipt,
            ..lane(&[], refusals)
        }
    };
    let joined = r#""pins.txt": "0", "quint-shards.json": "1""#;
    ends(
        "mismatch, of a join that the mismatch ended in its first shard",
        ended_by_a_mismatch(receipt("completed", joined, "")),
        &[],
        (Outcome::Mismatch, &detail, ""),
    );
    let unbound = (
        Outcome::Failure,
        "m-model: quint missing-provenance",
        unnamed,
    );
    ends(
        "tool failure: a run of one job that names no tool provenance",
        ended_by_a_mismatch(receipt("completed", r#""pins.txt": "0""#, "")),
        &[],
        unbound,
    );
    ends(
        "tool failure: a join whose receipt names a shard's tools",
        ended_by_a_mismatch(receipt(
            "completed",
            joined,
            r#""- Quint shard 0: quint 1""#,
        )),
        &[],
        unbound,
    );
    ends(
        "tool failure: a join with no tool provenance that ended as no mismatch",
        ended_by_a_mismatch(receipt("tool failure", joined, "")),
        &[],
        unbound,
    );
    // An arm that names no refusal as a mismatch's passes none over by the receipt: under the
    // workspace arm, which takes that default, the join that the Quint arm reports as a
    // mismatch ends as the tool failure of its missing provenance. A judgment that passes the
    // refusal over for every arm ends it as the mismatch.
    let defaulted = ended_by_a_mismatch(receipt("completed", joined, ""));
    let defaulted = verdict(&own, &Workspace, &defaulted, &[], false);
    let defaulted = defaulted.unwrap_or_else(|fault| panic!("{}", fault.reason()));
    assert_eq!(
        (
            defaulted.outcome,
            defaulted.detail.as_str(),
            defaulted.said.as_str()
        ),
        unbound,
        "an arm with the default passes no missing provenance over"
    );
    let stopped = "the lane stopped at its limit";
    ends(
        "incomplete",
        lane(&[], vec![refused("timeout", None, stopped)]),
        &[],
        (Outcome::Incomplete, "m-model: quint timeout", stopped),
    );
    let unended = "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: the evidence holds failure.txt, which the lane writes where it fails";
    ends(
        "tool failure: a lane that failed behind its judge's credit",
        lane(&["m-model"], vec![refused("tool-failure", None, unended)]),
        &[],
        (Outcome::Failure, "m-model: quint tool-failure", unended),
    );
    let unjudged = "the lane's run did not judge the record";
    ends(
        "tool failure: a record the run did not judge",
        lane(&["m-bare"], Vec::new()),
        &[],
        (Outcome::Failure, "m-model: quint unjudged", unjudged),
    );
    let said = format!("the lane's selection; {none}");
    ends(
        "tool failure: passed-over refusals alone",
        lane(&["m-model"], passed_over()),
        &[],
        (Outcome::Failure, "m-model: quint selection-refused", &said),
    );
    let other = refused("missing-result", Some("m-bare"), missing);
    let said = format!("{missing}; {none}");
    ends(
        "tool failure: a refusal under another record alone",
        lane(&["m-model"], vec![other]),
        &[],
        (Outcome::Failure, "m-model: quint missing-result", &said),
    );
    let judged_as = |shows: &str, run: &Run<'_>, lane: Judged, mutated: bool| {
        let ended = verdict(run, &Quint, &lane, &[], mutated);
        let ended = ended.unwrap_or_else(|fault| panic!("{shows}: {}", fault.reason()));
        (ended.outcome, ended.detail, ended.said)
    };
    let failed = refused("missing-result", Some("m-model"), missing);
    assert_eq!(
        judged_as("under --mutant", &own, lane(&[], vec![failed]), true),
        (
            Outcome::Failure,
            "m-model: quint missing-result".to_owned(),
            missing.to_owned()
        ),
        "a case with no ok outcome under --mutant is no mismatch"
    );
    assert_eq!(
        judged_as("under --mutant", &own, lane(&["m-model"], Vec::new()), true),
        (Outcome::Credited, credited.clone(), String::new()),
        "a credited judgment under --mutant"
    );
    let twice = self::judge(Selection::Record("m-named-twice"));
    let twice = self::run(&checkout, &environ, &twice, mutant);
    assert_eq!(
        judged_as(
            "named twice",
            &twice,
            lane(&["m-named-twice"], Vec::new()),
            false
        ),
        (
            Outcome::Credited,
            credited.replacen("m-model", "m-named-twice", 1),
            String::new()
        ),
        "a control that the record names twice has one entry"
    );
    let judge = self::judge(Selection::Record("m-unlisted"));
    let run = self::run(
        &checkout,
        &environ,
        &judge,
        [MODEL, DROP[0], DROP[1], "Safe"],
    );
    let unlisted = verdict(&run, &Quint, &lane(&["m-unlisted"], Vec::new()), &[], false);
    let reason = unlisted.err().expect("no detail").reason().to_string();
    assert!(
        reason.ends_with("\"m-mutant-gone\", which the Quint runner does not list"),
        "{reason}"
    );
}

/// The checkout that holds the lane's own models, its expected outcomes and the catalog.
const REAL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Over the tree's own declarations, with the runner's listing as the command's image prints
/// it: the entry of each case is that case with the outcome that the lane's expected outcomes
/// pin for it, the text the lane's judge holds the case's result to, so a credited detail
/// states what the lane's run was held to. A type check, a replay and the sampled run read
/// `ok` and no more. The handshake record's one control, whose declared outcome is the check
/// that passes, is the mutant of a row that names its replacement and expects that outcome:
/// the plan stands and the arm's verdict is the mismatch with the control's line.
#[test]
fn the_tree_s_cases_read_as_the_lane_pins_them_and_its_reach_control_rejects() {
    let real = Path::new(REAL);
    let read = |path: &str| {
        let text = fs::read_to_string(real.join(path)).expect("the tree holds the file");
        json::parse(&text).expect("the file is JSON")
    };
    let listed = listed_fields(real).expect("the tree's cases list");
    let scratch = Scratch::new("row-quint-tree");
    let runner = listing(&scratch, &json::dump(&Value::Array(listed)));
    let mut checkout = checkout(&scratch.0, runner);
    checkout.catalog = read("verification/obligations.json");
    let Value::Object(registry) = read("verification/quint/expected.json") else {
        panic!("the lane's expected outcomes are an object");
    };
    let Some(Value::Object(pins)) = registry.get("cases") else {
        panic!("the lane's expected outcomes hold their cases");
    };
    let (mut differing, mut bare) = (Vec::new(), 0);
    for (name, pin) in pins.iter() {
        let name = name.to_string();
        let outcome = match pin {
            Value::Object(pin) => match pin.get("outcome") {
                Some(Value::String(outcome)) => outcome.to_string(),
                _ => panic!("{name}: the pin holds no outcome"),
            },
            _ => panic!("{name}: the pin is no object"),
        };
        bare += usize::from(outcome == "ok");
        let entry = Quint.entry(&checkout, &name);
        let entry = entry.map_err(|refused| refused.reason().to_string());
        if entry != Ok(format!("{name}: {outcome}")) {
            differing.push(format!("{name}: {entry:?} beside the pinned {outcome}"));
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("\n"));
    assert!(bare > 0, "the lane pins a case that TLC does not check");
    let judge = judge(Selection::Record(
        "q1-handshake-reachable-actions-and-outcomes",
    ));
    let environ = Environ::new();
    let mutant = [
        "quint/session.qnt",
        "          reboot(peer), reopen(peer) },",
        "          reopen(peer) },",
        "ok unreached",
    ];
    let run = run(&checkout, &environ, &judge, mutant);
    let said = |fault: super::Fault| fault.reason().to_string();
    assert_eq!(Quint.planned(&run, true).map_err(said), Ok(Ok(None)));
    let ended = Quint.mutant(&run).map_err(said).expect("the control");
    let ended = ended.expect("no signal interrupts the arm");
    let line = "control mutant-step-drops-reboot: ok unreached";
    assert_eq!(
        (ended.outcome, ended.detail.as_str()),
        (Outcome::Mismatch, line)
    );
}

/// A stored run of the lane is bound to a commit by the results its runner writes at its end:
/// a run of one job that holds them and a join whose shards each hold them are taken, and a
/// run or a shard that holds none, as a runner that was stopped leaves it, is refused in words
/// that name no place of the evidence but the shard, so no receipt names a commit for a run
/// that states no revision. A join whose `shards` lists no shard holds no results at all and
/// is refused as well, where a join of one shard with its results is taken: the lane's judge
/// compares what stands. Results among a run's cases, in its `quint` directory, are not the
/// run's own, and a `shards` that cannot be listed is refused. The arm reads nothing of the
/// results.
#[test]
fn a_stored_run_that_states_no_revision_is_refused() {
    let scratch = Scratch::new("row-quint-bound");
    let made = |path: &str| {
        let directory = scratch.0.join(path);
        fs::create_dir_all(&directory).expect("a directory is made");
        directory
    };
    let results = |directory: &Path| {
        fs::write(directory.join("results.json"), "no JSON").expect("the results are written");
    };
    let bound = |evidence: &Path| {
        let bound = Quint.bound(COMMIT, evidence);
        bound.map_err(|refused| refused.reason().to_string())
    };
    let stopped = made("stopped");
    fs::write(stopped.join("quint.exit"), "124\n").expect("the exit is written");
    let refused = bound(&stopped).expect_err("no results");
    assert!(
        refused.starts_with(
            "the stored lane run states no revision: it holds no regular file results.json there"
        ),
        "{refused}"
    );
    assert!(!refused.contains("row-quint-bound"), "{refused}");
    results(&stopped);
    assert_eq!(bound(&stopped), Ok(None));
    let join = made("join");
    let (first, second) = (made("join/shards/first"), made("join/shards/second"));
    results(&first);
    let refused = bound(&join).expect_err("a shard with no results");
    assert!(
        refused.starts_with("the stored lane run states no revision in its shard second: "),
        "{refused}"
    );
    assert!(!refused.contains("row-quint-bound"), "{refused}");
    results(&second);
    assert_eq!(bound(&join), Ok(None));
    let (empty, lone) = (made("empty"), made("lone"));
    made("empty/shards");
    let refused = bound(&empty).expect_err("a join with no shard");
    assert!(
        refused.starts_with(
            "the stored lane run states no revision: its shards lists no directory of a shard, "
        ),
        "{refused}"
    );
    assert!(!refused.contains("row-quint-bound"), "{refused}");
    results(&empty);
    assert!(
        bound(&empty).is_err(),
        "results beside the shards are none of a join"
    );
    results(&made("lone/shards/first"));
    assert_eq!(
        bound(&lone),
        Ok(None),
        "a join of one shard with its results"
    );
    let directory = made("directory");
    fs::create_dir(directory.join("results.json")).expect("a directory of the results' name");
    assert!(bound(&directory).is_err(), "a directory is no results");
    let deep = made("deep");
    results(&made("deep/quint"));
    assert!(
        bound(&deep).is_err(),
        "results among the run's cases are none of the run's own"
    );
    // A directory of no mode lists for no one but a privileged user, who reads the join by its
    // shard as before.
    let (locked, shards) = (made("locked"), made("locked/shards"));
    results(&made("locked/shards/first"));
    let mode = |mode| fs::set_permissions(&shards, fs::Permissions::from_mode(mode));
    mode(0o000).expect("the mode is taken");
    let (lists, taken) = (fs::read_dir(&shards).is_ok(), bound(&locked));
    mode(0o700).expect("the mode is given back");
    match lists {
        true => assert_eq!(taken, Ok(None)),
        false => {
            let refused = taken.expect_err("shards that cannot be listed");
            let unlisted = "the shards of the stored lane run cannot be listed: ";
            assert!(refused.starts_with(unlisted), "{refused}");
            assert!(!refused.contains("row-quint-bound"), "{refused}");
        }
    }
}

/// The arm tests each entry of a join's `shards` as the directory lists it, by the entry's own
/// kind. A regular file among the shards is no shard's directory: a join whose shards each
/// hold their results is taken beside one, where an arm that asks every entry for results
/// refuses the join by the file's name as a shard that was stopped, and a `shards` of such
/// files alone lists no shard. Of two shards with no results the refusal names the least,
/// `a` ahead of `b`, whatever order a file system lists them in, and a directory of the
/// results' name is no results: the refusal says that no regular file stands there.
#[test]
fn a_join_s_entries_are_tested_by_their_kind_and_the_least_shard_with_no_results_is_named() {
    let scratch = Scratch::new("row-quint-entries");
    let made = |path: &str| {
        let directory = scratch.0.join(path);
        fs::create_dir_all(&directory).expect("a directory is made");
        directory
    };
    let results = |directory: &Path| {
        fs::write(directory.join("results.json"), "no JSON").expect("the results are written");
    };
    let bound = |evidence: &Path| {
        let bound = Quint.bound(COMMIT, evidence);
        bound.map_err(|refused| refused.reason().to_string())
    };
    let join = made("join");
    results(&made("join/shards/first"));
    results(&made("join/shards/second"));
    fs::write(join.join("shards/notes.txt"), "no shard").expect("a file among the shards");
    assert_eq!(bound(&join), Ok(None), "a regular file among the shards");
    let filed = made("filed");
    made("filed/shards");
    fs::write(filed.join("shards/notes.txt"), "no shard").expect("a file among the shards");
    let refused = bound(&filed).expect_err("a join of no shard's directory");
    let none = "the stored lane run states no revision: its shards lists no directory of a shard, ";
    assert!(refused.starts_with(none), "{refused}");
    let pair = made("pair");
    for shard in ["pair/shards/b", "pair/shards/a", "pair/shards/c"] {
        made(shard);
    }
    results(&scratch.0.join("pair/shards/c"));
    fs::create_dir(scratch.0.join("pair/shards/b/results.json")).expect("a directory");
    let refused = bound(&pair).expect_err("two shards with no results");
    let least = "the stored lane run states no revision in its shard a: it holds no regular file results.json there";
    assert!(refused.starts_with(least), "{refused}");
    assert!(!refused.contains("row-quint-entries"), "{refused}");
}

/// A first-shard mismatch from `credit` to a written receipt. The lane's receipt is shaped as
/// the lane's judge derives it for a join that a mismatch ended in its first shard: a
/// completed run whose selection is not credited and names the judge's reason, no execution,
/// no line of tool provenance, and the join's `quint-shards.json` and `pins.txt` bound by the
/// digests of the texts the judge writes where no shard passed, an empty object and an empty
/// line. `credit` refuses that receipt by its selection, by the missing provenance, by the
/// zero executions and, under the record, by its case with no `ok` outcome, in that order.
/// The command's judgment of those refusals over that receipt is the record's mismatch under
/// the Quint arm, with the case's refusal as its detail, and the receipt written for it holds
/// that outcome and that detail in its key. Under an arm that passes nothing over, the same
/// refusals end as the tool failure of the missing provenance, which leaves no receipt of a
/// mismatch: so the mismatch rests on the arm's reading of the receipt and on the order of
/// `credit`'s refusals together.
#[test]
fn a_first_shard_mismatch_runs_from_credit_s_refusals_to_a_written_receipt() {
    let world = World::new("row-quint-first-shard");
    let (manifest, pins) = ("{}\n", "\n");
    fs::write(world.evidence().join("quint-shards.json"), manifest).expect("the manifest");
    fs::write(world.evidence().join("pins.txt"), pins).expect("the pins");
    let digest = |text: &str| format!(r#""{}""#, hexdigest(text.as_bytes()));
    let reason = "the runner exited 1: it refused q1 by its outcome: its outcome";
    let (manifest, pins, reason) = (digest(manifest), digest(pins), format!(r#""{reason}""#));
    let receipt = planted(
        honest("quint", "null", "null"),
        &[
            ("inputs:quint-shards.json", &manifest),
            ("inputs:pins.txt", &pins),
            ("tool.provenance", "[]"),
            ("selection.credited", "false"),
            ("selection.reason", &reason),
            ("executions", "0"),
            ("executed", "[]"),
        ],
    );
    let (records, refusals) = credited(
        &world,
        ("quint", None),
        &receipt,
        (None, None),
        &Cell::new(0),
        true,
    )
    .expect("credit judges the receipt");
    let codes: Vec<(&str, String)> = refusals
        .iter()
        .map(|refused| (refused.code, json::line(&refused.record)))
        .collect();
    assert_eq!(
        codes,
        [
            ("selection-refused", "null".to_owned()),
            ("missing-provenance", "null".to_owned()),
            ("zero-executions", "null".to_owned()),
            ("missing-result", r#""open""#.to_owned()),
        ]
    );
    let lane = Judged {
        records,
        refusals,
        receipt,
        imported_sha256: None,
        passed: Vec::new(),
        failed: Vec::new(),
        evidence: std::path::PathBuf::new(),
    };
    let scratch = Scratch::new("row-quint-first-shard-run");
    let checkout = checkout(&scratch.0, listing(&scratch, &cases()));
    let environ = Environ::new();
    let judge = Judge {
        row: "e-open-holds",
        ..judge(Selection::Record("open"))
    };
    let run = run(
        &checkout,
        &environ,
        &judge,
        [MODEL, DROP[0], DROP[1], "Safe"],
    );
    let said = |fault: super::Fault| fault.reason().to_string();
    let ended = verdict(&run, &Quint, &lane, &[], false).map_err(said);
    let ended = ended.expect("the judgment ends");
    let detail = "open: quint missing-result: q1 has no ok outcome";
    assert_eq!(
        (ended.outcome, ended.detail.as_str(), ended.said.as_str()),
        (Outcome::Mismatch, detail, "")
    );
    let other = verdict(&run, &Workspace, &lane, &[], false).map_err(said);
    let other = other.expect("the judgment ends");
    assert_eq!(
        (other.outcome, other.detail.as_str()),
        (Outcome::Failure, "open: quint missing-provenance")
    );
    let place = scratch.0.join("r.json");
    // Each directory above the place is read as the caller's alone, whoever owns the temporary
    // directory of the host the case runs on.
    let place = placed_by(&place, &[], &|_| Ok(Vec::new()), identity);
    let place = place.map_err(said).expect("the place");
    let written = written(
        &place,
        &Receipt {
            row: judge.row,
            mode: "live",
            command: &judge.words(),
            inputs: &[],
            outcome: ended.outcome,
            detail: &ended.detail,
            started: "2026-01-01T00:00:00Z",
            seconds: 0.0,
            commit: COMMIT,
            evidence: "stored",
            lane_receipt: lane.imported_sha256.as_deref(),
        },
    );
    written.map_err(said).expect("the receipt is written");
    let text = fs::read_to_string(scratch.0.join("r.json")).expect("the receipt reads");
    let Ok(Value::Object(receipt)) = json::parse(&text) else {
        panic!("the receipt is an object: {text}");
    };
    let Some(Value::Object(key)) = receipt.get("key") else {
        panic!("the receipt holds its key: {text}");
    };
    let held = |name: &str| key.get(name).map(json::line);
    assert_eq!(held("outcome").as_deref(), Some(r#""mismatch""#));
    assert_eq!(held("detail"), Some(format!(r#""{detail}""#)));
}
