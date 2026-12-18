//! What a firing names of the record that raised it: the cases that hold `Matched` to the rows whose condition is
//! `in` over one report, to the row's signal, the value read there and the one accepted record, and that hold every
//! other firing to none.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    Deltas, Fired, Input, Matched, Reference, at, catalog, controls, evaluate, field, fired,
    report, row, series_of, with_value,
};
use crate::failover::records::VolumeId;
use crate::failover::report::Watermark;
use crate::net::ownership::Shard;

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

/// What `fired`, a firing of `row` over `inputs`, names. The firing names one accepted record of the row's source,
/// the row fired at that record's receive time, and the record's entry or zone part of the firing's series reads
/// the named value at the named field.
fn names_its_record<'f>(row: &Value, inputs: &[Input], fired: &'f Fired) -> &'f Matched {
    let id = &row["id"];
    let matched = fired.matched.as_ref();
    let matched = matched.unwrap_or_else(|| panic!("{id}: the firing names what matched"));
    let records = named(inputs, &row["source"], &matched.reference);
    let [(at_us, view)] = records[..] else {
        panic!("{id}: {:?} names one accepted record", matched.reference);
    };
    assert_eq!(at_us, fired.at_us, "{id}: the record the row fired on");
    let series = series_of(&matched.field, view);
    let scope = series.iter().find(|(key, _)| *key == fired.series);
    let (_, scope) = scope.unwrap_or_else(|| panic!("{id}: the record carries the series"));
    let read = field(view, scope, &matched.field);
    assert_eq!(
        read,
        Some(&matched.value),
        "{id}: the series reads the value"
    );
    matched
}

/// The reference of a firing that names what matched.
fn reference(fired: &Fired) -> &Reference {
    let matched = fired.matched.as_ref();
    &matched.expect("the firing names what matched").reference
}

/// Every shipped row whose condition is `in` over one report, on each value it lists: the row's control history
/// with the signal set to that value fires once, and the firing names the row's signal, that value and one accepted
/// record, the one the row fired on. The rows list 64 values between them, two of them flags, and
/// `store-regression-reconciler` on `log` and on `regression` are two of the 64.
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
            let matched = names_its_record(row, &each, &fired[0]);
            assert_eq!(
                (matched.field.as_str(), &matched.value),
                (signal, value),
                "{id}"
            );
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

/// A report with no refusal, then one report of two entries: a bystander on another shard and volume that reads no
/// refusal, and behind it the entry that reads the refusal `unrestorable` with the cause `clock`. `load-refused`
/// and `load-refused-clock` each fire once, on the second entry's series. Each firing names its row's field, the
/// value that entry reads there and one record, the writer boot's second report: host 1, the boot's nonce and the
/// sequence 2.
#[test]
fn two_rows_that_fire_on_one_record_name_two_fields_and_one_reference() {
    let catalog = catalog();
    let mut bystander = controls::owner();
    bystander.shard = Shard::new(2).unwrap();
    bystander.volume = VolumeId::new("vol-0b").unwrap();
    let mut refused = controls::owner();
    (refused.load_refusal, refused.load_cause) = controls::load_refused_clock().fault;
    let both = controls::Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: vec![bystander, refused],
    };
    let (inputs, unaccepted) = controls::sealed(&[report(controls::owner()), both]);
    assert_eq!(unaccepted, [], "both reports are accepted");
    let second = Reference {
        host: "1".to_owned(),
        boot: format!("\"{}\"", "01".repeat(16)),
        sequence: 2,
    };
    let on = |id: &str, field: &str, value: Value| {
        let row = row(&catalog, id);
        let fired = evaluate(&row, &inputs, Deltas::ResetAware);
        assert_eq!(fired.len(), 1, "{id} fires once");
        let expected = Matched {
            field: field.to_owned(),
            value,
            reference: second.clone(),
        };
        assert_eq!(fired[0].matched.as_ref(), Some(&expected), "{id}");
        names_its_record(&row, &inputs, &fired[0]);
        fired[0].series.clone()
    };
    let on_refusal = on(
        "load-refused",
        "entries.load_refusal",
        json!("unrestorable"),
    );
    let on_cause = on("load-refused-clock", "entries.load_cause", json!("clock"));
    assert_eq!(on_refusal, on_cause, "one entry");
}

/// One report of two entries that read two labels of `load-refused`: `limits` on one shard and volume, and
/// `unrestorable` on another. The row fires once on each entry's series. Each firing names the label its own entry
/// reads, so the two firings name the two labels between them, and both name one record.
#[test]
fn two_entries_of_one_record_each_name_the_label_their_own_series_reads() {
    let row = row(&catalog(), "load-refused");
    let mut limits = controls::owner();
    limits.load_refusal = controls::load_refused().fault;
    let mut unrestorable = controls::owner();
    unrestorable.shard = Shard::new(2).unwrap();
    unrestorable.volume = VolumeId::new("vol-0b").unwrap();
    (unrestorable.load_refusal, unrestorable.load_cause) = controls::load_refused_clock().fault;
    let both = controls::Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: vec![limits, unrestorable],
    };
    let (inputs, unaccepted) = controls::sealed(&[both]);
    assert_eq!(unaccepted, [], "the report is accepted");
    let firings = evaluate(&row, &inputs, Deltas::ResetAware);
    let [first, second] = &firings[..] else {
        panic!("one firing on each entry: {firings:?}");
    };
    assert_ne!(first.series, second.series, "two entries");
    let mut labels =
        [first, second].map(|firing| names_its_record(&row, &inputs, firing).value.as_str());
    labels.sort_unstable();
    assert_eq!(
        labels,
        [Some("limits"), Some("unrestorable")],
        "each entry's own label"
    );
    assert_eq!(reference(first), reference(second), "one record");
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
/// among them.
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
}

/// Two `in` rows over one report, each with its `missing` policy planted as `breach`: a firing on a listed value
/// names the field, the label and its report, as it does under `quiet`, and a firing without a value names nothing.
/// `load-refused` fires on an entry that reads no value at its signal. `store-regression` fires twice over three
/// reports of one writer boot: on the first, whose entry reads `log`, where it names what matched; not on the
/// second, whose entry reads `clear`, a present value the row does not list, which ends the run; and on the third,
/// which omits the entry of the series the row holds, where it names nothing. Over two further reports it fires
/// twice on the second: the first report's one entry reads `clear`, which holds its series with no firing, and the
/// second report omits that entry and holds another, on another shard and volume, that reads `log`. The omitted
/// series' firing names nothing, and the present entry's firing names the field, `log` and the second report.
#[test]
fn a_planted_breach_row_names_a_listed_value_and_nothing_on_a_firing_without_a_value() {
    let catalog = catalog();
    let breach = |id: &str| {
        let mut row = row(&catalog, id);
        assert!(one_report_in(&row), "{id}");
        row["missing"] = "breach".into();
        row
    };
    let unread = fired(&breach("load-refused"), &[report(controls::owner())]);
    assert_eq!(unread.len(), 1, "an unavailable value breaches");
    assert_eq!(unread[0].matched, None);
    let reads = |watermark| {
        let mut entry = controls::owner();
        entry.watermark = watermark;
        report(entry)
    };
    let empty = controls::Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: Vec::new(),
    };
    let regression = breach("store-regression");
    let steps = [reads(Watermark::Log), reads(Watermark::Clear), empty];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!((inputs.len(), unaccepted), (3, vec![]), "three reports");
    let firings = evaluate(&regression, &inputs, Deltas::ResetAware);
    let [listed, omitted] = &firings[..] else {
        panic!("one firing on the listed value and one on the omitted entry: {firings:?}");
    };
    assert_eq!(listed.at_us, at(&inputs[0]), "the report that reads `log`");
    let matched = names_its_record(&regression, &inputs, listed);
    assert_eq!(
        (matched.field.as_str(), &matched.value),
        ("entries.watermark", &json!("log")),
        "a `breach` row names a listed value"
    );
    assert_eq!(
        omitted.at_us,
        at(&inputs[2]),
        "the report that omits the entry"
    );
    assert_eq!(omitted.series, listed.series, "the series the row holds");
    assert_eq!(omitted.matched, None);
    let held = listed.series.clone();
    let mut other = controls::owner();
    other.shard = Shard::new(2).unwrap();
    other.volume = VolumeId::new("vol-0b").unwrap();
    other.watermark = Watermark::Log;
    let steps = [reads(Watermark::Clear), report(other)];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!((inputs.len(), unaccepted), (2, vec![]), "two reports");
    let firings = evaluate(&regression, &inputs, Deltas::ResetAware);
    let (absent, present): (Vec<&Fired>, Vec<&Fired>) =
        firings.iter().partition(|firing| firing.series == held);
    let ([absent], [present]) = (&absent[..], &present[..]) else {
        panic!("one firing on the omitted series and one on the present entry: {firings:?}");
    };
    assert_eq!(absent.at_us, at(&inputs[1]), "the report that omits it");
    assert_eq!(absent.matched, None);
    assert_eq!(present.at_us, at(&inputs[1]), "the same report");
    let matched = names_its_record(&regression, &inputs, present);
    assert_eq!(
        (matched.field.as_str(), &matched.value),
        ("entries.watermark", &json!("log")),
        "the present entry's own label"
    );
}
