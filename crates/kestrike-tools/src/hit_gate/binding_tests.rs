use std::fs;
use std::sync::LazyLock;

use super::{Bound, bound_samples};
use crate::hit_gate::run_support::{
    EPISODE, Run, as_object, as_object_mut, as_text, assert_prefix, assert_refusal, assert_samples,
    at, at_mut, body, number, parsed, text, weights,
};
use crate::hit_gate::statistics::tests::granting;
use crate::hit_gate::test_support::{MAIN, RATE, REQUESTS, SEED, document};
use crate::hit_gate::{Kind, Refusal, draw};
use crate::json::{self, Object, Value};

static RECORDED: LazyLock<Value> = LazyLock::new(|| parsed(include_str!("binding_recorded.json")));

fn recorded(name: &str) -> &'static Value {
    let key = format!("binding/{name}");
    at(at(&RECORDED, "cases"), &key)
}

type Edit<'a, T> = &'a dyn Fn(&mut T, &Run);
type Samples<'a> = &'a dyn Fn(&Run) -> String;
type QEdit<'a> = &'a dyn Fn(&mut Value);

struct Setup<'a> {
    q: QEdit<'a>,
    text: Samples<'a>,
    count: u64,
    observed: usize,
    section: Edit<'a, Object>,
    run: Edit<'a, Object>,
}

fn standard(run: &Run) -> String {
    run.samples_text(200, text("none"), None, &[])
}

const SETUP: Setup<'static> = Setup {
    q: &|_| {},
    text: &standard,
    count: REQUESTS,
    observed: 1,
    section: &|_, _| {},
    run: &|_, _| {},
};

fn arranged(setup: &Setup<'_>) -> (Result<Bound, Refusal>, Run) {
    let mut run = Run::new();
    (setup.q)(run.q_mut());
    let samples = (setup.text)(&run);
    let (mut section, mut written) = if setup.observed == 1 {
        run.bind(&samples, setup.count)
    } else {
        let written = run.write_run(EPISODE, MAIN, &samples, setup.count, setup.observed);
        let path = run.receipt_path(EPISODE, "client");
        let receipt = parsed(&fs::read_to_string(path).expect("the receipt reads"));
        (as_object(at(&receipt, "hardware")).clone(), written)
    };
    (setup.section)(&mut section, &run);
    (setup.run)(&mut written, &run);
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
}

fn check(name: &str, setup: &Setup<'_>) -> Result<Bound, Refusal> {
    let (result, run) = arranged(setup);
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

fn three_a_second(q: &mut Value) {
    as_object_mut(q).insert("offered_rate", number(3));
    as_object_mut(at_mut(q, "protocol")).insert("requests", number(5));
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
        let header = [("rate", number(3)), ("requests", number(5))];
        let samples = |run: &Run| run.samples_text(200, text("none"), Some(&rows), &header);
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
    let manifest = Value::Array(manifest_weights().into_iter().map(number).collect());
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
                    &[("rate", number(1000))],
                )
            },
            REQUESTS,
            "another rate, request count or seed",
        ),
        (
            "another seed",
            &|run| run.samples_text(200, text("none"), None, &[("seed", number(SEED + 1))]),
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
                    &[("requests", number(10))],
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

fn with_sample(sample: &str) -> impl Fn(&Run) -> String {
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
            format!("[{t}, {t}, {t}, {}, 4, \"hit\", 0]", t + 5),
            "is not",
        ),
        (
            "an intended send off the schedule",
            format!("[{0}, {0}, {0}, {1}, {d}, \"hit\", 0]", t + 1, t + 5),
            "off the fixed-interval",
        ),
        (
            "a record other than the draw",
            format!("[{t}, {t}, {t}, {}, {}, \"hit\", 0]", t + 5, (d + 1) % 4),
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
            first_observed(section).insert("detail", number(7));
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

#[test]
fn a_file_other_than_the_printed_one_is_refused() {
    let setup = Setup {
        section: &|_, run| {
            fs::write(run.dir().join(format!("{EPISODE}.samples")), "[]\n")
                .expect("the file is written");
        },
        ..SETUP
    };
    check("a_file_other_than_the_printed_one_is_refused", &setup).expect_err("another file");
}

fn samples_at(value: Value) -> impl Fn(&mut Object, &Run) {
    move |written, _| written.insert("samples", value.clone())
}

fn inputs(value: Value) -> impl Fn(&mut Object, &Run) {
    move |section, _| first_case(section).insert("inputs", value.clone())
}

#[test]
fn each_state_of_the_samples_path() {
    let collected = |written: &mut Object, run: &Run| {
        let copy = run.dir().join("collected.samples");
        fs::rename(run.dir().join(format!("{EPISODE}.samples")), &copy).expect("the file moves");
        written.insert(
            "samples",
            text(copy.to_str().expect("the scratch path is UTF-8")),
        );
    };
    let absent = |written: &mut Object, run: &Run| {
        let path = run.dir().join("absent");
        written.insert(
            "samples",
            text(path.to_str().expect("the scratch path is UTF-8")),
        );
    };
    let directory = |written: &mut Object, run: &Run| {
        written.insert(
            "samples",
            text(run.dir().to_str().expect("the scratch path is UTF-8")),
        );
    };
    let no_inputs = |section: &mut Object, _: &Run| {
        first_case(section).remove("inputs");
    };
    let empty = samples_at(text(""));
    let three = samples_at(number(3));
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
    let header = |run: &Run| replaced(&standard(run), 0, "not json");
    let sample = |run: &Run| replaced(&standard(run), 2, "not json");
    let late = |run: &Run| replaced(&replaced(&standard(run), 1, "[]"), 3, "not json");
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
    let samples = |run: &Run| replaced(&standard(run), 1, &line);
    let setup = Setup {
        text: &samples,
        ..SETUP
    };
    check("a_sample_sent_before_the_first_is_off_the_schedule", &setup)
        .expect_err("an earlier send");
}

fn printed(count: String) -> impl Fn(&mut Object, &Run) {
    move |section, _| {
        let observed = first_observed(section);
        let detail = as_text(observed.get("detail").expect("the line holds its detail")).replacen(
            &format!("samples {REQUESTS} "),
            &format!("samples {count} "),
            1,
        );
        observed.insert("detail", text(&detail));
    }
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
        assert_eq!(result.is_ok(), binds, "{name}");
    }
}

/// A header whose `previous` is an integer of 64 ones binds, since the integer's text is 64 lowercase
/// hex digits, and the bound header keeps the integer.
#[test]
fn an_integer_predecessor_of_64_digits_passes_the_header() {
    let ones = parsed(&"1".repeat(64));
    let samples = |run: &Run| run.samples_text(200, ones.clone(), None, &[]);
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
    let samples =
        |run: &Run| run.samples_text(200, text("none"), Some(""), &[("requests", number(0))]);
    let setup = Setup {
        q: &|q| as_object_mut(at_mut(q, "protocol")).insert("requests", number(0)),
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
}

#[test]
fn a_rate_of_zero_is_a_fault() {
    let samples = |run: &Run| {
        let rows = "[0,0,0,0,0,\"hit\",0]\n".repeat(25_000);
        run.samples_text(200, text("none"), Some(&rows), &[("rate", number(0))])
    };
    let setup = Setup {
        q: &|q| as_object_mut(q).insert("offered_rate", number(0)),
        text: &samples,
        ..SETUP
    };
    check("a_rate_of_zero_is_a_fault", &setup).expect_err("a rate of 0");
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
        check(&name, &setup).expect_err(&name);
        assert_eq!(fault_of(&name, &setup), sentence, "{name}");
    }
}

#[test]
fn a_case_or_an_observed_entry_that_is_no_object_is_a_fault() {
    let observed = |section: &mut Object, _: &Run| {
        let Some(Value::Array(observed)) = first_case(section).get_mut("observed") else {
            panic!("the case holds its observed lines");
        };
        observed.insert(0, text("x"));
    };
    let case = |section: &mut Object, _: &Run| {
        let Some(Value::Array(cases)) = section.get_mut("cases") else {
            panic!("the section holds its cases");
        };
        cases.insert(0, text("x"));
    };
    let rows: [(&str, Edit<'_, Object>, Option<&str>); 6] = [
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
            &|section, _| section.insert("cases", number(3)),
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
            &|section, _| first_case(section).insert("observed", number(3)),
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
    let edit = workload_edit("records", number(5));
    let setup = Setup { q: &edit, ..SETUP };
    check("records_with_no_length_are_a_fault", &setup).expect_err("records of no length");
    assert_eq!(
        fault_of("records", &setup),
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
        let name = format!("a_qualification_that_lacks_a_key_is_a_fault/{name}");
        check(&name, &setup).expect_err(&name);
    }
    let after: [(&str, Edit<'_, Object>); 2] = [("cell", &|_, _| {}), ("workloads", &|_, _| {})];
    for (key, _) in after {
        let mut run = Run::new();
        let samples = standard(&run);
        let written = run.write_run(EPISODE, MAIN, &samples, REQUESTS, 1);
        let receipt = parsed(
            &fs::read_to_string(run.receipt_path(EPISODE, "client")).expect("the receipt reads"),
        );
        let section = as_object(at(&receipt, "hardware")).clone();
        as_object_mut(run.q_mut()).remove(key);
        let fault = bound_samples(&section, &written, as_object(run.q()), SEED).expect_err(key);
        let name = format!("a_qualification_that_lacks_a_key_is_a_fault/{key}");
        assert_refusal(&fault, recorded(&name), run.dir(), &name);
        assert_eq!(
            fault.sentence().to_string(),
            format!("qualification.{key} is missing")
        );
    }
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
    assert!(
        granting(1, || arranged(&SETUP)).0.is_ok(),
        "one granted reservation holds the samples"
    );
}
