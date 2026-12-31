//! What a firing names of the record that raised it: the cases that hold `Matched` to the rows whose condition is
//! `in` over one report, to the row's signal, the value read there and the one accepted record, and that hold every
//! other firing to none. The last cases hold what a firing over a run names: each record of the run by writer host,
//! writer boot and sequence, for every row whose run condition counts a window of several reports, and none for
//! every other row.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    Deltas, Fired, Input, Matched, RUNS, Reference, accepted, at, catalog, controls, evaluate,
    field, fired, part, report, retime, row, series_of, tagged, with_value,
};
use crate::failover::records::VolumeId;
use crate::failover::report::status::StoreAlarm;
use crate::failover::report::{Health, Phase, VolumeEntry, Watermark};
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
/// record that triggered the firing.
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
            assert_eq!(fired[0].window, [], "{id}: a window of one report");
            let matched = names_its_record(row, &each, &fired[0]);
            assert_eq!(
                (matched.field.as_str(), &matched.value),
                (signal, value),
                "{id}"
            );
            pairs.push((id, value));
        }
    }
    assert_eq!(pairs.len(), 81, "the values the rows list");
    let flags = pairs.iter().filter(|(_, value)| value.is_boolean());
    assert_eq!(flags.count(), 3, "the flags among them");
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
    (
        refused.load_refusal,
        refused.load_cause,
        refused.clock_class,
    ) = controls::load_refused_clock().fault;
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

/// `load-refused-clock` over an entry of each class. One report carries one entry that reads the refusal
/// `unrestorable` with the cause `clock` and one of the four classes. The row fires once on that entry's series
/// whatever the class, its firing names the field `entries.load_cause`, the value `clock` and the one record, and
/// the record's entry reads the class's label at `entries.clock_class`. The row stays quiet over the same entry
/// with the cause `saved`, which names no class. A view that folds the class into the cause's label, or a codec
/// that loses the cause beside a class, silences the row for that class.
#[test]
fn the_clock_row_fires_once_over_an_entry_of_each_class_and_the_record_reads_the_class() {
    use crate::failover::report::ClockClass;
    let row = row(&catalog(), "load-refused-clock");
    let (refusal, cause, _) = controls::load_refused_clock().fault;
    let classes = [
        (ClockClass::MissingInput, "missing-input"),
        (ClockClass::WriterOrder, "writer-order"),
        (ClockClass::Contract, "contract"),
        (ClockClass::Other, "other"),
    ];
    for (class, label) in classes {
        let mut refused = controls::owner();
        (
            refused.load_refusal,
            refused.load_cause,
            refused.clock_class,
        ) = (refusal, cause, Some(class));
        let (inputs, unaccepted) = controls::sealed(&[report(refused)]);
        assert_eq!(unaccepted, [], "{label}: the report is accepted");
        let firings = evaluate(&row, &inputs, Deltas::ResetAware);
        let [firing] = &firings[..] else {
            panic!("{label}: one firing, {firings:?}");
        };
        let matched = names_its_record(&row, &inputs, firing);
        assert_eq!(
            (matched.field.as_str(), &matched.value),
            ("entries.load_cause", &json!("clock")),
            "{label}"
        );
        let Input::Record { view, .. } = &inputs[0] else {
            panic!("{label}: a report")
        };
        assert_eq!(view["entries"][0]["clock_class"], json!(label));
    }
    let mut saved = controls::owner();
    (saved.load_refusal, saved.load_cause, saved.clock_class) =
        controls::load_refused_clock().clean;
    let (inputs, unaccepted) = controls::sealed(&[report(saved)]);
    assert_eq!(unaccepted, [], "the report is accepted");
    assert_eq!(evaluate(&row, &inputs, Deltas::ResetAware), []);
    let Input::Record { view, .. } = &inputs[0] else {
        panic!("a report")
    };
    assert_eq!(view["entries"][0]["clock_class"], Value::Null);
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
    (
        unrestorable.load_refusal,
        unrestorable.load_cause,
        unrestorable.clock_class,
    ) = controls::load_refused_clock().fault;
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

/// Two writer boots of one host each seal a first report, sequence 1, that reads a refusal on the same entry,
/// `limits` under the first boot and `unrestorable` under the second, and the first boot's second report reads none
/// between them. `load-refused` fires at two onsets of the entry's one series: the report with no refusal ends the
/// run and clears the latch, and the second boot's report is accepted under that boot's own highest sequence. Each
/// firing names its own report and the label that report reads, so the second onset names nothing of the first.
/// The two firings name references that differ in the boot alone, so a writer host and a sequence without the boot
/// name two records.
#[test]
fn two_boots_that_count_from_one_give_two_references_that_differ_in_the_boot() {
    let row = row(&catalog(), "load-refused");
    let boot = |boot| controls::Step::Boot { host: 1, boot };
    let reads = |refusal| {
        let mut entry = controls::owner();
        entry.load_refusal = refusal;
        report(entry)
    };
    let (unrestorable, ..) = controls::load_refused_clock().fault;
    let steps = [
        boot(1),
        reads(controls::load_refused().fault),
        reads(None),
        boot(2),
        reads(unrestorable),
    ];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!(unaccepted, [], "every report is accepted");
    let fired = evaluate(&row, &inputs, Deltas::ResetAware);
    let [first, second] = &fired[..] else {
        panic!("one firing at each onset: {fired:?}");
    };
    assert_eq!(first.series, second.series, "one series");
    let labels =
        [first, second].map(|firing| names_its_record(&row, &inputs, firing).value.as_str());
    assert_eq!(
        labels,
        [Some("limits"), Some("unrestorable")],
        "each onset's own label"
    );
    let (first, second) = (reference(first), reference(second));
    assert_eq!(
        (&first.host, first.sequence),
        (&second.host, second.sequence)
    );
    assert_eq!(first.sequence, 1, "each boot counts from 1");
    assert_eq!(first.boot, format!("\"{}\"", "01".repeat(16)));
    assert_eq!(second.boot, format!("\"{}\"", "02".repeat(16)));
}

/// Two writer hosts under one boot nonce each seal a first report, sequence 1, that reads a refusal on an entry of
/// the same shard and volume, `limits` on host 1 and `unrestorable` on host 2. `load-refused` fires once on each
/// host's series: the evaluator keeps a highest sequence for each pair of writer host and writer boot, so the
/// second host's report is accepted beside the first's. Each firing names its own report and the label that report
/// reads: the firing that names host 1 names `limits`, and the firing that names host 2 names `unrestorable`. The
/// two references differ in the host alone, so a writer boot and a sequence without the host name two records.
#[test]
fn two_hosts_under_one_boot_nonce_give_two_references_that_differ_in_the_host() {
    let row = row(&catalog(), "load-refused");
    let sealed_by = |host, refusal| {
        let mut refused = controls::owner();
        refused.load_refusal = refusal;
        controls::Step::Report {
            host,
            state: Box::new(controls::host_state()),
            entries: vec![refused],
        }
    };
    let (unrestorable, ..) = controls::load_refused_clock().fault;
    let steps = [
        controls::Step::Boot { host: 2, boot: 1 },
        sealed_by(1, controls::load_refused().fault),
        sealed_by(2, unrestorable),
    ];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!(unaccepted, [], "both reports are accepted");
    let fired = evaluate(&row, &inputs, Deltas::ResetAware);
    let [first, second] = &fired[..] else {
        panic!("one firing on each host's series: {fired:?}");
    };
    assert_ne!(first.series, second.series, "two series");
    let mut named = [first, second].map(|firing| {
        let matched = names_its_record(&row, &inputs, firing);
        (matched.reference.host.as_str(), matched.value.as_str())
    });
    named.sort_unstable();
    assert_eq!(
        named,
        [("1", Some("limits")), ("2", Some("unrestorable"))],
        "each host's own label"
    );
    let (first, second) = (reference(first), reference(second));
    assert_eq!(
        (&first.boot, first.sequence),
        (&second.boot, second.sequence)
    );
    assert_eq!(first.sequence, 1, "each host counts from 1");
}

/// Every shipped row that is no `in` row over one report fires once on its control history and names nothing that
/// matched: a `delta` row, the `absent` row, a `positive` row and an `in` row over a run of several reports are
/// among them. What the firing names of its run follows the row's window, as the catalog states it: a row whose
/// window is one report or a span of microseconds names no record, and a row whose window is several reports,
/// each a row under a run condition, names that many accepted records of its source, and one more under `flat`,
/// whose run opens on a baseline. The records are named oldest first, each once, and the last is the record the
/// row fired on.
#[test]
fn a_firing_of_every_other_kind_names_nothing_that_matched() {
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let mut kinds = BTreeSet::new();
    let mut over_runs = 0;
    for row in rows.iter().filter(|row| !one_report_in(row)) {
        let id = row["id"].as_str().unwrap();
        let history = controls::history(row, row["control"].as_str().unwrap());
        let inputs = accepted(id, &history);
        let fired = evaluate(row, &inputs, Deltas::ResetAware);
        assert_eq!(fired.len(), 1, "{id} fires once on its control");
        assert_eq!(fired[0].matched, None, "{id}");
        let op = row["condition"]["op"].as_str().unwrap();
        let several = row["window"]["reports"].as_u64().filter(|n| *n > 1);
        let run = several.is_some();
        kinds.insert((op, run));
        let Some(window) = several else {
            assert_eq!(fired[0].window, [], "{id}: no run of several reports");
            continue;
        };
        assert!(RUNS.contains(&op), "{id}: a window of several reports");
        let records = window + u64::from(op == "flat");
        let times: Vec<u64> = (fired[0].window.iter())
            .map(
                |reference| match named(&inputs, &row["source"], reference)[..] {
                    [(at_us, _)] => at_us,
                    _ => panic!("{id}: {reference:?} names one accepted record"),
                },
            )
            .collect();
        assert_eq!(times.len() as u64, records, "{id}: the run's records");
        assert!(times.is_sorted_by(|a, b| a < b), "{id}: oldest first");
        assert_eq!(times.last(), Some(&fired[0].at_us), "{id}: its last");
        over_runs += 1;
    }
    assert_eq!(over_runs, 26, "the rows over a run of several reports");
    for kind in [
        ("delta", false),
        ("absent", false),
        ("positive", false),
        ("in", true),
    ] {
        assert!(kinds.contains(&kind), "{kind:?}: {kinds:?}");
    }
}

/// `status-absent` fires on its control history at an instant with no record, where the evaluator has no record to
/// name. Over two statuses of one zone, the second received more than the row's window behind the first, it fires
/// at the second status: the evaluator judges the zone's absence before the arriving status refreshes it. That
/// firing is raised with an accepted record at hand and names nothing either.
#[test]
fn an_absence_that_an_arriving_record_raises_names_nothing() {
    let absent = row(&catalog(), "status-absent");
    let window = absent["window"]["us"].as_u64().unwrap();
    let (mut inputs, unaccepted) = controls::sealed(&[tagged(1, 0), tagged(2, 0)]);
    assert_eq!((inputs.len(), unaccepted), (2, vec![]), "two statuses");
    let late = at(&inputs[0]) + window + 1;
    retime(&mut inputs[1], late);
    let firings = evaluate(&absent, &inputs, Deltas::ResetAware);
    let [raised] = &firings[..] else {
        panic!("one firing, at the late status: {firings:?}");
    };
    assert_eq!(raised.at_us, late, "the status that arrives late");
    assert_eq!(raised.matched, None);
}

/// Two `in` rows over one report, each with its `missing` policy planted as `breach`: a firing on a listed value
/// names the field, the label and its report, as it does under `quiet`, and a firing without a value names nothing.
/// `load-refused` fires on an entry that reads no value at its signal. `store-regression` fires twice over three
/// reports of one writer boot: on the first, whose entry reads `log`, where it names what matched; not on the
/// second, whose entry reads `clear`, a present value the row does not list, which ends the run; and on the third,
/// which omits the entry of the series the row holds, where it names nothing. Over two further reports it fires
/// twice on the second: the first report's one entry reads `clear`, which holds its series with no firing, and the
/// second report omits that entry and holds another, on another shard of the same volume, that reads `log`. The
/// omitted series' firing names nothing, and the present entry's firing names the field, `log` and the second
/// report. The two entries differ in the shard alone, so the shard tells their series apart.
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
    let held = &listed.series;
    let mut other = controls::owner();
    other.shard = Shard::new(2).unwrap();
    other.watermark = Watermark::Log;
    let steps = [reads(Watermark::Clear), report(other)];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!((inputs.len(), unaccepted), (2, vec![]), "two reports");
    let firings = evaluate(&regression, &inputs, Deltas::ResetAware);
    let (absent, present): (Vec<&Fired>, Vec<&Fired>) =
        firings.iter().partition(|firing| firing.series == *held);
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

/// `load-refused` with its `missing` policy planted as `breach`, over one report of two entries: one that reads
/// `limits`, on shard 1 and volume `vol-0a`, and one that reads no refusal, on shard 2 and volume `vol-0b`. The case
/// runs two histories of one report each, which hold the two entries in either order. In each the row fires once
/// on each entry's series at that report. The firing on the first entry's series names the field, `limits` and the
/// report. The firing on the second entry's series, which the unread value raised, names nothing: a firing takes
/// nothing from another entry of its record, whichever of the two the record holds first. Each firing is picked
/// by its series, which the case writes out as the evaluator keys an entry: the writer host, the shard and the
/// volume in quotes.
#[test]
fn a_planted_breach_row_names_nothing_for_an_unread_entry_beside_one_that_reads_a_listed_value() {
    const LIMITS: &str = "1/1/\"vol-0a\"";
    const UNREAD: &str = "1/2/\"vol-0b\"";
    let mut row = row(&catalog(), "load-refused");
    assert!(one_report_in(&row));
    row["missing"] = "breach".into();
    let mut limits = controls::owner();
    limits.load_refusal = controls::load_refused().fault;
    let mut unread = controls::owner();
    unread.shard = Shard::new(2).unwrap();
    unread.volume = VolumeId::new("vol-0b").unwrap();
    for entries in [vec![limits, unread], vec![unread, limits]] {
        let both = controls::Step::Report {
            host: 1,
            state: Box::new(controls::host_state()),
            entries,
        };
        let (inputs, unaccepted) = controls::sealed(&[both]);
        assert_eq!((inputs.len(), unaccepted), (1, vec![]), "one report");
        let firings = evaluate(&row, &inputs, Deltas::ResetAware);
        assert_eq!(firings.len(), 2, "one firing on each entry: {firings:?}");
        let on = |series: &str| {
            let found = firings.iter().find(|firing| firing.series == series);
            found.unwrap_or_else(|| panic!("a firing on {series}: {firings:?}"))
        };
        let matched = names_its_record(&row, &inputs, on(LIMITS));
        assert_eq!(
            (matched.field.as_str(), &matched.value),
            ("entries.load_refusal", &json!("limits")),
            "the entry that reads a listed value"
        );
        let Input::Record { view, .. } = &inputs[0] else {
            panic!("a record");
        };
        let entries = view["entries"].as_array().expect("the report's entries");
        let of_unread = |entry: &&Value| entry["shard"] == 2 && entry["volume"] == "vol-0b";
        let entry = entries.iter().find(of_unread);
        let read = &entry.expect("the report carries the second entry")["load_refusal"];
        assert!(read.is_null(), "no refusal: {read:?}");
        assert_eq!(on(UNREAD).matched, None, "nothing of the other entry");
    }
}

/// `store-regression` with its `missing` policy planted as `breach` and a `where` planted on the record's `health`,
/// over three reports of one writer boot: an unhealthy report whose entry reads `log`, a report outside the `where`
/// that omits the entry and reads `healthy`, a value the contract lists and the `where` does not, and an unhealthy
/// report that omits the entry. The row fires on the first report, where it names the field, `log` and that report.
/// The second report ends the run of the series it omits, so the third starts a second firing on the omitted entry.
/// That series last read `log`, and the firing names nothing of that reading.
#[test]
fn an_omitted_entry_whose_series_last_read_a_listed_value_fires_again_and_names_nothing() {
    let mut row = row(&catalog(), "store-regression");
    assert!(one_report_in(&row));
    row["missing"] = "breach".into();
    row["where"] = json!([{"field": "health", "in": ["unhealthy"]}]);
    let sealed_with = |health, entries| {
        let mut state = controls::host_state();
        state.health = health;
        controls::Step::Report {
            host: 1,
            state: Box::new(state),
            entries,
        }
    };
    let mut entry = controls::owner();
    entry.watermark = Watermark::Log;
    let unhealthy = Some(Health::Unhealthy);
    let steps = [
        sealed_with(unhealthy, vec![entry]),
        sealed_with(Some(Health::Healthy), Vec::new()),
        sealed_with(unhealthy, Vec::new()),
    ];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!((inputs.len(), unaccepted), (3, vec![]), "three reports");
    let firings = evaluate(&row, &inputs, Deltas::ResetAware);
    let [listed, omitted] = &firings[..] else {
        panic!("one firing on the listed value and one on the later omission: {firings:?}");
    };
    assert_eq!(listed.at_us, at(&inputs[0]), "the report that reads `log`");
    let matched = names_its_record(&row, &inputs, listed);
    assert_eq!(
        (matched.field.as_str(), &matched.value),
        ("entries.watermark", &json!("log"))
    );
    assert_eq!(
        omitted.at_us,
        at(&inputs[2]),
        "the omission inside the `where`"
    );
    assert_eq!(omitted.series, listed.series, "the series that read `log`");
    assert_eq!(omitted.matched, None, "nothing of the last reading");
}

/// `store-regression-reconciler` with a guard planted on the completeness flag `zones.flags.store`, over three
/// statuses of one zone and one writer boot, sealed at the ticks 7, 8 and 9 under the writer's sequences 1, 2 and
/// 3: a tick that read the store in part and reads `log`, a tick that read it in part and reads `clear`, and a
/// whole tick that reads `regression`. The row fires once, on the first status: a record the guard matches that
/// reads a listed value is evaluated as any other record, and its firing names the field, `log` and that status by
/// the writer's sequence 1, which no tick of the history equals. The second status, which the guard matches and
/// whose value the row does not list, is held and leaves the run as it stands, so the third starts no second
/// firing. The shipped row, which has no guard, ends its run on the second status and fires again on the third:
/// its first firing names `log` and the first status, and its second firing, inside the same writer boot and on
/// the same series, names `regression` and the third status, sequence 3, and nothing of the first.
#[test]
fn a_planted_completeness_guard_evaluates_a_listed_value_and_its_firing_names_what_matched() {
    let shipped = row(&catalog(), "store-regression-reconciler");
    assert!(one_report_in(&shipped));
    let mut guarded = shipped.clone();
    guarded["guard"] = json!([{"field": "zones.flags.store", "in": [false]}]);
    let status = |tick, alarm, whole| {
        let mut part = part(1, tick);
        part.store.alarm = alarm;
        part.flags.store = whole;
        controls::Step::Status(vec![part])
    };
    let steps = [
        status(7, StoreAlarm::Log, false),
        status(8, StoreAlarm::Clear, false),
        status(9, StoreAlarm::Regression, true),
    ];
    let (inputs, unaccepted) = controls::sealed(&steps);
    assert_eq!((inputs.len(), unaccepted), (3, vec![]), "three statuses");
    let firings = evaluate(&guarded, &inputs, Deltas::ResetAware);
    let [in_part] = &firings[..] else {
        panic!("one firing, on the first status: {firings:?}");
    };
    assert_eq!(in_part.at_us, at(&inputs[0]), "the tick that read in part");
    let matched = names_its_record(&guarded, &inputs, in_part);
    assert_eq!(
        (matched.field.as_str(), &matched.value),
        ("zones.store.alarm", &json!("log")),
        "a guarded record that reads a listed value"
    );
    assert_eq!(matched.reference.sequence, 1, "the sequence, not tick 7");
    let unguarded = evaluate(&shipped, &inputs, Deltas::ResetAware);
    let [first, again] = &unguarded[..] else {
        panic!("the row with no guard fires twice: {unguarded:?}");
    };
    assert_eq!(first.series, again.series, "one series");
    let named = [(first, 0, "log", 1), (again, 2, "regression", 3)];
    for (firing, status, label, sequence) in named {
        assert_eq!(firing.at_us, at(&inputs[status]), "{label}");
        let matched = names_its_record(&shipped, &inputs, firing);
        assert_eq!(
            (matched.value.as_str(), matched.reference.sequence),
            (Some(label), sequence),
            "the status the firing names"
        );
    }
    assert_eq!(reference(first).boot, reference(again).boot, "one boot");
}

/// The reference of the report that host 1 sealed at `sequence` under its writer boot `boot`, written as the
/// fixture writer seals it: each boot of a host counts its reports from 1, and the boot `n` carries the nonce of
/// sixteen bytes `n`, which the contract view prints as hexadecimal digits in quotes.
fn sealed_by(boot: u8, sequence: u64) -> Reference {
    Reference {
        host: "1".to_owned(),
        boot: format!("\"{}\"", format!("{boot:02x}").repeat(16)),
        sequence,
    }
}

/// `fresh-refused` fires on the third consecutive report of a refused first acquisition, and its firing names the
/// three reports. The history is five reports of host 1: one whose entry reads the clean twin's next step, which
/// stands outside the row's filter, then four that read the refusal, the first of them under the writer boot 1
/// and the others under boot 2, which counts from 1 again. The row fires once, on the third refused report, and
/// names the reports of its run oldest first: sequence 2 of boot 1, then sequences 1 and 2 of boot 2. The report
/// outside the filter and the fourth refused report, behind the firing, are named nowhere. Two of the three
/// reports carry one sequence and differ in the boot, so a firing that named sequences without the boot would name
/// two reports for one. A firing that names the last report of the window alone names one reference here.
#[test]
fn a_firing_of_fresh_refused_names_the_three_reports_of_its_window_by_host_boot_and_sequence() {
    let row = row(&catalog(), "fresh-refused");
    assert_eq!(row["window"], json!({"reports": 3}), "the row's window");
    let twin = controls::fresh_refused();
    let reads = |recovery| {
        report(VolumeEntry {
            recovery,
            tenure: None,
            serving: None,
            ..controls::owner()
        })
    };
    let boot = |boot| controls::Step::Boot { host: 1, boot };
    let steps = [
        boot(1),
        reads(twin.clean),
        reads(twin.fault),
        boot(2),
        reads(twin.fault),
        reads(twin.fault),
        reads(twin.fault),
    ];
    let inputs = accepted("fresh-refused", &steps);
    assert_eq!(inputs.len(), 5, "five reports");
    let firings = evaluate(&row, &inputs, Deltas::ResetAware);
    let [firing] = &firings[..] else {
        panic!("one firing, on the third refused report: {firings:?}");
    };
    assert_eq!(firing.at_us, at(&inputs[3]), "the third refused report");
    assert_eq!(
        firing.window,
        [sealed_by(1, 2), sealed_by(2, 1), sealed_by(2, 2)],
        "a firing that names the last report of the window alone"
    );
    assert_eq!(firing.matched, None, "a run names no one value");
}

/// `owner-stalled` fires on the sixth consecutive report of one tenure that shows no rise behind a baseline
/// report, and its firing names the baseline and the six. Two histories of host 1's serving owner entry at one
/// tenure hold it. In the first, under one writer boot, the served count reads 3 and then 5 on eight reports: the
/// second report rises, so it ends the first report's run and is the baseline of the next one, and the row fires
/// on the eighth report and names the sequences 2 to 8, the baseline first. The tenure's first report, a baseline
/// that a rise replaced, is not named. In the second history boot 2 seals a baseline that reads 7, boot 1 seals a
/// late report that reads 5, which is a record with no rise, and boot 2 seals five more reports that read 7: the
/// row fires on the last of them and names the baseline, boot 2's first report, then boot 1's first report, then
/// boot 2's sequences 2 to 6. Two of the seven carry the sequence 1 and differ in the boot. A firing that names
/// the last report of the window alone names one reference in each history, and one that left the baseline out
/// names six.
#[test]
fn a_firing_of_owner_stalled_names_its_baseline_report_and_the_six_reports_of_its_window() {
    let row = row(&catalog(), "owner-stalled");
    assert_eq!(row["window"], json!({"reports": 6}), "the row's window");
    assert_eq!(row["condition"], json!({"op": "flat"}));
    let served = |count: u64| {
        report(VolumeEntry {
            phase: Some(Phase::Serving),
            served: Some(count),
            ..controls::owner()
        })
    };
    let boot = |boot| controls::Step::Boot { host: 1, boot };
    let mut rising = vec![boot(1), served(3)];
    rising.extend((0..7).map(|_| served(5)));
    let inputs = accepted("owner-stalled", &rising);
    assert_eq!(inputs.len(), 8, "eight reports");
    let firings = evaluate(&row, &inputs, Deltas::ResetAware);
    let [firing] = &firings[..] else {
        panic!("one firing, on the eighth report: {firings:?}");
    };
    assert_eq!(
        firing.at_us,
        at(&inputs[7]),
        "the sixth report with no rise"
    );
    let expected: Vec<Reference> = (2..=8).map(|sequence| sealed_by(1, sequence)).collect();
    assert_eq!(
        firing.window, expected,
        "a firing that names the last report of the window alone"
    );
    let mut late = vec![boot(2), served(7), boot(1), served(5), boot(2)];
    late.extend((0..5).map(|_| served(7)));
    let inputs = accepted("owner-stalled", &late);
    assert_eq!(inputs.len(), 7, "seven reports");
    let firings = evaluate(&row, &inputs, Deltas::ResetAware);
    let [firing] = &firings[..] else {
        panic!("one firing, on the seventh report: {firings:?}");
    };
    assert_eq!(
        firing.at_us,
        at(&inputs[6]),
        "the sixth record with no rise"
    );
    let mut expected = vec![sealed_by(2, 1), sealed_by(1, 1)];
    expected.extend((2..=6).map(|sequence| sealed_by(2, sequence)));
    assert_eq!(
        firing.window, expected,
        "the baseline, the earlier boot's late report and the five behind it"
    );
}
