use std::fs;
use std::sync::LazyLock;

use super::{Bound, bound_samples};
use crate::hit_gate::run_support::{
    Arranged, EPISODE, LARGE, as_object, as_object_mut, as_text, assert_prefix, assert_refusal,
    assert_samples, at, at_mut, body, escaped_path, integer_value, own_plan, parsed, printed_as,
    printed_hits, recorded_records, strata, text, three_a_second, weights,
};
use crate::hit_gate::statistics::tests::granting;
use crate::hit_gate::test_support::{CELL, RATE, REQUESTS, SEED, document};
use crate::hit_gate::{Kind, Refusal, draw};
use crate::json::{self, Object, Value};

static RECORDED: LazyLock<Value> = LazyLock::new(|| parsed(include_str!("binding_recorded.json")));

fn recorded(name: &str) -> &'static Value {
    let key = format!("binding/{name}");
    at(at(&RECORDED, "cases"), &key)
}

type Edit<'a, T> = &'a dyn Fn(&mut T, &Arranged);
type Samples<'a> = &'a dyn Fn(&Arranged) -> String;
type QEdit<'a> = &'a dyn Fn(&mut Value);

struct Setup<'a> {
    q: QEdit<'a>,
    text: Samples<'a>,
    count: u64,
    observed: usize,
    section: Edit<'a, Object>,
    run: Edit<'a, Object>,
    late: QEdit<'a>,
}

fn standard(run: &Arranged) -> String {
    run.samples_text(200, text("none"), None, &[])
}

const SETUP: Setup<'static> = Setup {
    q: &|_| {},
    text: &standard,
    count: REQUESTS,
    observed: 1,
    section: &|_, _| {},
    run: &|_, _| {},
    late: &|_| {},
};

fn arranged(setup: &Setup<'_>) -> (Result<Bound, Refusal>, Arranged) {
    arranged_in(Arranged::new(), setup)
}

fn arranged_in(mut run: Arranged, setup: &Setup<'_>) -> (Result<Bound, Refusal>, Arranged) {
    (setup.q)(run.q_mut());
    let samples = (setup.text)(&run);
    let (mut section, mut written) = run.bind(&samples, setup.count, setup.observed);
    (setup.section)(&mut section, &run);
    (setup.run)(&mut written, &run);
    (setup.late)(run.q_mut());
    let result = bound_samples(&section, &written, as_object(run.q()), SEED);
    (result, run)
}

fn assert_bound(bound: &Bound, recorded: &Value, name: &str) {
    assert_eq!(
        Value::Object(bound.header().clone()),
        *at(recorded, "header"),
        "{name}"
    );
    assert_samples(bound.samples(), at(recorded, "samples"), name);
    assert_eq!(
        bound.digest().to_string(),
        as_text(at(recorded, "digest")),
        "{name}"
    );
    assert_eq!(bound.lines(), as_text(at(recorded, "lines")), "{name}");
    let header = at(recorded, "header");
    assert_eq!(
        (at(header, "slots"), at(header, "source")),
        (
            &integer_value(bound.slots()),
            &integer_value(bound.source())
        ),
        "{name}"
    );
}

fn check(name: &str, setup: &Setup<'_>) -> Result<Bound, Refusal> {
    checked(name, arranged(setup))
}

fn checked(
    name: &str,
    (result, run): (Result<Bound, Refusal>, Arranged),
) -> Result<Bound, Refusal> {
    let gate = recorded(name);
    match &result {
        Ok(bound) => assert_bound(bound, gate, name),
        Err(refusal) => assert_refusal(refusal, gate, run.dir(), name),
    }
    result
}

fn first_case(section: &mut Object) -> &mut Object {
    let Some(Value::Array(cases)) = section.get_mut("cases") else {
        panic!("the section holds its cases");
    };
    as_object_mut(&mut cases[0])
}

fn first_observed(section: &mut Object) -> &mut Object {
    let Some(Value::Array(observed)) = first_case(section).get_mut("observed") else {
        panic!("the case holds its observed lines");
    };
    as_object_mut(&mut observed[0])
}

fn replaced(text: &str, at: usize, line: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    lines[at] = line;
    format!("{}\n", lines.join("\n"))
}

fn manifest_weights() -> Vec<u64> {
    weights(at(&document(), "qualification"))
}

fn manifest_records() -> usize {
    let q = document();
    let Value::Array(records) = at(
        at(
            at(at(&q, "qualification"), "workloads"),
            crate::hit_gate::test_support::CELL.0,
        ),
        "records",
    ) else {
        panic!("the workload's records are a list");
    };
    assert!(records.len() >= 2, "the rows need two records or more");
    records.len()
}

fn other_weights() -> Value {
    let other = parsed("[0, 0, 1, 0]");
    let manifest = Value::Array(manifest_weights().into_iter().map(integer_value).collect());
    assert_ne!(
        other, manifest,
        "the row needs weights other than the manifest's"
    );
    other
}

fn spaced(rate: u64, n: u64) -> String {
    let weights = manifest_weights();
    (0..n)
        .map(|i| {
            let t = i * 1_000_000 / rate;
            let record = draw(SEED, i, &weights).expect("the manifest's weights draw");
            format!("[{t},{t},{t},{},{record},\"hit\",0]\n", t + 200)
        })
        .collect()
}

#[test]
fn the_judge_admits_the_cells_intended_times_at_a_rate_that_leaves_a_remainder() {
    let weights = manifest_weights();
    let exact = vec![0, 333_333, 666_666, 1_000_000, 1_333_333];
    let truncated: Vec<u64> = (0..5).map(|i| i * 333_333).collect();
    for (name, intended) in [("exact", &exact), ("truncated", &truncated)] {
        let rows: String = (0_u64..)
            .zip(intended.iter())
            .map(|(i, t)| {
                let record = draw(SEED, i, &weights).expect("the manifest's weights draw");
                format!("[{t},{t},{t},{},{record},\"hit\",0]\n", t + 200)
            })
            .collect();
        let header = [("rate", integer_value(3)), ("requests", integer_value(5))];
        let samples = |run: &Arranged| run.samples_text(200, text("none"), Some(&rows), &header);
        let setup = Setup {
            q: &three_a_second,
            text: &samples,
            count: 5,
            ..SETUP
        };
        let result = check(
            &format!(
                "the_judge_admits_the_cells_intended_times_at_a_rate_that_leaves_a_remainder/{name}"
            ),
            &setup,
        );
        match result {
            Ok(bound) => {
                let found: Vec<u64> = bound.samples().iter().map(|s| s.intended()).collect();
                assert_eq!(found, exact, "{name}");
            }
            Err(refusal) => assert!(
                refusal
                    .sentence()
                    .to_string()
                    .starts_with("sample 3's intended send is off the fixed-interval"),
                "{name}: {refusal}"
            ),
        }
    }
}

#[test]
fn samples_of_another_plan_are_refused_by_the_rule_that_names_it() {
    let other_weights = parsed("[0, 0, 1, 0]");
    let manifest = Value::Array(manifest_weights().into_iter().map(integer_value).collect());
    assert_ne!(
        other_weights, manifest,
        "the row needs weights other than the manifest's"
    );
    let rows: [(&str, Samples<'_>, u64, &str); 11] = [
        (
            "another rate",
            &|run| {
                run.samples_text(
                    200,
                    text("none"),
                    Some(&spaced(1000, REQUESTS)),
                    &[("rate", integer_value(1000))],
                )
            },
            REQUESTS,
            "another rate, request count or seed",
        ),
        (
            "another seed",
            &|run| {
                run.samples_text(
                    200,
                    text("none"),
                    None,
                    &[("seed", integer_value(SEED + 1))],
                )
            },
            REQUESTS,
            "another rate, request count or seed",
        ),
        (
            "another workload",
            &|run| {
                run.samples_text(
                    200,
                    text("none"),
                    None,
                    &[("weights", parsed("[0, 0, 1, 0]"))],
                )
            },
            REQUESTS,
            "another workload",
        ),
        (
            "a short run printed and written whole",
            &|run| {
                run.samples_text(
                    200,
                    text("none"),
                    Some(&spaced(RATE, 10)),
                    &[("requests", integer_value(10))],
                )
            },
            10,
            "another count than the protocol's",
        ),
        (
            "a printed count off the file",
            &standard,
            REQUESTS - 1,
            "another count than the protocol's",
        ),
        (
            "more lines than declared",
            &|run| standard(run) + &"not json\n".repeat(5),
            REQUESTS,
            "another count than the protocol's",
        ),
        (
            "a boolean slots value",
            &|run| run.samples_text(200, text("none"), None, &[("slots", Value::Bool(true))]),
            REQUESTS,
            "header field is malformed",
        ),
        (
            "a negative start",
            &|run| {
                run.samples_text(
                    200,
                    text("none"),
                    None,
                    &[("started_unix_ms", parsed("-1"))],
                )
            },
            REQUESTS,
            "header field is malformed",
        ),
        (
            "a malformed predecessor",
            &|run| run.samples_text(200, text("x"), None, &[]),
            REQUESTS,
            "header field is malformed",
        ),
        (
            "an uppercase predecessor",
            &|run| run.samples_text(200, text(&"A".repeat(64)), None, &[]),
            REQUESTS,
            "header field is malformed",
        ),
        (
            "a header that is a list",
            &|run| format!("[]\n{}", body(&weights(run.q()), 200, 0)),
            REQUESTS,
            "header keys",
        ),
    ];
    for (name, samples, count, reason) in rows {
        let setup = Setup {
            text: samples,
            count,
            ..SETUP
        };
        let name = format!("samples_of_another_plan_are_refused_by_the_rule_that_names_it/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        assert!(
            refusal.sentence().to_string().contains(reason),
            "{name}: {refusal}"
        );
    }
}

fn with_sample(sample: &str) -> impl Fn(&Arranged) -> String {
    let line = json::line(&parsed(sample));
    move |run| replaced(&standard(run), 2, &line)
}

#[test]
fn a_malformed_or_off_schedule_sample_is_refused() {
    let t = 1_000_000 / RATE;
    let d = draw(SEED, 1, &manifest_weights()).expect("the manifest's weights draw");
    let rows = [
        (
            "a boolean intended send",
            format!("[true, 0, 0, 5, {d}, \"hit\", 0]"),
            "is not",
        ),
        (
            "a first attempt before the intended send",
            format!("[{t}, {}, {t}, {}, {d}, \"hit\", 0]", t - 1, t + 5),
            "is not",
        ),
        (
            "an admission before the first attempt",
            format!("[{t}, {}, {}, {}, {d}, \"hit\", 0]", t + 2, t + 1, t + 5),
            "is not",
        ),
        (
            "an end before the admission",
            format!("[{t}, {t}, {}, {}, {d}, \"hit\", 0]", t + 9, t + 5),
            "is not",
        ),
        (
            "a sample with no first attempt",
            format!("[{t}, {t}, {}, {d}, \"hit\", 0]", t + 5),
            "is not",
        ),
        (
            "an unknown stratum",
            format!("[{t}, {t}, {}, {d}, \"cached\", 0]", t + 5),
            "is not",
        ),
        (
            "a float record",
            format!("[{t}, {t}, {t}, {}, {d}.0, \"hit\", 0]", t + 5),
            "is not",
        ),
        (
            "a boolean record",
            format!("[{t}, {t}, {t}, {}, true, \"hit\", 0]", t + 5),
            "is not",
        ),
        (
            "a record past the workload",
            format!(
                "[{t}, {t}, {t}, {}, {}, \"hit\", 0]",
                t + 5,
                manifest_records()
            ),
            "is not",
        ),
        (
            "an intended send off the schedule",
            format!("[{0}, {0}, {0}, {1}, {d}, \"hit\", 0]", t + 1, t + 5),
            "off the fixed-interval",
        ),
        (
            "a record other than the draw",
            format!(
                "[{t}, {t}, {t}, {}, {}, \"hit\", 0]",
                t + 5,
                (d + 1) % manifest_records()
            ),
            "seeded draw",
        ),
    ];
    for (name, sample, reason) in rows {
        let samples = with_sample(&sample);
        let setup = Setup {
            text: &samples,
            ..SETUP
        };
        let name = format!("a_malformed_or_off_schedule_sample_is_refused/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        assert!(
            refusal.sentence().to_string().contains(reason),
            "{name}: {refusal}"
        );
    }
}

#[test]
fn a_sample_of_another_shape_is_refused() {
    let t = 1_000_000 / RATE;
    let d = draw(SEED, 1, &manifest_weights()).expect("the manifest's weights draw");
    let rows = [
        ("a sample that is an object", "{}".to_owned()),
        ("a sample that is a text", "\"x\"".to_owned()),
        (
            "a source that is no integer",
            format!("[{t}, {t}, {t}, {}, {d}, \"hit\", \"0\"]", t + 5),
        ),
        (
            "an unknown stratum in a list of seven",
            format!("[{t}, {t}, {t}, {}, {d}, \"cached\", 0]", t + 5),
        ),
    ];
    for (name, sample) in rows {
        let samples = with_sample(&sample);
        let setup = Setup {
            text: &samples,
            ..SETUP
        };
        let name = format!("a_sample_of_another_shape_is_refused/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        assert_eq!(
            refusal.sentence().to_string(),
            "sample 1 is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]",
            "{name}"
        );
    }
}

#[test]
fn the_bound_samples_of_a_run() {
    let bound = check("the_bound_samples_of_a_run", &SETUP).expect("the run's samples bind");
    assert_eq!(bound.samples().len(), 25_000);
}

#[test]
fn a_section_with_no_cell_case_is_refused() {
    let rows: [(&str, Edit<'_, Object>); 2] = [
        ("another id", &|section, _| {
            first_case(section).insert("id", text("another"));
        }),
        ("no cases", &|section, _| {
            section.remove("cases");
        }),
    ];
    for (name, edit) in rows {
        let setup = Setup {
            section: edit,
            ..SETUP
        };
        check(
            &format!("a_section_with_no_cell_case_is_refused/{name}"),
            &setup,
        )
        .expect_err(name);
    }
}

#[test]
fn the_cell_must_print_one_samples_line() {
    let rows: [(&str, usize, Edit<'_, Object>); 6] = [
        ("two", 2, &|_, _| {}),
        ("none", 0, &|_, _| {}),
        ("another shape", 1, &|section, _| {
            first_observed(section).insert("detail", text("samples 5 hits 5"));
        }),
        ("a number", 1, &|section, _| {
            first_observed(section).insert("detail", integer_value(7));
        }),
        ("no detail", 1, &|section, _| {
            first_observed(section).remove("detail");
        }),
        ("another name beside it", 1, &|section, _| {
            let Some(Value::Array(observed)) = first_case(section).get_mut("observed") else {
                panic!("the case holds its observed lines");
            };
            observed.insert(0, parsed(r#"{"name": "other", "detail": 7}"#));
        }),
    ];
    for (name, observed, edit) in rows {
        let setup = Setup {
            observed,
            section: edit,
            ..SETUP
        };
        let result = check(
            &format!("the_cell_must_print_one_samples_line/{name}"),
            &setup,
        );
        assert_eq!(result.is_ok(), name == "another name beside it", "{name}");
    }
}

fn another_file(_: &mut Object, run: &Arranged) {
    fs::write(run.dir().join(format!("{EPISODE}.samples")), "[]\n").expect("the file is written");
}

#[test]
fn a_file_other_than_the_printed_one_is_refused() {
    let setup = Setup {
        section: &another_file,
        ..SETUP
    };
    check("a_file_other_than_the_printed_one_is_refused", &setup).expect_err("another file");
}

fn samples_at(value: Value) -> impl Fn(&mut Object, &Arranged) {
    move |written, _| written.insert("samples", value.clone())
}

fn inputs(value: Value) -> impl Fn(&mut Object, &Arranged) {
    move |section, _| first_case(section).insert("inputs", value.clone())
}

#[test]
fn each_state_of_the_samples_path() {
    let collected = |written: &mut Object, run: &Arranged| {
        let copy = run.dir().join("collected.samples");
        fs::rename(run.dir().join(format!("{EPISODE}.samples")), &copy).expect("the file moves");
        written.insert(
            "samples",
            text(copy.to_str().expect("the scratch path is UTF-8")),
        );
    };
    let absent = |written: &mut Object, run: &Arranged| {
        let path = run.dir().join("absent");
        written.insert(
            "samples",
            text(path.to_str().expect("the scratch path is UTF-8")),
        );
    };
    let directory = |written: &mut Object, run: &Arranged| {
        written.insert(
            "samples",
            text(run.dir().to_str().expect("the scratch path is UTF-8")),
        );
    };
    let no_inputs = |section: &mut Object, _: &Arranged| {
        first_case(section).remove("inputs");
    };
    let empty = samples_at(text(""));
    let three = samples_at(integer_value(3));
    let list = samples_at(parsed("[1]"));
    let surrogate = samples_at(parsed(r#""\ud800""#));
    let empty_inputs = inputs(parsed("[]"));
    let list_inputs = inputs(parsed("[1]"));
    let bound: [(&str, Edit<'_, Object>, Edit<'_, Object>); 2] = [
        ("a collected copy", &|_, _| {}, &collected),
        ("an empty samples path", &|_, _| {}, &empty),
    ];
    for (name, section, run) in bound {
        let setup = Setup {
            section,
            run,
            ..SETUP
        };
        check(&format!("each_state_of_the_samples_path/{name}"), &setup).expect(name);
    }
    let unreadable: [(&str, Edit<'_, Object>, Edit<'_, Object>, &str); 6] = [
        (
            "no path",
            &no_inputs,
            &|_, _| {},
            "samples file None is unreadable: the path is no text",
        ),
        (
            "empty inputs",
            &empty_inputs,
            &|_, _| {},
            "samples file None is unreadable: the path is no text",
        ),
        (
            "a number",
            &|_, _| {},
            &three,
            "samples file 3 is unreadable: the path is no text",
        ),
        (
            "a list",
            &|_, _| {},
            &list,
            "samples file [1] is unreadable: the path is no text",
        ),
        (
            "an absent file",
            &|_, _| {},
            &absent,
            "samples file '{dir}/absent' is unreadable: No such file or directory",
        ),
        (
            "a lone surrogate",
            &|_, _| {},
            &surrogate,
            "samples file '\\ud800' is unreadable: the path holds a surrogate that names no file",
        ),
    ];
    for (name, section, run, own) in unreadable {
        let setup = Setup {
            section,
            run,
            ..SETUP
        };
        let (result, scratch) = arranged(&setup);
        let name = format!("each_state_of_the_samples_path/{name}");
        let refusal = result.expect_err(&name);
        assert_prefix(
            &refusal,
            recorded(&name),
            scratch.dir(),
            "is unreadable: ",
            own,
            &name,
        );
    }
    let setup = Setup {
        run: &directory,
        ..SETUP
    };
    check("each_state_of_the_samples_path/a directory", &setup).expect_err("a directory");
    let setup = Setup {
        section: &list_inputs,
        ..SETUP
    };
    let fault = check(
        "each_state_of_the_samples_path/inputs that are a list",
        &setup,
    )
    .expect_err("inputs that are a list");
    assert_eq!(
        fault.sentence().to_string(),
        "the cell case's inputs is no object: list"
    );
}

#[test]
fn a_header_or_a_sample_that_is_no_json_is_refused() {
    let header = |run: &Arranged| replaced(&standard(run), 0, "not json");
    let sample = |run: &Arranged| replaced(&standard(run), 2, "not json");
    let late = |run: &Arranged| replaced(&replaced(&standard(run), 1, "[]"), 3, "not json");
    let rows: [(&str, Samples<'_>, &str); 3] = [
        ("header", &header, "the samples header is not JSON: "),
        ("sample", &sample, "a sample is not JSON: "),
        ("after a malformed sample", &late, "a sample is not JSON: "),
    ];
    for (name, samples, head) in rows {
        let setup = Setup {
            text: samples,
            ..SETUP
        };
        let (result, scratch) = arranged(&setup);
        let name = format!("a_header_or_a_sample_that_is_no_json_is_refused/{name}");
        let refusal = result.expect_err(&name);
        let own = format!("{head}expected a value at byte 0");
        assert_prefix(
            &refusal,
            recorded(&name),
            scratch.dir(),
            "is not JSON: ",
            &own,
            &name,
        );
    }
}

#[test]
fn a_sample_sent_before_the_first_is_off_the_schedule() {
    let d = draw(SEED, 0, &manifest_weights()).expect("the manifest's weights draw");
    let line = format!("[1000,1000,1000,1200,{d},\"hit\",0]");
    let samples = |run: &Arranged| replaced(&standard(run), 1, &line);
    let setup = Setup {
        text: &samples,
        ..SETUP
    };
    check("a_sample_sent_before_the_first_is_off_the_schedule", &setup)
        .expect_err("an earlier send");
}

fn printed(count: String) -> impl Fn(&mut Object, &Arranged) {
    move |section, _| printed_as(first_observed(section), "samples", &count)
}

#[test]
fn the_printed_count_is_read_as_python_reads_its_digits() {
    let arabic = printed("\u{662}\u{665}\u{660}\u{660}\u{660}".to_owned());
    let zeros = printed("00025000".to_owned());
    let long = printed("1".repeat(4301));
    let rows: [(&str, Edit<'_, Object>, bool); 3] = [
        ("arabic-indic digits", &arabic, true),
        ("leading zeros", &zeros, true),
        ("past the digits limit", &long, false),
    ];
    for (name, section, binds) in rows {
        let setup = Setup { section, ..SETUP };
        let result = check(
            &format!("the_printed_count_is_read_as_python_reads_its_digits/{name}"),
            &setup,
        );
        match result {
            Ok(_) => assert!(binds, "{name}"),
            Err(fault) => assert_eq!(
                (binds, fault.sentence().to_string()),
                (
                    false,
                    "the printed count of 4301 digits is no integer".to_owned()
                ),
                "{name}"
            ),
        }
    }
}

/// A header whose `previous` is an integer of 64 ones binds, since the integer's text is 64 lowercase
/// hex digits, and the bound header keeps the integer.
#[test]
fn an_integer_predecessor_of_64_digits_passes_the_header() {
    let ones = parsed(&"1".repeat(64));
    let samples = |run: &Arranged| run.samples_text(200, ones.clone(), None, &[]);
    let setup = Setup {
        text: &samples,
        ..SETUP
    };
    let bound = check(
        "an_integer_predecessor_of_64_digits_passes_the_header",
        &setup,
    )
    .expect("the header passes");
    assert_eq!(
        *bound
            .header()
            .get("previous")
            .expect("the header holds previous"),
        ones
    );
}

#[test]
fn a_file_of_no_sample_returns() {
    let samples = |run: &Arranged| {
        run.samples_text(
            200,
            text("none"),
            Some(""),
            &[("requests", integer_value(0))],
        )
    };
    let setup = Setup {
        q: &|q| as_object_mut(at_mut(q, "protocol")).insert("requests", integer_value(0)),
        text: &samples,
        count: 0,
        ..SETUP
    };
    let bound = check("a_file_of_no_sample_returns", &setup).expect("no sample binds");
    assert!(bound.samples().is_empty());
}

fn workload_edit(key: &'static str, value: Value) -> impl Fn(&mut Value) {
    move |q| {
        let workload = at_mut(
            at_mut(q, "workloads"),
            crate::hit_gate::test_support::CELL.0,
        );
        as_object_mut(workload).insert(key, value.clone());
    }
}

fn fault_of(name: &str, setup: &Setup<'_>) -> String {
    let (result, _) = arranged(setup);
    let fault = result.expect_err(name);
    assert_eq!(fault.kind(), Kind::Fault, "{name}: {fault}");
    fault.sentence().to_string()
}

#[test]
fn a_weight_that_is_no_integer_or_weights_that_sum_to_zero_are_a_fault() {
    let rows = [
        (
            "floats",
            "[1.0, 1.0, 1.0, 1.0]",
            "the run's workload's weight 0 is no integer from 0 to 18446744073709551615: 1.0",
        ),
        (
            "a negative",
            "[-1, 1, 1, 1]",
            "the run's workload's weight 0 is no integer from 0 to 18446744073709551615: -1",
        ),
        (
            "a boolean",
            "[true, 1, 1, 1]",
            "the run's workload's weight 0 is no integer from 0 to 18446744073709551615: True",
        ),
        (
            "two to the 64",
            "[18446744073709551616, 1, 1, 1]",
            "the run's workload's weight 0 is no integer from 0 to 18446744073709551615: 18446744073709551616",
        ),
        (
            "a text",
            "\"1111\"",
            "the run's workload's weights are no list: str",
        ),
        (
            "zeros",
            "[0, 0, 0, 0]",
            "the run's workload's weights sum to 0",
        ),
        ("empty", "[]", "the run's workload's weights sum to 0"),
    ];
    for (name, weights, sentence) in rows {
        let edit = workload_edit("weights", parsed(weights));
        let setup = Setup { q: &edit, ..SETUP };
        let name =
            format!("a_weight_that_is_no_integer_or_weights_that_sum_to_zero_are_a_fault/{name}");
        assert_eq!(fault_of(&name, &setup), sentence, "{name}");
        let gate = recorded(&name);
        let raises = matches!(gate, Value::Object(outcome) if outcome.get("raises").is_some());
        assert_eq!(
            raises,
            matches!(weights, "\"1111\"" | "[0, 0, 0, 0]" | "[]"),
            "{name}: {gate:?}"
        );
    }
    let floats = workload_edit("weights", parsed("[1.0, 1.0, 1.0, 1.0]"));
    let setup = Setup {
        q: &floats,
        ..SETUP
    };
    let outcome = |grants: usize| {
        let (result, _) = granting(grants, || arranged(&setup));
        let fault = result.expect_err("float weights");
        (fault.kind(), fault.sentence().to_string())
    };
    assert_eq!(
        outcome(1),
        (
            Kind::Fault,
            "the run's workload's weights do not fit in memory".to_owned()
        ),
        "the weights' reservation comes ahead of their conversion"
    );
    assert_eq!(
        outcome(2),
        (
            Kind::Fault,
            "the run's workload's weight 0 is no integer from 0 to 18446744073709551615: 1.0"
                .to_owned()
        )
    );
}

#[test]
fn a_rate_of_zero_is_a_fault() {
    let samples = |run: &Arranged| {
        let rows = "[0,0,0,0,0,\"hit\",0]\n".repeat(25_000);
        run.samples_text(
            200,
            text("none"),
            Some(&rows),
            &[("rate", integer_value(0))],
        )
    };
    let setup = Setup {
        q: &|q| as_object_mut(q).insert("offered_rate", integer_value(0)),
        text: &samples,
        ..SETUP
    };
    let fault = check("a_rate_of_zero_is_a_fault", &setup).expect_err("a rate of 0");
    assert_eq!(
        fault.sentence().to_string(),
        "the samples header's rate is 0, by which the schedule divides"
    );
}

#[test]
fn a_count_or_rate_that_is_no_integer_is_a_fault() {
    let requests =
        |q: &mut Value| as_object_mut(at_mut(q, "protocol")).insert("requests", parsed("25000.0"));
    let rate = |q: &mut Value| as_object_mut(q).insert("offered_rate", parsed("2000.0"));
    let rows: [(&str, QEdit<'_>, &str); 2] = [
        (
            "requests",
            &requests,
            "qualification.protocol.requests is no integer: 25000.0",
        ),
        (
            "offered_rate",
            &rate,
            "qualification.offered_rate is no integer: 2000.0",
        ),
    ];
    for (name, q, sentence) in rows {
        let setup = Setup { q, ..SETUP };
        let name = format!("a_count_or_rate_that_is_no_integer_is_a_fault/{name}");
        assert_eq!(fault_of(&name, &setup), sentence, "{name}");
        assert!(
            matches!(at(recorded(&name), "header"), Value::Object(_)),
            "{name}: the gate binds"
        );
    }
}

#[test]
fn a_run_with_no_workload_or_one_the_manifest_lacks_is_a_fault() {
    let rows: [(&str, Edit<'_, Object>, &str); 2] = [
        (
            "no workload",
            &|written, _| {
                written.remove("workload");
            },
            "run.workload is missing",
        ),
        (
            "another workload",
            &|written, _| written.insert("workload", text("other")),
            "qualification.workloads holds no workload of the run's name",
        ),
    ];
    for (name, run, sentence) in rows {
        let setup = Setup { run, ..SETUP };
        let name = format!("a_run_with_no_workload_or_one_the_manifest_lacks_is_a_fault/{name}");
        let fault = check(&name, &setup).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
}

#[test]
fn a_case_or_an_observed_entry_that_is_no_object_is_a_fault() {
    let observed = |section: &mut Object, _: &Arranged| {
        let Some(Value::Array(observed)) = first_case(section).get_mut("observed") else {
            panic!("the case holds its observed lines");
        };
        observed.insert(0, text("x"));
    };
    let case = |section: &mut Object, _: &Arranged| {
        let Some(Value::Array(cases)) = section.get_mut("cases") else {
            panic!("the section holds its cases");
        };
        cases.insert(0, text("x"));
    };
    let rows: [(&str, Edit<'_, Object>, Option<&str>); 9] = [
        (
            "cases an empty object",
            &|section, _| section.insert("cases", parsed("{}")),
            None,
        ),
        (
            "cases an object",
            &|section, _| section.insert("cases", parsed(r#"{"a": 1}"#)),
            Some("the client section's cases[0] is no object: str"),
        ),
        (
            "observed an empty object",
            &|section, _| first_case(section).insert("observed", parsed("{}")),
            Some("the cell printed 0 hit-gate sample lines"),
        ),
        (
            "observed",
            &observed,
            Some("the cell case's observed[0] is no object: str"),
        ),
        (
            "case",
            &case,
            Some("the client section's cases[0] is no object: str"),
        ),
        (
            "cases a number",
            &|section, _| section.insert("cases", integer_value(3)),
            Some("the client section's cases cannot be iterated: 3"),
        ),
        (
            "cases a text",
            &|section, _| section.insert("cases", text("ab")),
            Some("the client section's cases[0] is no object: str"),
        ),
        (
            "cases an empty text",
            &|section, _| section.insert("cases", text("")),
            None,
        ),
        (
            "observed a number",
            &|section, _| first_case(section).insert("observed", integer_value(3)),
            Some("the cell case's observed cannot be iterated: 3"),
        ),
    ];
    for (name, section, sentence) in rows {
        let setup = Setup { section, ..SETUP };
        let name = format!("a_case_or_an_observed_entry_that_is_no_object_is_a_fault/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        if let Some(sentence) = sentence {
            assert_eq!(refusal.sentence().to_string(), sentence, "{name}");
        }
    }
}

#[test]
fn records_with_no_length_are_a_fault() {
    let edit = workload_edit("records", integer_value(5));
    let setup = Setup { q: &edit, ..SETUP };
    let fault =
        check("records_with_no_length_are_a_fault", &setup).expect_err("records of no length");
    assert_eq!(
        fault.sentence().to_string(),
        "the run's workload's records have no length: 5"
    );
}

#[test]
fn a_qualification_that_lacks_a_key_is_a_fault() {
    let drop = |key: &'static str| {
        move |q: &mut Value| {
            as_object_mut(q).remove(key);
        }
    };
    let protocol = drop("protocol");
    let offered = drop("offered_rate");
    for (name, q) in [("protocol", &protocol), ("offered_rate", &offered)] {
        let setup = Setup { q, ..SETUP };
        let sentence = format!("qualification.{name} is missing");
        let name = format!("a_qualification_that_lacks_a_key_is_a_fault/{name}");
        let fault = check(&name, &setup).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
    let cell = drop("cell");
    let workloads = drop("workloads");
    for (name, late) in [("cell", &cell), ("workloads", &workloads)] {
        let setup = Setup { late, ..SETUP };
        let sentence = format!("qualification.{name} is missing");
        let name = format!("a_qualification_that_lacks_a_key_is_a_fault/{name}");
        let fault = check(&name, &setup).expect_err(&name);
        assert_eq!(fault.sentence().to_string(), sentence, "{name}");
    }
    let listed = |q: &mut Value| as_object_mut(q).insert("protocol", parsed("[]"));
    let setup = Setup {
        q: &listed,
        ..SETUP
    };
    let name = "a_qualification_that_lacks_a_key_is_a_fault/a protocol that is a list";
    let fault = check(name, &setup).expect_err(name);
    assert_eq!(
        (fault.kind(), fault.sentence().to_string()),
        (
            Kind::Fault,
            "qualification.protocol is no object: list".to_owned()
        )
    );
}

#[test]
fn a_rejected_reservation_for_the_samples_is_a_fault() {
    let (result, _) = granting(0, || arranged(&SETUP));
    let fault = result.expect_err("no reservation is granted");
    assert_eq!(fault.kind(), Kind::Fault);
    assert_eq!(
        fault.sentence().to_string(),
        "the samples of a run do not fit in memory"
    );
    let (result, _) = granting(1, || arranged(&SETUP));
    let fault = result.expect_err("the samples' reservation alone is granted");
    assert_eq!(
        (fault.kind(), fault.sentence().to_string()),
        (
            Kind::Fault,
            "the run's workload's weights do not fit in memory".to_owned()
        )
    );
    assert!(
        granting(2, || arranged(&SETUP)).0.is_ok(),
        "two granted reservations hold the samples and the weights"
    );
}

fn header_edit(edit: impl Fn(&mut Object)) -> impl Fn(&Arranged) -> String {
    move |run| {
        let samples = standard(run);
        let (head, rest) = samples
            .split_once('\n')
            .expect("the samples hold a header line");
        let mut head = parsed(head);
        edit(as_object_mut(&mut head));
        format!("{}\n{rest}", json::line(&head))
    }
}

fn set(key: &'static str, value: &'static str) -> impl Fn(&Arranged) -> String {
    header_edit(move |head| head.insert(key, parsed(value)))
}

fn refused_as(case: &str, name: &str, samples: Samples<'_>, sentence: &str) {
    let setup = Setup {
        text: samples,
        ..SETUP
    };
    let name = format!("{case}/{name}");
    let refusal = check(&name, &setup).expect_err(&name);
    assert_eq!(refusal.sentence().to_string(), sentence, "{name}");
}

const MALFORMED: &str = "a samples header field is malformed";
const KEYS: &str = "the samples header keys are not ['previous', 'rate', 'records', 'requests', 'seed', \
                    'slots', 'source', 'started_unix_ms', 'weights', 'workload']";
const WORKLOAD: &str = "the samples ran another workload than request-weighted";
const PLAN: &str = "the samples ran another rate, request count or seed than the protocol declares";
const SHAPE: &str =
    "sample 0 is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]";

#[test]
fn each_counted_header_field_is_held_to_its_kind() {
    let case = "each_counted_header_field_is_held_to_its_kind";
    for key in [
        "rate",
        "requests",
        "seed",
        "slots",
        "source",
        "started_unix_ms",
    ] {
        refused_as(
            case,
            &format!("{key} a text"),
            &set(key, "\"x\""),
            MALFORMED,
        );
    }
    refused_as(
        case,
        "source two to the 64",
        &set("source", "18446744073709551616"),
        MALFORMED,
    );
    refused_as(case, "source negative", &set("source", "-1"), MALFORMED);
    let largest = set("started_unix_ms", "18446744073709551615");
    let setup = Setup {
        text: &largest,
        ..SETUP
    };
    check(&format!("{case}/the largest start binds"), &setup).expect("the largest start binds");
}

#[test]
fn a_header_of_other_keys_is_refused() {
    let case = "a_header_of_other_keys_is_refused";
    let missing = header_edit(|head| {
        head.remove("previous");
    });
    let more = header_edit(|head| head.insert("extra", integer_value(1)));
    let renamed = header_edit(|head| {
        let previous = head.remove("previous").expect("the header holds previous");
        head.insert("prior", previous);
    });
    refused_as(case, "a key missing", &missing, KEYS);
    refused_as(case, "a key more", &more, KEYS);
    refused_as(case, "a key renamed", &renamed, KEYS);
}

#[test]
fn bytes_after_the_last_line_feed_are_another_count() {
    let trailing = |run: &Arranged| standard(run) + "x";
    let setup = Setup {
        text: &trailing,
        ..SETUP
    };
    check("bytes_after_the_last_line_feed_are_another_count", &setup).expect_err("trailing bytes");
}

#[test]
fn header_values_written_as_floats_bind() {
    fn floats(value: &Value) -> Value {
        match value {
            Value::Array(items) => Value::Array(items.iter().map(floats).collect()),
            Value::Integer(integer) => {
                let float =
                    Value::Float(integer.to_string().parse().expect("an integer has a float"));
                assert!(
                    crate::python::equal(&float, value),
                    "the manifest's {value:?} is a float exactly"
                );
                float
            }
            other => panic!("a list or an integer, not {other:?}"),
        }
    }
    let written = header_edit(|head| {
        for key in ["records", "weights"] {
            let found = floats(head.get(key).expect("the header holds the key"));
            head.insert(key, found);
        }
    });
    let setup = Setup {
        text: &written,
        ..SETUP
    };
    let bound =
        check("header_values_written_as_floats_bind", &setup).expect("floats equal the integers");
    let weights = bound
        .header()
        .get("weights")
        .expect("the header holds weights");
    assert!(
        matches!(weights, Value::Array(items) if matches!(items[0], Value::Float(_))),
        "the bound header keeps the floats"
    );
}

#[test]
fn each_part_of_the_plan_is_compared() {
    let case = "each_part_of_the_plan_is_compared";
    refused_as(
        case,
        "another workload name",
        &set("workload", "\"other\""),
        WORKLOAD,
    );
    refused_as(case, "other records", &set("records", "[[1, 1]]"), WORKLOAD);
    refused_as(case, "another request count", &set("requests", "10"), PLAN);
}

#[test]
fn the_first_rule_broken_is_the_refusal() {
    let case = "the_first_rule_broken_is_the_refusal";
    let both = header_edit(|head| {
        head.insert("weights", other_weights());
        head.insert("seed", integer_value(SEED + 1));
    });
    refused_as(case, "the workload before the seed", &both, WORKLOAD);
    let d = (draw(SEED, 1, &manifest_weights()).expect("the manifest's weights draw") + 1)
        % manifest_records();
    let line = format!("[501,501,501,701,{d},\"hit\",0]");
    let late = |run: &Arranged| replaced(&standard(run), 2, &line);
    refused_as(
        case,
        "the schedule before the draw",
        &late,
        "sample 1's intended send is off the fixed-interval schedule",
    );
    let setup = Setup {
        count: 7,
        section: &|_, run| {
            fs::write(run.dir().join(format!("{EPISODE}.samples")), "[]\n")
                .expect("the file is written");
        },
        ..SETUP
    };
    check(&format!("{case}/the digest before the count"), &setup).expect_err("another file");
}

#[test]
fn the_weights_and_the_rate_are_read_after_sample_0_is_shaped() {
    let case = "the_weights_and_the_rate_are_read_after_sample_0_is_shaped";
    let malformed = |run: &Arranged| replaced(&standard(run), 1, "[]");
    for (name, weights) in [
        ("float weights", "[1.0, 1.0, 1.0, 1.0]"),
        ("zero weights", "[0, 0, 0, 0]"),
    ] {
        let edit = workload_edit("weights", parsed(weights));
        let setup = Setup {
            q: &edit,
            text: &malformed,
            ..SETUP
        };
        let name = format!("{case}/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        assert_eq!(refusal.sentence().to_string(), SHAPE, "{name}");
    }
    let no_rate = |run: &Arranged| {
        let rows = "[]\n".repeat(25_000);
        run.samples_text(
            200,
            text("none"),
            Some(&rows),
            &[("rate", integer_value(0))],
        )
    };
    let setup = Setup {
        q: &|q| as_object_mut(q).insert("offered_rate", integer_value(0)),
        text: &no_rate,
        ..SETUP
    };
    let name = format!("{case}/a rate of zero");
    assert_eq!(
        check(&name, &setup)
            .expect_err(&name)
            .sentence()
            .to_string(),
        SHAPE
    );
    let text_weights = workload_edit("weights", text("1111"));
    let none = |run: &Arranged| {
        run.samples_text(
            200,
            text("none"),
            Some(""),
            &[("requests", integer_value(0))],
        )
    };
    let setup = Setup {
        q: &|q| {
            text_weights(q);
            as_object_mut(at_mut(q, "protocol")).insert("requests", integer_value(0));
        },
        text: &none,
        count: 0,
        ..SETUP
    };
    check(&format!("{case}/text weights and no sample"), &setup)
        .expect("no sample reads no weight");
    let no_length = workload_edit("records", integer_value(5));
    let setup = Setup {
        q: &no_length,
        text: &malformed,
        ..SETUP
    };
    let name = format!("{case}/records with no length and a sample that is no list");
    let refusal = check(&name, &setup).expect_err(&name);
    assert_eq!(refusal.sentence().to_string(), SHAPE, "{name}");
    let setup = Setup {
        q: &|q| {
            no_length(q);
            as_object_mut(at_mut(q, "protocol")).insert("requests", integer_value(0));
        },
        text: &none,
        count: 0,
        ..SETUP
    };
    check(
        &format!("{case}/records with no length and no sample"),
        &setup,
    )
    .expect("no sample reads the records' length");
}

#[test]
fn a_falsy_samples_path_falls_to_the_cases_input() {
    let rows = [
        ("null", "null"),
        ("false", "false"),
        ("zero", "0"),
        ("a float zero", "0.0"),
        ("an empty list", "[]"),
        ("an empty object", "{}"),
    ];
    for (name, value) in rows {
        let edit = samples_at(parsed(value));
        let setup = Setup {
            run: &edit,
            ..SETUP
        };
        check(
            &format!("a_falsy_samples_path_falls_to_the_cases_input/{name}"),
            &setup,
        )
        .expect(name);
    }
    let truthy = samples_at(Value::Bool(true));
    let (result, _) = arranged(&Setup {
        run: &truthy,
        ..SETUP
    });
    assert_eq!(
        result
            .expect_err("a truthy samples value is the path")
            .sentence()
            .to_string(),
        "samples file True is unreadable: the path is no text"
    );
}

#[test]
fn falsy_inputs_are_an_empty_object() {
    for (name, value) in [
        ("an empty object", "{}"),
        ("zero", "0"),
        ("an empty text", "\"\""),
    ] {
        let edit = inputs(parsed(value));
        let setup = Setup {
            section: &edit,
            ..SETUP
        };
        let (result, scratch) = arranged(&setup);
        let name = format!("falsy_inputs_are_an_empty_object/{name}");
        let own = "samples file None is unreadable: the path is no text";
        assert_prefix(
            &result.expect_err(&name),
            recorded(&name),
            scratch.dir(),
            "is unreadable: ",
            own,
            &name,
        );
    }
}

#[test]
fn a_sample_field_is_held_to_64_bits() {
    let t = 1_000_000 / RATE;
    let d = draw(SEED, 1, &manifest_weights()).expect("the manifest's weights draw");
    let rows = [
        (
            "the largest source binds",
            format!(
                "[{t}, {t}, {t}, {}, {d}, \"hit\", 18446744073709551615]",
                t + 5
            ),
            true,
        ),
        (
            "a source of two to the 64",
            format!(
                "[{t}, {t}, {t}, {}, {d}, \"hit\", 18446744073709551616]",
                t + 5
            ),
            false,
        ),
        (
            "an end of two to the 64",
            format!("[{t}, {t}, {t}, 18446744073709551616, {d}, \"hit\", 0]"),
            false,
        ),
    ];
    for (name, sample, binds) in rows {
        let samples = with_sample(&sample);
        let setup = Setup {
            text: &samples,
            ..SETUP
        };
        let result = check(&format!("a_sample_field_is_held_to_64_bits/{name}"), &setup);
        assert_eq!(result.is_ok(), binds, "{name}");
    }
}

#[test]
fn records_nested_past_100_levels_compare_on_a_thread_of_a_named_stack() {
    const STACK: usize = 64 << 20;
    let nested = |inner: &str| {
        let one = format!("{}{inner}{}", "[".repeat(400), "]".repeat(400));
        format!("[{one}, {one}, {one}, {one}]")
    };
    let compare = move || {
        let declared = parsed(&nested("1"));
        let edit = workload_edit("records", declared.clone());
        let mut outcomes = Vec::new();
        for inner in ["1.0", "2"] {
            let written = parsed(&nested(inner));
            let header = header_edit(move |head| head.insert("records", written.clone()));
            let setup = Setup {
                q: &edit,
                text: &header,
                ..SETUP
            };
            let outcome = arranged(&setup).0;
            outcomes.push(
                outcome
                    .map(|bound| bound.samples().len())
                    .map_err(|refusal| refusal.sentence().to_string()),
            );
        }
        outcomes
    };
    let outcomes = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(compare)
        .expect("the thread starts")
        .join()
        .expect("the comparisons return");
    assert_eq!(outcomes, [Ok(25_000), Err(WORKLOAD.to_owned())]);
}

#[test]
fn a_digest_predecessor_binds() {
    let digest = text(&"ab".repeat(32));
    let samples = |run: &Arranged| run.samples_text(200, digest.clone(), None, &[]);
    let setup = Setup {
        text: &samples,
        ..SETUP
    };
    let bound = check("a_digest_predecessor_binds", &setup).expect("the header passes");
    assert_eq!(bound.header().get("previous"), Some(&digest));
}

#[test]
fn samples_of_every_stratum_bind() {
    let mixed = |run: &Arranged| strata(&standard(run));
    let three =
        |section: &mut Object, _: &Arranged| printed_hits(first_observed(section), REQUESTS - 3);
    let setup = Setup {
        text: &mixed,
        section: &three,
        ..SETUP
    };
    let bound = check(
        "samples_of_every_stratum_bind/three that are no hit",
        &setup,
    )
    .expect("each stratum binds");
    let found: Vec<&str> = bound.samples()[..4]
        .iter()
        .map(|sample| sample.stratum().name())
        .collect();
    assert_eq!(found, ["hit", "miss", "refused", "error"]);
    let none = |section: &mut Object, _: &Arranged| printed_hits(first_observed(section), 0);
    let setup = Setup {
        section: &none,
        ..SETUP
    };
    check(
        "samples_of_every_stratum_bind/a printed hit count of zero",
        &setup,
    )
    .expect("the printed hit count is held to its digits alone");
}

#[test]
fn a_plan_of_unequal_weights_and_its_own_slots_binds() {
    let case = "a_plan_of_unequal_weights_and_its_own_slots_binds";
    let name = format!("{case}/the weighted draw");
    let records = recorded_records(at(recorded(&name), "samples"));
    let weighted = |run: &Arranged| run.own_samples(&records);
    let setup = Setup {
        q: &own_plan,
        text: &weighted,
        count: 5,
        ..SETUP
    };
    let bound = check(&name, &setup).expect("the weighted draw binds");
    assert_eq!((bound.slots(), bound.source()), (7, 3));
    let weights = manifest_weights();
    let drawn: Vec<u64> = (0..5)
        .map(|i| draw(SEED, i, &weights).expect("the manifest's weights draw") as u64)
        .collect();
    let nominal = |run: &Arranged| run.own_samples(&drawn);
    let setup = Setup {
        q: &own_plan,
        text: &nominal,
        count: 5,
        ..SETUP
    };
    let name = format!("{case}/the nominal draw");
    let refusal = check(&name, &setup).expect_err(&name);
    assert_eq!(
        refusal.sentence().to_string(),
        "sample 1's record is not the seeded draw"
    );
}

#[test]
fn a_count_or_rate_that_is_null_is_a_fault() {
    let requests =
        |q: &mut Value| as_object_mut(at_mut(q, "protocol")).insert("requests", Value::Null);
    let rate = |q: &mut Value| as_object_mut(q).insert("offered_rate", Value::Null);
    let rows: [(&str, QEdit<'_>, &str, &str); 2] = [
        (
            "requests",
            &requests,
            "qualification.protocol.requests is no integer: None",
            "the samples file holds another count than the protocol's None requests",
        ),
        (
            "offered_rate",
            &rate,
            "qualification.offered_rate is no integer: None",
            "the samples ran another rate, request count or seed than the protocol declares",
        ),
    ];
    for (name, q, sentence, refused) in rows {
        let setup = Setup { q, ..SETUP };
        let name = format!("a_count_or_rate_that_is_null_is_a_fault/{name}");
        assert_eq!(fault_of(&name, &setup), sentence, "{name}");
        assert_eq!(as_text(at(recorded(&name), "refused")), refused, "{name}");
    }
}

#[test]
fn workloads_that_are_a_text_are_a_fault() {
    let listed = |_: &Arranged| format!("[]\n{}", body(&manifest_weights(), 200, 0));
    let setup = Setup {
        q: &|q| as_object_mut(q).insert("workloads", text("abc")),
        text: &listed,
        run: &|written, _| written.insert("workload", integer_value(1)),
        ..SETUP
    };
    let name = "workloads_that_are_a_text_are_a_fault";
    assert_eq!(
        fault_of(name, &setup),
        "qualification.workloads is no object: str"
    );
    assert_eq!(as_text(at(recorded(name), "refused")), KEYS);
}

#[test]
fn records_past_two_to_the_53_compare_exactly() {
    let big = |q: &mut Value| {
        let workload = at_mut(at_mut(q, "workloads"), "request-weighted");
        let Value::Array(records) = at_mut(workload, "records") else {
            panic!("the records are a list");
        };
        let Value::Array(first) = &mut records[0] else {
            panic!("a record is a list");
        };
        first[0] = parsed("9007199254740993");
    };
    let setup = Setup { q: &big, ..SETUP };
    check(
        "records_past_two_to_the_53_compare_exactly/the integer",
        &setup,
    )
    .expect("the integer binds");
    let float = header_edit(|head| {
        let Some(Value::Array(records)) = head.get_mut("records") else {
            panic!("the header holds records");
        };
        let Value::Array(first) = &mut records[0] else {
            panic!("a record is a list");
        };
        first[0] = parsed("9007199254740992.0");
    });
    let setup = Setup {
        q: &big,
        text: &float,
        ..SETUP
    };
    let name = "records_past_two_to_the_53_compare_exactly/the nearest float";
    assert_eq!(
        check(name, &setup).expect_err(name).sentence().to_string(),
        WORKLOAD
    );
}

#[test]
fn the_first_of_two_broken_rules_of_the_binding_is_the_refusal() {
    let case = "the_first_rule_broken_is_the_refusal";
    let absent = |written: &mut Object, run: &Arranged| {
        let path = run.dir().join("absent");
        written.insert(
            "samples",
            text(path.to_str().expect("the scratch path is UTF-8")),
        );
    };
    let setup = Setup {
        section: &|section, _| first_observed(section).insert("detail", text("samples 5 hits 5")),
        run: &absent,
        ..SETUP
    };
    let name = format!("{case}/the printed line before the path");
    check(&name, &setup).expect_err(&name);
    let no_header = |run: &Arranged| replaced(&standard(run), 0, "not json");
    let setup = Setup {
        text: &no_header,
        count: REQUESTS - 1,
        ..SETUP
    };
    let name = format!("{case}/the count before the header");
    check(&name, &setup).expect_err(&name);
    let keys = header_edit(|head| {
        head.remove("previous");
        head.insert("slots", text("x"));
    });
    refused_as(case, "the header's keys before its fields", &keys, KEYS);
    let field = header_edit(|head| {
        head.insert("slots", text("x"));
        head.insert("weights", other_weights());
    });
    refused_as(
        case,
        "a header field before the workload",
        &field,
        MALFORMED,
    );
    let seed = header_edit(|head| head.insert("seed", integer_value(SEED + 1)));
    let plan = |run: &Arranged| replaced(&seed(run), 3, "not json");
    refused_as(
        case,
        "the plan before a sample that is no JSON",
        &plan,
        PLAN,
    );
    let t = 1_000_000 / RATE;
    let d = (draw(SEED, 1, &manifest_weights()).expect("the manifest's weights draw") + 1)
        % manifest_records();
    let line = format!("[{t},{t},{t},{},{d},\"hit\",0]", t + 200);
    let drawn = |run: &Arranged| replaced(&replaced(&standard(run), 2, &line), 4, "[]");
    refused_as(
        case,
        "an earlier sample's draw before a later sample's shape",
        &drawn,
        "sample 1's record is not the seeded draw",
    );
    let header_first = Setup {
        text: &no_header,
        run: &|written, _| {
            written.remove("workload");
        },
        ..SETUP
    };
    let name = format!("{case}/a header that is no JSON before a run with no workload");
    let (result, run) = arranged(&header_first);
    assert_prefix(
        &result.expect_err(&name),
        recorded(&name),
        run.dir(),
        "is not JSON: ",
        "the samples header is not JSON: expected a value at byte 0",
        &name,
    );
    let other_file = |_: &mut Object, run: &Arranged| {
        fs::write(run.dir().join(format!("{EPISODE}.samples")), "[]\n")
            .expect("the file is written");
    };
    let no_protocol = |q: &mut Value| {
        as_object_mut(q).remove("protocol");
    };
    let null_requests =
        |q: &mut Value| as_object_mut(at_mut(q, "protocol")).insert("requests", Value::Null);
    for (name, q) in [
        (
            "a file other than the printed one before a qualification with no protocol",
            &no_protocol as QEdit<'_>,
        ),
        (
            "a file other than the printed one before a null request count",
            &null_requests,
        ),
    ] {
        let setup = Setup {
            q,
            section: &other_file,
            ..SETUP
        };
        let name = format!("{case}/{name}");
        let refusal = check(&name, &setup).expect_err(&name);
        assert_eq!(refusal.kind(), Kind::Refused, "{name}");
    }
    let line_more = |run: &Arranged| format!("{}x\n", no_header(run));
    let bytes_after = |run: &Arranged| format!("{}x", no_header(run));
    for (name, samples) in [
        (
            "a line more before a header that is no JSON",
            &line_more as Samples<'_>,
        ),
        (
            "bytes after the last line feed before a header that is no JSON",
            &bytes_after,
        ),
    ] {
        refused_as(
            case,
            name,
            samples,
            "the samples file holds another count than the protocol's 25000 requests",
        );
    }
}

#[test]
fn a_samples_file_past_the_read_limit_is_refused() {
    let sparse = |written: &mut Object, run: &Arranged| {
        let path = run.dir().join("big");
        let file = fs::File::create(&path).expect("the file is made");
        crate::hit_gate::test_support::sparse(&file, crate::hit_gate::READ_LIMIT + 1);
        written.insert(
            "samples",
            text(path.to_str().expect("the scratch path is UTF-8")),
        );
    };
    let setup = Setup {
        run: &sparse,
        ..SETUP
    };
    let name = "each_state_of_the_samples_path/a file past the read limit";
    let refusal = check(name, &setup).expect_err(name);
    assert!(
        refusal
            .sentence()
            .to_string()
            .ends_with("/big' exceeds 1073741824 bytes"),
        "{refusal}"
    );
}

fn escaped(run: &Arranged, name: &str) -> Value {
    escaped_path(run.dir(), name, "")
}

fn moved_to_escaped_bytes(written: &mut Object, run: &Arranged) {
    let from = run.dir().join(format!("{EPISODE}.samples"));
    fs::rename(from, run.dir().join("x\u{e9}")).expect("the file moves");
    written.insert("samples", escaped(run, "x"));
}

#[test]
fn a_samples_path_of_escaped_bytes_names_the_file_those_bytes_spell() {
    let case = "each_state_of_the_samples_path";
    check(
        &format!("{case}/a name of escaped bytes"),
        &Setup {
            run: &moved_to_escaped_bytes,
            ..SETUP
        },
    )
    .expect("the escaped bytes name the file");
    let other = |written: &mut Object, run: &Arranged| {
        fs::write(run.dir().join("x\u{e9}"), "[]\n").expect("the file is written");
        written.insert("samples", escaped(run, "x"));
    };
    let name = format!("{case}/another file under a name of escaped bytes");
    check(
        &name,
        &Setup {
            run: &other,
            ..SETUP
        },
    )
    .expect_err(&name);
    let absent =
        |written: &mut Object, run: &Arranged| written.insert("samples", escaped(run, "absent"));
    let (result, scratch) = arranged(&Setup {
        run: &absent,
        ..SETUP
    });
    let name = format!("{case}/an absent name of escaped bytes");
    let found = crate::hit_gate::run_support::sentence(&result.expect_err(&name), scratch.dir());
    assert_eq!(
        found,
        "samples file '{dir}/absent\u{e9}' is unreadable: No such file or directory"
    );
    assert!(
        as_text(at(recorded(&name), "refused"))
            .starts_with("samples file '{dir}/absent\\udcc3\\udca9' is"),
        "the gate writes the path as given"
    );
}

#[test]
fn a_run_of_another_declared_workload_binds_to_its_own_plan() {
    let q = document();
    let workloads = at(at(&q, "qualification"), "workloads");
    assert_ne!(
        at(at(workloads, LARGE), "weights"),
        at(
            at(workloads, crate::hit_gate::test_support::CELL.0),
            "weights"
        ),
        "the rows need a second workload of other weights"
    );
    let case = "a_run_of_another_declared_workload_binds_to_its_own_plan";
    let named = |written: &mut Object, _: &Arranged| written.insert("workload", text(LARGE));
    let own = |run: &Arranged| run.large_samples(LARGE);
    let bound = check(
        &format!("{case}/its own plan"),
        &Setup {
            text: &own,
            run: &named,
            ..SETUP
        },
    )
    .expect("the run binds to its own workload's plan");
    assert_eq!(bound.header().get("workload"), Some(&text(LARGE)));
    let nominal = |run: &Arranged| run.large_samples(crate::hit_gate::test_support::CELL.0);
    let name = format!("{case}/the nominal plan under its name");
    let refusal = check(
        &name,
        &Setup {
            text: &nominal,
            run: &named,
            ..SETUP
        },
    )
    .expect_err(&name);
    assert_eq!(
        refusal.sentence().to_string(),
        "the samples ran another workload than large-object"
    );
}

#[test]
fn the_cell_case_is_sought_past_another_case() {
    let ahead = |section: &mut Object, _: &Arranged| {
        let Some(Value::Array(cases)) = section.get_mut("cases") else {
            panic!("the section holds its cases");
        };
        cases.insert(
            0,
            parsed(r#"{"id": "another", "observed": [{"name": "hit-gate", "detail": "x"}]}"#),
        );
    };
    check(
        "the_cell_case_is_sought_past_another_case",
        &Setup {
            section: &ahead,
            ..SETUP
        },
    )
    .expect("the cell's case binds behind another case");
}

fn padded(run: &Arranged) -> String {
    let standard = standard(run);
    let (head, rest) = standard
        .split_once('\n')
        .expect("the samples hold a header line");
    format!("{head} \n{rest}")
}

#[test]
fn a_file_that_differs_from_the_printed_one_in_one_byte() {
    let case = "a_file_that_differs_from_the_printed_one_in_one_byte";
    let rewritten = |_: &mut Object, run: &Arranged| {
        fs::write(run.dir().join(format!("{EPISODE}.samples")), padded(run))
            .expect("the file is written");
    };
    let name = format!("{case}/refused");
    let refusal = check(
        &name,
        &Setup {
            section: &rewritten,
            ..SETUP
        },
    )
    .expect_err(&name);
    assert!(
        refusal
            .sentence()
            .to_string()
            .ends_with("/r0.samples' is not the one the cell printed"),
        "{refusal}"
    );
    check(
        &format!("{case}/bound under its own digest"),
        &Setup {
            text: &padded,
            ..SETUP
        },
    )
    .expect("the padded file binds under its own digest");
}

#[test]
fn a_printed_count_past_the_digits_limit_is_a_fault_ahead_of_a_null_request_count() {
    let long = printed("1".repeat(4301));
    let null = |q: &mut Value| as_object_mut(at_mut(q, "protocol")).insert("requests", Value::Null);
    let setup = Setup {
        q: &null,
        section: &long,
        ..SETUP
    };
    let name = "a_printed_count_past_the_digits_limit_is_a_fault_ahead_of_a_null_request_count";
    let fault = check(name, &setup).expect_err(name);
    assert_eq!(
        (fault.kind(), fault.sentence().to_string()),
        (
            Kind::Fault,
            "the printed count of 4301 digits is no integer".to_owned()
        )
    );
    assert_eq!(as_text(at(recorded(name), "raises")), "ValueError");
}

/// A header matching the second workload's declared records binds. A header that carries the
/// nominal workload's records under the second workload's name and weights fails to bind.
#[test]
fn a_second_workloads_records_are_its_own() {
    let case = "a_second_workloads_records_are_its_own";
    let own = parsed("[[4096, 1], [15743, 48], [241011, 48], [8076, 0]]");
    let manifest = document();
    let workloads = at(at(&manifest, "qualification"), "workloads");
    let nominal = at(at(workloads, CELL.0), "records").clone();
    assert_eq!(
        *at(at(workloads, LARGE), "records"),
        nominal,
        "the rows start from a second workload that declares the nominal records"
    );
    assert_ne!(own, nominal, "the rows need records other than the nominal");
    let declared = |q: &mut Value| {
        as_object_mut(at_mut(at_mut(q, "workloads"), LARGE)).insert("records", own.clone())
    };
    let named = |written: &mut Object, _: &Arranged| written.insert("workload", text(LARGE));
    let its_own = |run: &Arranged| run.large_samples(LARGE);
    let bound = check(
        &format!("{case}/its own records"),
        &Setup {
            q: &declared,
            text: &its_own,
            run: &named,
            ..SETUP
        },
    )
    .expect("the run binds to its own workload's records");
    assert_eq!(bound.header().get("records"), Some(&own));
    let mixed = |run: &Arranged| {
        let samples = run.large_samples(LARGE);
        let (head, rest) = samples
            .split_once('\n')
            .expect("the samples hold a header line");
        let mut head = parsed(head);
        as_object_mut(&mut head).insert("records", nominal.clone());
        format!("{}\n{rest}", json::line(&head))
    };
    let name = format!("{case}/the nominal records under its name and weights");
    let refusal = check(
        &name,
        &Setup {
            q: &declared,
            text: &mixed,
            run: &named,
            ..SETUP
        },
    )
    .expect_err(&name);
    assert_eq!(
        refusal.sentence().to_string(),
        "the samples ran another workload than large-object"
    );
}

/// The file holds one sample fewer than the protocol's request count under the right printed count
/// and its own digest, so the count of lines alone refuses it.
#[test]
fn a_file_of_one_sample_fewer_under_the_right_printed_count_is_refused() {
    let short = |run: &Arranged| {
        let samples = standard(run);
        let (kept, _) = samples
            .trim_end_matches('\n')
            .rsplit_once('\n')
            .expect("the samples hold two lines or more");
        format!("{kept}\n")
    };
    let name = "a_file_of_one_sample_fewer_under_the_right_printed_count_is_refused";
    let setup = Setup {
        text: &short,
        ..SETUP
    };
    let refusal = check(name, &setup).expect_err(name);
    assert_eq!(
        refusal.sentence().to_string(),
        "the samples file holds another count than the protocol's 25000 requests"
    );
}

/// Each row breaks a check at sample 0 or 1 and returns that check's error. With sample 4 replaced
/// by a line that is no JSON, the same file returns the parse's refusal, as does a file whose
/// reservation fails.
#[test]
fn a_later_line_that_is_no_json_comes_ahead_of_a_held_refusal_or_fault() {
    let case = "a_later_line_that_is_no_json_comes_ahead_of_a_held_refusal_or_fault";
    let unparsed = "a sample is not JSON: expected a value at byte 0";
    let t = 1_000_000 / RATE;
    let d = draw(SEED, 1, &manifest_weights()).expect("the manifest's weights draw");
    let off = format!("[{0},{0},{0},{1},{d},\"hit\",0]", t + 1, t + 5);
    let other = (d + 1) % manifest_records();
    let undrawn = format!("[{t},{t},{t},{},{other},\"hit\",0]", t + 200);
    let schedule = |run: &Arranged| replaced(&standard(run), 2, &off);
    let drawn = |run: &Arranged| replaced(&standard(run), 2, &undrawn);
    let no_rate = |run: &Arranged| {
        let rows = "[0,0,0,0,0,\"hit\",0]\n".repeat(25_000);
        run.samples_text(
            200,
            text("none"),
            Some(&rows),
            &[("rate", integer_value(0))],
        )
    };
    let zero = |q: &mut Value| as_object_mut(q).insert("offered_rate", integer_value(0));
    let floats = workload_edit("weights", parsed("[1.0, 1.0, 1.0, 1.0]"));
    let no_length = workload_edit("records", integer_value(5));
    let unfit = "the run's workload's weights do not fit in memory";
    let rows: [(&str, QEdit<'_>, Samples<'_>, &str, &str); 5] = [
        (
            "the schedule",
            &|_| {},
            &schedule,
            "sample 1's intended send is off the fixed-interval schedule",
            unfit,
        ),
        (
            "the draw",
            &|_| {},
            &drawn,
            "sample 1's record is not the seeded draw",
            unfit,
        ),
        (
            "a rate of zero",
            &zero,
            &no_rate,
            "the samples header's rate is 0, by which the schedule divides",
            "the samples header's rate is 0, by which the schedule divides",
        ),
        (
            "float weights",
            &floats,
            &standard,
            "the run's workload's weight 0 is no integer from 0 to 18446744073709551615: 1.0",
            unfit,
        ),
        (
            "records with no length",
            &no_length,
            &standard,
            "the run's workload's records have no length: 5",
            "the run's workload's records have no length: 5",
        ),
    ];
    for (name, q, samples, held, one_grant) in rows {
        let alone = Setup {
            q,
            text: samples,
            ..SETUP
        };
        let (result, _) = arranged(&alone);
        assert_eq!(
            result.expect_err(name).sentence().to_string(),
            held,
            "{name}"
        );
        let (result, _) = granting(1, || arranged(&alone));
        assert_eq!(
            result.expect_err(name).sentence().to_string(),
            one_grant,
            "{name}: the samples' reservation alone is granted"
        );
        let (result, _) = granting(0, || arranged(&alone));
        let fault = result.expect_err(name);
        assert_eq!(
            (fault.kind(), fault.sentence().to_string()),
            (
                Kind::Fault,
                "the samples of a run do not fit in memory".to_owned()
            ),
            "{name}"
        );
        let garbled = |run: &Arranged| replaced(&samples(run), 5, "not json");
        let (result, scratch) = arranged(&Setup {
            q,
            text: &garbled,
            ..SETUP
        });
        let name = format!("{case}/{name}");
        assert_prefix(
            &result.expect_err(&name),
            recorded(&name),
            scratch.dir(),
            "is not JSON: ",
            unparsed,
            &name,
        );
    }
    let garbled = |run: &Arranged| replaced(&standard(run), 5, "not json");
    let setup = Setup {
        text: &garbled,
        ..SETUP
    };
    for grants in [0, 1] {
        let (result, _) = granting(grants, || arranged(&setup));
        let refusal = result.expect_err("a line that is no JSON");
        assert_eq!(
            (refusal.kind(), refusal.sentence().to_string()),
            (Kind::Refused, unparsed.to_owned()),
            "{grants} reservations granted"
        );
    }
    let twice = |run: &Arranged| replaced(&replaced(&schedule(run), 3, "not json"), 5, "1 2");
    let (result, scratch) = arranged(&Setup {
        text: &twice,
        ..SETUP
    });
    let name = format!("{case}/the schedule, then two lines that are no JSON");
    assert_prefix(
        &result.expect_err(&name),
        recorded(&name),
        scratch.dir(),
        "is not JSON: ",
        unparsed,
        &name,
    );
}

#[test]
fn a_scratch_path_that_holds_a_double_quote_binds_alike() {
    let rows: [(&str, Setup<'_>, bool); 3] = [
        ("the_bound_samples_of_a_run", SETUP, true),
        (
            "each_state_of_the_samples_path/a name of escaped bytes",
            Setup {
                run: &moved_to_escaped_bytes,
                ..SETUP
            },
            true,
        ),
        (
            "a_file_other_than_the_printed_one_is_refused",
            Setup {
                section: &another_file,
                ..SETUP
            },
            false,
        ),
    ];
    for (name, setup, binds) in rows {
        let (result, run) = arranged_in(Arranged::quoted(), &setup);
        assert!(
            run.dir().to_str().is_some_and(|dir| dir.contains('"')),
            "the run stands under the quoted directory"
        );
        assert_eq!(checked(name, (result, run)).is_ok(), binds, "{name}");
    }
}
