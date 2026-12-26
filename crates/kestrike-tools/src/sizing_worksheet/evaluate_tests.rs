use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::test_support::items;
use crate::measurement_frame::tracked_tree::starts;
use crate::measurement_frame::{COLUMNS, RecordKind};
use crate::python::round;
use crate::sizing_worksheet::evaluate_support::{
    DOCUMENT, Run, about, default_records, fill, fills, number, provenance, recorded, worksheet,
};
use crate::sizing_worksheet::{COUNTS, ESTIMATE, STORE, check_support, names};
use crate::text::Text;

const TAKEOVER: &str = "standby-takeover";

fn at<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, step| match value {
        Value::Object(object) => object
            .get(step)
            .unwrap_or_else(|| panic!("the output holds {step} along {path:?}")),
        Value::Array(items) => &items[step.parse::<usize>().expect("an index")],
        other => panic!("{step} of {other:?}"),
    })
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn texts(values: &[&str]) -> Value {
    Value::Array(values.iter().map(|value| text(value)).collect())
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("a literal of the case is JSON")
}

/// `same` compares two decoded values as the self-test's `==` compares dictionaries: whatever the
/// order of an object's members.
fn same(left: &Value, right: &Value) -> bool {
    json::line_sorted(left) == json::line_sorted(right)
}

/// `almost` holds `first` and `second` to `places` decimal places, as the self-test's
/// `assertAlmostEqual` does: equal values pass, and otherwise their absolute difference, rounded
/// to `places` digits by `round`, must be zero.
fn almost(first: f64, second: f64, places: usize, what: &str) {
    let rounded = round(&Value::Float((first - second).abs()), places);
    assert!(
        first == second || rounded == Some(Value::Float(0.0)),
        "{what}: {first} and {second} differ at {places} places"
    );
}

fn object_mut<'v>(value: &'v mut Value, path: &[&str]) -> &'v mut Object {
    let mut value = value;
    for step in path {
        value = match value {
            Value::Object(object) => object
                .get_mut(step)
                .unwrap_or_else(|| panic!("the worksheet holds {step}")),
            Value::Array(items) => &mut items[step.parse::<usize>().expect("an index")],
            other => panic!("{step} of {other:?}"),
        };
    }
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn set_input(sheet: &mut Value, name: &str, value: Value) {
    object_mut(sheet, &["inputs", name]).insert("value", value);
}

fn set_row(sheet: &mut Value, name: &str, expression: &str) {
    object_mut(sheet, &["rows", name]).insert("value", text(expression));
}

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn unchanged(_: &mut Value) {}

/// `full` is the self-test's evaluation with every hole filled, the worksheet changed by `edit`.
fn full(run: &mut Run, edit: impl FnOnce(&mut Value)) -> Value {
    attempt(run, edit).unwrap_or_else(|refusal| panic!("the filled worksheet evaluates: {refusal}"))
}

fn attempt(run: &mut Run, edit: impl FnOnce(&mut Value)) -> Result<Value, Refusal> {
    let held = default_records();
    let mut sheet = worksheet(&held);
    edit(&mut sheet);
    run.evaluate(&sheet, &held, &COUNTS)
}

fn owner(name: &str) -> f64 {
    fill("owner", name)
}

fn handoff(name: &str) -> f64 {
    fill("handoff", name)
}

fn measured(name: &str) -> f64 {
    fill("measured", name)
}

fn floor(name: &str) -> f64 {
    fill("calibrated", name) - fill("uncertainty", name)
}

fn e_max() -> f64 {
    number(at(
        default_records().get(RecordKind::Frame).document(),
        &["envelope", "e_max"],
    ))
}

fn objects() -> f64 {
    fill("envelope", "n_max")
}

fn read_bytes() -> f64 {
    (1.0 + (e_max() / 41.0).ceil() + owner("delta_blocks")) * 4096.0
}

fn committed_assumption(name: &str) -> Value {
    at(&check_support::worksheet(), &["assumptions", name]).clone()
}

/// `store` returns the committed worksheet's four store assumption texts.
fn store() -> Vec<Value> {
    STORE
        .iter()
        .map(|name| committed_assumption(name))
        .collect()
}

fn store_label() -> &'static str {
    COLUMNS
        .iter()
        .find(|(column, _)| *column == "store")
        .map(|(_, label)| *label)
        .expect("the frame names a store column")
}

fn among(value: &Value, wanted: &[Value]) -> Vec<Value> {
    items(value)
        .iter()
        .filter(|item| wanted.contains(item))
        .cloned()
        .collect()
}

fn holds(list: &Value, wanted: &str) -> bool {
    items(list).contains(&text(wanted))
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(object) => object.iter().map(|(key, _)| key.to_string()).collect(),
        other => panic!("an object, not {other:?}"),
    }
}

/// `takeover_rows` computes the self-test's standby takeover rows with every hole filled.
fn takeover_rows() -> Vec<(&'static str, f64)> {
    let published =
        owner("shards_per_host") * owner("mutation_rate") * measured("checkpoint_units");
    let link =
        floor("host_bandwidth") * (1.0 - owner("foreground_link_share")) - 2.0 * published * 4096.0;
    let ops = floor("host_iops") * (1.0 - owner("foreground_iops_share")) - 2.0 * published;
    let k = owner("concurrent_recoveries_per_host");
    let read = read_bytes();
    vec![
        ("volume_read", read / floor("volume_bandwidth")),
        ("volume_ops", handoff("recovery_ops") / floor("volume_iops")),
        (
            "share_read",
            (owner("shards_per_host") + k) * read / owner("recovery_share_rate"),
        ),
        ("host_read", k * read / link),
        ("host_ops", k * handoff("recovery_ops") / ops),
        (
            "index_build",
            k * handoff("index_bytes") / floor("ram_build_rate"),
        ),
        (
            "worker_cpu",
            k * measured("activation_cpu") / floor("worker_slots"),
        ),
        (
            "attempt_cpu",
            measured("activation_cpu") / owner("recovery_helpers"),
        ),
        ("store_steps", measured("authority") + measured("coverage")),
        ("detection", measured("detection")),
    ]
}

fn expected(rows: &[(&str, f64)], name: &str) -> f64 {
    rows.iter()
        .find(|(row, _)| *row == name)
        .map(|(_, value)| *value)
        .expect("an expected row")
}

#[test]
fn the_committed_worksheet_scores_nothing_and_names_every_missing_input() {
    let mut run = Run::of(
        &DOCUMENT,
        "the_committed_worksheet_scores_nothing_and_names_every_missing_input",
    );
    let out = run
        .evaluate(
            &check_support::worksheet(),
            &check_support::records(),
            &COUNTS,
        )
        .expect("the committed worksheet evaluates");
    for name in keys(at(&out, &["scenarios"])) {
        let scenario = at(&out, &["scenarios", &name]);
        assert_eq!(at(scenario, &["label"]), &text("conditional scenario"));
        assert_eq!(at(scenario, &["probability"]), &text("not identified"));
        assert_eq!(at(scenario, &["estimate"]), &text(ESTIMATE));
        assert_eq!(at(scenario, &["binding"]), &Value::Null, "{name}");
        at(scenario, &["capacity", "withheld"]);
        for row in keys(at(scenario, &["rows"])) {
            assert_eq!(
                at(scenario, &["rows", &row, "status"]),
                &text("unscored"),
                "{row}"
            );
        }
    }
    let rows = at(&out, &["scenarios", TAKEOVER, "rows"]);
    for (row, missing) in [
        (
            "detection",
            "detection: the owner records no quantile for this scenario",
        ),
        (
            "store_load",
            "owner input store_request_headroom is unrecorded (store owner)",
        ),
        (
            "volume_read",
            "volume_bandwidth: the receipt's calibration holds reasons: the policy declares no foreground reservation, so the worker slots are measured under none",
        ),
        (
            "volume_ops",
            "recovery_ops has no measured source: real-path-qualification: The recovery record a credited receipt binds counts the device operations the warm load issues.",
        ),
        (
            "protected_history",
            "the frame envelope declares no volume_size_bytes",
        ),
        (
            "census_encoding",
            "owner input standby_cap_per_az is unrecorded (fleet owners)",
        ),
    ] {
        assert!(
            holds(at(rows, &[row, "missing"]), missing),
            "{row}: {missing}"
        );
    }
    run.done();
}

#[test]
fn the_standby_takeover_names_its_binding_resource_path_and_levels() {
    let mut run = Run::of(
        &DOCUMENT,
        "the_standby_takeover_names_its_binding_resource_path_and_levels",
    );
    let out = full(&mut run, unchanged);
    let scenario = at(&out, &["scenarios", TAKEOVER]);
    let rows = takeover_rows();
    for (name, value) in &rows {
        almost(
            number(at(scenario, &["rows", name, "value"])),
            *value,
            9,
            name,
        );
    }
    let read = at(scenario, &["steps", "2"]);
    almost(
        number(at(read, &["L_S"])),
        expected(&rows, "volume_read"),
        7,
        "L_S",
    );
    let host = [
        "share_read",
        "host_read",
        "host_ops",
        "index_build",
        "worker_cpu",
        "attempt_cpu",
    ]
    .iter()
    .map(|name| expected(&rows, name))
    .fold(f64::NEG_INFINITY, f64::max);
    almost(number(at(read, &["L_h"])), host, 7, "L_h");
    let time = measured("l_data_ratio") * expected(&rows, "volume_read");
    almost(number(at(read, &["time"])), time, 7, "the read's time");
    assert_eq!(
        at(scenario, &["steps", "1", "binding"]),
        &text("store_steps")
    );
    assert_eq!(at(scenario, &["steps", "1", "L_h"]), &Value::Null);
    assert!(same(
        at(scenario, &["binding"]),
        &parsed(
            r#"{"row": "volume_read", "resource": "volume-bandwidth", "level": "shared",
                "path": ["detection", "store_steps", "volume_read"]}"#
        )
    ));
    let total =
        expected(&rows, "detection") + expected(&rows, "store_steps") + number(at(read, &["time"]));
    almost(number(at(scenario, &["time"])), total, 7, "the time");
    run.done();
}

#[test]
fn a_concurrent_host_load_moves_the_binding_to_the_successors_link() {
    let mut run = Run::of(
        &DOCUMENT,
        "a_concurrent_host_load_moves_the_binding_to_the_successors_link",
    );
    let out = full(&mut run, |sheet| {
        set_input(sheet, "concurrent_recoveries_per_host", integer(16));
        set_input(sheet, "recovery_share_rate", Value::Float(1e11));
    });
    let scenario = at(&out, &["scenarios", TAKEOVER]);
    assert_eq!(at(scenario, &["binding", "row"]), &text("host_read"));
    assert_eq!(at(scenario, &["binding", "level"]), &text("host"));
    let read = at(scenario, &["steps", "2"]);
    assert!(number(at(read, &["L_h"])) > number(at(read, &["L_S"])));
    run.done();
}

#[test]
fn a_small_recovery_share_binds_the_read_on_the_owners_part() {
    let mut run = Run::of(
        &DOCUMENT,
        "a_small_recovery_share_binds_the_read_on_the_owners_part",
    );
    let out = full(&mut run, |sheet| {
        set_input(sheet, "recovery_share_rate", Value::Float(1e9));
    });
    assert_eq!(
        at(&out, &["scenarios", TAKEOVER, "binding", "row"]),
        &text("share_read")
    );
    run.done();
}

#[test]
fn the_fresh_host_path_adds_its_designation_and_attachment_and_the_volume_loss_is_a_separate_cold_scenario()
 {
    let mut run = Run::of(
        &DOCUMENT,
        "the_fresh_host_path_adds_its_designation_and_attachment_and_the_volume_loss_is_a_separate_cold_scenario",
    );
    let out = full(&mut run, unchanged);
    let scenarios = at(&out, &["scenarios"]);
    let (fresh, cold) = (
        at(scenarios, &["fresh-host-recovery"]),
        at(scenarios, &["actual-volume-loss"]),
    );
    let takeover = at(scenarios, &[TAKEOVER]);
    assert_eq!(
        at(fresh, &["binding", "path"]),
        &texts(&[
            "fresh_host_designation",
            "fresh_host_attachment",
            "detection",
            "store_steps",
            "volume_read"
        ])
    );
    almost(
        number(at(fresh, &["time"])) - number(at(takeover, &["time"])),
        handoff("fresh_host_designation") + measured("fresh_host_attachment"),
        7,
        "the fresh host's added time",
    );
    at(fresh, &["assumptions", "designated-host-detection"]);
    for (key, value) in [
        ("row", "fresh_host_attachment"),
        ("resource", "stage"),
        ("level", "shared"),
    ] {
        assert_eq!(at(fresh, &["binding", key]), &text(value));
    }
    let capacity = items(at(fresh, &["capacity", "rows"]));
    assert_eq!(
        &capacity[capacity.len() - 2..],
        items(&texts(&["standby_census", "census_encoding"]))
    );
    let requests = handoff("designation_store_requests") + measured("store_requests");
    almost(
        number(at(fresh, &["rows", "fresh_host_store_load", "value"])),
        owner("concurrent_recoveries_per_az") * requests
            / (owner("store_burst_window") * owner("store_request_headroom")),
        7,
        "fresh_host_store_load",
    );
    assert!(!keys(at(fresh, &["rows"])).contains(&"store_load".to_owned()));
    let edged = full(&mut run, |sheet| {
        set_input(sheet, "store_request_headroom", integer(15100));
    });
    assert_eq!(at(&edged, &["scenarios", TAKEOVER, "unfit"]), &texts(&[]));
    assert_eq!(
        at(&edged, &["scenarios", "fresh-host-recovery", "unfit"]),
        &texts(&["fresh_host_store_load"])
    );
    let crowded = full(&mut run, |sheet| {
        set_input(sheet, "shards_per_az", integer(3000))
    });
    assert_eq!(
        at(&crowded, &["scenarios", "fresh-host-recovery", "unfit"]),
        &texts(&["standby_census"])
    );
    let attached: f64 = [
        "shards_per_host",
        "standbys_per_host",
        "handoffs_per_host",
        "enrollments_per_host",
        "replacement_attaches_per_host",
    ]
    .iter()
    .map(|name| owner(name))
    .sum();
    almost(
        number(at(cold, &["rows", "replacement_attachments", "value"])),
        attached / 27.0,
        7,
        "replacement_attachments",
    );
    assert_eq!(at(cold, &["class"]), &text("volume-loss-control"));
    assert!(same(
        at(cold, &["binding"]),
        &parsed(
            r#"{"row": "cold_refill", "resource": "stage", "level": "shared",
                "path": ["volume_create", "cold_refill"]}"#
        )
    ));
    let mut cold_rows = keys(at(cold, &["rows"]));
    cold_rows.sort();
    let mut named = [
        "volume_create",
        "cold_refill",
        "replacement_attachments",
        "volume_create_quota",
        "volume_bytes_quota",
        "volume_iops_quota",
        "replacement_store_load",
        "replacement_history",
        "replacement_extent_rows",
    ]
    .map(str::to_owned);
    named.sort();
    assert_eq!(cold_rows, named);
    for (name, warm) in [
        ("replacement_history", "protected_history"),
        ("replacement_extent_rows", "extent_rows"),
    ] {
        assert_eq!(
            at(cold, &["rows", name, "value"]),
            at(takeover, &["rows", warm, "value"]),
            "{name}"
        );
    }
    let dense = full(&mut run, |sheet| {
        set_input(sheet, "extents_per_object", integer(128))
    });
    assert_eq!(
        at(&dense, &["scenarios", "actual-volume-loss", "unfit"]),
        &texts(&["replacement_extent_rows"])
    );
    let long = full(&mut run, |sheet| {
        set_input(sheet, "delta_blocks", integer(1 << 28))
    });
    assert_eq!(
        at(&long, &["scenarios", "actual-volume-loss", "unfit"]),
        &texts(&["replacement_history"])
    );
    let concurrency = committed_assumption("cold-refill-concurrency");
    assert!(match at(cold, &["assumptions"]) {
        Value::Object(assumptions) => assumptions.iter().any(|(_, value)| *value == concurrency),
        _ => false,
    });
    let load = at(cold, &["rows", "replacement_store_load"]);
    almost(
        number(at(load, &["value"])),
        owner("concurrent_volume_losses") * handoff("replacement_store_requests")
            / (owner("store_burst_window") * owner("store_request_headroom")),
        7,
        "replacement_store_load",
    );
    assert_eq!(among(at(load, &["conditions"]), &store()), store());
    assert_eq!(at(load, &["fits"]), &Value::Bool(true));
    let throttled = full(&mut run, |sheet| {
        set_input(sheet, "store_request_headroom", integer(4000));
    });
    assert_eq!(
        at(&throttled, &["scenarios", "actual-volume-loss", "unfit"]),
        &texts(&["replacement_store_load"])
    );
    let unsourced = full(&mut run, |sheet| {
        let committed = at(
            &check_support::worksheet(),
            &["inputs", "replacement_store_requests"],
        )
        .clone();
        object_mut(sheet, &["inputs"]).insert("replacement_store_requests", committed);
    });
    assert_eq!(
        at(
            &unsourced,
            &["scenarios", "actual-volume-loss", "capacity", "withheld"]
        ),
        &texts(&["row replacement_store_load is unscored"])
    );
    assert!(!keys(at(takeover, &["rows"])).contains(&"cold_refill".to_owned()));
    assert_eq!(
        at(cold, &["capacity", "tightest"]),
        &text("volume_create_quota")
    );
    assert_eq!(
        at(cold, &["rows", "volume_create_quota", "value"]),
        &Value::Float(0.5)
    );
    almost(
        number(at(cold, &["rows", "volume_iops_quota", "value"])),
        10.0 * 16000.0 / 1e6,
        7,
        "volume_iops_quota",
    );
    assert_eq!(
        among(at(cold, &["rows", "volume_create", "conditions"]), &store()),
        store()
    );
    run.done();
}

#[test]
fn the_occupancy_rows_size_attachments_ram_history_store_and_extent_rows_apart() {
    let mut run = Run::of(
        &DOCUMENT,
        "the_occupancy_rows_size_attachments_ram_history_store_and_extent_rows_apart",
    );
    let out = full(&mut run, unchanged);
    let scenario = at(&out, &["scenarios", TAKEOVER]);
    let attached: f64 = [
        "shards_per_host",
        "standbys_per_host",
        "handoffs_per_host",
        "enrollments_per_host",
    ]
    .iter()
    .map(|name| owner(name))
    .sum();
    let k = owner("concurrent_recoveries_per_host");
    let prefix =
        (9.0 + owner("checkpoint_slots") * (1.0 + (e_max() / 41.0).ceil()) + owner("delta_blocks"))
            * 4096.0;
    let ram = handoff("runtime_ram")
        + (owner("shards_per_host") + k) * (handoff("index_bytes") + handoff("shard_ram"))
        + k * handoff("recovery_ram");
    let rows = [
        (
            "store_load",
            owner("concurrent_recoveries_per_az") * measured("store_requests")
                / (owner("store_burst_window") * owner("store_request_headroom")),
        ),
        (
            "host_attachments",
            attached / owner("host_attachment_limit"),
        ),
        (
            "volume_attachments",
            owner("live_attaches_per_volume") / 3.0,
        ),
        ("host_ram", ram / owner("host_ram_bytes")),
        (
            "campaign_ram",
            measured("peak_ram") / owner("host_ram_bytes"),
        ),
        (
            "protected_history",
            prefix / fill("envelope", "volume_size_bytes"),
        ),
        (
            "extent_rows",
            objects() * owner("extents_per_object") / e_max(),
        ),
        (
            "standby_census",
            owner("shards_per_az") / owner("standby_cap_per_az"),
        ),
        ("census_encoding", owner("standby_cap_per_az") / 4096.0),
    ];
    for (name, value) in rows {
        almost(
            number(at(scenario, &["rows", name, "value"])),
            value,
            12,
            name,
        );
        assert_eq!(
            at(scenario, &["rows", name, "fits"]),
            &Value::Bool(true),
            "{name}"
        );
    }
    let largest = rows.iter().fold(
        rows[0],
        |held, row| if row.1 > held.1 { *row } else { held },
    );
    assert_eq!(at(scenario, &["capacity", "tightest"]), &text(largest.0));
    assert_eq!(
        at(scenario, &["capacity", "tightest"]),
        &text("volume_attachments")
    );
    assert_eq!(at(scenario, &["unfit"]), &texts(&[]));
    run.done();
}

#[test]
fn an_overloaded_store_and_a_host_without_attachments_read_does_not_fit() {
    let mut run = Run::of(
        &DOCUMENT,
        "an_overloaded_store_and_a_host_without_attachments_read_does_not_fit",
    );
    let out = full(&mut run, |sheet| {
        set_input(sheet, "store_request_headroom", integer(4000));
    });
    let scenario = at(&out, &["scenarios", TAKEOVER]);
    almost(
        number(at(scenario, &["rows", "store_load", "value"])),
        3.75,
        7,
        "store_load",
    );
    assert_eq!(
        at(scenario, &["rows", "store_load", "fits"]),
        &Value::Bool(false)
    );
    assert_eq!(at(scenario, &["capacity", "tightest"]), &text("store_load"));
    assert_eq!(at(scenario, &["unfit"]), &texts(&["store_load"]));
    let out = full(&mut run, |sheet| {
        set_input(sheet, "host_attachment_limit", integer(0))
    });
    let scenario = at(&out, &["scenarios", TAKEOVER]);
    assert_eq!(
        at(scenario, &["rows", "host_attachments", "status"]),
        &text("unbounded")
    );
    assert_eq!(
        at(scenario, &["rows", "host_attachments", "fits"]),
        &Value::Bool(false)
    );
    assert_eq!(
        at(scenario, &["capacity", "tightest"]),
        &text("host_attachments")
    );
    run.done();
}

#[test]
fn elasticities_match_finite_differences_and_the_scenario_sensitivity_weighs_step_times() {
    let mut run = Run::of(
        &DOCUMENT,
        "elasticities_match_finite_differences_and_the_scenario_sensitivity_weighs_step_times",
    );
    let base = full(&mut run, unchanged);
    let mut filled: Vec<(String, f64)> = Vec::new();
    for group in ["owner", "handoff"] {
        for (name, value) in fills(group).iter() {
            filled.push((name.to_string(), number(value)));
        }
    }
    let committed = check_support::worksheet();
    let mut differences = Vec::new();
    let held = default_records();
    for scenario in keys(at(&base, &["scenarios"])) {
        let rows = at(&base, &["scenarios", &scenario, "rows"]);
        for row in keys(rows) {
            let entry = at(rows, &[&row]);
            if at(entry, &["status"]) != &text("conditional") {
                continue;
            }
            let read = match at(&committed, &["rows", &row, "value"]) {
                Value::String(expression) => names(expression).expect("a committed row reads"),
                other => panic!("an expression, not {other:?}"),
            };
            for name in read {
                let name = name.to_string();
                let Some((_, value)) = filled.iter().find(|(held, _)| *held == name) else {
                    continue;
                };
                let h = 1e-6 * value;
                let mut ups = Vec::new();
                for (d, sign) in [(h, "+"), (-h, "-")] {
                    differences.push(texts(&[&scenario, &row, &name, sign]));
                    let mut sheet = worksheet(&held);
                    set_input(&mut sheet, &name, Value::Float(value + d));
                    let out = run
                        .evaluate(&sheet, &held, &[])
                        .expect("the difference evaluates");
                    ups.push(number(at(
                        &out,
                        &["scenarios", &scenario, "rows", &row, "value"],
                    )));
                }
                let numeric = (ups[0] - ups[1]) / (2.0 * h) * value / number(at(entry, &["value"]));
                let elasticity = match at(entry, &["elasticity"]) {
                    Value::Object(elasticity) => elasticity.get(&name).map_or(0.0, number),
                    other => panic!("an elasticity table, not {other:?}"),
                };
                almost(elasticity, numeric, 5, &format!("{row} {name}"));
            }
        }
    }
    let script = items(recorded("differences"));
    assert_eq!(
        differences.len(),
        script.len(),
        "the case makes the script's differences"
    );
    for (at, (difference, script)) in differences.iter().zip(script).enumerate() {
        assert_eq!(difference, script, "difference {at}");
    }
    let takeover = at(&base, &["scenarios", TAKEOVER]);
    let elasticity =
        |row: &str, name: &str| number(at(takeover, &["rows", row, "elasticity", name]));
    almost(
        elasticity("host_read", "concurrent_recoveries_per_host"),
        1.0,
        7,
        "host_read",
    );
    almost(
        elasticity("volume_read", "volume_bandwidth"),
        -1.0,
        7,
        "volume_read",
    );
    almost(
        elasticity("volume_read", "e_max"),
        (e_max() / 41.0) * 4096.0 / read_bytes(),
        7,
        "e_max",
    );
    let t: Vec<f64> = items(at(takeover, &["steps"]))
        .iter()
        .map(|step| number(at(step, &["time"])))
        .collect();
    let sum: f64 = t.iter().sum();
    let steps = measured("authority") + measured("coverage");
    let sensitivity = |name: &str| number(at(takeover, &["sensitivity", name]));
    almost(sensitivity("l_data_ratio"), t[2] / sum, 7, "l_data_ratio");
    almost(
        sensitivity("volume_bandwidth"),
        -t[2] / sum,
        7,
        "volume_bandwidth",
    );
    almost(sensitivity("detection"), t[0] / sum, 7, "detection");
    almost(
        sensitivity("authority"),
        t[1] / sum * measured("authority") / steps,
        7,
        "authority",
    );
    run.done();
}

fn push_row(sheet: &mut Value, scenario: &str, step: &str, row: &str) {
    match object_mut(sheet, &["scenarios", scenario, "steps", step]).get_mut("rows") {
        Some(Value::Array(rows)) => rows.push(text(row)),
        other => panic!("a step's rows, not {other:?}"),
    }
}

fn tie_detection(sheet: &mut Value) {
    let detection = at(sheet, &["rows", "detection"]).clone();
    object_mut(sheet, &["rows"]).insert("detection_again", detection);
    push_row(sheet, TAKEOVER, "0", "detection_again");
}

#[test]
fn a_tied_binding_withholds_the_sensitivity() {
    let mut run = Run::of(&DOCUMENT, "a_tied_binding_withholds_the_sensitivity");
    let out = full(&mut run, tie_detection);
    let scenario = at(&out, &["scenarios", TAKEOVER]);
    assert_eq!(
        at(scenario, &["steps", "0", "tied"]),
        &texts(&["detection", "detection_again"])
    );
    assert_eq!(at(scenario, &["sensitivity"]), &Value::Null);
    let out = full(&mut run, unchanged);
    assert!(matches!(
        at(&out, &["scenarios", TAKEOVER, "sensitivity"]),
        Value::Object(sensitivity) if !sensitivity.is_empty()
    ));
    run.done();
}

#[test]
fn a_link_or_helper_pool_with_no_capacity_is_unbounded_and_binds() {
    let mut run = Run::of(
        &DOCUMENT,
        "a_link_or_helper_pool_with_no_capacity_is_unbounded_and_binds",
    );
    for (name, value, row) in [
        ("foreground_link_share", 1, "host_read"),
        ("recovery_helpers", 0, "attempt_cpu"),
    ] {
        let out = full(&mut run, |sheet| set_input(sheet, name, integer(value)));
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(
            at(scenario, &["rows", row, "status"]),
            &text("unbounded"),
            "{name}"
        );
        assert_eq!(at(scenario, &["binding", "row"]), &text(row), "{name}");
        assert_eq!(at(scenario, &["time"]), &text("unbounded"), "{name}");
        assert!(
            !keys(scenario).contains(&"sensitivity".to_owned()),
            "{name}"
        );
    }
    run.done();
}

#[test]
fn every_scenario_is_labeled_conditional_and_rows_carry_their_conditions() {
    let mut run = Run::of(
        &DOCUMENT,
        "every_scenario_is_labeled_conditional_and_rows_carry_their_conditions",
    );
    let out = full(&mut run, unchanged);
    let scenarios = at(&out, &["scenarios"]);
    for name in keys(scenarios) {
        assert_eq!(
            at(scenarios, &[&name, "label"]),
            &text("conditional scenario")
        );
        assert_eq!(
            at(scenarios, &[&name, "probability"]),
            &text("not identified")
        );
    }
    let takeover = at(scenarios, &[TAKEOVER]);
    for name in ["store_steps", "store_load"] {
        assert_eq!(
            among(at(takeover, &["rows", name, "conditions"]), &store()),
            store(),
            "{name}"
        );
    }
    assert_eq!(store()[0], text(store_label()));
    let assumptions = keys(at(takeover, &["assumptions"]));
    for name in STORE {
        assert!(assumptions.contains(&name.to_owned()), "{name}");
    }
    assert!(assumptions.contains(&"host-loss-keeps-volume".to_owned()));
    assert!(
        !keys(at(scenarios, &["actual-volume-loss", "assumptions"]))
            .contains(&"host-loss-keeps-volume".to_owned())
    );
    let detection = at(takeover, &["rows", "detection", "conditions"]);
    for condition in [
        "detection: Inconclusive: platform row unsupported",
        "detection: cell verdict inconclusive",
        "detection: no judge on this revision reads detection evidence",
    ] {
        assert!(holds(detection, condition), "{condition}");
    }
    assert!(holds(
        at(takeover, &["rows", "volume_read", "conditions"]),
        "volume_bandwidth: Inconclusive: platform row unsupported"
    ));
    assert!(holds(
        at(takeover, &["rows", "store_load", "conditions"]),
        "owner input store_request_headroom = 20000 (store owner)"
    ));
    assert!(holds(
        at(takeover, &["steps", "2", "conditions"]),
        "l_data_ratio: cell verdict inconclusive"
    ));
    run.done();
}

#[test]
fn the_receipts_reasons_reach_every_measured_and_calibrated_row() {
    let mut run = Run::of(
        &DOCUMENT,
        "the_receipts_reasons_reach_every_measured_and_calibrated_row",
    );
    let held = default_records();
    let reason = "control aa is unrun";
    let out = run
        .evaluate(&worksheet(&held), &held, &COUNTS)
        .expect("a receipt with a control note evaluates");
    assert_eq!(at(&out, &["receipt_reasons"]), &texts(&[reason]));
    let rows = at(&out, &["scenarios", TAKEOVER, "rows"]);
    assert!(holds(
        at(rows, &["detection", "conditions"]),
        "detection: the receipt withholds its ranking on 1 control notes, listed in receipt_reasons"
    ));
    assert!(holds(
        at(rows, &["volume_read", "conditions"]),
        "volume_bandwidth: the receipt withholds its ranking on 1 control notes, listed in receipt_reasons"
    ));
    let fault = "the campaign id is not measure-1, the one its records and revision derive";
    let out = run
        .evaluate(&worksheet(&held), &held, &COUNTS)
        .expect("a receipt with a fault evaluates");
    let problem = format!("the receipt's campaign is unestablished: {fault}");
    assert_eq!(at(&out, &["receipt_reasons"]), &texts(&[&problem]));
    let rows = at(&out, &["scenarios", TAKEOVER, "rows"]);
    assert_eq!(
        at(rows, &["detection", "missing"]),
        &texts(&[&format!("detection: {problem}")])
    );
    assert_eq!(
        at(rows, &["volume_read", "missing"]),
        &texts(&[&format!("volume_bandwidth: {problem}")])
    );
    run.done();
}

const REFUSED: [(&str, &str, &str); 4] = [
    (
        "detection",
        "fresh_host_attachment / detection",
        "row detection falls as measured inputs ['detection'] rise",
    ),
    (
        "volume_read",
        "volume_bandwidth / io_unit",
        "row volume_read rises with calibrated inputs ['volume_bandwidth']",
    ),
    (
        "detection",
        "detection - fresh_host_attachment",
        "row detection evaluates to -38.0",
    ),
    ("", "", "row extent_rows evaluates to inf"),
];

fn refuse_row(sheet: &mut Value, at: usize) {
    match REFUSED[at] {
        ("", _, _) => set_input(sheet, "extents_per_object", Value::Float(1e308)),
        (row, expression, _) => set_row(sheet, row, expression),
    }
}

#[test]
fn a_row_that_rises_with_a_floor_or_evaluates_negative_or_overflows_is_refused() {
    let mut run = Run::of(
        &DOCUMENT,
        "a_row_that_rises_with_a_floor_or_evaluates_negative_or_overflows_is_refused",
    );
    for (index, (_, _, message)) in REFUSED.iter().enumerate() {
        let refusal = attempt(&mut run, |sheet| refuse_row(sheet, index))
            .expect_err("the changed row is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{message}");
        assert!(
            refusal.sentence().to_string().contains(message),
            "{message}: {refusal}"
        );
    }
    run.done();
}

mod new {
    use super::*;
    use crate::measurement_frame::test_support::Opens;
    use crate::sizing_worksheet::evaluate_support::Placed;
    use crate::sizing_worksheet::{Context, Judges, admit, receipt_problem};

    fn file_name(value: &Value) -> String {
        match value {
            Value::String(path) => path
                .to_string()
                .rsplit('/')
                .next()
                .expect("a path")
                .to_owned(),
            other => panic!("a path, not {other:?}"),
        }
    }

    fn with_huge(sheet: &mut Value, expression: &str) {
        let huge = parsed(r#"{"kind": "owner", "unit": "s", "owner": "test", "value": 1e300}"#);
        object_mut(sheet, &["inputs"]).insert("huge", huge);
        set_row(sheet, "detection", expression);
    }

    fn tie_steps(sheet: &mut Value) {
        match object_mut(sheet, &["scenarios", TAKEOVER]).get_mut("steps") {
            Some(Value::Array(steps)) => {
                let read = steps[2].clone();
                steps.push(read);
            }
            other => panic!("a scenario's steps, not {other:?}"),
        }
    }

    #[test]
    fn almost_rounds_the_difference_as_python_does() {
        almost(4.9e-6, 0.0, 5, "below the half");
        almost(f64::INFINITY, f64::INFINITY, 5, "equal infinities");
        for (first, second) in [(5e-6, 0.0), (0.0, 5e-6), (f64::NAN, 0.0)] {
            let held = std::panic::catch_unwind(|| almost(first, second, 5, "the half"));
            assert!(held.is_err(), "{first} and {second} differ at 5 places");
        }
    }

    #[test]
    fn the_recorded_document_names_its_commit_release_digests_token_and_commands() {
        let original = Value::Object(DOCUMENT.clone());
        assert!(provenance(original.clone()).is_ok());
        for key in [
            "commit",
            "python",
            "commands",
            "token",
            "sizing_worksheet_sha256",
            "self_test_sha256",
            "measurement_frame_sha256",
            "manifest_sha256",
            "recorder_sha256",
            "machine",
            "libc",
        ] {
            let mut document = original.clone();
            object_mut(&mut document, &["recorded"]).remove(key);
            assert!(
                provenance(document).is_err(),
                "a document without {key} is refused"
            );
        }
        let mut later = original.clone();
        object_mut(&mut later, &["recorded"]).insert("python", text("3.12.0"));
        assert!(
            provenance(later).is_err(),
            "a recording under 3.12 is refused"
        );
        assert_eq!(about("python"), &text("3.9.25"));
    }

    #[test]
    fn the_inputs_file_of_other_keys_is_refused_beside_one_that_passes() {
        let mut run = Run::of(
            &DOCUMENT,
            "the_inputs_file_of_other_keys_is_refused_beside_one_that_passes",
        );
        let held = default_records();
        let sheet = worksheet(&held);
        run.evaluate(&sheet, &held, &COUNTS)
            .expect("the inputs file of its two members passes");
        let listed = starts(&run.planted.log).len();
        assert!(
            listed > 0,
            "the passing evaluation lists the worksheet's sources"
        );
        run.renew();
        let passing = run.inputs(0);
        assert_eq!(keys(passing), ["receipt", "values"]);
        let shapes: Vec<&Value> = (1..5).map(|at| run.inputs(at)).collect();
        assert_eq!(keys(shapes[0]), ["receipt", "values", "extra"]);
        assert_eq!(keys(shapes[1]), ["receipt"]);
        assert_eq!(keys(&items(shapes[2])[0]), ["receipt", "values"]);
        assert_eq!(keys(shapes[3]), ["receipt", "value"]);
        for at in 1..5 {
            let refusal = run
                .evaluate(&sheet, &held, &COUNTS)
                .expect_err("another shape is refused");
            assert_eq!(refusal.kind(), Kind::Refused);
            assert_eq!(
                refusal.sentence().to_string(),
                "malformed inputs file: its keys are not receipt and values",
                "shape {at}"
            );
        }
        assert_eq!(
            starts(&run.planted.log).len(),
            listed,
            "a fresh pair lists no source for a refused inputs file"
        );
        run.done();
    }

    #[test]
    fn a_row_named_twice_in_a_scenario_holds_one_entry() {
        let mut run = Run::of(&DOCUMENT, "a_row_named_twice_in_a_scenario_holds_one_entry");
        let held = default_records();
        let mut sheet = worksheet(&held);
        push_row(&mut sheet, TAKEOVER, "0", "detection");
        let (out, opened) = run.counted(&sheet, &held, &COUNTS);
        let out = out.expect("a row named twice evaluates");
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(
            at(scenario, &["steps", "0", "rows"]),
            &texts(&["detection", "detection"])
        );
        assert_eq!(
            at(scenario, &["steps", "0", "tied"]),
            &texts(&["detection", "detection"])
        );
        let rows = keys(at(scenario, &["rows"]));
        assert_eq!(rows.iter().filter(|row| *row == "detection").count(), 1);
        assert_eq!(rows[0], "detection");
        let placed = Placed::of(&DOCUMENT, run.arrangement(0));
        let evidence = file_name(at(
            &placed.document,
            &["values", "detection", "0", "evidence", "path"],
        ));
        assert_eq!(opened.get(&evidence), Some(&1));
        let receipt = receipt_problem(
            at(&placed.document, &["receipt"]),
            &held,
            &run.digest("measurement_frame_sha256"),
            &run.digest("manifest_sha256"),
        )
        .expect("the receipt reads")
        .expect("the receipt passes");
        let Value::Object(inputs) = at(&sheet, &["inputs"]) else {
            panic!("the worksheet's inputs are an object");
        };
        let frame = held.get(RecordKind::Frame).document();
        let values = at(&placed.document, &["values"]);
        let entry = at(&sheet, &["inputs", "detection"]);
        let scenario = at(&sheet, &["scenarios", TAKEOVER]);
        let name = Text::from("detection");
        let mut opens = Opens::own(&placed.scratch.0);
        let mut shared = Context::new(frame, inputs, values, Ok(&receipt), None);
        for _ in 0..2 {
            admit(&name, entry, scenario, &mut shared).expect("detection admits");
        }
        let once = opens.counted();
        assert_eq!(once.get(&evidence), Some(&1));
        for _ in 0..2 {
            let mut fresh = Context::new(frame, inputs, values, Ok(&receipt), None);
            admit(&name, entry, scenario, &mut fresh).expect("detection admits");
        }
        let twice = opens.counted();
        assert_eq!(twice.get(&evidence), Some(&2));
        run.done();
    }

    #[test]
    fn a_step_with_no_row_of_a_level_writes_null_for_that_level() {
        let mut run = Run::of(
            &DOCUMENT,
            "a_step_with_no_row_of_a_level_writes_null_for_that_level",
        );
        let out = full(&mut run, unchanged);
        let steps = at(&out, &["scenarios", TAKEOVER, "steps"]);
        assert_eq!(at(steps, &["0", "L_S"]), &Value::Null);
        assert_eq!(
            at(steps, &["0", "L_h"]),
            &Value::Float(measured("detection"))
        );
        assert_eq!(at(steps, &["1", "L_h"]), &Value::Null);
        assert!(matches!(at(steps, &["1", "L_S"]), Value::Float(_)));
        assert!(matches!(at(steps, &["2", "L_h"]), Value::Float(_)));
        assert!(matches!(at(steps, &["2", "L_S"]), Value::Float(_)));
        run.done();
    }

    #[test]
    fn two_steps_tied_keep_the_sensitivity_and_rows_tied_withhold_it() {
        let mut run = Run::of(
            &DOCUMENT,
            "two_steps_tied_keep_the_sensitivity_and_rows_tied_withhold_it",
        );
        let out = full(&mut run, tie_steps);
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(at(scenario, &["binding", "row"]), &text("volume_read"));
        assert_eq!(
            at(scenario, &["binding", "tied"]),
            &texts(&["volume_read", "volume_read"])
        );
        assert!(
            matches!(at(scenario, &["sensitivity"]), Value::Object(found) if !found.is_empty())
        );
        let out = full(&mut run, |sheet| {
            tie_detection(sheet);
            tie_steps(sheet);
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(
            at(scenario, &["binding", "tied"]),
            &texts(&["volume_read", "volume_read"])
        );
        assert_eq!(at(scenario, &["sensitivity"]), &Value::Null);
        run.done();
    }

    #[test]
    fn a_time_of_zero_gives_a_null_sensitivity() {
        let mut run = Run::of(&DOCUMENT, "a_time_of_zero_gives_a_null_sensitivity");
        let out = full(&mut run, |sheet| {
            set_row(sheet, "detection", "detection - detection");
            object_mut(sheet, &["scenarios", TAKEOVER])
                .insert("steps", parsed(r#"[{"rows": ["detection"]}]"#));
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(at(scenario, &["time"]), &Value::Float(0.0));
        assert_eq!(at(scenario, &["sensitivity"]), &Value::Null);
        assert!(same(
            at(scenario, &["rows", "detection", "elasticity"]),
            &parsed("{}")
        ));
        run.done();
    }

    #[test]
    fn an_empty_capacity_list_names_no_tightest_row() {
        let mut run = Run::of(&DOCUMENT, "an_empty_capacity_list_names_no_tightest_row");
        let out = full(&mut run, |sheet| {
            let mut copy = at(sheet, &["scenarios", TAKEOVER]).clone();
            if let Value::Object(copy) = &mut copy {
                copy.insert("capacity", parsed("[]"));
            }
            object_mut(sheet, &["scenarios"]).insert("standby-takeover-empty", copy);
        });
        let scenario = at(&out, &["scenarios", "standby-takeover-empty"]);
        assert!(same(
            at(scenario, &["capacity"]),
            &parsed(r#"{"rows": [], "tightest": null}"#)
        ));
        assert_eq!(at(scenario, &["unfit"]), &texts(&[]));
        assert!(!keys(at(scenario, &["rows"])).contains(&"store_load".to_owned()));
        let takeover = at(&out, &["scenarios", TAKEOVER]);
        assert!(keys(at(takeover, &["rows"])).contains(&"store_load".to_owned()));
        assert_eq!(
            at(takeover, &["capacity", "tightest"]),
            &text("volume_attachments")
        );
        run.done();
    }

    #[test]
    fn a_row_of_negative_zero_passes_and_is_written_negative() {
        let mut run = Run::of(
            &DOCUMENT,
            "a_row_of_negative_zero_passes_and_is_written_negative",
        );
        let out = full(&mut run, |sheet| {
            set_row(sheet, "detection", "(detection - detection) * (1 - 2)");
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        for value in [
            at(scenario, &["rows", "detection", "value"]),
            at(scenario, &["steps", "0", "time"]),
        ] {
            assert!(negative_zero(value));
        }
        assert_eq!(
            at(scenario, &["rows", "detection", "status"]),
            &text("conditional")
        );
        run.done();
    }

    #[test]
    fn a_nan_elasticity_reaches_the_row_and_the_sensitivity() {
        let mut run = Run::of(
            &DOCUMENT,
            "a_nan_elasticity_reaches_the_row_and_the_sensitivity",
        );
        let out = full(&mut run, |sheet| {
            with_huge(sheet, "detection + detection / (huge * huge * huge)");
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(
            at(scenario, &["rows", "detection", "value"]),
            &Value::Float(measured("detection"))
        );
        assert!(number(at(scenario, &["rows", "detection", "elasticity", "huge"])).is_nan());
        assert_eq!(
            at(scenario, &["rows", "detection", "elasticity", "detection"]),
            &Value::Float(1.0)
        );
        assert!(number(at(scenario, &["sensitivity", "huge"])).is_nan());
        run.done();
    }

    #[test]
    fn an_integer_ratio_is_written_as_an_integer() {
        let mut run = Run::of(&DOCUMENT, "an_integer_ratio_is_written_as_an_integer");
        let held = default_records();
        let out = run
            .evaluate(&worksheet(&held), &held, &COUNTS)
            .expect("an integer ratio evaluates");
        let read = at(&out, &["scenarios", TAKEOVER, "steps", "2"]);
        assert_eq!(at(read, &["ratio"]), &integer(2));
        let binding = match at(read, &["binding"]) {
            Value::String(row) => row.to_string(),
            other => panic!("a row, not {other:?}"),
        };
        let size = number(at(
            &out,
            &["scenarios", TAKEOVER, "rows", &binding, "value"],
        ));
        assert_eq!(at(read, &["time"]), &Value::Float(2.0 * size));
        assert_eq!(
            at(&out, &["scenarios", TAKEOVER, "steps", "0", "ratio"]),
            &Value::Float(1.0)
        );
        run.done();
    }

    #[test]
    fn the_ceiling_of_a_nan_and_a_ratio_past_the_double_range_are_faults() {
        let mut run = Run::of(
            &DOCUMENT,
            "the_ceiling_of_a_nan_and_a_ratio_past_the_double_range_are_faults",
        );
        let refusal = attempt(&mut run, |sheet| {
            with_huge(sheet, "detection + ceil(huge * huge - huge * huge)");
        })
        .expect_err("the ceiling of a NaN is a fault");
        assert_eq!(refusal.kind(), Kind::Fault);
        assert_eq!(
            refusal.sentence().to_string(),
            "the ceiling of a NaN has no integer value"
        );
        let held = default_records();
        let refusal = run
            .evaluate(&worksheet(&held), &held, &COUNTS)
            .expect_err("a ratio past the double range is a fault");
        assert_eq!(refusal.kind(), Kind::Fault);
        assert_eq!(
            refusal.sentence().to_string(),
            format!(
                "the integer 1{} is past the range of a double",
                "0".repeat(400)
            )
        );
        run.done();
    }

    #[test]
    fn each_refusal_of_a_row_fires_beside_the_filled_worksheet_that_passes() {
        let mut run = Run::of(
            &DOCUMENT,
            "each_refusal_of_a_row_fires_beside_the_filled_worksheet_that_passes",
        );
        full(&mut run, unchanged);
        for (index, (_, _, message)) in REFUSED.iter().enumerate() {
            let refusal = attempt(&mut run, |sheet| refuse_row(sheet, index))
                .expect_err("the changed row is refused");
            assert_eq!(refusal.kind(), Kind::Refused, "{message}");
            assert!(
                refusal.sentence().to_string().contains(message),
                "{message}"
            );
        }
        run.done();
    }

    #[test]
    fn one_pair_of_sources_lists_each_source_once_for_a_case() {
        let mut run = Run::of(
            &DOCUMENT,
            "one_pair_of_sources_lists_each_source_once_for_a_case",
        );
        full(&mut run, unchanged);
        let listed = starts(&run.planted.log);
        let first = listed.len();
        let replies = match check_support::recorded("replies") {
            Value::Object(replies) => replies,
            other => panic!("the recorded replies, not {other:?}"),
        };
        for (at, digest) in listed.iter().enumerate() {
            assert!(
                !listed[..at].contains(digest),
                "the first evaluation lists {digest} once"
            );
            assert!(
                replies.get(digest).is_some(),
                "{digest} is a recorded source"
            );
        }
        assert!(
            first > 0,
            "the first evaluation lists the worksheet's sources"
        );
        full(&mut run, unchanged);
        assert_eq!(
            starts(&run.planted.log).len(),
            first,
            "the same pair lists nothing again"
        );
        run.renew();
        full(&mut run, unchanged);
        assert_eq!(
            starts(&run.planted.log).len(),
            2 * first,
            "a new pair lists each source again"
        );
        run.done();
    }

    #[test]
    fn the_judges_digests_are_the_callers_texts() {
        let case = "the_judges_digests_are_the_callers_texts";
        let mut run = Run::of(&DOCUMENT, case);
        let held = default_records();
        let sheet = worksheet(&held);
        run.evaluate(&sheet, &held, &COUNTS)
            .expect("the evaluation passes");
        run.done();
        let recorded_sha256 = at(recorded("cases"), &[case, "0", "sha256"]).clone();
        let this = Text::from("f".repeat(64));
        let (out, placed) = run.judged(
            &sheet,
            &held,
            0,
            Judges {
                frame: &run.digest("measurement_frame_sha256"),
                worksheet: &this,
            },
        );
        let mut out = out.expect("the evaluation passes");
        assert_eq!(at(&out, &["judge_sha256"]), &Value::String(this.clone()));
        assert_eq!(at(&out, &["receipt_reasons"]), &texts(&[]));
        if let Value::Object(members) = &mut out {
            members.insert(
                "judge_sha256",
                Value::String(run.digest("sizing_worksheet_sha256")),
            );
        }
        let written = placed.tokened(
            &crate::hit_gate::render(&crate::sizing_worksheet::evaluate_support::as_recorded(
                &out,
            ))
            .expect("the text fits"),
        );
        assert_eq!(
            Value::String(Text::from(crate::python::hexdigest(written.as_bytes()))),
            recorded_sha256,
            "the caller's digest changes the output's judge_sha256 alone"
        );
        let other = Text::from("e".repeat(64));
        let (out, _) = run.judged(
            &sheet,
            &held,
            0,
            Judges {
                frame: &other,
                worksheet: &run.digest("sizing_worksheet_sha256"),
            },
        );
        let out = out.expect("the evaluation passes");
        let problem = "the receipt was judged by another measurement-frame.py or manifest than the committed ones";
        assert_eq!(at(&out, &["receipt_reasons"]), &texts(&[problem]));
        assert_eq!(
            at(
                &out,
                &["scenarios", TAKEOVER, "rows", "detection", "missing"]
            ),
            &texts(&[&format!("detection: {problem}")])
        );
    }

    fn negative_zero(value: &Value) -> bool {
        matches!(value, Value::Float(zero) if *zero == 0.0 && zero.is_sign_negative())
    }

    fn positive_zero(value: &Value) -> bool {
        matches!(value, Value::Float(zero) if *zero == 0.0 && zero.is_sign_positive())
    }

    fn sentence(refusal: &Refusal) -> String {
        refusal.sentence().to_string()
    }

    #[test]
    fn the_checks_of_evaluate_run_in_the_scripts_order() {
        let mut run = Run::of(&DOCUMENT, "the_checks_of_evaluate_run_in_the_scripts_order");
        let held = default_records();
        let sheet = worksheet(&held);
        let mut refused = worksheet(&held);
        if let Value::Object(members) = &mut refused {
            members.insert("probability", Value::Float(0.01));
        }
        let keys_refused = "malformed sizing worksheet: the worksheet keys are not";
        let values_refused =
            "malformed inputs file: it supplies volume_bandwidth, which is no measured input";
        for (arm, (worksheet, refusal)) in [
            (
                &refused,
                "malformed inputs file: its keys are not receipt and values",
            ),
            (&refused, keys_refused),
            (&sheet, values_refused),
            (&refused, keys_refused),
            (&sheet, values_refused),
        ]
        .into_iter()
        .enumerate()
        {
            let (found, opened) = run.named(worksheet, &held, &COUNTS);
            let found = found.expect_err("a check refuses");
            assert!(sentence(&found).starts_with(refusal), "arm {arm}: {found}");
            let receipt = file_name(at(run.inputs(arm), &["receipt", "path"]));
            assert!(!opened.contains(&receipt), "arm {arm} reads no receipt");
        }
        let (out, opened) = run.named(&sheet, &held, &COUNTS);
        let out = out.expect("a receipt off its digest leaves the values admitted to their checks");
        assert_eq!(items(at(&out, &["receipt_reasons"])).len(), 1);
        let receipt = file_name(at(run.inputs(5), &["receipt", "path"]));
        assert!(
            opened.contains(&receipt),
            "the control arm reads the receipt"
        );
        run.done();
    }

    #[test]
    fn a_sum_starts_from_positive_zero() {
        let mut run = Run::of(&DOCUMENT, "a_sum_starts_from_positive_zero");
        let out = full(&mut run, |sheet| {
            set_row(sheet, "detection", "(detection - detection) * (1 - 2)");
            object_mut(sheet, &["scenarios", TAKEOVER])
                .insert("steps", parsed(r#"[{"rows": ["detection"]}]"#));
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert!(negative_zero(at(scenario, &["steps", "0", "time"])));
        assert!(positive_zero(at(scenario, &["time"])));
        assert_eq!(at(scenario, &["sensitivity"]), &Value::Null);
        let out = full(&mut run, |sheet| {
            let zero = parsed(r#"{"kind": "owner", "unit": "s", "owner": "test", "value": 0}"#);
            object_mut(sheet, &["inputs"]).insert("zero", zero);
            set_row(sheet, "detection", "detection - zero");
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert!(negative_zero(at(
            scenario,
            &["rows", "detection", "elasticity", "zero"]
        )));
        assert!(positive_zero(at(scenario, &["sensitivity", "zero"])));
        run.done();
    }

    #[test]
    fn a_nan_partial_of_a_measured_or_calibrated_input_passes_and_a_nan_value_is_refused() {
        let mut run = Run::of(
            &DOCUMENT,
            "a_nan_partial_of_a_measured_or_calibrated_input_passes_and_a_nan_value_is_refused",
        );
        for divisor in ["detection", "volume_bandwidth"] {
            let out = full(&mut run, |sheet| {
                with_huge(
                    sheet,
                    &format!(
                        "detection + fresh_host_attachment / ({divisor} * huge * huge * huge)"
                    ),
                );
            });
            let row = at(&out, &["scenarios", TAKEOVER, "rows", "detection"]);
            assert_eq!(at(row, &["status"]), &text("conditional"), "{divisor}");
            assert!(
                number(at(row, &["elasticity", divisor])).is_nan(),
                "{divisor}"
            );
        }
        for (expression, value) in [
            ("detection + (huge * huge - huge * huge)", "nan"),
            ("detection + ceil(huge * huge)", "inf"),
        ] {
            let refusal = attempt(&mut run, |sheet| with_huge(sheet, expression))
                .expect_err("a value that is not finite is refused");
            assert_eq!(refusal.kind(), Kind::Refused);
            assert_eq!(
                sentence(&refusal),
                format!(
                    "malformed sizing worksheet: row detection evaluates to {value}, no finite non-negative number"
                )
            );
        }
        run.done();
    }

    #[test]
    fn capacity_rows_of_equal_size_tie_and_a_capacity_row_named_twice_is_one_row() {
        let mut run = Run::of(
            &DOCUMENT,
            "capacity_rows_of_equal_size_tie_and_a_capacity_row_named_twice_is_one_row",
        );
        let out = full(&mut run, |sheet| {
            set_input(sheet, "host_attachment_limit", integer(10));
        });
        let capacity = at(&out, &["scenarios", TAKEOVER, "capacity"]);
        assert_eq!(at(capacity, &["tightest"]), &text("host_attachments"));
        assert_eq!(
            at(capacity, &["tied"]),
            &texts(&["host_attachments", "volume_attachments"])
        );
        let out = full(&mut run, |sheet| {
            match object_mut(sheet, &["scenarios", TAKEOVER]).get_mut("capacity") {
                Some(Value::Array(rows)) => rows.push(text("volume_attachments")),
                other => panic!("a capacity list, not {other:?}"),
            }
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        let listed = items(at(scenario, &["capacity", "rows"]));
        assert_eq!(
            listed
                .iter()
                .filter(|row| **row == text("volume_attachments"))
                .count(),
            2
        );
        assert_eq!(at(scenario, &["unfit"]), &texts(&[]));
        assert_eq!(
            at(scenario, &["capacity", "tightest"]),
            &text("volume_attachments")
        );
        assert!(!keys(at(scenario, &["capacity"])).contains(&"tied".to_owned()));
        run.done();
    }

    #[test]
    fn a_step_with_an_admitted_ratio_and_an_unscored_row_is_withheld_without_the_ratios_notes() {
        let mut run = Run::of(
            &DOCUMENT,
            "a_step_with_an_admitted_ratio_and_an_unscored_row_is_withheld_without_the_ratios_notes",
        );
        let out = full(&mut run, |sheet| {
            let committed = at(&check_support::worksheet(), &["inputs", "recovery_ops"]).clone();
            object_mut(sheet, &["inputs"]).insert("recovery_ops", committed);
        });
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(
            at(scenario, &["withheld"]),
            &texts(&["row volume_ops is unscored", "row host_ops is unscored"])
        );
        assert_eq!(at(scenario, &["binding"]), &Value::Null);
        assert_eq!(keys(at(scenario, &["steps", "2"])), ["rows", "binding"]);
        assert!(matches!(
            at(scenario, &["steps", "0", "binding"]),
            Value::String(_)
        ));
        run.done();
    }

    #[test]
    fn two_steps_of_equal_time_bind_at_the_first() {
        let mut run = Run::of(&DOCUMENT, "two_steps_of_equal_time_bind_at_the_first");
        let out = full(&mut run, |sheet| {
            set_input(sheet, "volume_create_latency", integer(900));
        });
        let binding = at(&out, &["scenarios", "actual-volume-loss", "binding"]);
        assert_eq!(at(binding, &["row"]), &text("volume_create"));
        assert_eq!(
            at(binding, &["tied"]),
            &texts(&["volume_create", "cold_refill"])
        );
        run.done();
    }
}

mod shown {
    use super::*;
    use crate::sizing_worksheet::evaluate_support::self_test_text;
    use crate::sizing_worksheet::input_lines;

    const CASE: &str = "the_judges_digests_are_the_callers_texts";

    fn line_of(written: &str, input: &str) -> Value {
        let opening = format!("\"{input}\": {{");
        let at = written
            .lines()
            .position(|line| line.trim_start() == opening)
            .unwrap_or_else(|| panic!("the worksheet's text opens the input {input}"));
        integer(u64::try_from(at).expect("a line's place") + 1)
    }

    fn lined(sheet: &Value) -> (Value, String) {
        let mut run = Run::of(&DOCUMENT, CASE);
        let held = default_records();
        let written = self_test_text(sheet);
        let out = run
            .lined(
                sheet,
                &input_lines(written.as_bytes()).expect("the lines fit"),
                &held,
            )
            .unwrap_or_else(|refusal| panic!("the filled worksheet evaluates: {refusal}"));
        (out, written)
    }

    #[test]
    fn a_scored_row_shows_a_calibration_floor_with_its_unit_and_its_line() {
        let (out, written) = lined(&worksheet(&default_records()));
        let row = at(&out, &["scenarios", TAKEOVER, "rows", "volume_read"]);
        assert_eq!(at(row, &["status"]), &text("conditional"));
        let bandwidth = at(row, &["inputs", "volume_bandwidth"]);
        assert_eq!(keys(bandwidth), ["kind", "value", "unit", "line"]);
        assert_eq!(at(bandwidth, &["kind"]), &text("calibrated"));
        almost(
            number(at(bandwidth, &["value"])),
            floor("volume_bandwidth"),
            9,
            "the calibration floor",
        );
        assert_eq!(at(bandwidth, &["unit"]), &text("bytes/s"));
        assert_eq!(
            at(bandwidth, &["line"]),
            &line_of(&written, "volume_bandwidth")
        );
    }

    #[test]
    fn a_scored_row_shows_every_input_its_expression_reads_of_each_kind() {
        let (out, written) = lined(&worksheet(&default_records()));
        let rows = at(&out, &["scenarios", TAKEOVER, "rows"]);
        let expected = [
            ("volume_read", "delta_blocks", "owner", "units"),
            ("volume_read", "e_max", "envelope", "extents"),
            ("volume_read", "io_unit", "structural", "bytes"),
            ("volume_read", "unit_entries", "structural", "entries"),
            ("volume_read", "volume_bandwidth", "calibrated", "bytes/s"),
            ("detection", "detection", "measured", "s"),
        ];
        for (row, input, kind, unit) in expected {
            let shown = at(rows, &[row, "inputs", input]);
            assert_eq!(at(shown, &["kind"]), &text(kind), "{row} {input}");
            assert_eq!(at(shown, &["unit"]), &text(unit), "{row} {input}");
            assert_eq!(at(shown, &["line"]), &line_of(&written, input), "{input}");
        }
        assert_eq!(
            keys(at(rows, &["volume_read", "inputs"])),
            [
                "delta_blocks",
                "e_max",
                "io_unit",
                "unit_entries",
                "volume_bandwidth"
            ]
        );
        almost(
            number(at(rows, &["detection", "inputs", "detection", "value"])),
            measured("detection"),
            9,
            "the measured detection",
        );
        assert_eq!(
            number(at(
                rows,
                &["volume_read", "inputs", "delta_blocks", "value"]
            )),
            owner("delta_blocks")
        );
    }

    #[test]
    fn a_store_window_written_in_milliseconds_shows_seconds_beside_its_value() {
        let mut sheet = worksheet(&default_records());
        set_input(&mut sheet, "store_burst_window", integer(60_000));
        let (out, written) = lined(&sheet);
        let row = at(&out, &["scenarios", TAKEOVER, "rows", "store_load"]);
        assert_eq!(at(row, &["status"]), &text("conditional"));
        let window = at(row, &["inputs", "store_burst_window"]);
        assert_eq!(keys(window), ["kind", "value", "unit", "line"]);
        assert_eq!(at(window, &["kind"]), &text("owner"));
        assert_eq!(at(window, &["value"]), &integer(60_000));
        assert_eq!(at(window, &["unit"]), &text("s"));
        assert_eq!(
            at(window, &["line"]),
            &line_of(&written, "store_burst_window")
        );
    }

    #[test]
    fn a_row_evaluated_with_no_lines_shows_its_inputs_with_no_line() {
        let mut run = Run::of(&DOCUMENT, CASE);
        let held = default_records();
        let out = run
            .lined(
                &worksheet(&held),
                &crate::sizing_worksheet::Lines::new(),
                &held,
            )
            .expect("the filled worksheet evaluates");
        let bandwidth = at(
            &out,
            &[
                "scenarios",
                TAKEOVER,
                "rows",
                "volume_read",
                "inputs",
                "volume_bandwidth",
            ],
        );
        assert_eq!(keys(bandwidth), ["kind", "value", "unit"]);
    }

    #[test]
    fn an_unscored_row_shows_no_inputs() {
        let mut sheet = worksheet(&default_records());
        set_input(&mut sheet, "delta_blocks", Value::Null);
        let (out, _) = lined(&sheet);
        let row = at(&out, &["scenarios", TAKEOVER, "rows", "volume_read"]);
        assert_eq!(at(row, &["status"]), &text("unscored"));
        assert!(!keys(row).contains(&"inputs".to_owned()));
    }
}
