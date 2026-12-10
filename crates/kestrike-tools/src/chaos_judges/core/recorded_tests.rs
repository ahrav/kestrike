#![cfg(target_os = "linux")]

use std::collections::BTreeMap;

use super::super::evidence_support::{Run, merged, object, scenario, told, value};
use super::super::{Code, Evidence, INCOMPLETE, INVALID, Verdict, row_digest};
use super::{entry_counts, recorded, sweep_options, swept_setup, uncredited};
use crate::json::{self, Integer, Object, Text, Value};

/// The changes a case makes to the scenario row, the run record and the status of a sound sweep, and
/// the files it plants in place of the sound ones.
struct Planted<'a> {
    scenario: &'a str,
    record: &'a str,
    status: &'a str,
    history: Option<String>,
    suspects: Option<String>,
    findings: Option<&'a str>,
}

impl Default for Planted<'_> {
    fn default() -> Self {
        Self {
            scenario: "{}",
            record: "{}",
            status: "{}",
            history: None,
            suspects: None,
            findings: None,
        }
    }
}

/// `refusal` is the detail of a verdict whose code is `INVALID`.
fn refusal(verdict: &Verdict) -> String {
    let (code, detail) = told(verdict);
    assert_eq!(code, INVALID, "{detail}");
    detail
}

/// `opened` plants the case's files and opens the run. The record names the digest of the changed
/// scenario row, which `opened` returns, ahead of the case's own changes to the record.
fn opened(planted: &Planted<'_>) -> (Run, Object, Evidence) {
    let run = Run::new("r-one");
    let row = merged(&scenario(), &object(planted.scenario));
    let mut record = run.record();
    record.insert(
        "scenario_row",
        Value::String(Text::from(row_digest(&row).as_str())),
    );
    let record = merged(&record, &object(planted.record));
    let status = merged(&run.status(), &object(planted.status));
    let history = planted
        .history
        .clone()
        .unwrap_or_else(|| run.history("alpha", 8));
    let suspects = planted.suspects.clone().unwrap_or_default();
    run.fill(
        &status,
        &history,
        &suspects,
        planted.findings.unwrap_or(r#"{"findings": []}"#),
    );
    let evidence = run.opened(&record);
    (run, row, evidence)
}

/// `judged` calls `recorded` on a record that `Evidence::check` accepts against the case's row.
fn judged(planted: &Planted<'_>) -> Result<Object, String> {
    let (_run, row, mut evidence) = opened(planted);
    let checked = evidence.check(&row).map_err(|verdict| told(&verdict));
    assert_eq!(checked, Ok(()), "the check accepts the case's record");
    recorded(&row, &mut evidence).map_err(|verdict| refusal(&verdict))
}

/// `unchecked` calls `recorded` on the record as it stands and gives the verdict's code too.
fn unchecked(planted: &Planted<'_>) -> Result<Object, (Code, String)> {
    let (_run, row, mut evidence) = opened(planted);
    recorded(&row, &mut evidence).map_err(|verdict| told(&verdict))
}

fn refused_record(changes: &str) -> String {
    let planted = Planted {
        record: changes,
        ..Planted::default()
    };
    judged(&planted).expect_err("the record is refused")
}

fn refused_status(changes: &str) -> String {
    let planted = Planted {
        status: changes,
        ..Planted::default()
    };
    judged(&planted).expect_err("the status is refused")
}

fn refused_row(changes: &str) -> String {
    let planted = Planted {
        scenario: changes,
        ..Planted::default()
    };
    judged(&planted).expect_err("the row is refused")
}

#[test]
fn the_records_of_a_sound_sweep_agree_and_give_the_status() {
    let run = Run::new("r-one");
    assert_eq!(judged(&Planted::default()), Ok(run.status()));
    let flagged = Planted {
        record: r#"{"sweep_exit": 1}"#,
        status: r#"{"alarm": true}"#,
        ..Planted::default()
    };
    let status = merged(&run.status(), &object(flagged.status));
    assert_eq!(judged(&flagged), Ok(status));
}

#[test]
fn the_check_decides_a_run_s_completion_and_its_row_ahead_of_the_agreement() {
    let checked = |record: &str, row_change: &str| {
        let planted = Planted {
            record,
            ..Planted::default()
        };
        let (_run, row, mut evidence) = opened(&planted);
        let row = merged(&row, &object(row_change));
        let checked = evidence.check(&row);
        let judged = checked.and_then(|()| recorded(&row, &mut evidence));
        judged.map_err(|verdict| told(&verdict))
    };
    let run = Run::new("r-one");
    assert_eq!(checked("{}", "{}"), Ok(run.status()));
    let unmarked = "run.json does not mark the run complete: campaign sweep did not return by itself or \
                    the evidence was not written";
    assert_eq!(
        checked(r#"{"complete": false}"#, "{}"),
        Err((INCOMPLETE, unmarked.to_owned()))
    );
    let stopped = "the run was stopped: deadline fired False, signal 15";
    assert_eq!(
        checked(r#"{"signal": 15}"#, "{}"),
        Err((INCOMPLETE, stopped.to_owned()))
    );
    let stale = "the scenario row differs from the row the run started with";
    assert_eq!(
        checked("{}", r#"{"load_delivery": {"min_passes_per_profile": 2}}"#),
        Err((INVALID, stale.to_owned()))
    );
}

#[test]
fn an_incomplete_sweep_exit_is_decided_ahead_of_every_later_rule() {
    for exit in [3, 4] {
        let record = format!(r#"{{"sweep_exit": {exit}, "root_build": null}}"#);
        let planted = Planted {
            record: &record,
            ..Planted::default()
        };
        let sentence =
            format!("campaign sweep exited {exit}, so the root's records are no complete sweep");
        assert_eq!(unchecked(&planted), Err((INCOMPLETE, sentence)));
    }
}

#[test]
fn the_recorded_command_is_option_and_value_pairs_each_option_once() {
    let read = |argv: &str| sweep_options(&value(argv)).map_err(|verdict| refusal(&verdict));
    let (options, sets) = read(
        r#"["/c", "sweep", "--for", "10", "--set", "a=1", "--root", "a=1", "--set", "b_2=0"]"#,
    )
    .expect("a command line");
    assert_eq!(options.get("--for"), Some(&Text::from("10")));
    assert_eq!(options.get("--root"), Some(&Text::from("a=1")));
    let count = |key: &str, number: u64| (key.to_owned(), Integer::from(number));
    assert_eq!(sets, BTreeMap::from([count("a", 1), count("b_2", 0)]));
    let none = Err("run.json records no sweep command line of option and value pairs".to_owned());
    for argv in [
        "null",
        "[]",
        r#"["/c"]"#,
        r#"["/c", "status"]"#,
        r#"["/c", "sweep", "--for"]"#,
        r#"["/c", "sweep", "--for", 10]"#,
    ] {
        assert_eq!(read(argv).map(|_| ()), none, "{argv}");
    }
    let odd = [
        (r#"["--for", "1", "--for", "2"]"#, "--for 2"),
        (r#"["--set", "a=1", "--set", "a=2"]"#, "--set a=2"),
        (r#"["--set", "a=01"]"#, "--set a=01"),
        (r#"["--set", "A=1"]"#, "--set A=1"),
        (r#"["--set", "a"]"#, "--set a"),
        (r#"["--dry", "x"]"#, "--dry x"),
        (r#"["--dry", "a=1"]"#, "--dry a=1"),
    ];
    for (pairs, shown) in odd {
        let argv = format!(r#"["/c", "sweep", {}]"#, &pairs[1..pairs.len() - 1]);
        let sentence =
            format!("the recorded sweep command repeats or holds an option no run passes: {shown}");
        assert_eq!(read(&argv).map(|_| ()), Err(sentence), "{argv}");
    }
    let long = format!(r#"["/c", "sweep", "--dry", "{}"]"#, "x".repeat(100));
    let detail = read(&long).expect_err("refused");
    assert!(
        detail.ends_with(&format!("--dry {}", "x".repeat(80))),
        "{detail}"
    );
}

#[test]
fn a_set_count_past_the_integer_digit_limit_is_a_judge_fault() {
    let read = |digits: usize| {
        let argv = format!(r#"["/c", "sweep", "--set", "a={}"]"#, "9".repeat(digits));
        sweep_options(&value(&argv)).map_err(|verdict| refusal(&verdict))
    };
    let (_, sets) = read(4300).expect("a count of 4,300 digits");
    assert_eq!(sets["a"].to_string(), "9".repeat(4300));
    let fault = "judge fault: ValueError: Exceeds the limit (4300) for integer string conversion: \
                 value has 4301 digits; use sys.set_int_max_str_digits() to increase the limit";
    assert_eq!(read(4301).map(|_| ()), Err(fault.to_owned()));
    let repeated = format!(
        r#"["/c", "sweep", "--set", "a=1", "--set", "a={}"]"#,
        "9".repeat(4301)
    );
    let refused = sweep_options(&value(&repeated)).expect_err("a repeated key");
    assert!(refusal(&refused).starts_with("the recorded sweep command repeats"));
}

#[test]
fn the_run_swept_what_the_row_sets() {
    let sweep = |words: &str| format!(r#""commands": {{"sweep": ["/c", "sweep", {words}]}}"#);
    let base = r#""--root", "/roots/r", "--archive", "/a", "--campaign", "r-one", "--profiles", "alpha", "--workers", "2", "--batch", "5", "--for", "10", "--set", "restarts=3""#;
    let command = |from: &str, to: &str| format!("{{{}}}", sweep(&base.replace(from, to)));
    let both = |record: &str, from: &str, to: &str| {
        format!("{{{record}, {}}}", sweep(&base.replace(from, to)))
    };
    let fields = [
        (r#"{"workers": 3}"#.to_owned(), "workers"),
        (
            command(r#""--workers", "2""#, r#""--workers", "3""#),
            "workers",
        ),
        (r#"{"batch_s": 5.0}"#.to_owned(), "batch_s"),
        (command(r#""--for", "10", "#, ""), "for_s"),
        (r#"{"deadline_s": 901}"#.to_owned(), "deadline_s"),
        (command("restarts=3", "restarts=4"), "counts"),
        (command(r#", "--set", "restarts=3""#, ""), "counts"),
        (
            command("restarts=3", r#"restarts=3", "--set", "more=1"#),
            "counts",
        ),
        (r#"{"counts": {"restarts": 4}}"#.to_owned(), "counts"),
        (command(r#""alpha""#, r#""alpha,beta""#), "profiles"),
        (command(r#""r-one""#, r#""r-two""#), "campaign"),
        (r#"{"root": ""}"#.to_owned(), "root"),
        (both(r#""root": """#, r#""/roots/r""#, r#""""#), "root"),
        (
            both(r#""root": null"#, r#""--root", "/roots/r", "#, ""),
            "root",
        ),
        (command(r#""/a""#, r#""/b""#), "archive"),
        (both(r#""archive": """#, r#""/a""#, r#""""#), "archive"),
        (
            both(r#""archive": null"#, r#""--archive", "/a", "#, ""),
            "archive",
        ),
        (r#"{"workers": 3, "archive": 7}"#.to_owned(), "workers"),
    ];
    let sentence = |field: &str| {
        format!(
            "run.json or the sweep's command line records a {field} the scenario row does not set"
        )
    };
    for (changes, field) in fields {
        assert_eq!(refused_record(&changes), sentence(field), "{changes}");
    }
    for (key, field) in [
        ("workers", "workers"),
        ("batch_s", "batch_s"),
        ("for_s", "for_s"),
    ] {
        let row = format!(r#"{{"load": {{"{key}": 9}}}}"#);
        assert_eq!(refused_row(&row), sentence(field), "{row}");
    }
}

#[test]
fn every_member_of_the_recorded_profile_list_is_a_name() {
    for profiles in [r#"["alpha", 7]"#, r#"["alpha", "\ud800"]"#] {
        let record = format!(r#"{{"profiles": {profiles}}}"#);
        let planted = Planted {
            record: &record,
            ..Planted::default()
        };
        let (_run, row, evidence) = opened(&planted);
        let refused = swept_setup(&row, &evidence).expect_err("a member that is no name");
        let sentence =
            "run.json or the sweep's command line records a profiles the scenario row does not set";
        assert_eq!(refusal(&refused), sentence, "{profiles}");
    }
}

#[test]
fn a_control_run_may_sweep_its_defect_behind_the_row_s_profiles() {
    let words = r#""--root", "/roots/r", "--archive", "/a", "--campaign", "r-one", "--profiles", "alpha,d-one", "--workers", "2", "--batch", "5", "--for", "10", "--set", "restarts=3""#;
    let record = format!(
        r#"{{"mode": "control", "defect": "d-one", "profiles": ["alpha", "d-one"],
            "runs": {{"d-one": {{"first": 0, "next": 2}}}},
            "commands": {{"sweep": ["/c", "sweep", {words}]}}}}"#
    );
    let status = r#"{"profiles": {"d-one": {"control": true, "runs": 2, "caught": 2, "missed": 0,
        "next": 2, "suspects": 0, "suspect_keys": {}, "uncredited": {}}},
        "controls": {"profiles": 1, "runs": 2, "caught": 2}}"#;
    let run = Run::new("r-one");
    let history = format!("{}{}", run.history("alpha", 8), run.history("d-one", 2));
    let planted = Planted {
        record: &record,
        status,
        history: Some(history.clone()),
        ..Planted::default()
    };
    assert!(judged(&planted).is_ok());
    let live = record.replace(r#""mode": "control", "defect": "d-one", "#, "");
    let planted = Planted {
        record: &live,
        status,
        history: Some(history),
        ..Planted::default()
    };
    let sentence =
        "run.json or the sweep's command line records a profiles the scenario row does not set";
    assert_eq!(judged(&planted), Err(sentence.to_owned()));
    let labelled = r#"{"mode": "control", "defect": "d-one"}"#;
    let planted = Planted {
        record: labelled,
        ..Planted::default()
    };
    assert_eq!(judged(&planted), Ok(run.status()));
    for (listed, joined) in [
        (r#"["d-one", "alpha"]"#, "d-one,alpha"),
        (r#"["alpha", "e-two"]"#, "alpha,e-two"),
        (r#"["alpha", "d-one", "d-one"]"#, "alpha,d-one,d-one"),
    ] {
        let record = record
            .replace(r#"["alpha", "d-one"]"#, listed)
            .replace("alpha,d-one", joined);
        assert_eq!(refused_record(&record), sentence, "{listed}");
    }
}

#[test]
fn the_root_holds_the_archive_s_build_and_the_run_restored_its_host() {
    let build = "a".repeat(64);
    let root = refused_record(r#"{"root_build": null}"#);
    assert_eq!(
        root,
        format!("the root names build None and the archive's build is {build}")
    );
    let other = "b".repeat(64);
    let root = refused_record(&format!(r#"{{"root_build": "{other}"}}"#));
    assert_eq!(
        root,
        format!("the root names build '{other}' and the archive's build is {build}")
    );
    let rule = ", and a valid run left no process in a cgroup under its cgroup root and verified its \
                archive after its last run";
    let after = refused_record(&format!(r#"{{"archive_build_after": "{other}"}}"#));
    let shown = "{'left_a_process': 0, 'archive_verified': True, 'cause': None}";
    assert_eq!(
        after,
        format!("restoration not shown: run.json records {shown}{rule}")
    );
    let restored = [
        (r#"{"restored": null}"#, "None"),
        (
            r#"{"restored": {"left_a_process": 1}}"#,
            "{'left_a_process': 1, 'archive_verified': True, 'cause': None}",
        ),
        (
            r#"{"restored": {"left_a_process": false}}"#,
            "{'left_a_process': False, 'archive_verified': True, 'cause': None}",
        ),
        (
            r#"{"restored": {"archive_verified": 1}}"#,
            "{'left_a_process': 0, 'archive_verified': 1, 'cause': None}",
        ),
        (
            r#"{"archive_build_after": "x"}"#,
            "{'left_a_process': 0, 'archive_verified': True, 'cause': None}",
        ),
    ];
    for (changes, shown) in restored {
        let sentence = format!("restoration not shown: run.json records {shown}{rule}");
        assert_eq!(refused_record(changes), sentence, "{changes}");
    }
    let elapsed = [
        (
            r#"{"sweep_elapsed_s": 9.99}"#,
            "9.99 s against a --for of 10 s",
        ),
        (
            r#"{"sweep_elapsed_s": null}"#,
            "None s against a --for of 10 s",
        ),
        (
            r#"{"sweep_elapsed_s": true}"#,
            "True s against a --for of 10 s",
        ),
        (
            r#"{"sweep_elapsed_s": NaN}"#,
            "nan s against a --for of 10 s",
        ),
        (r#"{"for_s": 10.0}"#, "10.5 s against a --for of 10.0 s"),
    ];
    for (changes, words) in elapsed {
        let sentence =
            format!("run.json marks the run complete and the sweep's status records {words}");
        assert_eq!(refused_record(changes), sentence, "{changes}");
    }
    let planted = Planted {
        record: r#"{"sweep_elapsed_s": 10}"#,
        ..Planted::default()
    };
    assert!(judged(&planted).is_ok());
}

#[test]
fn a_status_entry_holds_a_control_marker_and_suspect_keys_that_sum_to_its_suspects() {
    let rule = "the status's entry for alpha has no control marker true or false, or no suspect_keys \
                counts of at least 1";
    for changes in [
        r#"{"profiles": {"alpha": {"control": null}}}"#,
        r#"{"profiles": {"alpha": {"control": 0}}}"#,
        r#"{"profiles": {"alpha": {"suspect_keys": null}}}"#,
        r#"{"profiles": {"alpha": {"suspect_keys": {"k": 0}}}}"#,
        r#"{"profiles": {"alpha": {"suspect_keys": {"k": true}}}}"#,
    ] {
        assert_eq!(refused_status(changes), rule, "{changes}");
    }
    let wide =
        refused_status(r#"{"profiles": {"alpha": {"suspect_keys": {"k": 18446744073709551616}}}}"#);
    let sentence = "alpha counts 0 suspects and 18446744073709551616 under its suspect_keys, and a sweep \
                    counts each suspect once in both";
    assert_eq!(wide, sentence);
    let odd = refused_status(r#"{"profiles": {"beta": 7}}"#);
    assert_eq!(odd, rule.replace("alpha", "beta"));
    let sum = refused_status(
        r#"{"profiles": {"alpha": {"suspects": 1, "suspect_keys": {"a": 1, "b": 1}}}}"#,
    );
    let sentence = "alpha counts 1 suspects and 2 under its suspect_keys, and a sweep counts each suspect \
                    once in both";
    assert_eq!(sum, sentence);
}

#[test]
fn an_entry_s_counts_are_counts_a_sweep_writes() {
    let checked = |entry: &str| {
        entry_counts(&Text::from("alpha"), &object(entry)).map_err(|verdict| refusal(&verdict))
    };
    assert_eq!(checked("{}"), Ok(()));
    let sound = r#"{"runs": 9, "pass": 5, "covered": 5, "caught": 4, "replays": 99,
        "caught_rules": {"r": 3, "s": 1},
        "reached": {"hits": {"runs": 5, "total": 21474836475}, "none": {"runs": 0, "total": 0}}}"#;
    assert_eq!(checked(sound), Ok(()));
    let unwritten = |counts: &str, sum: u64| {
        Err(format!(
            "alpha records counts no sweep writes: {counts}, caught_rules summing to {sum}"
        ))
    };
    assert_eq!(
        checked(r#"{"runs": 8, "pass": 5, "caught": 4}"#),
        unwritten(r#"{"caught": 4, "pass": 5, "runs": 8}"#, 0)
    );
    assert_eq!(checked(r#"{"pass": 1}"#), unwritten(r#"{"pass": 1}"#, 0));
    assert_eq!(
        checked(r#"{"runs": 5, "pass": 4, "covered": 5}"#),
        unwritten(r#"{"covered": 5, "pass": 4, "runs": 5}"#, 0)
    );
    assert_eq!(
        checked(r#"{"runs": 5, "caught": 2, "caught_rules": {"r": 2, "s": 1}}"#),
        unwritten(r#"{"caught": 2, "runs": 5}"#, 3)
    );
    assert_eq!(
        checked(r#"{"runs": 18446744073709551615, "pass": 18446744073709551615, "caught": 1}"#),
        unwritten(
            r#"{"caught": 1, "pass": 18446744073709551615, "runs": 18446744073709551615}"#,
            0
        )
    );
    let sentences = [
        (
            r#"{"runs": "8"}"#,
            "profile alpha records runs as '8', which is no count",
        ),
        (
            r#"{"caught_rules": []}"#,
            "profile alpha records caught_rules as []",
        ),
        (
            r#"{"caught_rules": null}"#,
            "profile alpha records caught_rules as None",
        ),
        (
            r#"{"caught_rules": {"r": -1}}"#,
            "profile alpha records r as -1, which is no count",
        ),
        (r#"{"reached": 7}"#, "profile alpha records reached as 7"),
        (
            r#"{"reached": {"hits": 7}}"#,
            "alpha's reached.hits records runs as None, which is no count",
        ),
        (
            r#"{"reached": {"hits": {"runs": 1}}}"#,
            "alpha's reached.hits records total as None, which is no count",
        ),
        (
            r#"{"runs": 4, "pass": 4, "covered": 2, "reached": {"hits": {"runs": 3, "total": 3}}}"#,
            "alpha records 3 covered passes that reached hits, more than its covered passes",
        ),
        (
            r#"{"runs": 4, "pass": 4, "covered": 4, "reached": {"hits": {"runs": 3, "total": 2}}}"#,
            "alpha records 3 passes that reached hits 2 times, which no sweep writes",
        ),
        (
            r#"{"runs": 4, "pass": 4, "covered": 4, "reached": {"hits": {"runs": 1, "total": 4294967296}}}"#,
            "alpha records 1 passes that reached hits 4294967296 times, which no sweep writes",
        ),
        (
            r#"{"runs": 4, "pass": 4, "covered": 4, "reached": {"hits": {"runs": 0, "total": 1}}}"#,
            "alpha records 0 passes that reached hits 1 times, which no sweep writes",
        ),
    ];
    for (entry, sentence) in sentences {
        assert_eq!(checked(entry), Err(sentence.to_owned()), "{entry}");
    }
    let ended = |entry: &str| {
        let sum = uncredited(&Text::from("alpha"), &object(entry));
        sum.map(|sum| sum.exact().map(ToString::to_string))
            .map_err(|v| refusal(&v))
    };
    assert_eq!(
        ended(r#"{"uncredited": {"a": 18446744073709551615, "b": 2}}"#),
        Ok(Some("18446744073709551617".to_owned()))
    );
    let past = format!(r#"{{"uncredited": {{"a": {}, "b": 1}}}}"#, "9".repeat(4300));
    assert_eq!(ended(&past), Ok(None));
    assert_eq!(
        ended("{}"),
        Err("profile alpha records uncredited as None".to_owned())
    );
    let bucket = "profile alpha's uncredited records a as 1.5, which is no count";
    assert_eq!(
        ended(r#"{"uncredited": {"a": 1.5}}"#),
        Err(bucket.to_owned())
    );
    assert_eq!(ended(r#"{"uncredited": {}}"#), Ok(Some("0".to_owned())));
}

#[test]
fn a_sum_past_4300_digits_is_above_every_count_and_a_judge_fault_where_a_detail_prints_it() {
    let checked = |entry: &str| {
        entry_counts(&Text::from("alpha"), &object(entry)).map_err(|verdict| refusal(&verdict))
    };
    let last = "9".repeat(4300);
    let below = format!("{}8", "9".repeat(4299));
    let fault = "judge fault: ValueError: Exceeds the limit (4300) for integer string conversion; \
                 use sys.set_int_max_str_digits() to increase the limit";
    let exact = format!(
        r#"{{"runs": {last}, "caught": {last}, "caught_rules": {{"r": {below}, "s": 1}}}}"#
    );
    assert_eq!(checked(&exact), Ok(()));
    let compared =
        format!(r#"{{"runs": {last}, "pass": {last}, "caught": 1, "caught_rules": {{"r": 1}}}}"#);
    let counts = format!(r#"{{"caught": 1, "pass": {last}, "runs": {last}}}"#);
    let sentence =
        format!("alpha records counts no sweep writes: {counts}, caught_rules summing to 1");
    assert_eq!(checked(&compared), Err(sentence));
    let printed =
        format!(r#"{{"runs": {last}, "caught": {last}, "caught_rules": {{"r": {last}, "s": 1}}}}"#);
    assert_eq!(checked(&printed), Err(fault.to_owned()));
    let keyed = |suspects: &str, first: &str| {
        format!(
            r#"{{"profiles": {{"alpha": {{"suspects": {suspects},
                "suspect_keys": {{"limit: a": {first}, "limit: b": 1}}}}}}}}"#
        )
    };
    let planted = Planted {
        status: &keyed(&last, &below),
        ..Planted::default()
    };
    assert!(judged(&planted).is_ok());
    assert_eq!(refused_status(&keyed(&last, &last)), fault);
    let wide = "18446744073709551616";
    let sentence = format!(
        "alpha counts {wide} suspects and 18446744073709551617 under its suspect_keys, and a sweep \
         counts each suspect once in both"
    );
    assert_eq!(refused_status(&keyed(wide, wide)), sentence);
}

#[test]
fn the_controls_totals_equal_the_sums_over_the_entries_marked_as_controls() {
    let control = r#"{"control": true, "runs": 3, "caught": 2, "missed": 1, "next": 0, "suspects": 0,
        "suspect_keys": {}, "uncredited": {"no effect": 1, "limit": 2}}"#;
    let with =
        |totals: &str| format!(r#"{{"profiles": {{"gamma": {control}}}, "controls": {totals}}}"#);
    let agreed =
        r#"{"profiles": 1, "runs": 3, "caught": 2, "missed": 1, "no_effect": 1, "other": 2}"#;
    let planted = Planted {
        status: &with(agreed),
        ..Planted::default()
    };
    assert!(judged(&planted).is_ok());
    let split =
        r#"{"profiles": 1, "runs": 3, "caught": 2, "missed": 1, "no_effect": 3, "other": 0}"#;
    let planted = Planted {
        status: &with(split),
        ..Planted::default()
    };
    assert!(judged(&planted).is_ok());
    let tail = "and its entries marked as controls hold 1, 3, 2, 1, 3";
    let differing = [
        (
            r#"{"profiles": 0}"#,
            "0 profiles, 3 runs, 2 caught, 1 missed and 3",
        ),
        (
            r#"{"runs": 4}"#,
            "1 profiles, 4 runs, 2 caught, 1 missed and 3",
        ),
        (
            r#"{"caught": 3}"#,
            "1 profiles, 3 runs, 3 caught, 1 missed and 3",
        ),
        (
            r#"{"missed": 0}"#,
            "1 profiles, 3 runs, 2 caught, 0 missed and 3",
        ),
        (
            r#"{"other": 3}"#,
            "1 profiles, 3 runs, 2 caught, 1 missed and 4",
        ),
    ];
    for (change, counts) in differing {
        let totals = merged(&object(agreed), &object(change));
        let totals = crate::json::line(&crate::json::Value::Object(totals));
        let sentence = format!(
            "the status's controls count {counts} with no effect or another ending, {tail}"
        );
        assert_eq!(refused_status(&with(&totals)), sentence, "{change}");
    }
    let absent = refused_status(r#"{"controls": null}"#);
    assert_eq!(
        absent,
        "the status's controls records profiles as None, which is no count"
    );
    let entry = refused_status(&with(agreed).replace(
        r#""caught": 2, "missed": 1, "next""#,
        r#""missed": 1, "next""#,
    ));
    assert_eq!(entry, "a control records caught as None, which is no count");
    let lost = with(
        r#"{"profiles": 1, "runs": 3, "caught": 2, "missed": 1, "no_effect": 3, "other": null}"#,
    )
    .replace(
        r#""runs": 3, "caught": 2, "missed": 1, "next""#,
        r#""next""#,
    );
    assert_eq!(
        refused_status(&lost),
        "the status's controls records other as None, which is no count"
    );
}

#[test]
fn the_controls_totals_sum_every_control_entry_and_stop_at_the_count_width() {
    let control = |runs: &str, caught: u64, missed: u64, ended: &str| {
        format!(
            r#"{{"control": true, "runs": {runs}, "caught": {caught}, "missed": {missed}, "next": 0,
                "suspects": 0, "suspect_keys": {{}}, "uncredited": {ended}}}"#
        )
    };
    let status = |first: &str, second: &str, totals: &str| {
        format!(r#"{{"profiles": {{"gamma": {first}, "delta": {second}}}, "controls": {totals}}}"#)
    };
    let accepted = |status: &str| {
        let planted = Planted {
            status,
            ..Planted::default()
        };
        judged(&planted).map(|_| ())
    };
    let gamma = control("9", 4, 2, r#"{"no effect": 1, "limit": 2}"#);
    let delta = control("5", 1, 3, r#"{"limit": 1}"#);
    let both =
        r#"{"profiles": 2, "runs": 14, "caught": 5, "missed": 5, "no_effect": 1, "other": 3}"#;
    assert_eq!(accepted(&status(&gamma, &delta, both)), Ok(()));
    let last =
        r#"{"profiles": 2, "runs": 5, "caught": 1, "missed": 3, "no_effect": 0, "other": 1}"#;
    let sentence = "the status's controls count 2 profiles, 5 runs, 1 caught, 3 missed and 1 with no \
                    effect or another ending, and its entries marked as controls hold 2, 14, 5, 5, 4";
    assert_eq!(
        accepted(&status(&gamma, &delta, last)),
        Err(sentence.to_owned())
    );
    let most = u64::MAX;
    let wide = control(
        &most.to_string(),
        0,
        0,
        &format!(r#"{{"no effect": {most}}}"#),
    );
    let small = control("3", 0, 0, r#"{"no effect": 1, "limit": 2}"#);
    let capped = format!(
        r#"{{"profiles": 2, "runs": {most}, "caught": 0, "missed": 0, "no_effect": {most}, "other": 2}}"#
    );
    assert_eq!(accepted(&status(&wide, &small, &capped)), Ok(()));
    let below = capped.replace(
        &format!(r#""runs": {most}"#),
        &format!(r#""runs": {}"#, most - 1),
    );
    let refused = accepted(&status(&wide, &small, &below)).expect_err("a total below the cap");
    assert!(
        refused.ends_with(&format!("hold 2, {most}, 0, 0, {most}")),
        "{refused}"
    );
    let (past, last) = ("18446744073709551616", "9".repeat(4300));
    let ended = format!(r#"{{"no effect": {last}, "limit": {last}}}"#);
    let (wide, wider) = (control(past, 0, 0, &ended), control(&last, 0, 0, &ended));
    let capped = |runs: &str, no_effect: &str| {
        format!(
            r#"{{"profiles": 2, "runs": {runs}, "caught": 0, "missed": 0, "no_effect": {no_effect},
                "other": {last}}}"#
        )
    };
    let most = most.to_string();
    assert_eq!(
        accepted(&status(&wide, &wider, &capped(&most, &last))),
        Ok(())
    );
    assert_eq!(
        accepted(&status(&wide, &wider, &capped(&most, "0"))),
        Ok(())
    );
    let sentence = format!(
        "the status's controls count 2 profiles, {past} runs, 0 caught, 0 missed and {most} with no \
         effect or another ending, and its entries marked as controls hold 2, {most}, 0, 0, {most}"
    );
    let over = accepted(&status(&wide, &wider, &capped(past, &last)));
    assert_eq!(over, Err(sentence));
    let missed = |control: &str, missed: &str| {
        control.replace(r#""missed": 0"#, &format!(r#""missed": {missed}"#))
    };
    let (first, odd) = (
        missed(&wide, past),
        missed(&control("1", 0, 0, "{}"), "1.5"),
    );
    let sentence = "a control records missed as 1.5, which is no count";
    let behind = accepted(&status(&first, &odd, &capped(&most, &last)));
    assert_eq!(behind, Err(sentence.to_owned()));
    let odd = control("1", 0, 0, r#"{"limit": true}"#);
    let sentence = "profile delta's uncredited records limit as True, which is no count";
    let behind = accepted(&status(&wide, &odd, &capped(&most, &last)));
    assert_eq!(behind, Err(sentence.to_owned()));
}

#[test]
fn the_run_ranges_and_the_history_agree_with_the_status() {
    let run = Run::new("r-one");
    let names = refused_record(r#"{"runs": {"beta": {"first": 0, "next": 8}}}"#);
    assert_eq!(
        names,
        "run.json's run ranges name other profiles than the swept ones"
    );
    assert_eq!(refused_record(r#"{"runs": []}"#), names);
    let line = |change: &str| {
        let line = merged(&object(&run.history("alpha", 8)), &object(change));
        let history = format!("{}\n", crate::json::line(&crate::json::Value::Object(line)));
        let planted = Planted {
            history: Some(history),
            ..Planted::default()
        };
        judged(&planted).expect_err("the history is refused")
    };
    let differs = |field: &str| {
        format!(
            "history.jsonl's line for alpha disagrees with the run record or the status on its {field}"
        )
    };
    assert_eq!(line(r#"{"campaign": "r-two"}"#), differs("campaign"));
    assert_eq!(line(r#"{"counts": {"restarts": 3.0}}"#), differs("counts"));
    assert_eq!(line(r#"{"build": null}"#), differs("build"));
    assert_eq!(line(r#"{"runs": {"first": 1}}"#), differs("first run"));
    assert_eq!(line(r#"{"runs": {"next": 9}}"#), differs("next run"));
    assert_eq!(line(r#"{"runs": {"more": 0}}"#), differs("next run"));
    assert_eq!(
        line(r#"{"runs": 7}"#),
        "alpha records next as None, which is no count"
    );
    assert_eq!(
        line(r#"{"runs": {"first": null}}"#),
        "alpha records first as None, which is no count"
    );
    let other = format!(r#"{{"build": "{}"}}"#, "b".repeat(64));
    assert_eq!(line(&other), differs("build"));
    let next = refused_record(r#"{"runs": {"alpha": {"next": 7}}}"#);
    assert_eq!(next, differs("next run"));
    let first = refused_record(r#"{"runs": {"alpha": {"first": 1}}}"#);
    assert_eq!(first, differs("first run"));
    let more = refused_record(r#"{"runs": {"alpha": {"more": 0}}}"#);
    assert_eq!(more, differs("next run"));
    assert_eq!(refused_record(r#"{"runs": {"alpha": null}}"#), names);
    let renamed = r#"{"runs": {"alpha": null, "beta": {"first": 0, "next": 8}}}"#;
    assert_eq!(refused_record(renamed), names);
    let (_run, row, mut evidence) = opened(&Planted::default());
    assert!(evidence.check(&row).is_ok());
    let mut view = evidence.full_run().unwrap().into_owned();
    view.insert("runs", value(r#"{"alpha": {"first": 0, "next": 7}}"#));
    let installed = evidence.judged_as(view, None, |evidence| recorded(&row, evidence));
    let installed = installed.expect_err("the installed record's range");
    assert_eq!(refusal(&installed), differs("next run"));
    assert_eq!(recorded(&row, &mut evidence), Ok(run.status()));
    let room = refused_status(r#"{"profiles": {"alpha": {"runs": 9, "pass": 9}}}"#);
    assert_eq!(room, differs("room for its runs"));
    let cursor = refused_status(r#"{"profiles": {"alpha": {"next": null}}}"#);
    assert_eq!(
        cursor,
        "profile alpha records next as None, which is no count"
    );
    let counts = refused_status(r#"{"profiles": {"alpha": {"covered": 9}}}"#);
    let written = r#"{"caught": 0, "covered": 9, "pass": 8, "replays": 1, "runs": 8}"#;
    assert_eq!(
        counts,
        format!("alpha records counts no sweep writes: {written}, caught_rules summing to 0")
    );
}

#[test]
fn each_listed_suspect_is_a_run_of_this_sweep_under_a_key_its_profile_counts() {
    let run = Run::new("r-one");
    let violation = format!("violation: 0201{}", "0".repeat(84));
    let counted = format!(
        r#"{{"profiles": {{"alpha": {{"suspects": 2, "suspect_keys": {{"{violation}": 1, "other": 1}}}}}}}}"#
    );
    let with = |lines: String| {
        let planted = Planted {
            status: &counted,
            suspects: Some(lines),
            ..Planted::default()
        };
        judged(&planted)
    };
    let listed = run.suspect("alpha", &violation, "violation", 7);
    let other = run.suspect("alpha", "other", "limit", 0);
    assert!(with(format!("{listed}{other}")).is_ok());
    assert!(with(String::new()).is_err());
    let range = "under another campaign, build, counts or run range than this run's";
    let outside = [
        (
            run.suspect("alpha", &violation, "violation", 8),
            "run 8 of alpha",
        ),
        (
            run.suspect("beta", &violation, "violation", 0),
            "run 0 of beta",
        ),
        (
            listed.replace(r#""campaign": "r-one""#, r#""campaign": "r-two""#),
            "run 7 of alpha",
        ),
        (
            listed.replace(r#""build": "a"#, r#""build": "b"#),
            "run 7 of alpha",
        ),
        (
            listed.replace(r#"{"restarts": 3}"#, r#"{"restarts": 4}"#),
            "run 7 of alpha",
        ),
    ];
    for (line, words) in outside {
        let sentence = format!("suspects.jsonl lists {words} {range}");
        assert_eq!(with(format!("{other}{line}")), Err(sentence), "{line}");
    }
    let class = with(format!(
        "{other}{}",
        run.suspect("alpha", &violation, "limit", 1)
    ));
    let sentence = format!(
        "suspects.jsonl lists a suspect of class 'limit' under the key '{violation}' of another class"
    );
    assert_eq!(class, Err(sentence));
    let twice = with(format!(
        "{other}{listed}{}",
        run.suspect("alpha", &violation, "violation", 6)
    ));
    let sentence = format!(
        "suspects.jsonl lists 2 suspects of alpha under '{violation}', and the status counts 1"
    );
    assert_eq!(twice, Err(sentence));
    let uncounted = with(format!(
        "{other}{listed}{}",
        run.suspect("alpha", "limit: wall", "limit", 1)
    ));
    let sentence =
        "suspects.jsonl lists 1 suspects of alpha under 'limit: wall', and the status counts 0";
    assert_eq!(uncounted, Err(sentence.to_owned()));
    let unlisted = with(listed.clone());
    let sentence = "alpha counts 1 suspects under other and lists 0, so no record shows that none of them \
                    replayed with another ending";
    assert_eq!(unlisted, Err(sentence.to_owned()));
}

#[test]
fn a_profile_lists_a_distinct_line_for_each_suspect_it_counts_under_other() {
    let run = Run::new("r-one");
    let with = |lines: String| {
        let planted = Planted {
            status: r#"{"profiles": {"alpha": {"suspects": 2, "suspect_keys": {"other": 2}}}}"#,
            suspects: Some(lines),
            ..Planted::default()
        };
        judged(&planted).map(|_| ())
    };
    let line = run.suspect("alpha", "other", "limit", 0);
    let mut reordered = Object::new();
    let members: Vec<(Text, Value)> = object(&line).into_members().collect();
    for (key, member) in members.into_iter().rev() {
        reordered.insert(key, member);
    }
    let reordered = format!("{}\n", json::line(&Value::Object(reordered)));
    assert_ne!(line, reordered);
    let sentence = "alpha counts 2 suspects under other and lists 1, so no record shows that none of them \
                    replayed with another ending";
    assert_eq!(with(format!("{line}{reordered}")), Err(sentence.to_owned()));
    let second = run.suspect("alpha", "other", "limit", 1);
    assert_eq!(with(format!("{line}{second}")), Ok(()));
}

#[test]
fn a_run_range_and_a_listed_run_above_2_to_the_64_are_compared_as_integers() {
    let run = Run::new("r-one");
    let (cursor, other) = ("18446744073709551621", "18446744073709551622");
    let violation = format!("violation: 0201{}", "0".repeat(84));
    let status = format!(
        r#"{{"profiles": {{"alpha": {{"next": {cursor}, "suspects": 1,
            "suspect_keys": {{"{violation}": 1}}}}}}}}"#
    );
    let with = |record: &str, history: &str, lines: String| {
        let record = format!(r#"{{"runs": {{"alpha": {{"next": {record}}}}}}}"#);
        let planted = Planted {
            record: &record,
            status: &status,
            history: Some(run.history("alpha", history)),
            suspects: Some(lines),
            ..Planted::default()
        };
        judged(&planted).map(|_| ())
    };
    let below = run.suspect("alpha", &violation, "violation", "18446744073709551620");
    assert_eq!(with(cursor, cursor, below.clone()), Ok(()));
    let differs = "history.jsonl's line for alpha disagrees with the run record or the status on its \
                   next run";
    assert_eq!(with(other, cursor, below.clone()), Err(differs.to_owned()));
    assert_eq!(with(cursor, other, below), Err(differs.to_owned()));
    let at = run.suspect("alpha", &violation, "violation", cursor);
    let sentence = format!(
        "suspects.jsonl lists run {cursor} of alpha under another campaign, build, counts or run range \
         than this run's"
    );
    assert_eq!(with(cursor, cursor, at), Err(sentence));
    let wide = "18446744073709551616";
    let counted = format!(
        r#"{{"profiles": {{"alpha": {{"suspects": {wide}, "suspect_keys": {{"other": {wide}}}}}}}}}"#
    );
    let planted = Planted {
        status: &counted,
        suspects: Some(run.suspect("alpha", "other", "limit", 0)),
        ..Planted::default()
    };
    let sentence = format!(
        "alpha counts {wide} suspects under other and lists 1, so no record shows that none of them \
         replayed with another ending"
    );
    assert_eq!(judged(&planted).map(|_| ()), Err(sentence));
}

#[test]
fn a_listed_suspect_s_next_run_number_is_read_once_its_line_names_this_run() {
    let run = Run::new("r-one");
    let with = |line: String| {
        let planted = Planted {
            status: r#"{"profiles": {"beta": {"control": false, "suspects": 1,
                "suspect_keys": {"other": 1}}}}"#,
            suspects: Some(line),
            ..Planted::default()
        };
        judged(&planted).map(|_| ())
    };
    let line = run.suspect("beta", "other", "limit", 0);
    let cursor = "profile beta records next as None, which is no count";
    assert_eq!(with(line.clone()), Err(cursor.to_owned()));
    let foreign = line.replace(r#""campaign": "r-one""#, r#""campaign": "r-two""#);
    let range = "suspects.jsonl lists run 0 of beta under another campaign, build, counts or run range \
                 than this run's";
    assert_eq!(with(foreign), Err(range.to_owned()));
}

#[test]
fn a_suspect_of_class_replay_differs_in_a_key_or_a_line_is_invalid() {
    let run = Run::new("r-one");
    let head = "a run replayed with another ending in a fresh process, so the build's runs are not shown \
                deterministic: ";
    let keyed = refused_status(
        r#"{"profiles": {"alpha": {"suspects": 2, "suspect_keys": {"replay differs: b": 1, "replay differs: a": 1}}}}"#,
    );
    assert_eq!(keyed, format!("{head}alpha: replay differs: a"));
    let status = r#"{"profiles": {"alpha": {"suspects": 1, "suspect_keys": {"other": 1}}}}"#;
    let line = run.suspect("alpha", "other", "replay differs", 0);
    let planted = Planted {
        status,
        suspects: Some(line),
        ..Planted::default()
    };
    assert_eq!(judged(&planted), Err(format!("{head}alpha: other")));
    let unswept = |keys: &str| {
        format!(
            r#"{{"profiles": {{"beta": {{"control": false, "runs": 1, "next": 1, "suspects": 1,
                "suspect_keys": {keys}}}}}}}"#
        )
    };
    let keyed = refused_status(&unswept(r#"{"replay differs: x": 1}"#));
    assert_eq!(keyed, format!("{head}beta: replay differs: x"));
    let status = unswept(r#"{"other": 1}"#);
    let planted = Planted {
        status: &status,
        suspects: Some(run.suspect("beta", "other", "replay differs", 0)),
        ..Planted::default()
    };
    assert_eq!(judged(&planted), Err(format!("{head}beta: other")));
}

#[test]
fn the_findings_are_read_last() {
    let planted = Planted {
        findings: Some("[]"),
        ..Planted::default()
    };
    assert_eq!(
        judged(&planted),
        Err("findings.json is not a JSON object".to_owned())
    );
    let both = Planted {
        suspects: Some("7\n".to_owned()),
        findings: Some("[]"),
        ..Planted::default()
    };
    let sentence = "suspects.jsonl holds a line without its key, profile, class, run or seed: 7";
    assert_eq!(judged(&both), Err(sentence.to_owned()));
    let run = Run::new("r-one");
    let uncounted = Planted {
        suspects: Some(run.suspect("alpha", "limit: wall", "limit", 1)),
        findings: Some("[]"),
        ..Planted::default()
    };
    let sentence =
        "suspects.jsonl lists 1 suspects of alpha under 'limit: wall', and the status counts 0";
    let (_run, row, mut evidence) = opened(&uncounted);
    let refused = recorded(&row, &mut evidence).expect_err("an uncounted suspect");
    assert_eq!(refusal(&refused), sentence);
    let read = evidence.read_digests();
    assert!(read.get("suspects.jsonl").is_some());
    assert_eq!(read.get("findings.json"), None);
}

/// Under Python 3.9.25, `chaos/judges/core/validity.py`, `chaos/judges/ordering/validity.py` and
/// both reach judges gave `judge fault: RecursionError: maximum recursion depth exceeded while
/// encoding a JSON object` for each plant of `deep`, and the field's sentence for the same plant
/// one array shallower. For two arrays fewer around an object of two members they gave `judge
/// fault: RecursionError: maximum recursion depth exceeded in comparison`, and the field's
/// sentence one array shallower again. `chaos/judges/core/invariant.py`, whose `recorded` runs
/// one call shallower, gave the field's sentence for each of these plants.
#[test]
fn a_compared_value_past_what_the_script_encodes_is_the_judge_fault_of_its_recursion() {
    use super::super::evidence::Frames;
    type Plant = fn(&str) -> (String, String);
    let arrays = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    let pair = |levels: usize| {
        let inner = r#"{"a":1,"b":2}"#;
        format!("{}{inner}{}", "[".repeat(levels), "]".repeat(levels))
    };
    let fault = "judge fault: RecursionError: maximum recursion depth exceeded while encoding a JSON \
                 object";
    let compared = "judge fault: RecursionError: maximum recursion depth exceeded in comparison";
    let field = |name: &str| {
        format!(
            "run.json or the sweep's command line records a {name} the scenario row does not set"
        )
    };
    let deep: [(&str, usize, Plant); 5] = [
        ("deadline_s", 989, |nest| {
            ("{}".to_owned(), format!(r#"{{"deadline_s": {nest}}}"#))
        }),
        ("deadline_s", 989, |nest| {
            (format!(r#"{{"deadline_s": {nest}}}"#), "{}".to_owned())
        }),
        ("counts", 988, |nest| {
            ("{}".to_owned(), format!(r#"{{"counts": {{"a": {nest}}}}}"#))
        }),
        ("workers", 988, |nest| {
            (
                format!(r#"{{"load": {{"workers": {nest}}}}}"#),
                "{}".to_owned(),
            )
        }),
        ("batch_s", 988, |nest| {
            (
                format!(r#"{{"load": {{"batch_s": {nest}}}}}"#),
                "{}".to_owned(),
            )
        }),
    ];
    for (name, levels, plant) in deep {
        let judged = |nest: String, recorded: usize| {
            let (scenario, record) = plant(&nest);
            let planted = Planted {
                scenario: &scenario,
                record: &record,
                ..Planted::default()
            };
            let (_run, row, mut evidence) = opened(&planted);
            evidence.frames = Frames::under(recorded);
            refusal(&swept_setup(&row, &evidence).expect_err("a refused setup"))
        };
        assert_eq!(judged(arrays(levels), 6), fault, "{name} at {levels}");
        assert_eq!(
            judged(arrays(levels - 1), 6),
            field(name),
            "{name} below {levels}"
        );
        assert_eq!(
            judged(arrays(levels), 5),
            field(name),
            "{name} at {levels}, shallower"
        );
        assert_eq!(
            judged(pair(levels - 2), 6),
            compared,
            "{name} around two members"
        );
        assert_eq!(
            judged(pair(levels - 3), 6),
            field(name),
            "{name} around two members, below"
        );
        assert_eq!(
            judged(pair(levels - 2), 5),
            field(name),
            "{name} around two members, shallower"
        );
    }
}
