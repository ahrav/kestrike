//! What a firing names of the record that raised it: the cases that hold `Matched` to the rows whose condition is
//! `in` over one report, to the row's signal, the value read there and the one accepted record, and that hold every
//! other firing to none.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    Deltas, Fired, Input, Reference, catalog, controls, evaluate, field, fired, report, row,
    series_of, with_value,
};

/// Whether `row` is a row whose firing names what matched: its condition is `in` and its window is one report.
fn one_report_in(row: &Value) -> bool {
    row["condition"]["op"] == "in" && row["window"]["reports"] == 1
}

/// The accepted records of `source` among `inputs` that `reference` names, each with its receive time: those whose
/// view reads the reference's host as its writer's number, the reference's boot as its writer's nonce in quotes
/// and the reference's sequence.
fn named<'i>(inputs: &'i [Input], source: &Value, reference: &Reference) -> Vec<(u64, &'i Value)> {
    let names = |view: &Value| {
        let (host, boot) = (&view["writer"]["host"], &view["writer"]["boot"]);
        host.as_u64()
            .is_some_and(|host| reference.host == host.to_string())
            && boot
                .as_str()
                .is_some_and(|boot| reference.boot == format!("\"{boot}\""))
            && view["sequence"].as_u64() == Some(reference.sequence)
    };
    (inputs.iter())
        .filter_map(|input| match input {
            Input::Record {
                at_us,
                source: of,
                view,
            } if source == of && names(view) => Some((*at_us, view)),
            _ => None,
        })
        .collect()
}

/// The reference of a firing that names what matched.
fn reference(fired: &Fired) -> &Reference {
    let matched = fired.matched.as_ref();
    &matched.expect("the firing names what matched").reference
}

/// Every shipped row whose condition is `in` over one report, on each value it lists: the row's control history
/// with the signal set to that value fires once, and the firing names the row's signal, that value and one accepted
/// record, the one the row fired on, whose entry or zone part of the firing's series reads the value at the signal.
/// The rows list 64 values between them, two of them flags, and `store-regression-reconciler` on `log` and on
/// `regression` are two of the 64.
#[test]
fn a_firing_of_an_in_row_over_one_report_names_its_signal_each_listed_value_and_the_record_that_raised_it()
 {
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let mut pairs = Vec::new();
    for row in rows.iter().filter(|row| one_report_in(row)) {
        let (id, signal) = (row["id"].as_str().unwrap(), row["signal"].as_str().unwrap());
        let control = controls::history(row, row["control"].as_str().unwrap());
        let (inputs, refused) = controls::sealed(&control);
        assert_eq!(refused, [], "{id}: every control record is accepted");
        for value in row["condition"]["values"].as_array().unwrap() {
            let each = with_value(&inputs, signal, value);
            let fired = evaluate(row, &each, Deltas::ResetAware);
            assert_eq!(fired.len(), 1, "{id} fires once on {value}");
            let matched = fired[0].matched.as_ref();
            let matched = matched.unwrap_or_else(|| panic!("{id} on {value} names what matched"));
            assert_eq!(
                (matched.field.as_str(), &matched.value),
                (signal, value),
                "{id}"
            );
            let records = named(&each, &row["source"], &matched.reference);
            let [(at_us, view)] = records[..] else {
                panic!(
                    "{id} on {value}: {:?} names one accepted record",
                    matched.reference
                );
            };
            assert_eq!(at_us, fired[0].at_us, "{id}: the record the row fired on");
            let series = series_of(signal, view);
            let scope = series.iter().find(|(key, _)| *key == fired[0].series);
            let (_, scope) = scope.unwrap_or_else(|| panic!("{id}: the record carries the series"));
            assert_eq!(field(view, scope, signal), Some(value), "{id}");
            pairs.push((id, value));
        }
    }
    assert_eq!(pairs.len(), 64, "the values the rows list");
    let flags = pairs.iter().filter(|(_, value)| value.is_boolean());
    assert_eq!(flags.count(), 2, "the flags among them");
    for label in [json!("log"), json!("regression")] {
        assert!(
            pairs.contains(&("store-regression-reconciler", &label)),
            "{label}"
        );
    }
}

/// One report whose entry reads the refusal `unrestorable` with the cause `clock`: `load-refused` and
/// `load-refused-clock` each fire once on it, each names its own field and value, and both name the one record.
#[test]
fn two_rows_that_fire_on_one_record_name_two_fields_and_one_reference() {
    let catalog = catalog();
    let mut entry = controls::owner();
    (entry.load_refusal, entry.load_cause) = controls::load_refused_clock().fault;
    let steps = [report(entry)];
    let [refused, clock] = ["load-refused", "load-refused-clock"].map(|id| {
        let fired = fired(&row(&catalog, id), &steps);
        assert_eq!(fired.len(), 1, "{id} fires once");
        fired[0]
            .matched
            .clone()
            .expect("the firing names what matched")
    });
    assert_eq!(
        (refused.field.as_str(), &refused.value),
        ("entries.load_refusal", &json!("unrestorable"))
    );
    assert_eq!(
        (clock.field.as_str(), &clock.value),
        ("entries.load_cause", &json!("clock"))
    );
    assert_eq!(refused.reference, clock.reference);
    assert_eq!(
        refused.reference.sequence, 1,
        "the writer boot's first report"
    );
}

/// Two writer boots of one host each seal a first report, sequence 1, that reads a refusal on the same entry, and
/// the first boot's second report reads none between them. `load-refused` fires at two onsets of the entry's one
/// series: the report with no refusal ends the run and clears the latch, and the second boot's report is accepted
/// under that boot's own highest sequence. The two firings name references that differ in the boot alone, so a
/// writer host and a sequence without the boot name two records.
#[test]
fn two_boots_that_count_from_one_give_two_references_that_differ_in_the_boot() {
    let boot = |boot| controls::Step::Boot { host: 1, boot };
    let reads = |refusal| {
        let mut entry = controls::owner();
        entry.load_refusal = refusal;
        report(entry)
    };
    let refusal = controls::load_refused().fault;
    let steps = [
        boot(1),
        reads(refusal),
        reads(None),
        boot(2),
        reads(refusal),
    ];
    let fired = fired(&row(&catalog(), "load-refused"), &steps);
    let [first, second] = &fired[..] else {
        panic!("one firing at each onset: {fired:?}");
    };
    assert_eq!(first.series, second.series, "one series");
    let (first, second) = (reference(first), reference(second));
    assert_eq!(
        (&first.host, first.sequence),
        (&second.host, second.sequence)
    );
    assert_eq!(first.sequence, 1, "each boot counts from 1");
    assert_eq!(first.boot, format!("\"{}\"", "01".repeat(16)));
    assert_eq!(second.boot, format!("\"{}\"", "02".repeat(16)));
}

/// Every shipped row that is no `in` row over one report fires once on its control history and names nothing that
/// matched: a `delta` row, the `absent` row, a `positive` row and an `in` row over a run of several reports are
/// among them. An `in` row over one report whose `missing` policy is planted as `breach` fires on an entry that
/// reads no value at its signal and names none either.
#[test]
fn a_firing_of_every_other_kind_names_nothing_that_matched() {
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let mut kinds = BTreeSet::new();
    for row in rows.iter().filter(|row| !one_report_in(row)) {
        let id = row["id"].as_str().unwrap();
        let fired = fired(
            row,
            &controls::history(row, row["control"].as_str().unwrap()),
        );
        assert_eq!(fired.len(), 1, "{id} fires once on its control");
        assert_eq!(fired[0].matched, None, "{id}");
        let run = row["window"]["reports"].as_u64().is_some_and(|n| n > 1);
        kinds.insert((row["condition"]["op"].as_str().unwrap(), run));
    }
    for kind in [
        ("delta", false),
        ("absent", false),
        ("positive", false),
        ("in", true),
    ] {
        assert!(kinds.contains(&kind), "{kind:?}: {kinds:?}");
    }
    let mut breach = row(&catalog, "load-refused");
    assert!(one_report_in(&breach));
    breach["missing"] = "breach".into();
    let fired = fired(&breach, &[report(controls::owner())]);
    assert_eq!(fired.len(), 1, "an unavailable value breaches");
    assert_eq!(fired[0].matched, None);
}
