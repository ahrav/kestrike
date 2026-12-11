#![cfg(target_os = "linux")]

use std::path::Path;

use super::super::sweep_support::{scenario, sweep, sweep_of};
use super::{
    FLAGS, MISSED, NO_EFFECT, alarm, alarmed, controls, flags, missed_shown, ranges, totals,
};
use crate::chaos_judges::core::INVALID;
use crate::chaos_judges::core::evidence_support::{merged, object, told};
use crate::json::{Object, Text};

fn supervisor(file: &str) -> String {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../campaign-supervisor/src/campaign")
        .join(file);
    std::fs::read_to_string(&source).unwrap_or_else(|error| panic!("{}: {error}", source.display()))
}

/// The quoted strings of the first array that stands behind `head` in `source`.
fn listed(source: &str, head: &str) -> Vec<String> {
    let at = source
        .find(head)
        .unwrap_or_else(|| panic!("the source declares no {head}"));
    let rest = &source[at + head.len()..];
    let open = rest.find('[').expect("an array opens");
    let close = rest[open..].find(']').expect("the array closes") + open;
    let mut quoted = rest[open + 1..close]
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    quoted.sort();
    quoted
}

#[test]
fn the_suspect_classes_the_no_effect_ending_and_the_flags_are_the_supervisor_s() {
    let (seeds, plants) = (
        supervisor("seeds.rs"),
        supervisor("calibration/controls.rs"),
    );
    let sorted = |names: &[&str]| {
        let mut names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        names.sort();
        names
    };
    assert_eq!(listed(&seeds, "const MISSED: [&str; 2] ="), sorted(&MISSED));
    assert_eq!(
        listed(&seeds, "fn carries_verdict(status: &Value) -> bool {"),
        sorted(&FLAGS)
    );
    assert!(seeds.contains(r#"format!("unsuccessful: {rule}")"#));
    let head = r#"const NO_EFFECT: &str = ""#;
    let at = plants
        .find(head)
        .expect("the control table declares NO_EFFECT")
        + head.len();
    let ending = &plants[at..at + plants[at..].find('"').expect("the text closes")];
    assert_eq!(NO_EFFECT, format!("unsuccessful: {ending}"));
}

fn status_with(changes: &str) -> Object {
    let (_run, mut evidence) = sweep("{}", changes, "");
    evidence.status().expect("the status reads")
}

#[test]
fn the_flags_are_the_totals_keys_that_stand_whatever_their_values() {
    let status = object(r#"{"unreached": null, "alarm": false, "no_window": [], "other": 1}"#);
    assert_eq!(flags(&status).unwrap(), ["alarm", "no_window", "unreached"]);
    assert!(flags(&Object::new()).unwrap().is_empty());
}

#[test]
fn the_swept_profiles_are_the_scenario_s_controls_in_the_listing_and_the_status() {
    let judged = |record: &str, status: &str| {
        let (_run, mut evidence) = sweep(record, status, "");
        let status = evidence.status().expect("the status reads");
        controls(&scenario(), &evidence, &status).map_err(|verdict| told(&verdict))
    };
    assert_eq!(
        judged("{}", "{}"),
        Ok(vec!["order-1".to_owned(), "order-2".to_owned()])
    );
    let swept = judged(r#"{"profiles": ["order-1"]}"#, "{}");
    let sentence = "run.json records the swept profiles ['order-1'], and the scenario sweeps ['order-1', 'order-2']";
    assert_eq!(swept, Err((INVALID, sentence.to_owned())));
    let absent = judged("{}", r#"{"profiles": {"order-2": null}}"#);
    let sentence = "the status holds no entry for the scenario's control order-2";
    assert_eq!(absent, Err((INVALID, sentence.to_owned())));
    let class = judged(r#"{"listing": {"order-1": {"class": "cluster"}}}"#, "{}");
    let sentence = "run.json's listing does not list order-1 as a control: {'class': 'cluster', 'cluster': True, 'fails': None}";
    assert_eq!(class, Err((INVALID, sentence.to_owned())));
    let marker = judged("{}", r#"{"profiles": {"order-1": {"control": 1}}}"#);
    let sentence = "the status does not count order-1 as a control: control 1";
    assert_eq!(marker, Err((INVALID, sentence.to_owned())));
    let kinds = judged("{}", r#"{"profiles": {"order-1": {"history": true}}}"#);
    let sentence =
        "the status marks order-1's history True and the worker's listing gives it class 'control'";
    assert_eq!(kinds, Err((INVALID, sentence.to_owned())));
}

#[test]
fn every_other_profile_that_ran_is_a_history_the_totals_count() {
    let judged = |status: &str| {
        let (_run, mut evidence) = sweep("{}", status, "");
        let status = evidence.status().expect("the status reads");
        controls(&scenario(), &evidence, &status)
            .map(|_| ())
            .map_err(|verdict| told(&verdict))
    };
    let history = r#""hist": {"control": false, "history": true, "runs": 5, "next": 5}"#;
    let idle = r#""idle": {"control": false, "history": true, "runs": 0, "next": 0}"#;
    let counted = format!(
        r#"{{"profiles": {{{history}, {idle}}}, "histories": {{"profiles": 2, "ran": 1, "runs": 5}}}}"#
    );
    assert_eq!(judged(&counted), Ok(()));
    let tail = ", and its entries marked as histories hold 2, 1 and 5";
    for (totals, counts) in [
        (
            r#"{"profiles": 1, "ran": 1, "runs": 5}"#,
            "1 profiles, 1 with runs and 5 runs",
        ),
        (
            r#"{"profiles": 2, "ran": 2, "runs": 5}"#,
            "2 profiles, 2 with runs and 5 runs",
        ),
        (
            r#"{"profiles": 2, "ran": 1, "runs": 4}"#,
            "2 profiles, 1 with runs and 4 runs",
        ),
    ] {
        let status = format!(r#"{{"profiles": {{{history}, {idle}}}, "histories": {totals}}}"#);
        assert_eq!(
            judged(&status),
            Err((
                INVALID,
                format!("scope: the status's histories count {counts}{tail}")
            )),
            "{totals}"
        );
    }
    let ran = r#"{"profiles": {"beta": {"control": false, "runs": 0, "next": 1}, "quiet": {"control": true, "runs": 0, "next": 0}}}"#;
    let sentence = "scope: the status shows the profiles ['beta', 'order-1', 'order-2'] ran, and run.json records ['order-1', 'order-2']";
    assert_eq!(judged(ran), Err((INVALID, sentence.to_owned())));
    for entry in [
        r#"{"control": false, "history": 1, "runs": 1, "next": 1}"#,
        r#"{"history": true, "runs": 1, "next": 1}"#,
    ] {
        let status = format!(
            r#"{{"profiles": {{"beta": {entry}}}, "histories": {{"profiles": 1, "ran": 1, "runs": 1}}}}"#
        );
        assert_eq!(
            judged(&status),
            Err((INVALID, sentence.to_owned())),
            "{entry}"
        );
    }
    let runs_alone = r#"{"profiles": {"beta": {"control": false, "runs": 1, "next": 0}}}"#;
    assert_eq!(judged(runs_alone), Err((INVALID, sentence.to_owned())));
    let unmarked =
        r#"{"profiles": {"hist": {"control": true, "history": true, "runs": 1, "next": 1}}}"#;
    let (code, detail) = judged(unmarked).expect_err("a control is no history");
    assert_eq!(code, INVALID);
    assert!(
        detail.starts_with("scope: the status shows the profiles ['hist', "),
        "{detail}"
    );
    let none = judged(r#"{"histories": null}"#);
    let sentence = "the status's histories records profiles as None, which is no count";
    assert_eq!(none, Err((INVALID, sentence.to_owned())));
    let (most, past) = (u64::MAX, "18446744073709551616");
    let wide = |reported: &str| {
        format!(
            r#"{{"profiles": {{"hist": {{"control": false, "history": true, "runs": {most}, "next": {most}}},
                "more": {{"control": false, "history": true, "runs": {past}, "next": {past}}}}},
                "histories": {{"profiles": 2, "ran": 2, "runs": {reported}}}}}"#
        )
    };
    assert_eq!(judged(&wide(&most.to_string())), Ok(()));
    let sentence = format!(
        "scope: the status's histories count 2 profiles, 2 with runs and {past} runs, and its entries \
         marked as histories hold 2, 2 and {most}"
    );
    assert_eq!(judged(&wide(past)), Err((INVALID, sentence)));
}

#[test]
fn the_run_ranges_the_runs_and_the_history_agree_with_the_run_record() {
    let judged = |record: &str, status: &str| {
        let (_run, mut evidence) = sweep(record, status, "");
        let status = evidence.status().expect("the status reads");
        ranges(&mut evidence, &status).map_err(|verdict| told(&verdict))
    };
    let refused = |sentence: &str| Err((INVALID, sentence.to_owned()));
    assert_eq!(judged("{}", "{}"), Ok(()));
    let weighted = r#""profiles": ["order-1", "order-2", "order-1"]"#;
    assert_eq!(judged(&format!("{{{weighted}}}"), "{}"), Ok(()));
    let sentence = format!(
        "scope: the evidence shows root build 'b' and run.json records '{}'",
        "a".repeat(64)
    );
    assert_eq!(judged(r#"{"root_build": "b"}"#, "{}"), refused(&sentence));
    let repeated = format!(r#"{{"root_build": "b", {weighted}}}"#);
    assert_eq!(judged(&repeated, "{}"), refused(&sentence));
    let ordered = r#"{"profiles": ["order-2", "order-1", "order-2"],
        "runs": {"order-1": {"next": 9}, "order-2": {"next": 7}}}"#;
    let sentence = "scope: the evidence shows run range of order-2 {'first': 0, 'next': 8} and run.json records {'first': 0, 'next': 7}";
    assert_eq!(judged(ordered, "{}"), refused(sentence));
    let range = judged(r#"{"runs": {"order-1": {"first": 0, "next": 9}}}"#, "{}");
    let sentence = "scope: the evidence shows run range of order-1 {'first': 0, 'next': 10} and run.json records {'first': 0, 'next': 9}";
    assert_eq!(range, refused(sentence));
    let form = judged(r#"{"runs": {"order-1": {"more": 1}}}"#, "{}");
    let sentence = "scope: run.json's run range of order-1 is {'first': 0, 'next': 10, 'more': 1}, which is no pair of run numbers first and next";
    assert_eq!(form, refused(sentence));
    let later = judged(
        r#"{"root_build": "b", "runs": {"order-2": {"more": 1}}}"#,
        "{}",
    );
    let sentence = "scope: run.json's run range of order-2 is {'first': 0, 'next': 8, 'more': 1}, which is no pair of run numbers first and next";
    assert_eq!(later, refused(sentence));
    let end = judged(r#"{"runs": {"order-1": {"next": "x"}}}"#, "{}");
    let sentence = "scope: run.json's run range of order-1 records next as 'x', which is no count";
    assert_eq!(end, refused(sentence));
    let length = judged("{}", r#"{"profiles": {"order-2": {"runs": 7}}}"#);
    let sentence = "scope: the status counts 7 runs of order-2, and its run range holds 8";
    assert_eq!(length, refused(sentence));
    let (cursor, other) = ("18446744073709551617", "18446744073709551618");
    let wide = |record: &str, history: &str| {
        let record = format!(r#"{{"runs": {{"order-1": {{"next": {record}}}}}}}"#);
        let status =
            format!(r#"{{"profiles": {{"order-1": {{"runs": {cursor}, "next": {cursor}}}}}}}"#);
        let line = format!(r#"{{"runs": {{"next": {history}}}}}"#);
        let files = [record.as_str(), status.as_str(), ""];
        let (_run, mut evidence) = sweep_of(&scenario(), files, [10, 8], ("order-1", &line));
        let status = evidence.status().expect("the status reads");
        ranges(&mut evidence, &status).map_err(|verdict| told(&verdict))
    };
    assert_eq!(wide(cursor, cursor), Ok(()));
    let sentence = format!(
        "scope: the evidence shows run range of order-1 {{'first': 0, 'next': {cursor}}} and run.json \
         records {{'first': 0, 'next': {other}}}"
    );
    assert_eq!(wide(other, cursor), refused(&sentence));
    let sentence = format!(
        "scope: the evidence shows history line's run range of order-1 {{'first': 0, 'next': {other}}} \
         and run.json records {{'first': 0, 'next': {cursor}}}"
    );
    assert_eq!(wide(cursor, other), refused(&sentence));
}

#[test]
fn each_field_of_a_history_line_agrees_with_the_run_record() {
    let judged_on = |record: &str, next: [u64; 2], history: (&str, &str)| {
        let (_run, mut evidence) = sweep_of(&scenario(), [record, "{}", ""], next, history);
        let status = evidence.status().expect("the status reads");
        ranges(&mut evidence, &status).map_err(|verdict| told(&verdict))
    };
    let judged = |next: [u64; 2], history: (&str, &str)| judged_on("{}", next, history);
    let refused = |sentence: &str| Err((INVALID, sentence.to_owned()));
    let sound = [10, 8];
    assert_eq!(judged(sound, ("", "{}")), Ok(()));
    let first = format!(
        "scope: the evidence shows root build 'b' and run.json records '{}'",
        "a".repeat(64)
    );
    let both = judged_on(
        r#"{"root_build": "b"}"#,
        sound,
        ("order-1", r#"{"build": "c"}"#),
    );
    assert_eq!(both, refused(&first));
    let sentence = "scope: the evidence shows history line's run range of order-2 {'first': 0, 'next': 7} and run.json records {'first': 0, 'next': 8}";
    assert_eq!(judged([10, 7], ("", "{}")), refused(sentence));
    let build = format!(
        "scope: the evidence shows history line's build of order-1 'b' and run.json records '{}'",
        "a".repeat(64)
    );
    let campaign = "scope: the evidence shows history line's campaign of order-2 'r-two' and run.json records 'r-one'";
    let counts = "scope: the evidence shows history line's counts of order-1 {'restarts': 4} and run.json records {'restarts': 3}";
    let form = "scope: history line's run range of order-1 is 7, which is no pair of run numbers first and next";
    for (history, sentence) in [
        (("order-1", r#"{"build": "b"}"#), build.as_str()),
        (("order-2", r#"{"campaign": "r-two"}"#), campaign),
        (("order-1", r#"{"counts": {"restarts": 4}}"#), counts),
        (("order-1", r#"{"runs": 7}"#), form),
    ] {
        assert_eq!(judged(sound, history), refused(sentence), "{history:?}");
    }
}

#[test]
fn the_control_totals_equal_the_sums_over_the_control_entries_by_ending() {
    let judged = |changes: &str| totals(&status_with(changes)).map_err(|verdict| told(&verdict));
    assert_eq!(judged("{}"), Ok(()));
    let others = r#"{"profiles": {"bare": {"control": false}, "hist": {"control": false, "history": true,
        "missed": 2, "uncredited": {"unsuccessful: the control's plant took no effect": 3, "limit: wall": 4}}}}"#;
    assert_eq!(judged(others), Ok(()));
    let missed = r#"{"profiles": {"order-1": {"missed": 2}}, "controls": {"missed": 2}}"#;
    assert_eq!(judged(missed), Ok(()));
    let tail = ", and its entries marked as controls hold 0 missed, 12 with no effect and 1 under other endings";
    for (totals, counts) in [
        (r#"{"missed": 1}"#, "1 missed, 12 with no effect and 1"),
        (
            r#"{"no_effect": 13, "other": 0}"#,
            "0 missed, 13 with no effect and 0",
        ),
        (r#"{"other": 2}"#, "0 missed, 12 with no effect and 2"),
    ] {
        let sentence = format!("the status's controls count {counts} under other endings{tail}");
        assert_eq!(
            judged(&format!(r#"{{"controls": {totals}}}"#)),
            Err((INVALID, sentence)),
            "{totals}"
        );
    }
    let none = judged(r#"{"profiles": {"order-1": {"uncredited": null}}}"#);
    let sentence = "order-1 records no uncredited map";
    assert_eq!(none, Err((INVALID, sentence.to_owned())));
    let (most, past) = (u64::MAX, "18446744073709551616");
    let capped = |reported: &str, other: &str| {
        format!(
            r#"{{"profiles": {{"order-1": {{"missed": {past}, "uncredited": {{"{NO_EFFECT}": {most}}}}}}},
                "controls": {{"missed": {reported}, "no_effect": {most}, "other": {other}}}}}"#
        )
    };
    assert_eq!(judged(&capped(&most.to_string(), "1")), Ok(()));
    let sentence = format!(
        "the status's controls count {past} missed, {most} with no effect and 1 under other endings, \
         and its entries marked as controls hold {most} missed, {most} with no effect and 1 under \
         other endings"
    );
    assert_eq!(judged(&capped(past, "1")), Err((INVALID, sentence)));
    let behind = capped(&most.to_string(), "true");
    let sentence = "the status's controls records other as True, which is no count";
    assert_eq!(judged(&behind), Err((INVALID, sentence.to_owned())));
}

#[test]
fn the_alarm_names_the_missed_runs_of_every_profile_and_stands_only_with_them() {
    let quiet = status_with("{}");
    assert_eq!(alarm(&quiet).map_err(|v| told(&v)), Ok(None));
    assert_eq!(alarmed(&quiet).map_err(|v| told(&v)), Ok(()));
    let nulled = merged(&quiet, &object(r#"{"alarm": 0}"#));
    let sentence =
        "the status's profiles call for the alarm None, and its totals carry the alarm 0";
    assert_eq!(
        alarmed(&nulled).map_err(|v| told(&v)),
        Err((INVALID, sentence.to_owned()))
    );
    let missing = r#"{"profiles": {"order-1": {"missed": 2}, "hist": {"control": false, "history": true, "missed": 1}}}"#;
    let missed = status_with(missing);
    let expected = Text::from("3 control runs were missed");
    assert_eq!(alarm(&missed).map_err(|v| told(&v)), Ok(Some(expected)));
    let sentence = "the status's profiles call for the alarm '3 control runs were missed', and its totals carry \
                    the alarm None";
    assert_eq!(
        alarmed(&missed).map_err(|v| told(&v)),
        Err((INVALID, sentence.to_owned()))
    );
    let carried = merged(
        &missed,
        &object(r#"{"alarm": "3 control runs were missed"}"#),
    );
    assert_eq!(alarmed(&carried).map_err(|v| told(&v)), Ok(()));
    let other = merged(
        &missed,
        &object(r#"{"alarm": "2 control runs were missed"}"#),
    );
    let sentence = "the status's profiles call for the alarm '3 control runs were missed', and its totals carry \
                    the alarm '2 control runs were missed'";
    assert_eq!(
        alarmed(&other).map_err(|v| told(&v)),
        Err((INVALID, sentence.to_owned()))
    );
    let most = u64::MAX;
    for first in [most.to_string(), "18446744073709551616".to_owned()] {
        let over = format!(
            r#"{{"profiles": {{"order-1": {{"missed": {first}}},
                "hist": {{"control": false, "history": true, "missed": 1}}}}}}"#
        );
        let expected = Text::from(format!("{most} control runs were missed"));
        let named = alarm(&status_with(&over)).map_err(|v| told(&v));
        assert_eq!(named, Ok(Some(expected)), "{first}");
    }
}

#[test]
fn a_control_that_missed_runs_counts_a_suspect_of_a_missed_class() {
    let shown = |keys: &str| {
        let status = object(&format!(
            r#"{{"profiles": {{"order-1": {{"suspect_keys": {keys}}}}}}}"#
        ));
        missed_shown(&status, "order-1").map_err(|verdict| told(&verdict))
    };
    let refused = |sentence: String| Err((INVALID, sentence));
    assert_eq!(shown(r#"{"control passed: x": 1}"#), Ok(()));
    assert_eq!(
        shown(r#"{"violation: y": 2, "control met no check": 1}"#),
        Ok(())
    );
    let head = "order-1 counts missed runs, and its suspect_keys count no suspect of the classes control \
                passed, control met no check: ";
    assert_eq!(
        shown(r#"{"z": 1, "violation: y": 2, "a": 1}"#),
        refused(format!("{head}['a', 'violation: y']"))
    );
    assert_eq!(
        shown(r#"{"control passed: x": 0}"#),
        refused(format!("{head}['control passed: x']"))
    );
    assert_eq!(shown("null"), refused(format!("{head}[]")));
    let long = format!(r#"{{"{}": 1}}"#, "k".repeat(500));
    let (code, detail) = shown(&long).expect_err("refused");
    assert_eq!((code, detail.chars().count()), (INVALID, 400));
}

/// `cut_inside` returns up to `most` characters from `head` followed by `times` copies of `escape`,
/// modeling a recorded detail that the script cut inside a quoted value.
fn cut_inside(head: &str, escape: &str, times: usize, most: usize) -> String {
    format!("{head}{}", escape.repeat(times))
        .chars()
        .take(most)
        .collect()
}

/// `records.py` under Python 3.9.25 gave each detail for the planted value. Python 3.9.25 escapes
/// U+0378 (unassigned), U+1FAD7 (assigned in Unicode 14.0), and U+FFFF (a noncharacter). Each
/// character limit applies after escaping, so a detail can end partway through an escape.
#[test]
fn a_quoted_value_writes_a_code_point_unicode_13_leaves_unassigned_as_python_3_9_escapes_it() {
    fn refused<T>(sentence: &str) -> Result<T, (crate::chaos_judges::core::Code, String)> {
        Err((INVALID, sentence.to_owned()))
    }
    let swept = |record: &str, status: &str| {
        let (_run, mut evidence) = sweep(record, status, "");
        let status = evidence.status().expect("the status reads");
        controls(&scenario(), &evidence, &status).map_err(|verdict| told(&verdict))
    };
    let line = swept(r#"{"listing": {"order-1": {"class": "\u0378"}}}"#, "{}");
    let sentence = "run.json's listing does not list order-1 as a control: {'class': '\\u0378', 'cluster': \
                    True, 'fails': None}";
    assert_eq!(line, refused(sentence));
    let long = format!(
        r#"{{"listing": {{"order-1": {{"class": "{}"}}}}}}"#,
        r"\u0378\ud83e\uded7".repeat(150)
    );
    let head = "run.json's listing does not list order-1 as a control: {'class': '";
    let sentence = cut_inside(head, r"\u0378\U0001fad7", 150, 300);
    assert!(sentence.ends_with(r"fad7\u0378\U00"));
    assert_eq!(swept(&long, "{}"), refused(&sentence));
    let marker = swept(
        "{}",
        r#"{"profiles": {"order-1": {"control": "\u0378\uffff"}}}"#,
    );
    let sentence = r"the status does not count order-1 as a control: control '\u0378\uffff'";
    assert_eq!(marker, refused(sentence));
    let long = format!(
        r#"{{"profiles": {{"order-1": {{"control": "{}"}}}}}}"#,
        r"\u0378".repeat(300)
    );
    let head = "the status does not count order-1 as a control: control '";
    let sentence = cut_inside(head, r"\u0378", 300, 300);
    assert!(sentence.ends_with(r"u0378\u0378\u0"));
    assert_eq!(swept("{}", &long), refused(&sentence));

    let ranged = |record: &str, history: (&str, &str)| {
        let (_run, mut evidence) = sweep_of(&scenario(), [record, "{}", ""], [10, 8], history);
        let status = evidence.status().expect("the status reads");
        ranges(&mut evidence, &status).map_err(|verdict| told(&verdict))
    };
    let whole = ("", "{}");
    let range = ranged(r#"{"runs": {"order-1": "\u0378x"}}"#, whole);
    let sentence = r"scope: run.json's run range of order-1 is '\u0378x', which is no pair of run numbers first and next";
    assert_eq!(range, refused(sentence));
    let long = format!(r#"{{"runs": {{"order-1": "{}"}}}}"#, r"\u0378".repeat(600));
    let head = "scope: run.json's run range of order-1 is '";
    let sentence = cut_inside(head, r"\u0378", 600, 600);
    assert!(sentence.ends_with(r"378\u0378\u037"));
    assert_eq!(ranged(&long, whole), refused(&sentence));
    let listed = ranged("{}", ("order-1", r#"{"runs": ["\ud83e\uded7"]}"#));
    let sentence = r"scope: history line's run range of order-1 is ['\U0001fad7'], which is no pair of run numbers first and next";
    assert_eq!(listed, refused(sentence));
    let build = ranged(r#"{"root_build": "b\u0378"}"#, whole);
    let sentence = format!(
        r"scope: the evidence shows root build 'b\u0378' and run.json records '{}'",
        "a".repeat(64)
    );
    assert_eq!(build, refused(&sentence));
    let long = format!(r#"{{"root_build": "{}"}}"#, r"\u0378".repeat(600));
    let head = "scope: the evidence shows root build '";
    let sentence = cut_inside(head, r"\u0378", 600, 600);
    assert!(sentence.ends_with(r"0378\u0378\u03"));
    assert_eq!(ranged(&long, whole), refused(&sentence));
    let campaign = ranged("{}", ("order-2", r#"{"campaign": "c\ud83e\uded7\uffff"}"#));
    let sentence = r"scope: the evidence shows history line's campaign of order-2 'c\U0001fad7\uffff' and run.json records 'r-one'";
    assert_eq!(campaign, refused(sentence));

    let quiet = status_with("{}");
    let carried = merged(&quiet, &object(r#"{"alarm": "\u0378 runs"}"#));
    let sentence = r"the status's profiles call for the alarm None, and its totals carry the alarm '\u0378 runs'";
    assert_eq!(alarmed(&carried).map_err(|v| told(&v)), refused(sentence));
    let long = format!(r#"{{"alarm": "{}"}}"#, r"\u0378".repeat(400));
    let head = "the status's profiles call for the alarm None, and its totals carry the alarm '";
    let sentence = cut_inside(head, r"\u0378", 400, 400);
    assert!(sentence.ends_with(r"u0378\u0378\u0"));
    let carried = merged(&quiet, &object(&long));
    assert_eq!(alarmed(&carried).map_err(|v| told(&v)), refused(&sentence));

    let keyed = |keys: &str| {
        let status = object(&format!(
            r#"{{"profiles": {{"order-1": {{"suspect_keys": {keys}}}}}}}"#
        ));
        missed_shown(&status, "order-1").map_err(|verdict| told(&verdict))
    };
    let head = "order-1 counts missed runs, and its suspect_keys count no suspect of the classes control \
                passed, control met no check: ";
    let keys = keyed(r#"{"b\u0378": 1, "a\ud83e\uded7": 2, "c": 1}"#);
    let sentence = format!(r"{head}['a\U0001fad7', 'b\u0378']");
    assert_eq!(keys, refused(&sentence));
    let long = format!(r#"{{"{}": 1}}"#, r"\u0378".repeat(400));
    let sentence = cut_inside(&format!("{head}['"), r"\u0378", 400, 400);
    assert!(sentence.ends_with(r"u0378\u0378\u0"));
    assert_eq!(keyed(&long), refused(&sentence));
}
