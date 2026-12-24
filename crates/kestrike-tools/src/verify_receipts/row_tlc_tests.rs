use std::fs;
use std::path::Path;

use super::super::admit::{Checkout, WORKFLOW};
use super::super::command::Judged;
use super::super::credit::Refused;
use super::super::pointer_links::{Judge, Selection};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::row::{Arm, Mutant, Run, verdict, weighed};
use super::super::row_receipt::Outcome;
use super::super::starts::Starts;
use super::{HOSTED_STEPS, Tlc, WORKFLOW_VALUES, rejection};
use crate::environ::Environ;
use crate::json::{self, Value};
use crate::measurement_frame::tracked_tree::{self, commit, repository};
use crate::paths::tests::Scratch;
use crate::tla_check::{self, Case, violation};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const MODEL: &str = "tla/M.tla";
const DROP: [&str; 2] = ["    /\\ keep(x)", "    /\\ drop(x)"];
const REJECTION: &str = "control m-drop: Error: Invariant Safe is violated.";
const KILLED: &str = "Error: Invariant Safe is violated.";
const OWN: [&str; 4] = [MODEL, DROP[0], DROP[1], KILLED];

fn cases() -> Vec<Case> {
    let case = |name: &str, target: &str| Case::new(name, "M.cfg", "MMC", target, &[]);
    let mutant = |name: &str, target: &str, old: &str, new: &str| Case {
        mutation: Some((old.to_owned(), new.to_owned())),
        expected: violation("Safe"),
        ..case(name, target)
    };
    let line = |text: &str| format!("{text}\n");
    vec![
        case("m-safe", "M.tla"),
        mutant("m-drop", "M.tla", &line(DROP[0]), &line(DROP[1])),
        mutant("m-drop-again", "M.tla", DROP[0], DROP[1]),
        mutant("m-two-lines", "M.tla", "a\nb\n", "c\nd\n"),
        mutant("m-open-end", "M.tla", &line(DROP[0]), DROP[1]),
        mutant("n-drop", "N.tla", DROP[0], DROP[1]),
        case("m-twice", "M.tla"),
        case("m-twice", "M.tla"),
        Case {
            expected: "Stuck.".to_owned(),
            ..mutant("m-stuck", "M.tla", "stuck", "free")
        },
        Case {
            expected: tla_check::COMPLETED.to_owned(),
            ..mutant("m-completes", "M.tla", "reach", "rest")
        },
        Case {
            expected: "Error: Deadlock reached.".to_owned(),
            ..mutant("m-deadlocks", "M.tla", "move", "wait")
        },
    ]
}

fn catalog() -> Value {
    let record = |id: &str, controls: &[&str]| {
        let controls: Vec<String> = controls
            .iter()
            .map(|control| format!(r#"{{"test": "{control}", "violation": "Safe"}}"#))
            .collect();
        format!(
            r#"{{"id": "{id}", "job": "tlc", "module": "pr", "tests": ["m-safe"], "controls": [{}]}}"#,
            controls.join(", ")
        )
    };
    let records = [
        record("m-model", &["m-drop"]),
        record("m-bare", &[]),
        record("m-doubled", &["m-drop", "m-drop-again"]),
        record("m-named-twice", &["m-drop", "m-drop"]),
        record(
            "m-later",
            &["m-two-lines", "m-open-end", "n-drop", "m-drop"],
        ),
        record("n-model", &["n-drop"]),
        record("m-unlisted", &["m-gone"]),
        record("m-listed-twice", &["m-twice"]),
        record("m-unread", &["m-stuck"]),
        record("m-completing", &["m-completes"]),
        record("m-deadlocking", &["m-deadlocks"]),
        record("m-scheduled", &["m-drop"]).replace(r#""module": "pr""#, r#""module": "scheduled""#),
        record("m-other-job", &["m-drop"]).replace(r#""job": "tlc""#, r#""job": "quint""#),
        record("m-unnamed", &[]).replace(
            r#""controls": []"#,
            r#""controls": [{"violation": "Safe"}]"#,
        ),
    ];
    json::parse(&format!(r#"{{"records": [{}]}}"#, records.join(", "))).expect("a catalog")
}

fn checkout(top: &Path, catalog: Value) -> Checkout<'_> {
    Checkout {
        top,
        quint: Runner::new(Starts::own(top)),
        declaration: QuintDeclaration::new(top),
        catalog,
        inventory: Value::Null,
        fuzz: Vec::new(),
        qualified: Vec::new(),
    }
}

fn judge(selection: Selection<'static>) -> Judge<'static> {
    Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "e-m-keeps",
        job: "tlc",
        module: Some("pr"),
        selection,
    }
}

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

fn held(run: &Run<'_>) -> [Result<(), String>; 2] {
    let ahead = Tlc.planned(run, false).map(drop);
    let behind = Tlc.closing(run);
    [ahead, behind].map(|held| held.map_err(|refused| refused.reason().to_string()))
}

fn refused(run: &Run<'_>, opening: &str) {
    for held in held(run) {
        let reason = held.expect_err("a model that the commit does not hold as a regular file");
        assert!(reason.starts_with(opening), "{reason}");
    }
}

fn at<'a>(
    checkout: &'a Checkout<'a>,
    environ: &'a Environ,
    judge: &'a Judge<'a>,
    head: &'a str,
    mutant: [&'a str; 4],
) -> Run<'a> {
    Run {
        commit: head,
        side: Tree::new(checkout.top, environ).at(head),
        ..run(checkout, environ, judge, mutant)
    }
}

#[test]
fn a_mutant_s_control_is_the_one_whose_case_declares_the_row_s_one_line_replacement() {
    let scratch = Scratch::new("row-tlc-controls");
    let checkout = checkout(&scratch.0, catalog());
    let environ = Environ::new();
    let listed = cases();
    let rejected = |record: &'static str, mutant: [&str; 4]| {
        let judge = judge(Selection::Record(record));
        let run = run(&checkout, &environ, &judge, mutant);
        rejection(&run, &listed).map_err(|refused| refused.reason().to_string())
    };
    let own = [MODEL, DROP[0], DROP[1], KILLED];
    assert_eq!(rejected("m-model", own), Ok(REJECTION.to_owned()));
    assert_eq!(rejected("m-named-twice", own), Ok(REJECTION.to_owned()));
    assert_eq!(rejected("m-later", own), Ok(REJECTION.to_owned()));
    let whole = [MODEL, DROP[0], DROP[1], REJECTION];
    assert_eq!(rejected("m-model", whole), Ok(REJECTION.to_owned()));
    let none = |record: &str, path: &str| {
        Err(format!(
            "no control of the record {record} declares the replacement of the mutant's old text by its new text in {path}"
        ))
    };
    assert_eq!(rejected("m-bare", own), none("m-bare", MODEL));
    assert_eq!(rejected("n-model", own), none("n-model", MODEL));
    let other = ["tla/N.tla", DROP[0], DROP[1], KILLED];
    assert_eq!(rejected("m-model", other), none("m-model", "tla/N.tla"));
    let reversed = [MODEL, DROP[1], DROP[0], KILLED];
    assert_eq!(rejected("m-model", reversed), none("m-model", MODEL));
    let doubled = "2 controls of the record m-doubled declare the mutant's replacement in tla/M.tla, m-drop and m-drop-again among them, where one control is the row's mutant";
    assert_eq!(rejected("m-doubled", own), Err(doubled.to_owned()));
    let unheld = format!(
        "the row's expected text, its mutant.expect, does not end the line by which the lane's run rejects the mutant with the declared outcome of the mutant's control whole: {REJECTION}"
    );
    for expect in [
        "Safe is violated.",
        "Error: Invariant Safe",
        "Invariant Live is violated.",
        "Error: Invariant Live is violated.",
        "m-drop: Error: Invariant Safe is violated",
    ] {
        let partial = [MODEL, DROP[0], DROP[1], expect];
        assert_eq!(
            rejected("m-model", partial),
            Err(unheld.clone()),
            "{expect}"
        );
    }
    let unlisted = "the arm reads a control of the record m-unlisted of no one case: the TLC runner lists the case \"m-gone\" 0 times, not once";
    assert_eq!(rejected("m-unlisted", own), Err(unlisted.to_owned()));
    let twice = "the arm reads a control of the record m-listed-twice of no one case: the TLC runner lists the case \"m-twice\" 2 times, not once";
    assert_eq!(rejected("m-listed-twice", own), Err(twice.to_owned()));
    let unnamed =
        "a control of the record m-unnamed names no case, so the arm reads no replacement of it";
    assert_eq!(rejected("m-unnamed", own), Err(unnamed.to_owned()));
    let unread = rejected("m-unread", [MODEL, "stuck", "free", "Stuck."]);
    let unread = unread.expect_err("an outcome with no exit status");
    assert!(
        unread
            .starts_with("the case m-stuck declares an outcome that the TLC runner does not read"),
        "{unread}"
    );
    for (record, old, new, expect) in [
        ("m-completing", "reach", "rest", "ok"),
        ("m-deadlocking", "move", "wait", "Error: Deadlock reached."),
    ] {
        let unkilled = rejected(record, [MODEL, old, new, expect]).expect_err("no kill");
        let none = "which is no violation of an invariant or of an action property";
        assert!(unkilled.contains(none), "{unkilled}");
    }
    let profiled = "the row is none of its record's profile: its judge names the module \"pr\", and its record m-scheduled states the module \"scheduled\"";
    let elsewhere = "verification/obligations.json holds no record m-other-job of the job tlc, which the judge names";
    for (record, refusal) in [("m-scheduled", profiled), ("m-other-job", elsewhere)] {
        assert_eq!(rejected(record, own), Err(refusal.to_owned()));
        let judge = judge(Selection::Record(record));
        let live = Tlc.planned(&run(&checkout, &environ, &judge, own), false);
        let live = live.map_err(|refused| refused.reason().to_string());
        assert_eq!(
            live,
            Err(refusal.to_owned()),
            "ahead of the lane, with no mutant"
        );
    }
    let absent = rejected("m-absent", own);
    assert_eq!(
        absent,
        Err("verification/obligations.json holds no record m-absent".to_owned())
    );
    let exact = judge(Selection::Exact {
        package: "p",
        target: "lib",
        tests: vec!["a"],
    });
    let refused = rejection(&run(&checkout, &environ, &exact, own), &listed);
    let refused = refused.expect_err("no record").reason().to_string();
    assert_eq!(
        refused,
        "the arm of the job tlc judges a record, and the judge selects exact tests"
    );
}

#[test]
fn a_row_of_the_tlc_lane_ends_in_each_outcome_by_the_lane_s_judgment() {
    const RECORDS: &str = r#"{"records": [
        {"id": "identity-holds", "job": "tlc", "module": "pr", "tests": ["identity"],
         "controls": [{"test": "admit-over-share", "violation": "Capacity"}]},
        {"id": "other", "job": "tlc", "module": "pr", "tests": [], "controls": []},
        {"id": "unlisted", "job": "tlc", "module": "pr", "tests": ["no-such-case"], "controls": []}]}"#;
    let scratch = Scratch::new("row-tlc-outcomes");
    let checkout = checkout(&scratch.0, json::parse(RECORDS).expect("a catalog"));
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
        passed: Vec::new(),
    };
    let mutant = ["tla/Identity.tla", "a", "b", "c"];
    let own = judge(Selection::Record("identity-holds"));
    let own = run(&checkout, &environ, &own, mutant);
    let ends = |shows: &str, lane: Judged, ends: (Outcome, &str, &str)| {
        let ended = verdict(&own, &Tlc, &lane, &[], false);
        let ended = ended.unwrap_or_else(|fault| panic!("{shows}: {}", fault.reason()));
        let ended = (ended.outcome, ended.detail.as_str(), ended.said.as_str());
        assert_eq!(ended, ends, "{shows}");
    };
    let credited = format!(
        "identity-holds: tlc credited at {COMMIT}; identity: ok; control admit-over-share: Error: Invariant Capacity is violated."
    );
    let judged = lane(&["identity-holds"], Vec::new());
    ends("credited", judged, (Outcome::Credited, &credited, ""));
    let missing = "identity has no ok outcome";
    let unmet = vec![
        refused(
            "selection-refused",
            None,
            "admit-over-share: outcome mismatch",
        ),
        refused("zero-executions", None, "the receipt counts no executions"),
        refused("missing-result", Some("identity-holds"), missing),
    ];
    let detail = format!("identity-holds: tlc missing-result: {missing}");
    ends(
        "mismatch",
        lane(&[], unmet),
        (Outcome::Mismatch, &detail, ""),
    );
    for code in ["timeout", "exhausted"] {
        let stopped = "the model check stopped at its limit";
        let detail = format!("identity-holds: tlc {code}");
        let judged = lane(&[], vec![refused(code, None, stopped)]);
        ends(code, judged, (Outcome::Incomplete, &detail, stopped));
    }
    let unjudged = "the lane's run did not judge the record";
    ends(
        "tool failure",
        lane(&["other"], Vec::new()),
        (Outcome::Failure, "identity-holds: tlc unjudged", unjudged),
    );
    let unlisted = judge(Selection::Record("unlisted"));
    let unlisted = run(&checkout, &environ, &unlisted, mutant);
    let undeclared = verdict(
        &unlisted,
        &Tlc,
        &lane(&["unlisted"], Vec::new()),
        &[],
        false,
    );
    let reason = undeclared.err().expect("no detail").reason().to_string();
    assert_eq!(
        reason,
        "a detail holds no declared outcome of a case of the row's record: the TLC runner lists the case \"no-such-case\" 0 times, not once"
    );
    let receipt = |credited: bool| {
        let text = format!(
            r#"{{"selection": {{"credited": {credited}, "reason": "admit-over-share: outcome mismatch"}}}}"#
        );
        json::parse(&text).expect("a receipt")
    };
    let ended = |exit: Option<&str>, failure: Option<&str>| {
        for (name, text) in [("exit.txt", exit), ("failure.txt", failure)] {
            let path = scratch.0.join(name);
            match text {
                Some(text) => fs::write(path, text).expect("the lane's record"),
                None => drop(fs::remove_file(path)),
            }
        }
        let stated = Tlc.search(&scratch.0, &receipt(true), false);
        stated.map_err(|refused| refused.reason().to_string())
    };
    assert_eq!(
        ended(Some("0\n"), None),
        Ok(None),
        "a credited profile of a lane that ended on its judge's credit states nothing more"
    );
    let stopped =
        "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: ";
    let failed = "the evidence holds failure.txt, which the lane writes where it fails";
    let unended = "the evidence holds no exit.txt, which the lane writes behind its judge";
    let other = |exit: &str| {
        format!(
            "exit.txt holds \"{exit}\", where a lane that ends behind its judge's credit records 0"
        )
    };
    for (exit, failure, why) in [
        (None, None, unended.to_owned()),
        (Some("143\n"), None, other("143\\n")),
        (Some("0"), None, other("0")),
        (Some("0\n0\n"), None, other("0\\n0\\n")),
        (Some(""), None, other("")),
        (
            Some("0\n"),
            Some("Cargo.lock changed during the lane\n"),
            failed.to_owned(),
        ),
        (Some("0\n"), Some(""), failed.to_owned()),
    ] {
        let reason = format!("{stopped}{why}");
        assert_eq!(ended(exit, failure), Err(reason), "{exit:?} {failure:?}");
    }
    assert_eq!(ended(Some("0\n"), None), Ok(None));
    let unmet = || {
        vec![
            refused(
                "selection-refused",
                None,
                "admit-over-share: outcome mismatch",
            ),
            refused("missing-result", Some("identity-holds"), missing),
        ]
    };
    for mutated in [false, true] {
        let judged = Judged {
            receipt: receipt(false),
            ..lane(&[], unmet())
        };
        let search = || Tlc.search(&scratch.0, &judged.receipt, false);
        let whole = weighed(&own, &Tlc, &judged, &[], mutated, search);
        let reason = whole.err().expect("no verdict").reason().to_string();
        assert_eq!(
            reason,
            "the lane's judge refused the profile's run as a whole, and its receipt attributes that to no case, so the run gives no verdict on the row: admit-over-share: outcome mismatch",
            "under --mutant: {mutated}"
        );
        let silent = weighed(&own, &Tlc, &lane(&[], unmet()), &[], mutated, || Ok(None));
        let silent = silent
            .map(|ended| ended.outcome)
            .map_err(|fault| fault.reason().to_string());
        let unstated = match mutated {
            true => Outcome::Failure,
            false => Outcome::Mismatch,
        };
        assert_eq!(silent, Ok(unstated), "under --mutant: {mutated}");
        let limit = refused("timeout", None, "the model check stopped at its limit");
        let stopped = lane(&[], vec![limit]);
        let ended = weighed(&own, &Tlc, &stopped, &[], mutated, || {
            panic!("an incomplete run asks for no search")
        });
        let ended = ended
            .map(|ended| ended.outcome)
            .map_err(|fault| fault.reason().to_string());
        assert_eq!(ended, Ok(Outcome::Incomplete), "under --mutant: {mutated}");
    }
    for unattributed in [receipt(false), Value::Null] {
        let unstated = Tlc.search(&scratch.0, &unattributed, false);
        let reason = unstated.expect_err("no verdict").reason().to_string();
        let whole = "the lane's judge refused the profile's run as a whole";
        assert!(reason.starts_with(whole), "{reason}");
    }
    assert_eq!(Tlc.jobs(), ["tlc"]);
    assert!(!Tlc.exact());
    assert_eq!(Tlc.declared(), ["verification/tlc/expected.json"]);
}

#[test]
fn the_tree_s_own_control_rejects_its_declared_replacement_in_the_tree_s_model() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let catalog = fs::read_to_string(top.join("verification/obligations.json"));
    let catalog = json::parse(&catalog.expect("the catalog reads")).expect("the catalog parses");
    let listed = tla_check::cases();
    let share = listed.iter().find(|case| case.name == "admit-over-share");
    let (old, new) = share
        .and_then(|case| case.mutation.as_ref())
        .expect("a mutation");
    let model = fs::read_to_string(top.join("tla/Identity.tla")).expect("the model reads");
    assert_eq!(
        model.matches(old.as_str()).count(),
        1,
        "the old text stands once"
    );
    let repository = repository("row-tlc-own", &[("tla/Identity.tla", model.as_bytes())]);
    let head = commit(&repository.0, "the tree's model");
    let checkout = checkout(&repository.0, catalog);
    let environ = tracked_tree::environ();
    let judge = judge(Selection::Record(
        "exact-identity-gates-every-owner-mutation",
    ));
    let killed = "Error: Invariant Capacity is violated.";
    let own = ["tla/Identity.tla", old, new, killed];
    let run = at(&checkout, &environ, &judge, &head, own);
    let line = rejection(&run, &listed).map_err(|refused| refused.reason().to_string());
    assert_eq!(line, Ok(format!("control admit-over-share: {killed}")));
    let planned = Tlc
        .planned(&run, true)
        .map_err(|refused| refused.reason().to_string());
    assert_eq!(planned, Ok(Ok(None)));
    let reversed = ["tla/Identity.tla", new, old, killed];
    let reversed = at(&checkout, &environ, &judge, &head, reversed);
    let live = Tlc
        .planned(&reversed, false)
        .map_err(|refused| refused.reason().to_string());
    assert_eq!(live, Ok(Ok(None)), "a live plan asks for no control");
    let refused = Tlc.planned(&reversed, true).expect_err("no control");
    let refused = refused.reason().to_string();
    assert!(refused.starts_with("no control of the record"), "{refused}");
    let verdict = Tlc
        .mutant(&run)
        .ok()
        .and_then(Result::ok)
        .expect("a verdict");
    assert_eq!(verdict.outcome, Outcome::Mismatch);
    assert_eq!(
        verdict.detail,
        format!("control admit-over-share: {killed}")
    );
    let entry = Tlc
        .entry(&checkout, "identity")
        .map_err(|refused| refused.reason().to_string());
    assert_eq!(entry, Ok("identity: ok".to_owned()));
}

#[test]
fn the_recipe_is_the_tlc_job_s_steps_under_the_workflow_s_own_toolchains() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the hosted workflow reads");
    let (shared, jobs) = workflow
        .split_once("\njobs:\n")
        .expect("the workflow's jobs");
    for name in WORKFLOW_VALUES {
        assert!(
            shared.contains(&format!("\n  {name}: \"")),
            "the workflow states {name}"
        );
    }
    let (_, job) = jobs.split_once("\n  tlc:\n").expect("the tlc job");
    let job = job.split("\n  quint-shard:\n").next().unwrap_or_default();
    let words = job.split_whitespace().collect::<Vec<_>>().join(" ");
    let step = |step: &str| step.replace("\"$1\"", "\"$TLC_PROFILE\"");
    let summary = step(
        HOSTED_STEPS[1]
            .strip_prefix("exec ")
            .expect("the summary step"),
    );
    let receipt = "run: >- bash scripts/tool.sh verify-receipts credit --job tlc --module \"$TLC_PROFILE\" --receipt evidence/receipt.json --evidence evidence";
    let mut rest = words.as_str();
    for held in [
        format!("run: >- {}", step(HOSTED_STEPS[0])),
        format!("run: {summary}"),
        receipt.to_owned(),
    ] {
        let (_, behind) = rest
            .split_once(&held)
            .unwrap_or_else(|| panic!("the tlc job holds, in order: {held}"));
        rest = behind;
    }
}

#[test]
fn a_model_that_the_judged_commit_does_not_hold_is_refused_ahead_of_the_lane_and_at_the_run_s_close()
 {
    let ignored: &[u8] = b"/tla/*_TTrace_*\n/tla/states/\n";
    let repository = repository(
        "row-tlc-models",
        &[("tla/M.tla", b"m\n"), (".gitignore", ignored)],
    );
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let environ = tracked_tree::environ();
    let checkout = checkout(top, catalog());
    let judge = judge(Selection::Record("m-model"));
    let run = at(&checkout, &environ, &judge, &head, OWN);
    fs::create_dir(top.join("tla/states")).expect("a directory of TLC's states");
    for unread in ["tla/states/s.tla", "tla/notes.txt", "N.tla"] {
        fs::write(top.join(unread), "x\n").expect("a file the judge does not read");
    }
    assert_eq!(held(&run), [Ok(()), Ok(())]);
    for stray in ["tla/N.tla", "tla/M.cfg", "tla/M_TTrace_1.tla"] {
        fs::write(top.join(stray), "x\n").expect("a model no commit holds");
        let opening = format!(
            "the checkout holds \"{stray}\", which is no regular file of the judged commit, among the models under tla"
        );
        refused(&run, &opening);
        fs::remove_file(top.join(stray)).expect("the model goes");
    }
    assert_eq!(held(&run), [Ok(()), Ok(())]);
    fs::remove_dir_all(top.join("tla")).expect("the models' directory goes");
    for held in held(&run) {
        let reason = held.expect_err("a checkout with no directory of models");
        assert!(
            reason.starts_with("unreadable directory \"tla\": "),
            "{reason}"
        );
    }
}

#[test]
fn a_repository_of_its_own_at_the_models_directory_hides_no_model_from_the_arm() {
    let repository = repository("row-tlc-nested", &[("notes.txt", b"n\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit that tracks nothing under tla");
    let models = top.join("tla");
    fs::create_dir(&models).expect("the models' directory");
    tracked_tree::git(&models, &["init", "--quiet"]);
    fs::write(models.join("Stray.tla"), "x\n").expect("a model no commit holds");
    let untracked = tracked_tree::git(top, &["ls-files", "--others", "--", "tla"]).stdout;
    assert_eq!(String::from_utf8_lossy(&untracked), "tla/\n");
    let environ = tracked_tree::environ();
    let checkout = checkout(top, catalog());
    let judge = judge(Selection::Record("m-model"));
    let run = at(&checkout, &environ, &judge, &head, OWN);
    let opening = "the checkout holds \"tla/Stray.tla\", which is no regular file of the judged commit, among the models under tla";
    refused(&run, opening);
}

#[test]
fn an_entry_under_a_model_s_name_that_is_no_regular_file_is_refused_by_its_kind() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStringExt;

    let repository = repository("row-tlc-kinds", &[("tla/M.tla", b"m\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let environ = tracked_tree::environ();
    let checkout = checkout(top, catalog());
    let judge = judge(Selection::Record("m-model"));
    let run = at(&checkout, &environ, &judge, &head, OWN);
    assert_eq!(held(&run), [Ok(()), Ok(())]);
    let kind = |path: &str| {
        format!("the checkout holds \"{path}\", which is no regular file there, among the models")
    };
    fs::create_dir(top.join("tla/Dir.cfg")).expect("a directory under a model's name");
    let untracked = tracked_tree::git(top, &["ls-files", "--others", "--", "tla"]).stdout;
    assert_eq!(String::from_utf8_lossy(&untracked), "");
    refused(&run, &kind("tla/Dir.cfg"));
    fs::remove_dir(top.join("tla/Dir.cfg")).expect("the directory goes");
    let pipe = top.join("tla/Pipe.tla");
    let named = CString::new(pipe.clone().into_os_string().into_vec()).expect("a path");
    // SAFETY: `named` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o000) }, 0);
    refused(&run, &kind("tla/Pipe.tla"));
    fs::remove_file(pipe).expect("the FIFO goes");
    std::os::unix::fs::symlink("M.tla", top.join("tla/Link.tla")).expect("a link to a model");
    let linked = commit(top, "a commit that holds a link under a model's name");
    let run = at(&checkout, &environ, &judge, &linked, OWN);
    refused(&run, &kind("tla/Link.tla"));
}

#[test]
fn a_name_that_ends_in_a_space_is_read_as_the_judge_reads_it() {
    let repository = repository("row-tlc-spaced", &[("tla/M.tla", b"m\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let environ = tracked_tree::environ();
    let checkout = checkout(top, catalog());
    let judge = judge(Selection::Record("m-model"));
    let run = at(&checkout, &environ, &judge, &head, OWN);
    for spaced in ["tla/M.tla ", "tla/Stray.cfg "] {
        fs::write(top.join(spaced), "x\n").expect("a file whose name ends in a space");
    }
    let read: Vec<_> = crate::judge_tlc::model_files(top).expect("the judge's models");
    let read: Vec<_> = read
        .iter()
        .filter(|path| path.starts_with(top.join("tla")))
        .collect();
    assert_eq!(read, [&top.join("tla/M.tla")]);
    assert_eq!(held(&run), [Ok(()), Ok(())]);
    fs::write(top.join("tla/ .tla"), "x\n").expect("a model whose name opens with a space");
    let opening = "the checkout holds \"tla/ .tla\", which is no regular file of the judged commit, among the models under tla";
    refused(&run, opening);
}

#[test]
fn a_model_whose_name_is_no_plain_text_is_held_by_its_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let repository = repository("row-tlc-bytes", &[("tla/M.tla", b"m\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let environ = tracked_tree::environ();
    let checkout = checkout(top, catalog());
    let judge = judge(Selection::Record("m-model"));
    let tabbed = top.join("tla/A\tb.tla");
    fs::write(&tabbed, "x\n").expect("a model whose name holds a tab");
    let run = at(&checkout, &environ, &judge, &head, OWN);
    refused(&run, "the checkout holds \"tla/A");
    fs::remove_file(&tabbed).expect("the model goes");
    let raw = top.join("tla").join(OsStr::from_bytes(b"N\xff.tla"));
    fs::write(&raw, "x\n").expect("a model whose name is no UTF-8");
    let opening =
        "the checkout holds \"tla/N\\xff.tla\", which is no regular file of the judged commit";
    refused(&run, opening);
    fs::write(&tabbed, "x\n").expect("a model whose name holds a tab");
    let named = commit(top, "a commit that holds both models");
    let run = at(&checkout, &environ, &judge, &named, OWN);
    assert_eq!(held(&run), [Ok(()), Ok(())]);
}
