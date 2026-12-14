use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use super::{LAST_DAY, Reading, civil, seconds, since_epoch};
use crate::chaos_contract::support_tests::{fixed, object};
use crate::chaos_contract::{Arguments, Checker};
use crate::chaos_judges::core::row_digest;
use crate::json::{Object, Text, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

fn last_day() -> i64 {
    LAST_DAY
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

const LEDGER: &str = r#"{"scenarios": [{"id": "s", "judge": "j.py", "invariants": ["i"]}],
    "invariants": [{"id": "i", "judge": "k.py"}]}"#;

fn checker(root: Option<Text>) -> Checker {
    let args = Arguments {
        root,
        ..Arguments::default()
    };
    let mut checker = Checker::new(object(LEDGER), args);
    checker.set_clock(fixed);
    checker
}

fn findings(checker: &Checker) -> Vec<String> {
    checker.findings().iter().map(Text::to_string).collect()
}

fn digest(data: &[u8]) -> Value {
    Value::String(Text::from(hexdigest(data)))
}

fn receipt(checker: &Checker, stem: &str, outcome: &str) -> Object {
    let row_of = |id: &str| {
        let id = Text::from(id);
        let row = checker
            .scenarios()
            .get(&id)
            .or_else(|| checker.invariants().get(&id));
        Value::String(Text::from(row_digest(row.expect("a ledger row"))))
    };
    let script = if stem == "s" { "j.py" } else { "k.py" };
    let mut rows = Object::new();
    rows.insert(Text::from(stem), row_of(stem));
    rows.insert(Text::from("s"), row_of("s"));
    let mut judge = Object::new();
    judge.insert(Text::from(script), digest(script.as_bytes()));
    let mut receipt = object(
        r#"{"run_id": "r", "scenario": "s", "mode": "live", "defect": "", "system_build": "b",
            "started": "2026-11-20T22:00:00Z", "judged": "2026-11-20T22:30:00Z"}"#,
    );
    let mut harness = Object::new();
    harness.insert(Text::from("h.py"), digest(b"h.py"));
    let mut evidence = Object::new();
    evidence.insert(Text::from("run.json"), digest(b"{}"));
    evidence.insert(Text::from("history.jsonl"), digest(b""));
    receipt.insert(Text::from("row"), string(stem));
    receipt.insert(Text::from("outcome"), string(outcome));
    receipt.insert(Text::from("rows"), Value::Object(rows));
    receipt.insert(Text::from("command"), Value::Array(vec![string(script)]));
    receipt.insert(Text::from("judge"), Value::Object(judge));
    receipt.insert(Text::from("harness"), Value::Object(harness));
    receipt.insert(Text::from("evidence"), Value::Object(evidence));
    receipt
}

fn with(mut receipt: Object, key: &str, value: Value) -> Object {
    receipt.insert(Text::from(key), value);
    receipt
}

fn pair(stem: &str, receipt: Object) -> (Text, Object) {
    (Text::from(stem), receipt)
}

const MALFORMED: &str = "r: malformed-run: the receipts need mode live or control, no seeded defect for a live run, a \
                         scenario, a build, and a start time before each judgement, each time written as \
                         2026-11-20T22:58:00Z and no later than this clock";

#[test]
fn seconds_counts_from_the_epoch_through_leap_days_and_before_it() {
    assert_eq!(seconds("1970-01-01T00:00:00Z"), 0);
    assert_eq!(seconds("2026-11-20T22:58:00Z"), fixed());
    assert_eq!(
        seconds("2024-03-01T00:00:00Z") - seconds("2024-02-28T00:00:00Z"),
        2 * 86_400
    );
    assert_eq!(seconds("1969-12-31T23:59:59Z"), -1);
    assert_eq!(seconds("0001-01-01T00:00:00Z"), -62_135_596_800);
    assert_eq!(seconds("9999-12-31T00:00:00Z"), LAST_DAY);
}

#[test]
fn since_epoch_rounds_down_on_both_sides_of_the_epoch() {
    assert_eq!(since_epoch(UNIX_EPOCH), 0);
    assert_eq!(since_epoch(UNIX_EPOCH + Duration::from_millis(1_500)), 1);
    assert_eq!(since_epoch(UNIX_EPOCH - Duration::from_secs(1)), -1);
    assert_eq!(since_epoch(UNIX_EPOCH - Duration::from_millis(500)), -1);
    assert_eq!(since_epoch(UNIX_EPOCH - Duration::from_millis(1_500)), -2);
}

const SAMPLED: i64 = 1_796_766_427;

#[test]
#[ignore = "a child of civil_follows_the_zone_file_of_the_process, which sets TZ for it"]
fn civil_prints_its_correction() {
    let read = civil(SAMPLED).expect("the fields of a time in 2026");
    println!("correction={}", SAMPLED - read);
}

#[test]
fn civil_follows_the_zone_file_of_the_process() {
    let correction = |zone: &str| {
        let child = std::process::Command::new(std::env::current_exe().expect("this executable"))
            .args([
                "--exact",
                "chaos_contract::run::tests::civil_prints_its_correction",
            ])
            .args(["--ignored", "--nocapture"])
            .env("TZ", zone)
            .output()
            .expect("the child starts");
        assert!(child.status.success(), "{child:?}");
        let said = String::from_utf8(child.stdout).expect("UTF-8");
        let line = said
            .lines()
            .find_map(|line| line.strip_prefix("correction="));
        line.expect("the child's line").to_owned()
    };
    assert_eq!(correction("UTC"), "0");
    if Path::new("/usr/share/zoneinfo/right/UTC").exists() {
        assert_eq!(correction("right/UTC"), "27");
    }
}

#[test]
fn stamp_takes_a_time_one_day_ahead_of_the_clock_and_refuses_one_second_more() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    checker.set_clock(fixed);
    let stamp = |checker: &Checker, time: &str| checker.stamp(&string(time)).expect("no refusal");
    assert!(stamp(&checker, "2026-11-21T22:58:00Z"));
    assert!(!stamp(&checker, "2026-11-21T22:58:01Z"));
    assert!(stamp(&checker, "0001-01-01T00:00:00Z"));
    assert!(!stamp(&checker, "9999-12-31T23:59:59Z"));
    assert!(!stamp(&checker, "2026-02-29T00:00:00Z"));
    checker.set_clock(last_day);
    assert!(!stamp(&checker, "2026-11-20T22:58"));
    assert_eq!(
        checker
            .stamp(&string("2026-11-20T22:58:00Z"))
            .expect_err("past the calendar")
            .line()
            .to_string(),
        "validate_contract: the check itself failed and decided nothing: OverflowError: date value out of range"
    );
}

#[test]
fn run_of_marks_a_fresh_run_usable_and_verdict_reads_its_outcomes() {
    let mut checker = checker(None);
    let row = checker
        .scenarios()
        .get(&Text::from("s"))
        .expect("s")
        .clone();
    let mut read = |scenario: &str, invariant: &str| {
        let receipts = vec![
            pair("s", receipt(&checker, "s", scenario)),
            pair("i", receipt(&checker, "i", invariant)),
        ];
        let run = checker
            .run_of(&Text::from("r"), receipts)
            .expect("no refusal");
        assert!(run.usable());
        Checker::verdict(&row, &run)
    };
    assert_eq!(read("held", "held"), Reading::Held);
    assert_eq!(read("held", "broken"), Reading::Broken);
    assert_eq!(read("held", "incomplete"), Reading::Undecided);
    assert_eq!(Reading::Undecided.word(), "none");
    assert!(findings(&checker).is_empty(), "{:?}", findings(&checker));
    let alone = vec![pair("s", receipt(&checker, "s", "held"))];
    let run = checker.run_of(&Text::from("r"), alone).expect("no refusal");
    assert_eq!(Checker::verdict(&row, &run), Reading::Incomplete);
    let twice = vec![
        pair("s", receipt(&checker, "s", "held")),
        pair("i", receipt(&checker, "i", "held")),
        pair("i", receipt(&checker, "i", "broken")),
    ];
    let run = checker.run_of(&Text::from("r"), twice).expect("no refusal");
    assert_eq!(Checker::verdict(&row, &run), Reading::Broken);
    assert_eq!(run.receipts.len(), 2);
}

#[test]
fn run_of_adds_one_finding_of_agreement_or_form() {
    let mut checker = checker(None);
    let name = Text::from("r");
    let run = checker.run_of(&name, Vec::new()).expect("no refusal");
    assert!(!run.usable());
    let wrong = vec![
        pair(
            "s",
            with(receipt(&checker, "s", "held"), "row", string("x")),
        ),
        pair(
            "i",
            with(receipt(&checker, "i", "held"), "run_id", string("q")),
        ),
    ];
    checker.run_of(&name, wrong).expect("no refusal");
    let ahead = vec![pair(
        "s",
        with(
            receipt(&checker, "s", "held"),
            "judged",
            string("2026-11-21T22:58:01Z"),
        ),
    )];
    checker.run_of(&name, ahead).expect("no refusal");
    let early = vec![pair(
        "s",
        with(
            receipt(&checker, "s", "held"),
            "judged",
            string("2026-11-20T21:59:59Z"),
        ),
    )];
    checker.run_of(&name, early).expect("no refusal");
    let mut evidence = Object::new();
    evidence.insert(Text::from("run.json"), digest(b"{}"));
    let alone = |outcome: &str| {
        vec![pair(
            "s",
            with(
                receipt(&checker, "s", outcome),
                "evidence",
                Value::Object(evidence.clone()),
            ),
        )]
    };
    let (held, incomplete) = (alone("held"), alone("incomplete"));
    checker.run_of(&name, held).expect("no refusal");
    assert!(
        checker
            .run_of(&name, incomplete)
            .expect("no refusal")
            .usable()
    );
    assert_eq!(
        findings(&checker),
        [
            "r: incomplete-receipts: the run has a receipt directory and no receipt; judge its evidence".to_owned(),
            "r: inconsistent-receipts: receipt i.json names row 'i' of run 'q'".to_owned(),
            MALFORMED.to_owned(),
            MALFORMED.to_owned(),
            "r: malformed-run: each receipt needs the SHA-256 digests of its judge files, of the harness files and of \
             the evidence files, run.json among them and a record file beside it for any verdict but incomplete, so \
             that the verdict is bound to the code and the records that produced it".to_owned(),
        ]
    );
}

#[test]
fn run_of_reads_the_clock_only_for_a_run_that_reaches_the_form_test() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn counted() -> i64 {
        READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        fixed()
    }
    let mut counting = checker(None);
    counting.set_clock(counted);
    let reads = || READS.load(std::sync::atomic::Ordering::SeqCst);
    counting
        .run_of(&Text::from("r"), Vec::new())
        .expect("no refusal");
    let wrong = vec![pair(
        "s",
        with(receipt(&counting, "s", "held"), "row", string("x")),
    )];
    counting
        .run_of(&Text::from("r"), wrong)
        .expect("no refusal");
    assert_eq!(reads(), 0);
    let formed = vec![pair("s", receipt(&counting, "s", "held"))];
    assert!(
        counting
            .run_of(&Text::from("r"), formed)
            .expect("no refusal")
            .usable()
    );
    assert_eq!(reads(), 2);
    let before = counting.findings().len();
    let twice = vec![
        pair(
            "s",
            with(receipt(&counting, "s", "held"), "row", string("x")),
        ),
        pair("i", receipt(&counting, "i", "held")),
        pair("s", receipt(&counting, "s", "held")),
    ];
    let run = counting
        .run_of(&Text::from("r"), twice)
        .expect("no refusal");
    assert!(run.usable());
    let stems: Vec<String> = run
        .receipts
        .iter()
        .map(|(stem, _)| stem.to_string())
        .collect();
    assert_eq!(stems, ["s", "i"]);
    assert!(
        run.receipt(&Text::from("s"))
            .is_some_and(|receipt| receipt.get("row") == Some(&string("s")))
    );
    assert_eq!(counting.findings().len(), before);
    let mut checker = checker(None);
    checker.set_clock(last_day);
    let name = Text::from("r");
    let wrong = vec![pair(
        "s",
        with(receipt(&checker, "s", "held"), "row", string("x")),
    )];
    assert!(
        !checker
            .run_of(&name, wrong)
            .expect("no clock read")
            .usable()
    );
    let formed = vec![pair("s", receipt(&checker, "s", "held"))];
    let refused = checker.run_of(&name, formed).expect_err("a clock read");
    assert!(
        refused
            .line()
            .to_string()
            .ends_with("OverflowError: date value out of range")
    );
}

fn tree(scratch: &Scratch) -> Text {
    for name in ["j.py", "k.py", "h.py"] {
        std::fs::write(scratch.0.join(name), name).expect("a scratch file");
    }
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in crate::judges::files("chaos_harness").expect("the build lists the harness") {
        let to = scratch.0.join(crate::judges::below_top(path));
        std::fs::create_dir_all(to.parent().expect("a hashed file stands in a directory"))
            .expect("the library's directory");
        std::fs::copy(package.join(path), &to).expect("a hashed file of the harness");
    }
    Text::from(scratch.0.to_str().expect("a UTF-8 path"))
}

#[test]
fn stale_gives_each_reason_in_its_order() {
    let scratch = Scratch::new("chaos-contract-run");
    let mut checker = checker(Some(tree(&scratch)));
    let stem = Text::from("i");
    let fresh = receipt(&checker, "i", "held");
    let mut reason = |receipt: Object| {
        checker
            .stale(&stem, &receipt)
            .expect("no refusal")
            .map(|reason| reason.to_string())
    };
    let mut rows = Object::new();
    rows.insert(Text::from("i"), string("x"));
    let mut wider = Object::new();
    wider.insert(Text::from("k.py"), digest(b"k.py"));
    wider.insert(Text::from("missing.py"), Value::Null);
    let mut drifted = Object::new();
    drifted.insert(Text::from("k.py"), digest(b"other"));
    let mut outside = Object::new();
    outside.insert(Text::from("k.py"), digest(b"k.py"));
    outside.insert(Text::from("../a\0b"), digest(b""));
    let mut built = Object::new();
    let harness = crate::judges::digest("chaos_harness").expect("the build hashes the harness");
    built.insert(Text::from("chaos-run-scenario"), string(harness));
    let mut rebuilt = built.clone();
    rebuilt.insert(Text::from("chaos-run-scenario"), digest(b"h.py"));
    let cases = [
        (
            with(fresh.clone(), "scenario", string("t")),
            Some("its row or scenario is not in the ledger"),
        ),
        (
            with(fresh.clone(), "rows", Value::Object(rows)),
            Some("the row or its scenario changed since the judgement"),
        ),
        (
            with(fresh.clone(), "command", Value::Array(vec![string("j.py")])),
            Some("it was judged by another command than the row's judge"),
        ),
        (
            with(fresh.clone(), "judge", Value::Object(Object::new())),
            Some("its judge digests leave out the script that judged it"),
        ),
        (
            with(fresh.clone(), "judge", Value::Object(drifted)),
            Some("k.py differs from the file that produced it"),
        ),
        (
            with(fresh.clone(), "harness", Value::Object(outside)),
            Some("../a\0b differs from the file that produced it"),
        ),
        (with(fresh.clone(), "judge", Value::Object(wider)), None),
        (
            with(fresh.clone(), "harness", Value::Object(built.clone())),
            None,
        ),
        (
            with(fresh.clone(), "harness", Value::Object(rebuilt)),
            Some("chaos-run-scenario differs from the build that produced it"),
        ),
        (fresh.clone(), None),
    ];
    for (receipt, expected) in cases {
        assert_eq!(reason(receipt).as_deref(), expected);
    }
    let hashed = crate::judges::files("chaos_harness").expect("the build lists the harness");
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in ["build.rs", "../../Cargo.lock"] {
        assert!(hashed.contains(&path), "{path}");
        let changed = scratch.0.join(crate::judges::below_top(path));
        std::fs::write(&changed, b"another library").expect("a hashed file changes in the tree");
        assert_eq!(
            reason(with(fresh.clone(), "harness", Value::Object(built.clone()))).as_deref(),
            Some("chaos-run-scenario differs from the build that produced it"),
            "{path}"
        );
        std::fs::copy(package.join(path), &changed).expect("the hashed file stands again");
        assert_eq!(
            reason(with(fresh.clone(), "harness", Value::Object(built.clone()))),
            None,
            "{path}"
        );
    }
    let lock = scratch.0.join("Cargo.lock");
    let locked = std::fs::read_to_string(&lock).expect("the lock file");
    let entry = "name = \"NAME\"\nversion = \"0.1.0\"\ndependencies = [\n";
    let (member, tools) = (
        entry.replace("NAME", "campaign-monitor"),
        entry.replace("NAME", "kestrike-tools"),
    );
    assert!(locked.contains(&member) && locked.contains(&tools));
    let differs = Some("chaos-run-scenario differs from the build that produced it");
    let rows = [
        (
            "a line in another member's list",
            locked.replacen(&member, &format!("{member} \"sha2 0.11.3\",\n"), 1),
            None,
        ),
        (
            "a line in the tools package's list",
            locked.replacen(&tools, &format!("{tools} \"sha2 0.10.9\",\n"), 1),
            differs,
        ),
        (
            "a metadata table",
            format!("{locked}\n[metadata]\n"),
            differs,
        ),
        ("the lock file of the build", locked.clone(), None),
    ];
    for (row, text, expected) in rows {
        std::fs::write(&lock, text).expect("the lock file changes in the tree");
        assert_eq!(
            reason(with(fresh.clone(), "harness", Value::Object(built.clone()))).as_deref(),
            expected,
            "{row}"
        );
    }
}

#[test]
fn stale_requires_the_harness_tool_in_a_receipt_a_judge_tool_wrote() {
    let ledger = r#"{"scenarios": [{"id": "s", "judge": "chaos-judge-validity s", "invariants": ["i"]}],
        "invariants": [{"id": "i", "judge": "chaos-judge-invariant i"}]}"#;
    let mut checker = Checker::new(object(ledger), Arguments::default());
    let mut judge = Object::new();
    judge.insert(Text::from("chaos-judge-invariant"), digest(b"a library"));
    let command = Value::Array(vec![string("chaos-judge-invariant"), string("i")]);
    let judged = with(receipt(&checker, "i", "held"), "command", command);
    let judged = with(judged, "judge", Value::Object(judge));
    let mut reason = |receipt: Object| {
        checker
            .stale(&Text::from("i"), &receipt)
            .expect("no refusal")
            .map(|reason| reason.to_string())
    };
    assert_eq!(
        reason(judged.clone()).as_deref(),
        Some("its harness digests leave out chaos-run-scenario")
    );
    let mut harness = Object::new();
    harness.insert(Text::from("chaos-run-scenario"), digest(b"a library"));
    assert_eq!(
        reason(with(judged, "harness", Value::Object(harness))),
        None
    );
}

#[test]
fn stale_finds_a_scenario_that_judges_no_such_row() {
    let ledger = r#"{"scenarios": [{"id": "s", "judge": "j.py", "invariants": []}],
        "invariants": [{"id": "i", "judge": "k.py"}]}"#;
    let mut checker = Checker::new(object(ledger), Arguments::default());
    let fresh = receipt(&checker, "i", "held");
    assert_eq!(
        checker
            .stale(&Text::from("i"), &fresh)
            .expect("no refusal")
            .map(|reason| reason.to_string())
            .as_deref(),
        Some("its scenario does not judge this row")
    );
}

#[test]
fn stale_ends_the_check_for_a_row_the_script_s_encoder_takes_no_digest_of() {
    let ledger = |levels: usize| {
        format!(
            r#"{{"scenarios": [{{"id": "s", "judge": "j.py", "invariants": ["i"], "x": {}{}}}],
            "invariants": [{{"id": "i", "judge": "k.py"}}]}}"#,
            "[".repeat(levels),
            "]".repeat(levels)
        )
    };
    let mut checker = Checker::new(object(&ledger(986)), Arguments::default());
    let fresh = receipt(&checker, "i", "held");
    assert_eq!(
        checker.stale(&Text::from("i"), &fresh).expect("987 levels"),
        None
    );
    let mut checker = Checker::new(object(&ledger(987)), Arguments::default());
    let fresh = receipt(&checker, "i", "held");
    let refused = checker
        .stale(&Text::from("i"), &fresh)
        .expect_err("988 levels");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: RecursionError: maximum \
         recursion depth exceeded while encoding a JSON object"
    );
}

#[test]
fn run_of_quotes_a_row_and_a_run_id_as_python_3_9_does() {
    let mut checker = checker(None);
    let odd = with(receipt(&checker, "s", "held"), "row", string("\u{378}x"));
    let odd = with(odd, "run_id", Value::Array(vec![string("\u{378}")]));
    checker
        .run_of(&Text::from("r"), vec![pair("s", odd)])
        .expect("no refusal");
    assert_eq!(
        findings(&checker),
        ["r: inconsistent-receipts: receipt s.json names row '\\u0378x' of run ['\\u0378']"]
    );
}

#[test]
fn stale_ends_the_check_for_a_mapped_path_with_a_nul_and_run_of_passes_it_on() {
    let scratch = Scratch::new("chaos-contract-run");
    let mut checker = checker(Some(tree(&scratch)));
    let mut judge = Object::new();
    judge.insert(Text::from("a\0b"), digest(b""));
    judge.insert(Text::from("k.py"), digest(b"k.py"));
    let planted = with(
        receipt(&checker, "i", "held"),
        "judge",
        Value::Object(judge),
    );
    let nul = "validate_contract: the check itself failed and decided nothing: ValueError: embedded null byte";
    let mut rows = Object::new();
    rows.insert(Text::from("i"), string("x"));
    let changed = with(planted.clone(), "rows", Value::Object(rows));
    assert_eq!(
        checker
            .stale(&Text::from("i"), &changed)
            .expect("the rows are compared ahead of the files")
            .map(|reason| reason.to_string())
            .as_deref(),
        Some("the row or its scenario changed since the judgement")
    );
    let refused = checker
        .stale(&Text::from("i"), &planted)
        .expect_err("a NUL");
    assert_eq!(refused.line().to_string(), nul);
    assert_eq!(
        refused.raised().map(Text::to_string).as_deref(),
        Some("ValueError: embedded null byte")
    );
    let receipts = vec![
        pair("s", receipt(&checker, "s", "held")),
        pair("i", planted.clone()),
    ];
    let refused = checker
        .run_of(&Text::from("r"), receipts)
        .expect_err("a NUL");
    assert_eq!(refused.line().to_string(), nul);
    let mut rootless = self::checker(None);
    assert_eq!(
        rootless.stale(&Text::from("i"), &planted).expect("no root"),
        None
    );
}

#[test]
fn stale_ends_the_check_for_a_root_or_a_mapped_path_no_file_name_encodes() {
    let surrogate = Text::from_code_points([0x61, 0xd800]).expect("a lone surrogate");
    let root = Text::from_code_points([0x2f, 0xd800]).expect("a lone surrogate");
    let lead = "validate_contract: the check itself failed and decided nothing: UnicodeEncodeError: \
                'utf-8' codec can't encode character '\\ud800' in position";
    let words = format!("{lead} 1: surrogates not allowed");
    let mut unencodable = checker(Some(root));
    let fresh = receipt(&unencodable, "i", "held");
    let mut first = Object::new();
    first.insert(Text::from("../k.py"), digest(b"k.py"));
    let outside = with(fresh.clone(), "harness", Value::Object(first));
    let mut judge = Object::new();
    judge.insert(Text::from("../k.py"), digest(b"k.py"));
    judge.insert(Text::from("k.py"), digest(b"k.py"));
    let outside = with(outside, "judge", Value::Object(judge));
    assert_eq!(
        unencodable
            .stale(&Text::from("i"), &outside)
            .expect("an outside path first")
            .map(|reason| reason.to_string())
            .as_deref(),
        Some("../k.py differs from the file that produced it")
    );
    let receipts = vec![pair("s", receipt(&unencodable, "s", "held"))];
    let refused = unencodable
        .run_of(&Text::from("r"), receipts)
        .expect_err("the root");
    assert_eq!(refused.line().to_string(), words);
    let refused = unencodable
        .stale(&Text::from("i"), &fresh)
        .expect_err("the root");
    assert_eq!(refused.line().to_string(), words);
    let scratch = Scratch::new("chaos-contract-run");
    let top = tree(&scratch);
    let place = top.code_points().count() + 2;
    let mut checker = checker(Some(top));
    let mut harness = Object::new();
    harness.insert(surrogate, digest(b""));
    let planted = with(
        receipt(&checker, "i", "held"),
        "harness",
        Value::Object(harness),
    );
    let refused = checker
        .stale(&Text::from("i"), &planted)
        .expect_err("the path");
    assert_eq!(
        refused.line().to_string(),
        format!("{lead} {place}: surrogates not allowed")
    );
    assert!(Path::new(&scratch.0).join("k.py").exists());
}
