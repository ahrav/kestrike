use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::LazyLock;

use super::{PHASES, RESERVATION, calibrate};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::Control;
use crate::measurement_frame::evidence_problem;
use crate::measurement_frame::test_support::{Opens, counts, items, members};
use crate::paths::tests::Scratch;
use crate::plants::files::strerror;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_bound.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn rows(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        other => panic!("the recorded document holds rows of {name}, not {other:?}"),
    }
}

fn string(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn hex(x: &Value) -> Value {
    match x {
        Value::Float(x) => Value::String(Text::from(format!("{:016x}", x.to_bits()))),
        other => panic!("a double, not {other:?}"),
    }
}

fn evidence() -> Scratch {
    let scratch = Scratch::new("calibration-evidence");
    let shown = scratch
        .0
        .to_str()
        .expect("the recorded reasons quote <dir> plainly, so TMPDIR names a path of UTF-8 bytes");
    assert_eq!(
        Text::from(shown).repr(),
        format!("'{shown}'"),
        "the recorded reasons quote <dir> plainly, so TMPDIR names no quote or backslash"
    );
    for (name, body) in members(RECORDED.get("evidence").expect("the evidence is recorded")).iter()
    {
        let path = scratch.0.join(name.to_str().expect("a name of UTF-8"));
        fs::File::create_new(&path)
            .and_then(|mut file| file.write_all(string(body).to_string().as_bytes()))
            .expect("the evidence file is written");
    }
    scratch
}

fn placed(value: &Value, place: &Path) -> Value {
    let shown = Text::from_os(place.as_os_str());
    match value {
        Value::String(text) => Value::String(text.replace(&Text::from("<dir>"), &shown)),
        Value::Array(items) => Value::Array(items.iter().map(|item| placed(item, place)).collect()),
        Value::Object(object) => {
            let mut out = Object::new();
            for (key, member) in object.iter() {
                out.insert(key.clone(), placed(member, place));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn cut(value: Value, place: &Path) -> Value {
    let shown = Text::from_os(place.as_os_str());
    match value {
        Value::String(text) => {
            let text = text.replace(&shown, &Text::from("<dir>")).to_string();
            Value::String(Text::from(unread(&text)))
        }
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|item| cut(item, place)).collect())
        }
        Value::Object(object) => {
            let mut out = Object::new();
            for (key, member) in object.iter() {
                out.insert(key.clone(), cut(member.clone(), place));
            }
            Value::Object(out)
        }
        other => other,
    }
}

fn unread(sentence: &str) -> &str {
    let reason = "is unreadable: ";
    sentence
        .find(reason)
        .map_or(sentence, |at| &sentence[..at + reason.len()])
}

fn texts_of(value: &Value) -> BTreeSet<Text> {
    items(value)
        .iter()
        .map(|item| string(item).clone())
        .collect()
}

/// `section` in the recorded form: each term's drift and range as the bits of their doubles.
fn recorded_form(section: &Object, place: &Path) -> Value {
    let Some(Value::Object(terms)) = section.get("terms") else {
        panic!("a section holds its terms, not {section:?}");
    };
    let mut written = Object::new();
    for (name, term) in terms.iter() {
        let term = members(term);
        let mut out = Object::new();
        for (key, member) in term.iter() {
            let member = match key.to_str() {
                Some("drift") => hex(member),
                Some("range") => Value::Array(items(member).iter().map(hex).collect()),
                _ => member.clone(),
            };
            out.insert(key.clone(), member);
        }
        written.insert(name.clone(), Value::Object(out));
    }
    let mut out = Object::new();
    out.insert("terms", Value::Object(written));
    out.insert(
        "reasons",
        cut(
            section
                .get("reasons")
                .expect("a section holds its reasons")
                .clone(),
            place,
        ),
    );
    Value::Object(out)
}

fn control(found: (Option<&'static str>, Vec<Text>), place: &Path) -> Value {
    let (observed, reasons) = found;
    Value::Array(vec![
        observed.map_or(Value::Null, |word| Value::String(Text::from(word))),
        cut(
            Value::Array(reasons.into_iter().map(Value::String).collect()),
            place,
        ),
    ])
}

fn raises(expected: &Value) -> bool {
    matches!(expected, Value::Object(members) if members.get("raises").is_some())
}

#[test]
fn each_recorded_calibration_gives_the_recorded_section_and_drift_control() {
    let scratch = evidence();
    let (mut results, mut faults) = (0, 0);
    for row in rows("calibrate") {
        let placed_row = placed(row, &scratch.0);
        let [
            _,
            calibration,
            terms,
            band,
            reservation,
            scored,
            hosts,
            block_hosts,
            _,
        ] = items(&placed_row)
        else {
            panic!("a calibration's arguments and its result, not {row:?}");
        };
        let expected = items(row).last().expect("a row ends with its result");
        let found = calibrate(
            Some(calibration),
            terms,
            band,
            reservation,
            &texts_of(scored),
            members(hosts),
            &texts_of(block_hosts),
        );
        if matches!(calibration, Value::Null) {
            let absent = calibrate(
                None,
                terms,
                band,
                reservation,
                &texts_of(scored),
                members(hosts),
                &texts_of(block_hosts),
            );
            assert_eq!(
                absent.as_ref().ok(),
                found.as_ref().ok(),
                "None and null give one result: {row:?}"
            );
        }
        if raises(expected) {
            let fault = found.expect_err("the script raises, so the library faults");
            assert_eq!(fault.kind(), Kind::Fault, "{row:?}");
            faults += 1;
            continue;
        }
        let (section, drift) = found.expect("a calibration of the shape");
        let keys: Vec<String> = section.iter().map(|(key, _)| key.to_string()).collect();
        assert_eq!(keys, ["terms", "reasons"], "{row:?}");
        if items(row)[0] == Value::String(Text::from("an end evidence of no file")) {
            let enoent = strerror(&io::Error::from_raw_os_error(libc::ENOENT));
            let whole = Text::from(format!(
                "calibration end evidence '{}/absent' is unreadable: {enoent}",
                scratch.0.display()
            ));
            assert_eq!(
                section.get("reasons"),
                Some(&Value::Array(vec![Value::String(whole.clone())])),
                "{row:?}"
            );
            assert_eq!(drift.1, [whole], "{row:?}");
        }
        let expected = members(expected);
        assert_eq!(
            json::dump(&recorded_form(&section, &scratch.0)),
            json::dump(&cut(
                expected.get("section").expect("a recorded section").clone(),
                &scratch.0
            )),
            "{row:?}"
        );
        assert_eq!(
            control(drift, &scratch.0),
            cut(
                expected.get("control").expect("a recorded control").clone(),
                &scratch.0
            ),
            "{row:?}"
        );
        results += 1;
    }
    assert!(
        results > 0 && faults > 0,
        "the rows hold results and faults"
    );
}

fn outcomes() -> Vec<(Value, Vec<String>)> {
    rows("calibrate")
        .iter()
        .filter_map(|row| {
            let Value::Object(found) = items(row).last()? else {
                return None;
            };
            let [observed, reasons] = items(found.get("control")?) else {
                return None;
            };
            let reasons = items(reasons)
                .iter()
                .map(|r| string(r).to_string())
                .collect();
            Some((observed.clone(), reasons))
        })
        .collect()
}

#[test]
fn each_reason_and_outcome_of_the_drift_control_fires_alone_in_a_recorded_row() {
    let outcomes = outcomes();
    for start in [
        "the campaign holds no calibration",
        "calibration start evidence '<dir>/start' is not the file its SHA-256 names",
        "calibration end evidence '<dir>' is not a regular file",
        "calibration start evidence names no path and SHA-256",
        "the calibration's start evidence is a scored position's",
        "the calibration's end evidence is a scored position's",
        "the calibration's start and end ran on different hosts",
        "the calibration's start and end name one evidence file",
        "the calibration's start and end measured different volumes",
        "the campaign holds no usable block",
        "the calibration host h1 ran no usable block",
        "calibration term host_iops lacks a positive start or end value",
        "calibration term worker_cpu's start uncertainty reaches zero",
        "calibration term worker_cpu's drift is no finite number",
        "the statistics version declares no drift band",
        "the uncertainty of calibration terms ['worker_cpu'] spans the drift band",
        "calibration end evidence '<dir>/absent' is unreadable: ",
    ] {
        assert!(
            outcomes
                .iter()
                .any(|(observed, reasons)| *observed == Value::Null
                    && reasons.len() == 1
                    && reasons[0].starts_with(start)),
            "no row holds a reason starting {start:?} alone"
        );
    }
    for (host, rest) in [
        ("h3", "is no admitted host"),
        (
            "hu",
            "has an untrusted clock, so its rates are not measured",
        ),
    ] {
        let pair = PHASES.map(|name| format!("the calibration's {name} host {host} {rest}"));
        assert!(
            outcomes
                .iter()
                .any(|(observed, reasons)| *observed == Value::Null && reasons[..] == pair[..]),
            "no row holds {pair:?} alone"
        );
    }
    let reserved = rows("calibrate").iter().any(|row| {
        let Some(Value::Object(found)) = items(row).last() else {
            return false;
        };
        let section = members(found.get("section").expect("a recorded section"));
        let reasons = items(section.get("reasons").expect("the section's reasons"));
        matches!(reasons, [Value::String(only)] if *only == RESERVATION)
            && items(found.get("control").expect("a recorded control"))[0]
                == Value::String(Text::from("stable"))
    });
    assert!(
        reserved,
        "no row holds the reservation's reason alone beside a stable control"
    );
    for word in ["drifted", "stable"] {
        let observed = Value::String(Text::from(word));
        assert!(
            outcomes.iter().any(|(found, _)| *found == observed),
            "no row reads {word}"
        );
    }
}

#[test]
fn a_fault_of_the_evidence_read_leaves_the_calibration_with_it() {
    let scratch = evidence();
    let row = rows("calibrate")
        .iter()
        .find(|row| matches!(items(row).first(), Some(Value::String(name)) if *name == "taken"))
        .expect("the taken row");
    let placed_row = placed(row, &scratch.0);
    let [
        _,
        calibration,
        terms,
        band,
        reservation,
        scored,
        hosts,
        block_hosts,
        _,
    ] = items(&placed_row)
    else {
        panic!("a calibration's arguments and its result, not {row:?}");
    };
    let run = |path: &str| {
        let mut calibration = calibration.clone();
        let Value::Object(phases) = &mut calibration else {
            panic!("a calibration object");
        };
        let Some(Value::Object(start)) = phases.get_mut("start") else {
            panic!("a start phase");
        };
        let Some(Value::Object(evidence)) = start.get_mut("evidence") else {
            panic!("a start evidence");
        };
        evidence.insert("path", Value::String(Text::from(path)));
        calibrate(
            Some(&calibration),
            terms,
            band,
            reservation,
            &texts_of(scored),
            members(hosts),
            &texts_of(block_hosts),
        )
    };
    let fault = run("/proc/self/mem").expect_err("the read faults");
    let mut reference = Object::new();
    reference.insert("path", Value::String(Text::from("/proc/self/mem")));
    reference.insert("sha256", Value::String(Text::from("0".repeat(64))));
    let called = evidence_problem(
        &Value::Object(reference),
        &Text::from("calibration start evidence"),
    )
    .expect_err("the read faults");
    assert_eq!(
        (fault.kind(), fault.sentence()),
        (Kind::Fault, called.sentence())
    );
    let end = scratch.0.join("end");
    let end = end.to_str().expect("a path of UTF-8");
    let mut opens = Opens::own(&scratch.0);
    run("/proc/self/mem").expect_err("the read faults");
    assert_eq!(opens.counted(), counts(&[]));
    let (_, (observed, reasons)) = run(end).expect("a problem");
    assert_eq!(opens.counted(), counts(&[("end", 2)]));
    assert_eq!(observed, None);
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0]
            .to_string()
            .ends_with("is not the file its SHA-256 names"),
        "{reasons:?}"
    );
}

fn calibrated(name: &str, place: &Path) -> Result<(Object, Control), Refusal> {
    let row = rows("calibrate")
        .iter()
        .find(|row| items(row)[0] == Value::String(Text::from(name)))
        .unwrap_or_else(|| panic!("the row {name}"));
    let placed_row = placed(row, place);
    let [
        _,
        calibration,
        terms,
        band,
        reservation,
        scored,
        hosts,
        block_hosts,
        _,
    ] = items(&placed_row)
    else {
        panic!("a calibration's arguments and its result, not {row:?}");
    };
    calibrate(
        Some(calibration),
        terms,
        band,
        reservation,
        &texts_of(scored),
        members(hosts),
        &texts_of(block_hosts),
    )
}

#[test]
fn calibrate_opens_each_phase_evidence_once_the_start_ahead_of_the_end() {
    let scratch = evidence();
    let mut opens = Opens::own(&scratch.0);
    calibrated("taken", &scratch.0).expect("a calibration of the shape");
    assert_eq!(opens.opened(), ["start", "end"]);
    calibrated("one evidence file", &scratch.0).expect("a calibration of the shape");
    assert_eq!(opens.opened(), ["start", "start"]);
}
