use super::super::INVALID;
use super::super::evidence_support::{Run, merged, object, scenario, told, value};
use super::{entry_counts, recorded, sweep_options, uncredited};
use crate::json::{Object, Text};

/// The files a case plants beside the record; `None` keeps the file of a sound sweep.
#[derive(Default)]
struct Planted<'a> {
    record: &'a str,
    status: &'a str,
    history: Option<String>,
    suspects: Option<String>,
    findings: Option<&'a str>,
}

fn judged(planted: &Planted<'_>) -> Result<Object, String> {
    let run = Run::new("r-one");
    let record = merged(&run.record(), &object(planted.record));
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
    let mut evidence = run.opened(&record);
    recorded(&scenario(), &mut evidence).map_err(|verdict| {
        let (code, detail) = told(&verdict);
        assert_eq!(code, INVALID, "{detail}");
        detail
    })
}

fn refused_record(changes: &str) -> String {
    let planted = Planted {
        record: changes,
        status: "{}",
        ..Planted::default()
    };
    judged(&planted).expect_err("the record is refused")
}

fn refused_status(changes: &str) -> String {
    let planted = Planted {
        record: "{}",
        status: changes,
        ..Planted::default()
    };
    judged(&planted).expect_err("the status is refused")
}

#[test]
fn the_records_of_a_sound_sweep_agree_and_give_the_status() {
    let run = Run::new("r-one");
    let planted = Planted {
        record: "{}",
        status: "{}",
        ..Planted::default()
    };
    assert_eq!(judged(&planted), Ok(run.status()));
}

#[test]
fn the_recorded_command_is_option_and_value_pairs_each_option_once() {
    let read = |argv: &str| sweep_options(&value(argv)).map_err(|verdict| told(&verdict).1);
    let (options, sets) =
        read(r#"["/c", "sweep", "--for", "10", "--set", "a=1", "--set", "b_2=0"]"#)
            .expect("a command line");
    assert_eq!(options.get("--for"), Some(&Text::from("10")));
    assert_eq!(sets, object(r#"{"a": 1, "b_2": 0}"#));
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
fn the_run_swept_what_the_row_sets() {
    let sweep = |words: &str| format!(r#"{{"commands": {{"sweep": ["/c", "sweep", {words}]}}}}"#);
    let base = r#""--root", "/roots/r", "--archive", "/a", "--campaign", "r-one", "--profiles", "alpha", "--workers", "2", "--batch", "5", "--for", "10", "--set", "restarts=3""#;
    let fields = [
        (r#"{"workers": 3}"#.to_owned(), "workers"),
        (
            sweep(&base.replace(r#""--workers", "2""#, r#""--workers", "3""#)),
            "workers",
        ),
        (r#"{"batch_s": 5.0}"#.to_owned(), "batch_s"),
        (sweep(&base.replace(r#""--for", "10", "#, "")), "for_s"),
        (r#"{"deadline_s": 901}"#.to_owned(), "deadline_s"),
        (sweep(&base.replace("restarts=3", "restarts=4")), "counts"),
        (
            sweep(&base.replace(r#", "--set", "restarts=3""#, "")),
            "counts",
        ),
        (
            sweep(&base.replace(r#""alpha""#, r#""alpha,beta""#)),
            "profiles",
        ),
        (sweep(&base.replace(r#""r-one""#, r#""r-two""#)), "campaign"),
        (r#"{"root": ""}"#.to_owned(), "root"),
        (sweep(&base.replace(r#""/a""#, r#""/b""#)), "archive"),
        (r#"{"workers": 3, "archive": 7}"#.to_owned(), "workers"),
    ];
    for (changes, field) in fields {
        let sentence = format!(
            "run.json or the sweep's command line records a {field} the scenario row does not set"
        );
        assert_eq!(refused_record(&changes), sentence, "{changes}");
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
}

#[test]
fn the_root_holds_the_archive_s_build_and_the_run_restored_its_host() {
    let build = "a".repeat(64);
    let root = refused_record(r#"{"root_build": null}"#);
    assert_eq!(
        root,
        format!("the root names build None and the archive's build is {build}")
    );
    let rule = ", and a valid run left no process in a cgroup under its cgroup root and verified its \
                archive after its last run";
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
    ];
    for (changes, words) in elapsed {
        let sentence =
            format!("run.json marks the run complete and the sweep's status records {words}");
        assert_eq!(refused_record(changes), sentence, "{changes}");
    }
    let planted = Planted {
        record: r#"{"sweep_elapsed_s": 10}"#,
        status: "{}",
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
        r#"{"profiles": {"alpha": {"suspect_keys": {"k": 18446744073709551616}}}}"#,
    ] {
        assert_eq!(refused_status(changes), rule, "{changes}");
    }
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
        entry_counts(&Text::from("alpha"), &object(entry)).map_err(|verdict| told(&verdict).1)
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
    let ended =
        |entry: &str| uncredited(&Text::from("alpha"), &object(entry)).map_err(|v| told(&v).1);
    assert_eq!(
        ended(r#"{"uncredited": {"a": 18446744073709551615, "b": 2}}"#),
        Ok(u128::from(u64::MAX) + 2)
    );
    assert_eq!(
        ended("{}"),
        Err("profile alpha records uncredited as None".to_owned())
    );
    let bucket = "profile alpha's uncredited records a as 1.5, which is no count";
    assert_eq!(
        ended(r#"{"uncredited": {"a": 1.5}}"#),
        Err(bucket.to_owned())
    );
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
        record: "{}",
        status: &with(agreed),
        ..Planted::default()
    };
    assert!(judged(&planted).is_ok());
    let split =
        r#"{"profiles": 1, "runs": 3, "caught": 2, "missed": 1, "no_effect": 3, "other": 0}"#;
    let planted = Planted {
        record: "{}",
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
            record: "{}",
            status: "{}",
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
    let recorded = refused_record(r#"{"runs": {"alpha": {"next": 7}}}"#);
    assert_eq!(recorded, differs("next run"));
    let room = refused_status(r#"{"profiles": {"alpha": {"runs": 9, "pass": 9}}}"#);
    assert_eq!(room, differs("room for its runs"));
    let cursor = refused_status(r#"{"profiles": {"alpha": {"next": null}}}"#);
    assert_eq!(
        cursor,
        "profile alpha records next as None, which is no count"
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
            record: "{}",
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
        record: "{}",
        status,
        suspects: Some(line),
        ..Planted::default()
    };
    assert_eq!(judged(&planted), Err(format!("{head}alpha: other")));
}

#[test]
fn the_findings_are_read_last() {
    let planted = Planted {
        record: "{}",
        status: "{}",
        findings: Some("[]"),
        ..Planted::default()
    };
    assert_eq!(
        judged(&planted),
        Err("findings.json is not a JSON object".to_owned())
    );
    let both = Planted {
        record: "{}",
        status: "{}",
        suspects: Some("7\n".to_owned()),
        findings: Some("[]"),
        ..Planted::default()
    };
    let sentence = "suspects.jsonl holds a line without its key, profile, class, run or seed: 7";
    assert_eq!(judged(&both), Err(sentence.to_owned()));
}
