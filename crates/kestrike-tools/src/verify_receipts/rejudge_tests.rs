//! Each case judges a planted lane again with judges that record what they are given.

use std::cell::RefCell;
use std::fs;
use std::path::Path;

use super::{Expectation, LaneJudges, recredit};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::checker::{Checker, Run};
use crate::verify_receipts::credit::Refused;
use crate::verify_receipts::fault::Fault;
use crate::verify_receipts::receipt::COMMITTED;
use crate::verify_receipts::shared::Crash;

const INVENTORY: &str =
    r#"{"qualified": {"isa-x86-64": {"target": "isa", "rows": []}, "fuzz": {"rows": []}}}"#;

/// Judges that answer `derive` with `derived` and `credit` with `credited`, and record each
/// call. `malformed` holds the ids of the catalog records the shape rule fails, or the reason
/// the catalog cannot be read.
struct Recorded {
    malformed: Result<&'static [&'static str], &'static str>,
    derived: Result<(&'static str, bool), &'static str>,
    credited: Result<&'static str, &'static str>,
    calls: RefCell<Vec<String>>,
}

impl LaneJudges for Recorded {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        let ids = self
            .malformed
            .map_err(|reason| Fault::new("TypeError", reason))?;
        Ok(ids
            .iter()
            .map(|id| Refused {
                code: "malformed-record",
                record: Value::String((*id).into()),
                reason: Value::String("needs a test or a control".into()),
            })
            .collect())
    }

    fn derive(
        &self,
        checker: &Checker,
        module: Option<&Text>,
        _: &Path,
        revision: &Text,
        run: &Run,
    ) -> Result<(Value, bool), Crash> {
        let module = module.map_or("-", |module| module.to_str().unwrap());
        let call = format!("derive {} {module} {revision} {run:?}", checker.job());
        self.calls.borrow_mut().push(call);
        match self.derived {
            Ok((receipt, reported)) => Ok((json::parse(receipt).unwrap(), reported)),
            Err(reason) => Err(Crash::new(Text::from(reason))),
        }
    }

    fn credit(
        &self,
        receipt: &Value,
        job: &Text,
        module: Option<&Text>,
        revision: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        let module = module.map_or("-", |module| module.to_str().unwrap());
        let call = format!("credit {job} {module} {revision} {}", json::line(receipt));
        self.calls.borrow_mut().push(call);
        match self.credited {
            Ok(reasons) => Ok(reasons
                .split('|')
                .filter(|reason| !reason.is_empty())
                .map(|reason| Refused {
                    code: "missing-result",
                    record: Value::String("R1".into()),
                    reason: Value::String(reason.into()),
                })
                .collect()),
            Err(reason) => Err(Fault::new("KeyError", reason)),
        }
    }
}

/// `recredited` plants `files` as a lane's evidence and returns what `recredit` answers for the
/// receipt `saved`, each refusal as `<code>: <reason>` and a fault as its sentence, with the
/// calls the judges recorded.
fn recredited(
    judges: &Recorded,
    saved: &str,
    files: &[(&str, &str)],
) -> (Result<Vec<String>, String>, Vec<String>) {
    let scratch = Scratch::new("rejudge");
    for name in COMMITTED {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "committed\n").unwrap();
    }
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).unwrap();
    for (name, text) in files {
        if name.ends_with('/') {
            fs::create_dir(evidence.join(name)).unwrap();
        } else {
            fs::write(evidence.join(name), text).unwrap();
        }
    }
    let inventory = json::parse(INVENTORY).unwrap();
    let [revision, run, attempt] = ["r1", "77", "2"].map(Text::from);
    let expected = Expectation {
        top: &scratch.0,
        inventory: &inventory,
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let Value::Object(saved) = json::parse(saved).unwrap() else {
        panic!("no receipt");
    };
    let rows = |refusals: Vec<Refused>| {
        refusals
            .iter()
            .map(|refused| match &refused.reason {
                Value::String(reason) => format!("{}: {reason}", refused.code),
                other => panic!("the reason is {other:?}"),
            })
            .collect()
    };
    let answered = recredit(judges, &expected, &saved, &evidence)
        .map(rows)
        .map_err(|fault| fault.to_string());
    (answered, judges.calls.take())
}

fn judged(judges: &Recorded, saved: &str, files: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
    let (answered, calls) = recredited(judges, saved, files);
    (answered.expect("the receipt is judged again"), calls)
}

fn judges(
    derived: Result<(&'static str, bool), &'static str>,
    credited: Result<&'static str, &'static str>,
) -> Recorded {
    Recorded {
        malformed: Ok(&[]),
        derived,
        credited,
        calls: RefCell::new(Vec::new()),
    }
}

const SAVED: &str =
    r#"{"job": "rc11", "module": null, "executions": 3, "ci": {"GITHUB_RUN_ID": "77"}}"#;
const DERIVED: &str =
    r#"{"job": "rc11", "module": null, "executions": 3, "ci": {"GITHUB_RUN_ID": null}}"#;

#[test]
fn a_checker_lane_is_credited_over_the_receipt_its_judge_derives() {
    // The derived receipt takes the saved receipt's run, and credit judges the derived one.
    let (refusals, calls) = judged(&judges(Ok((DERIVED, true)), Ok("")), SAVED, &[]);
    assert_eq!(refusals, [] as [&str; 0]);
    assert_eq!(calls.len(), 2);
    assert!(calls[0].starts_with("derive rc11 - r1 Run"), "{}", calls[0]);
    assert!(
        calls[0].contains(r#""77""#) && calls[0].contains(r#""2""#),
        "{}",
        calls[0]
    );
    assert_eq!(calls[1], format!("credit rc11 - r1 {SAVED}"));
    // A saved receipt that claims more than the evidence derives is refused, a report that is
    // not the derived one is refused ahead of it, and credit's refusals follow both.
    let inflated = SAVED.replace(r#""executions": 3"#, r#""executions": 4"#);
    let credited = "a test has no ok outcome";
    let (refusals, _) = judged(&judges(Ok((DERIVED, false)), Ok(credited)), &inflated, &[]);
    assert_eq!(
        refusals,
        [
            "unbound-input: report.json differs from the report derived from the evidence",
            "unbound-input: the receipt differs from the receipt derived from the evidence",
            "missing-result: a test has no ok outcome",
        ]
    );
}

#[test]
fn a_receipt_of_no_receipt_s_shape_is_a_fault_ahead_of_every_judge() {
    // Each receipt fails one rule of a saved receipt's shape. No judge is chosen or called, and
    // the saved `ci` reaches no derived receipt.
    let recorded = judges(Ok((DERIVED, true)), Ok(""));
    for (saved, gap) in [
        (
            r#"{"job": "rc11", "module": null, "executions": 3, "ci": ["77"]}"#,
            "the receipt's ci is list, not dict",
        ),
        (
            r#"{"job": "rc11", "module": null, "executions": 3.0, "ci": {"GITHUB_RUN_ID": "77"}}"#,
            "the receipt's executions is float, not int",
        ),
        (r#"{"job": "", "module": "m"}"#, "the receipt names no job"),
        (
            r#"{"job": "quint", "module": null, "ci": {"GITHUB_RUN_ID": 77}}"#,
            "the receipt's ci holds a value that is no string or null",
        ),
    ] {
        let (answered, calls) = recredited(&recorded, saved, &[]);
        assert_eq!(answered, Err(format!("Crash: {gap}")), "{saved}");
        assert!(calls.is_empty(), "{saved}: {calls:?}");
    }
    // A receipt of a receipt's shape that differs from the derived one reaches both judges and
    // is refused by the comparison.
    let inflated = SAVED.replace(r#""executions": 3"#, r#""executions": 4"#);
    let (refusals, calls) = judged(&recorded, &inflated, &[]);
    assert_eq!(
        refusals,
        ["unbound-input: the receipt differs from the receipt derived from the evidence"]
    );
    assert_eq!(calls.len(), 2);
}

#[test]
fn evidence_that_cannot_be_judged_again_is_the_lanes_one_refusal() {
    let cannot = "unbound-input: the lane's evidence cannot be judged again: ";
    let (refusals, calls) = judged(
        &judges(Err("judge-rc11 derive was stopped"), Ok("")),
        SAVED,
        &[],
    );
    assert_eq!(refusals, [format!("{cannot}judge-rc11 derive was stopped")]);
    assert_eq!(calls.len(), 1);
    let (refusals, _) = judged(&judges(Ok(("[]", true)), Ok("")), SAVED, &[]);
    assert_eq!(
        refusals,
        [format!("{cannot}the derived receipt is no object")]
    );
    let (refusals, _) = judged(&judges(Ok((DERIVED, true)), Err("'tests'")), SAVED, &[]);
    assert_eq!(refusals, [format!("{cannot}'tests'")]);
    // A lane whose receipt the library builds fails the same way on evidence it cannot read.
    let saved = r#"{"job": "isa-x86-64", "module": null}"#;
    let (refusals, calls) = judged(
        &judges(Ok((DERIVED, true)), Ok("")),
        saved,
        &[("report.json", "[]")],
    );
    assert_eq!(refusals.len(), 1);
    assert!(
        refusals[0].starts_with(cannot)
            && refusals[0].ends_with("report.json holds no JSON object")
    );
    assert!(calls.is_empty());
}

#[test]
fn a_lane_with_no_judge_and_a_quint_join_without_its_shards_are_refused_unjudged() {
    let recorded = judges(Ok((DERIVED, true)), Ok(""));
    let quint = r#"{"job": "quint", "module": null}"#;
    let (refusals, calls) = judged(
        &recorded,
        quint,
        &[("shards", "a file is no shard directory")],
    );
    assert_eq!(
        refusals,
        [
            "saved-join-only: the quint artifact holds the join's saved report and manifest and no shards directory to judge"
        ]
    );
    assert!(calls.is_empty());
    let (_, calls) = judged(&recorded, quint, &[("shards/", "")]);
    assert_eq!(calls.len(), 2);
    for job in ["long-run-other", "barriers"] {
        let saved = format!(r#"{{"job": "{job}", "module": "m"}}"#);
        let (refusals, calls) = judged(&recorded, &saved, &[]);
        let wanted =
            format!("unbound-lane: no judge in this checkout derives the credit of job '{job}'");
        assert_eq!(refusals, [wanted]);
        assert!(calls.is_empty());
    }
}

#[test]
fn a_selection_lane_is_credited_over_the_receipt_built_from_its_evidence() {
    let files = [
        ("failure.txt", "the build failed\n"),
        ("pins.txt", "rustc 1.99.0\n"),
    ];
    let recorded = judges(Ok((DERIVED, true)), Ok(""));
    let saved =
        r#"{"job": "fuzz", "module": null, "ci": {"GITHUB_RUN_ID": "77", "GITHUB_JOB": "fuzz"}}"#;
    let (refusals, calls) = judged(&recorded, saved, &files);
    assert_eq!(
        refusals,
        ["unbound-input: the receipt differs from the receipt derived from the evidence"]
    );
    // Credit is given the built receipt under the saved receipt's run; saved as the receipt, it
    // is the derived one.
    let built = calls[0].strip_prefix("credit fuzz - r1 ").unwrap();
    let Value::Object(receipt) = json::parse(built).unwrap() else {
        panic!("no receipt");
    };
    let held = |members: &Object, name: &str| json::line(members.get(name).unwrap());
    assert_eq!(
        held(&receipt, "ci"),
        r#"{"GITHUB_RUN_ID": "77", "GITHUB_JOB": "fuzz"}"#
    );
    assert_eq!(held(&receipt, "completion"), r#""tool failure""#);
    assert_eq!(held(&receipt, "revision"), r#""r1""#);
    let (refusals, _) = judged(&recorded, built, &files);
    assert_eq!(refusals, [] as [&str; 0]);
}

#[test]
fn a_catalog_record_of_another_shape_is_the_lane_s_refusal_ahead_of_every_judge() {
    let mut recorded = judges(Ok((DERIVED, true)), Ok(""));
    recorded.malformed = Ok(&["R7", "R9"]);
    let files = [("pins.txt", "rustc 1.99.0\n")];
    for saved in [SAVED, r#"{"job": "fuzz", "module": null}"#] {
        let (refusals, calls) = judged(&recorded, saved, &files);
        assert_eq!(
            refusals,
            [
                "malformed-record: needs a test or a control",
                "malformed-record: needs a test or a control"
            ],
            "{saved}"
        );
        assert!(calls.is_empty(), "{saved}: {calls:?}");
    }
    // A catalog whose records cannot be read is the lane's one refusal, and no judge runs.
    recorded.malformed = Err("'NoneType' object is not iterable");
    let (refusals, calls) = judged(&recorded, SAVED, &[]);
    assert_eq!(
        refusals,
        [
            "unbound-input: the lane's evidence cannot be judged again: 'NoneType' object is not iterable"
        ]
    );
    assert!(calls.is_empty());
    // A lane with no judge reads no catalog record and keeps its own refusal.
    let (refusals, _) = judged(&recorded, r#"{"job": "barriers", "module": null}"#, &[]);
    assert_eq!(
        refusals,
        ["unbound-lane: no judge in this checkout derives the credit of job 'barriers'"]
    );
}

/// Judges whose answer named by `at` first reads `wide` with the verifier's JSON reader, and
/// who answer every call well behind that read: no malformed record, the receipt `DERIVED`
/// with its report, and no refusal of credit.
struct Reading<'a> {
    wide: &'a Path,
    at: &'static str,
}

impl Reading<'_> {
    fn read(&self, answer: &str) -> Result<(), Crash> {
        if self.at == answer {
            crate::verify_receipts::shared::read_json(self.wide)?;
        }
        Ok(())
    }
}

impl LaneJudges for Reading<'_> {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        self.read("records")?;
        Ok(Vec::new())
    }

    fn derive(
        &self,
        _: &Checker,
        _: Option<&Text>,
        _: &Path,
        _: &Text,
        _: &Run,
    ) -> Result<(Value, bool), Crash> {
        self.read("derive")?;
        Ok((json::parse(DERIVED).unwrap(), true))
    }

    fn credit(
        &self,
        _: &Value,
        _: &Text,
        _: Option<&Text>,
        _: &Text,
        _: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        self.read("credit")?;
        Ok(Vec::new())
    }
}

/// A refused reservation in a lane's second judgment is that judgment's fault and no refusal
/// of the lane, wherever it falls: in the read of the catalog's records, in the judge's
/// derivation, in the credit, and in the receipt the library builds from the lane's evidence.
/// Each of the first three is a judge's read of a valid file of 16,384 numbers under the
/// thread's limit, which refuses the reader the one reservation that takes the array past
/// 4,096 values, room for one more value; the fourth is the library's own read of such a
/// `report.json`. The judgment returns the read's crash, which names the file and the
/// reservation, and with the limit lifted the same lane is judged and refused nothing. A
/// judgment that folds every fault into the lane's refusal answers `unbound-input`, `the
/// lane's evidence cannot be judged again`, for each row.
#[test]
fn a_refused_reservation_in_the_second_judgment_is_its_fault_and_no_refusal_of_the_lane() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, no_room, wide};

    let scratch = Scratch::new("rejudge-no-room");
    for name in COMMITTED {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "committed\n").unwrap();
    }
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).unwrap();
    let document = format!(r#"{{"samples": {}}}"#, wide("0", "0"));
    let room = no_room(&document);
    let inventory = json::parse(INVENTORY).unwrap();
    let [revision, run, attempt] = ["r1", "77", "2"].map(Text::from);
    let expected = Expectation {
        top: &scratch.0,
        inventory: &inventory,
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let again = |judges: &dyn LaneJudges, saved: &str| {
        let Value::Object(saved) = json::parse(saved).unwrap() else {
            panic!("no receipt");
        };
        let answered = recredit(judges, &expected, &saved, &evidence);
        answered
            .map(|refusals| refusals.len())
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };

    let wide_file = scratch.0.join("wide.json");
    fs::write(&wide_file, &document).unwrap();
    let fault = format!("Crash: unreadable {}: {room}", wide_file.display());
    for at in ["records", "derive", "credit"] {
        let judges = Reading {
            wide: &wide_file,
            at,
        };
        let under = refusals(|| limited(ROOM, || again(&judges, SAVED)));
        assert_eq!(under, (Err((fault.clone(), true)), 1), "{at}");
        assert_eq!(again(&judges, SAVED), Ok(0), "{at}");
    }

    // The library builds the receipt of a qualified lane and reads its report itself.
    let built = r#"{"job": "isa-x86-64", "module": null}"#;
    let report = evidence.join("report.json");
    fs::write(&report, &document).unwrap();
    let fault = format!("Crash: unreadable {}: {room}", report.display());
    let judges = Reading {
        wide: &wide_file,
        at: "none",
    };
    let under = refusals(|| limited(ROOM, || again(&judges, built)));
    assert_eq!(under, (Err((fault, true)), 1));
    assert!(
        again(&judges, built).is_ok(),
        "the lane is judged with room"
    );
}
