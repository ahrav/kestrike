//! The carried cases replay `evaluate_missing_recorded.json`: the n-th evaluation of a case runs on
//! the n-th arrangement its recorded calls name. `Case` counts the evaluations a case has made, so
//! `Case::edit`, `Case::entry` and `Case::receipt` read the inputs of the evaluation that runs next.
//! `FIXTURE` holds each edited receipt as its built receipt's index, its edit's name and its
//! digest, and `RECORDING` holds that receipt written whole for the replay.

use std::sync::LazyLock;

use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::{IDENTITY, NO_PATCH, RecordKind, Records, pin};
use crate::python::{hexdigest, round};
use crate::sizing_worksheet::COUNTS;
use crate::sizing_worksheet::check_support::{self, word};
use crate::sizing_worksheet::evaluate_support::{
    Run, index_of, number, provenance, recorded, records, self_test_text, worksheet_of,
};
use crate::text::Text;

const TAKEOVER: &str = "standby-takeover";

/// `RECORDING` is the case file's recorded document with each edited receipt written whole: an
/// entry `{"of", "edit", "sha256"}` of `texts` becomes the text of entry `of` with the edit applied
/// and written as the self-test writes a receipt, and the written text's SHA-256 is `sha256`.
static RECORDING: LazyLock<Object> = LazyLock::new(|| {
    let mut document = FIXTURE.clone();
    let held = items(FIXTURE.get("texts").expect("the recorded texts"));
    let texts = held
        .iter()
        .map(|entry| match entry {
            Value::Object(edited) => Value::String(Text::from(applied(held, edited))),
            text => text.clone(),
        })
        .collect();
    document.insert("texts", Value::Array(texts));
    for arrangement in items(document.get("arrangements").expect("the arrangements")) {
        placed_names(arrangement);
    }
    document
});

fn placed_names(arrangement: &Value) {
    let files = members(at(arrangement, &["files"]));
    for (name, _) in files.iter() {
        let name = name.to_string();
        let number = name.strip_prefix('f').unwrap_or_default();
        assert!(
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()),
            "the arrangement's file {name} is a name f<n> of the case directory"
        );
    }
    paths_of(at(arrangement, &["document"]), files);
}

fn paths_of(value: &Value, files: &Object) {
    match value {
        Value::Object(object) => {
            for (key, member) in object.iter() {
                if *key == "path" {
                    let path = word(member);
                    let name = path
                        .strip_prefix("{dir}/")
                        .unwrap_or_else(|| panic!("the path {path} stands in the case directory"));
                    assert!(
                        files.get(name).is_some(),
                        "the path {path} names a file of its arrangement"
                    );
                } else {
                    paths_of(member, files);
                }
            }
        }
        Value::Array(entries) => entries.iter().for_each(|entry| paths_of(entry, files)),
        _ => {}
    }
}

static FIXTURE: LazyLock<Object> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("evaluate_missing_recorded.json"))
        .expect("the recorded document is JSON");
    provenance(document).unwrap_or_else(|problem| panic!("{problem}"))
});

fn applied(texts: &[Value], edited: &Object) -> String {
    let of = index_of(
        edited
            .get("of")
            .expect("an edited receipt names the index of its receipt"),
    );
    let name = word(
        edited
            .get("edit")
            .expect("an edited receipt names its edit"),
    );
    let mut receipt = json::parse(word(&texts[of])).expect("a recorded receipt is JSON");
    let (_, edit) = EDITS
        .iter()
        .find(|(edit, _)| *edit == name)
        .unwrap_or_else(|| panic!("the case file holds the receipt edit {name}"));
    edit(&mut receipt);
    let written = self_test_text(&receipt);
    assert_eq!(
        hexdigest(written.as_bytes()),
        word(edited.get("sha256").expect("an edited receipt's SHA-256")),
        "the receipt edit {name} writes the receipt the self-test wrote"
    );
    written
}

type Edit = fn(&mut Value);

/// `EDITS` names each change the cases of this module make to a built receipt's document.
const EDITS: [(&str, Edit); 18] = [
    ("negative_uncertainty", |d| {
        object_mut(
            d,
            &["comparison", "calibration", "terms", "host_iops", "end"],
        )
        .insert("uncertainty", Value::Float(-1.0));
    }),
    ("nan_value", |d| {
        object_mut(
            d,
            &["comparison", "calibration", "terms", "host_iops", "end"],
        )
        .insert("value", Value::Float(f64::NAN));
    }),
    ("no_reasons", |d| {
        object_mut(d, &["comparison", "calibration"]).insert("reasons", Value::Null);
    }),
    ("envelope", |d| {
        object_mut(d, &[]).insert("envelope", json_of(r#"{"version": 0}"#));
    }),
    ("no_comparison", |d| removed(d, &[], "comparison")),
    ("hosts_list", |d| {
        object_mut(d, &[]).insert("hosts", Value::Array(Vec::new()));
    }),
    ("whole", |d| {
        for phase in ["start", "end"] {
            let entry = object_mut(
                d,
                &[
                    "comparison",
                    "calibration",
                    "terms",
                    "volume_bandwidth",
                    phase,
                ],
            );
            let half = number(entry.get("value").expect("a term's value")) / 2.0;
            entry.insert("uncertainty", Value::Float(half));
        }
    }),
    ("gone", |d| {
        let terms = ["comparison", "calibration", "terms", "volume_bandwidth"];
        object_mut(d, &[&terms[..], &["start"]].concat()).insert("uncertainty", Value::Float(0.0));
        let end = object_mut(d, &[&terms[..], &["end"]].concat());
        let value = end.get("value").expect("a term's value").clone();
        end.insert("uncertainty", value);
    }),
    ("short_key", |d| {
        let cells = object_mut(d, &["cells"]);
        let cell = cells.remove(&detection_key()).expect("the detection cell");
        cells.insert(short_key(), cell);
    }),
    ("judge", |d| {
        object_mut(d, &[]).insert("judge_sha256", text(&"0".repeat(64)));
    }),
    ("manifest", |d| {
        object_mut(d, &[]).insert("manifest_sha256", text(&"0".repeat(64)));
    }),
    ("campaign", |d| {
        object_mut(d, &[]).insert("campaign", text("measure-1"));
    }),
    ("no_verdict", |d| {
        removed(d, &["cells", &detection_key()], "verdict")
    }),
    ("no_store_column", |d| removed(d, &["columns"], "store")),
    ("header_list", |d| {
        object_mut(d, &["cells", &detection_key()]).insert("header", Value::Array(Vec::new()));
    }),
    ("no_ranking", |d| removed(d, &[], "ranking")),
    ("no_hardware_label", |d| {
        removed(d, &["columns", "hardware"], "label")
    }),
    ("no_volume_bandwidth_term", |d| {
        removed(
            d,
            &["comparison", "calibration", "terms"],
            "volume_bandwidth",
        );
    }),
];

fn object_mut<'v>(value: &'v mut Value, path: &[&str]) -> &'v mut Object {
    let mut value = value;
    for step in path {
        value = match value {
            Value::Object(object) => object
                .get_mut(step)
                .unwrap_or_else(|| panic!("the document holds {step} along {path:?}")),
            other => panic!("{step} of {other:?}"),
        };
    }
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn removed(value: &mut Value, path: &[&str], key: &str) {
    object_mut(value, path)
        .remove(key)
        .unwrap_or_else(|| panic!("the document holds {key} along {path:?}"));
}

fn at<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, step| match value {
        Value::Object(object) => object
            .get(step)
            .unwrap_or_else(|| panic!("the value holds {step} along {path:?}")),
        other => panic!("{step} of {other:?}"),
    })
}

fn json_of(text: &str) -> Value {
    json::parse(text).expect("a literal of the case is JSON")
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn texts(values: &[&str]) -> Value {
    Value::Array(values.iter().map(|value| text(value)).collect())
}

fn holds(list: &Value, wanted: &str) -> bool {
    items(list).contains(&text(wanted))
}

/// `cell_key` writes the identity of a hardware or simulation cell on host `h1` of campaign
/// `measure-0` as the self-test keys it: the JSON list of the identity's values in identity order.
fn cell_key(field: &str, class: &str, stratum: &str, evidence: &str) -> String {
    let n_max = recorded_fills("envelope")
        .get("n_max")
        .expect("the envelope's N_max");
    let values = IDENTITY.map(|name| match name {
        "campaign" => text("measure-0"),
        "commit" => text(&"c".repeat(40)),
        "patch_sha256" => text(NO_PATCH),
        "cpu_family" => text("zen4"),
        "class" => text(class),
        "field" => text(field),
        "stratum" => text(stratum),
        "evidence" => text(evidence),
        "host" => text("h1"),
        "samples_sha256" => Value::Null,
        "n_max" => n_max.clone(),
        other => panic!("the identity holds no value {other}"),
    });
    json::line(&Value::Array(values.to_vec()))
}

fn detection_key() -> String {
    cell_key("detection", "warm-takeover", "recovery", "hardware")
}

/// `short_key` is the detection cell's identity without its last value, N_max.
fn short_key() -> String {
    match json_of(&detection_key()) {
        Value::Array(mut values) => {
            values.pop();
            json::line(&Value::Array(values))
        }
        other => panic!("a list, not {other:?}"),
    }
}

fn recorded_fills(group: &str) -> &'static Object {
    members(at(
        FIXTURE.get("fills").expect("the recorded fills"),
        &[group],
    ))
}

fn recorded_fill(group: &str, name: &str) -> f64 {
    number(at(
        FIXTURE.get("fills").expect("the recorded fills"),
        &[group, name],
    ))
}

static FILLED: LazyLock<Records> = LazyLock::new(|| held_at(Some(0.05)));

static SHEET: LazyLock<Value> = LazyLock::new(|| worksheet_of(&RECORDING, &FILLED));

fn held_at(band: Option<f64>) -> Records {
    let member = band.map_or_else(|| "committed".to_owned(), crate::python::repr_float);
    let statistics = format!("statistics-{member}");
    let held = records(&RECORDING, band, &statistics);
    let digests = members(FIXTURE.get("records").expect("the recorded record digests"));
    for (kind, member) in [
        (RecordKind::Frame, "frame"),
        (RecordKind::Statistics, statistics.as_str()),
        (RecordKind::Policy, "policy"),
    ] {
        let pinned = pin(&held, kind).expect("a record holds its version");
        assert_eq!(
            at(&pinned, &["sha256"]),
            digests
                .get(member)
                .expect("the recording holds the record's digest"),
            "the {member} record the evaluation reads"
        );
    }
    held
}

fn filled() -> Records {
    FILLED.clone()
}

fn without_handoff(held: &Records) -> Value {
    let mut sheet = worksheet_of(&RECORDING, held);
    let committed = check_support::worksheet();
    for (name, _) in recorded_fills("handoff").iter() {
        let entry = at(&committed, &["inputs", &name.to_string()]).clone();
        object_mut(&mut sheet, &["inputs"]).insert(name.clone(), entry);
    }
    sheet
}

fn with_quantile(held: &Records, quantile: Value) -> Value {
    let mut sheet = worksheet_of(&RECORDING, held);
    let scenarios = object_mut(&mut sheet, &["scenarios"]);
    let names: Vec<String> = scenarios.iter().map(|(name, _)| name.to_string()).collect();
    for name in names {
        object_mut(&mut sheet, &["scenarios", &name]).insert("quantile", quantile.clone());
    }
    sheet
}

struct Case {
    run: Run,
    made: usize,
}

impl Case {
    fn of(name: &'static str) -> Self {
        Self {
            run: Run::of(&RECORDING, name),
            made: 0,
        }
    }

    fn evaluate(&mut self, sheet: &Value, held: &Records) -> Result<Value, Refusal> {
        let result = self.run.evaluate(sheet, held, &COUNTS);
        self.made += 1;
        result
    }

    fn arrangement(&self) -> &'static Value {
        let arrangements = items(RECORDING.get("arrangements").expect("the arrangements"));
        &arrangements[self.run.arrangement(self.made)]
    }

    fn document(&self) -> &'static Object {
        members(at(self.arrangement(), &["document"]))
    }

    fn values(&self) -> &'static Object {
        members(
            self.document()
                .get("values")
                .expect("the inputs document's values"),
        )
    }

    fn entry(&self, name: &str) -> &'static Object {
        let entries = self
            .values()
            .get(name)
            .unwrap_or_else(|| panic!("values of {name}"));
        members(&items(entries)[0])
    }

    fn receipt_index(&self) -> usize {
        let path = word(at(self.arrangement(), &["document", "receipt", "path"]));
        let name = path.rsplit_once('/').expect("a receipt's path").1;
        index_of(at(self.arrangement(), &["files", name]))
    }

    fn edit(&self) -> Option<&'static str> {
        match &items(FIXTURE.get("texts").expect("the recorded texts"))[self.receipt_index()] {
            Value::Object(edited) => {
                Some(word(edited.get("edit").expect("an edited receipt's edit")))
            }
            _ => None,
        }
    }

    fn receipt(&self) -> Value {
        let texts = items(RECORDING.get("texts").expect("the recorded texts"));
        json::parse(word(&texts[self.receipt_index()])).expect("a recorded receipt is JSON")
    }

    fn done(&self) {
        self.run.done();
    }
}

fn passed(case: &mut Case, sheet: &Value, held: &Records) -> Value {
    case.evaluate(sheet, held)
        .unwrap_or_else(|refusal| panic!("the worksheet evaluates: {refusal}"))
}

fn full(case: &mut Case) -> Value {
    passed(case, &SHEET, &FILLED)
}

fn edited(case: &mut Case, edit: &str) -> Value {
    assert_eq!(
        case.edit(),
        Some(edit),
        "evaluation {}'s receipt",
        case.made
    );
    full(case)
}

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn header(case: &Case, key: &str, member: &str) -> Value {
    at(&case.receipt(), &["cells", key, "header", member]).clone()
}

fn end_phase(case: &Case, member: &str) -> f64 {
    let path = [
        "comparison",
        "calibration",
        "terms",
        "volume_bandwidth",
        "end",
        member,
    ];
    number(at(&case.receipt(), &path))
}

fn supplied(case: &Case) -> String {
    let mut values = Object::new();
    for (name, entries) in case.values().iter() {
        let mut entries = entries.clone();
        if let Value::Array(entries) = &mut entries {
            for entry in entries.iter_mut() {
                removed(entry, &[], "evidence");
            }
        }
        values.insert(name.clone(), entries);
    }
    json::line(&Value::Object(values))
}

fn row<'v>(out: &'v Value, scenario: &str, row: &str) -> &'v Value {
    at(out, &["scenarios", scenario, "rows", row])
}

fn detection(out: &Value) -> &Value {
    row(out, TAKEOVER, "detection")
}

fn unscored<'v>(out: &'v Value, scenario: &str, name: &str) -> &'v Value {
    let entry = row(out, scenario, name);
    assert_eq!(at(entry, &["status"]), &text("unscored"), "row {name}");
    at(entry, &["missing"])
}

fn refused(result: Result<Value, Refusal>) -> Refusal {
    let refusal = result.expect_err("the evaluation is refused");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    refusal
}

/// `almost` holds `first` and `second` to seven decimal places, the default of the self-test's
/// `assertAlmostEqual`: equal values pass, and otherwise their absolute difference, rounded to
/// seven digits by `round`, must be zero.
fn almost(first: f64, second: f64, what: &str) {
    let rounded = round(&Value::Float((first - second).abs()), 7);
    assert!(
        first == second || rounded == Some(Value::Float(0.0)),
        "{what}: {first} and {second} differ at 7 places"
    );
}

fn floor(name: &str) -> f64 {
    recorded_fill("calibrated", name) - recorded_fill("uncertainty", name)
}

fn read_bytes(held: &Records) -> f64 {
    let frame = held.get(RecordKind::Frame).document();
    let e_max = number(at(frame, &["envelope", "e_max"]));
    (1.0 + (e_max / 41.0).ceil() + recorded_fill("owner", "delta_blocks")) * 4096.0
}

fn receipt_path(out: &Value) -> &str {
    let path = word(at(out, &["receipt", "path"]));
    assert!(
        !path.contains("{dir}"),
        "the output names its receipt by the case directory: {path}"
    );
    path
}

fn directory(out: &Value) -> &str {
    receipt_path(out)
        .rsplit_once('/')
        .expect("a receipt's path")
        .0
}

macro_rules! carried {
    ($(fn $name:ident($case:ident) $body:block)+) => {
        const CARRIED: &[&str] = &[$(stringify!($name)),+];
        $(
            #[test]
            fn $name() {
                let $case = &mut Case::of(stringify!($name));
                $body
                $case.done();
            }
        )+
    };
}

carried! {
    fn a_handoff_input_stays_unscored_and_withholds_the_binding(case) {
        let held = filled();
        let out = passed(case, &without_handoff(&held), &held);
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(at(scenario, &["binding"]), &Value::Null);
        assert_eq!(
            at(scenario, &["withheld"]),
            &texts(&[
                "row volume_ops is unscored",
                "row host_ops is unscored",
                "row index_build is unscored"
            ])
        );
        assert_eq!(
            at(scenario, &["rows", "volume_read", "status"]),
            &text("conditional")
        );
        assert_eq!(
            at(scenario, &["capacity", "withheld"]),
            &texts(&["row host_ram is unscored"])
        );
        assert!(holds(
            at(&out, &["scenarios", "fresh-host-recovery", "withheld"]),
            "row fresh_host_designation is unscored"
        ));
        assert!(holds(
            at(
                row(&out, "actual-volume-loss", "volume_create"),
                &["missing"]
            ),
            "volume_create_latency has no measured source: volume-loss-separation: The reconciler's actual-volume-loss \
             path records the loss judgment, the create request and the replacement volume's attach."
        ));
    }

    fn an_unrecorded_quantile_a_value_at_another_quantile_or_below_the_floor_is_missing(case) {
        let held = filled();
        let out = passed(case, &with_quantile(&held, Value::Null), &held);
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&["detection: the owner records no quantile for this scenario"])
        );
        assert_eq!(case.entry("detection").get("statistic"), Some(&text("p90")));
        let out = full(case);
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&["detection has no measured value at p99"])
        );
        for (samples, kind) in [(999, "edge"), (99, "beyond the sample")] {
            assert_eq!(case.entry("detection").get("samples"), Some(&integer(samples)));
            let out = full(case);
            assert_eq!(
                at(detection(&out), &["missing"]),
                &texts(&[&format!(
                    "detection: p99 over {samples} samples reads {kind}, so it reports no quantile"
                )])
            );
        }
        assert_eq!(case.entry("detection").get("samples"), Some(&integer(1000)));
        let out = full(case);
        assert_eq!(at(detection(&out), &["status"]), &text("conditional"));
    }

    fn a_cell_of_another_class_field_or_stratum_is_missing_so_host_loss_never_takes_a_cold_measurement(case) {
        for spec in [
            ["detection", "volume-loss-control", "recovery"],
            ["coverage", "warm-takeover", "recovery"],
            ["detection", "warm-takeover", "publication"],
        ] {
            let key = cell_key(spec[0], spec[1], spec[2], "hardware");
            assert_eq!(case.entry("detection").get("cell"), Some(&text(&key)), "{spec:?}");
            let out = full(case);
            assert_eq!(
                at(detection(&out), &["missing"]),
                &texts(&[&format!(
                    "detection: cell {key} measures {}, not detection/warm-takeover/recovery",
                    spec.join("/")
                )]),
                "{spec:?}"
            );
        }
    }

    fn a_cell_of_another_evidence_kind_an_untrusted_clock_or_an_unadmitted_host_is_missing(case) {
        let checkpoint = cell_key("checkpoint_units", "warm-takeover", "publication", "simulation");
        assert_eq!(case.entry("checkpoint_units").get("cell"), Some(&text(&checkpoint)));
        let out = full(case);
        assert_eq!(
            at(row(&out, TAKEOVER, "host_read"), &["status"]),
            &text("conditional")
        );
        let simulated = cell_key("detection", "warm-takeover", "recovery", "simulation");
        assert_eq!(case.entry("detection").get("cell"), Some(&text(&simulated)));
        let out = full(case);
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&[&format!(
                "detection: cell {simulated} is no hardware evidence of an admitted host with a trusted clock"
            )])
        );
        let key = detection_key();
        for (clock, admitted) in [("untrusted", true), ("trusted", false)] {
            let host = case.receipt();
            let host = at(&host, &["hosts", "h1"]);
            assert_eq!(
                (at(host, &["clock"]), at(host, &["admitted"])),
                (&text(clock), &Value::Bool(admitted))
            );
            let out = full(case);
            assert_eq!(
                unscored(&out, TAKEOVER, "detection"),
                &texts(&[&format!(
                    "detection: cell {key} is no hardware evidence of an admitted host with a trusted clock"
                )]),
                "clock {clock}, admitted {admitted}"
            );
        }
    }

    fn a_sizing_field_outside_the_receipts_sizing_hand_off_is_missing(case) {
        assert_eq!(at(&case.receipt(), &["sizing", "cells"]), &Value::Array(Vec::new()));
        let out = full(case);
        let missing = unscored(&out, TAKEOVER, "store_load");
        assert!(holds(
            at(&out, &["scenarios", TAKEOVER, "capacity", "withheld"]),
            "row store_load is unscored"
        ));
        let key = cell_key("store_requests", "warm-takeover", "recovery", "hardware");
        assert_eq!(
            missing,
            &texts(&[&format!(
                "store_requests: cell {key} is not in the receipt's sizing hand-off"
            )])
        );
    }

    fn inputs_measured_at_another_object_count_or_volume_size_are_not_extrapolated(case) {
        let objects = json::line(
            recorded_fills("envelope")
                .get("n_max")
                .expect("the envelope's N_max"),
        );
        let mut out = Value::Null;
        for (row, name) in [
            ("campaign_ram", "peak_ram"),
            ("worker_cpu", "activation_cpu"),
            ("store_load", "store_requests"),
            ("host_read", "checkpoint_units"),
            ("store_steps", "coverage"),
        ] {
            let stratum = if name == "checkpoint_units" {
                "publication"
            } else {
                "recovery"
            };
            let key = cell_key(name, "warm-takeover", stratum, "hardware");
            assert_eq!(header(case, &key, "objects_measured"), integer(1 << 18));
            out = full(case);
            let why = format!(
                "{name}: cell {key} was measured at objects_measured {}, not n_max {objects}, and no \
                 value is extrapolated",
                1 << 18
            );
            assert!(holds(unscored(&out, TAKEOVER, row), &why), "row {row}");
        }
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(at(scenario, &["binding"]), &Value::Null);
        let withheld = items(at(scenario, &["withheld"]));
        assert!(
            withheld
                .iter()
                .any(|why| word(why).starts_with("l_data_ratio: cell")),
            "{withheld:?}"
        );
        let key = cell_key("cold_refill", "volume-loss-control", "recovery", "hardware");
        assert_eq!(header(case, &key, "volume_size_bytes"), integer(1 << 39));
        let out = full(case);
        assert_eq!(
            unscored(&out, "actual-volume-loss", "cold_refill"),
            &texts(&[&format!(
                "cold_refill: cell {key} was measured at volume_size_bytes {}, not the envelope's {}, and \
                 no value is extrapolated",
                1_u64 << 39,
                1_u64 << 40
            )])
        );
        let loss = &["scenarios", "actual-volume-loss", "binding"];
        assert_eq!(at(&out, loss), &Value::Null);
        assert_eq!(header(case, &key, "objects_measured"), integer(1 << 18));
        let out = full(case);
        assert_eq!(
            unscored(&out, "actual-volume-loss", "cold_refill"),
            &texts(&[&format!(
                "cold_refill: cell {key} was measured at objects_measured {}, not n_max {objects}, and no \
                 value is extrapolated",
                1 << 18
            )])
        );
        assert_eq!(at(&out, loss), &Value::Null);
    }

    fn a_drifted_or_malformed_calibration_a_missing_band_or_a_foreign_receipt_admits_no_rate(case) {
        let terms = "['host_bandwidth', 'host_iops', 'ram_build_rate', 'volume_bandwidth', \
                     'volume_iops', 'worker_cpu', 'worker_slots']";
        let calibrated = recorded_fill("calibrated", "volume_bandwidth");
        assert_eq!(end_phase(case, "value"), calibrated * 1.2);
        let out = full(case);
        assert_eq!(
            unscored(&out, TAKEOVER, "volume_read"),
            &texts(&[&format!(
                "volume_bandwidth: calibration terms {terms} drift past the band 0.05"
            )])
        );
        let calibrated = recorded_fill("calibrated", "volume_bandwidth");
        assert_eq!(end_phase(case, "value"), calibrated * 1.049);
        let out = full(case);
        assert_eq!(
            unscored(&out, TAKEOVER, "volume_read"),
            &texts(&[&format!(
                "volume_bandwidth: the uncertainty of calibration terms {terms} spans the drift band 0.05"
            )])
        );
        let term = "volume_bandwidth: calibration term host_iops lacks a positive start or end value \
                    with a non-negative uncertainty";
        for (edit, why) in [
            ("negative_uncertainty", term),
            ("nan_value", term),
            (
                "no_reasons",
                "volume_bandwidth: the receipt's calibration holds no list of reasons and table of terms",
            ),
        ] {
            let out = edited(case, edit);
            assert_eq!(
                at(row(&out, TAKEOVER, "volume_read"), &["missing"]),
                &texts(&[why])
            );
        }
        let committed = held_at(None);
        let out = passed(case, &worksheet_of(&RECORDING, &committed), &committed);
        assert_eq!(
            at(row(&out, TAKEOVER, "volume_read"), &["missing"]),
            &texts(&[
                "volume_bandwidth: the statistics version declares no drift band, so no calibration is stable"
            ])
        );
        let out = passed(case, &worksheet_of(&RECORDING, &committed), &committed);
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&["detection: the receipt was judged under other records than the committed ones"])
        );
        for (edit, why) in [
            ("envelope", "the receipt's format envelope is not"),
            ("no_comparison", "the receipt holds no comparison"),
            ("hosts_list", "the receipt's cells, columns, hosts"),
        ] {
            let out = edited(case, edit);
            let missing = items(at(detection(&out), &["missing"]));
            assert!(word(&missing[0]).contains(why), "{why}: {missing:?}");
        }
        assert_eq!(case.edit(), None);
        let out = full(case);
        let path = receipt_path(&out);
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&[&format!(
                "detection: comparison receipt '{path}' is not the file its SHA-256 names"
            )])
        );
    }

    fn the_calibrated_floor_is_the_lower_phase_and_a_non_positive_floor_is_missing(case) {
        let banded = held_at(Some(0.1));
        let uncertainty = recorded_fill("uncertainty", "volume_bandwidth");
        let calibrated = recorded_fill("calibrated", "volume_bandwidth");
        assert_eq!(end_phase(case, "value"), calibrated * 1.01);
        assert_eq!(end_phase(case, "uncertainty"), uncertainty * 3.0);
        let out = passed(case, &worksheet_of(&RECORDING, &banded), &banded);
        let start = floor("volume_bandwidth");
        let end = recorded_fill("calibrated", "volume_bandwidth") * 1.01
            - 3.0 * recorded_fill("uncertainty", "volume_bandwidth");
        assert!(start < end, "{start} < {end}");
        let read = read_bytes(&banded);
        let value = |out: &Value| number(at(row(out, TAKEOVER, "volume_read"), &["value"]));
        almost(value(&out), read / start, "the start phase's floor");
        let calibrated = recorded_fill("calibrated", "volume_bandwidth");
        assert_eq!(end_phase(case, "value"), calibrated * 0.99);
        let out = passed(case, &worksheet_of(&RECORDING, &banded), &banded);
        let end = recorded_fill("calibrated", "volume_bandwidth") * 0.99
            - 3.0 * recorded_fill("uncertainty", "volume_bandwidth");
        almost(value(&out), read / end, "the end phase's floor");
        let wide = held_at(Some(2.0));
        assert_eq!(case.edit(), Some("whole"));
        let out = passed(case, &worksheet_of(&RECORDING, &wide), &wide);
        assert_eq!(
            at(row(&out, TAKEOVER, "volume_read"), &["status"]),
            &text("conditional")
        );
        assert_eq!(case.edit(), Some("gone"));
        let out = passed(case, &worksheet_of(&RECORDING, &wide), &wide);
        assert_eq!(
            at(row(&out, TAKEOVER, "volume_read"), &["missing"]),
            &texts(&["volume_bandwidth's calibrated floor 0.0 is not positive"])
        );
    }

    fn evidence_off_its_digest_is_missing(case) {
        let evidence = members(case.entry("detection").get("evidence").expect("the evidence"));
        assert_eq!(evidence.get("sha256"), Some(&text(&"0".repeat(64))));
        let evidence = word(evidence.get("path").expect("the evidence's path"));
        let out = full(case);
        let path = evidence.replace("{dir}", directory(&out));
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&[&format!(
                "detection: evidence '{path}' is not the file its SHA-256 names"
            )])
        );
    }

    fn a_cell_key_without_every_identity_value_is_missing(case) {
        let out = edited(case, "short_key");
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&[&format!(
                "detection: cell {} is no cell identity of {} values",
                short_key(),
                IDENTITY.len()
            )])
        );
    }

    fn a_receipt_of_another_judge_or_manifest_or_a_cell_of_another_campaign_admits_nothing(case) {
        for edit in ["judge", "manifest"] {
            let out = edited(case, edit);
            assert_eq!(
                at(detection(&out), &["missing"]),
                &texts(&[
                    "detection: the receipt was judged by another measurement-frame.py or manifest than \
                     the committed ones"
                ]),
                "{edit}"
            );
        }
        let out = edited(case, "campaign");
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&[&format!(
                "detection: cell {} belongs to campaign measure-0, not the receipt's",
                detection_key()
            )])
        );
    }

    fn the_output_states_whose_declarations_the_receipt_and_the_values_are(case) {
        let declared = text(
            "the receipt's judgments and the inputs file's values, sample counts and censored counts are \
             their producer's declarations; evaluate compares the receipt file and each evidence file \
             with its referenced SHA-256, and the judge, manifest and record digests the receipt states \
             with the committed ones",
        );
        for (edit, status) in [(None, "conditional"), (Some("judge"), "unscored")] {
            assert_eq!(case.edit(), edit);
            let out = full(case);
            assert_eq!(
                (at(detection(&out), &["status"]), at(&out, &["provenance"])),
                (&text(status), &declared)
            );
        }
    }

    fn a_field_admit_reads_off_its_shape_refuses_the_receipt(case) {
        let why = "the receipt's cells, columns, hosts, sizing hand-off, reasons or campaign are off their shape";
        for edit in [
            "no_verdict",
            "no_store_column",
            "header_list",
            "no_ranking",
            "no_hardware_label",
        ] {
            let out = edited(case, edit);
            assert_eq!(
                at(detection(&out), &["missing"]),
                &texts(&[&format!("detection: {why}")]),
                "{edit}"
            );
            assert_eq!(at(&out, &["receipt_reasons"]), &texts(&[why]), "{edit}");
        }
    }

    fn a_quantile_over_censored_runs_or_below_its_own_floor_is_missing(case) {
        assert_eq!(case.entry("detection").get("censored"), Some(&integer(20)));
        let out = full(case);
        assert_eq!(at(detection(&out), &["status"]), &text("conditional"));
        assert!(holds(
            at(detection(&out), &["conditions"]),
            "detection: p99 over 2000 samples with 20 censored, 20 expected exceedances, as the inputs \
             file states"
        ));
        assert_eq!(case.entry("detection").get("censored"), Some(&integer(21)));
        let out = full(case);
        assert_eq!(
            at(detection(&out), &["missing"]),
            &texts(&["detection: p99 over 2000 samples ranks among its 21 censored runs"])
        );
        let held = filled();
        for (quantile, samples, status) in [
            ("p999", 10000, "conditional"),
            ("p999", 9999, "unscored"),
            ("p90", 100, "conditional"),
            ("p90", 99, "unscored"),
        ] {
            let entry = case.entry("detection");
            assert_eq!(
                (entry.get("statistic"), entry.get("samples")),
                (Some(&text(quantile)), Some(&integer(samples)))
            );
            let out = passed(case, &with_quantile(&held, text(quantile)), &held);
            assert_eq!(
                at(detection(&out), &["status"]),
                &text(status),
                "{quantile} over {samples} samples"
            );
        }
    }

    fn a_missing_ratio_alone_withholds_the_binding_and_an_early_step_can_bind(case) {
        assert!(case.values().get("l_data_ratio").is_none());
        let out = full(case);
        let scenario = at(&out, &["scenarios", TAKEOVER]);
        assert_eq!(
            at(scenario, &["withheld"]),
            &texts(&["l_data_ratio has no measured value at p99"])
        );
        assert_eq!(at(scenario, &["binding"]), &Value::Null);
        assert_eq!(case.entry("detection").get("value"), Some(&Value::Float(1000.0)));
        let out = full(case);
        assert_eq!(
            at(&out, &["scenarios", TAKEOVER, "binding", "row"]),
            &text("detection")
        );
    }

    fn a_calibration_without_a_worksheet_term_or_a_value_past_float_range(case) {
        let out = edited(case, "no_volume_bandwidth_term");
        assert_eq!(
            at(row(&out, TAKEOVER, "volume_read"), &["missing"]),
            &texts(&["volume_bandwidth: the receipt's calibration holds no term volume_bandwidth"])
        );
        let held = filled();
        let huge = case.entry("detection").get("value");
        assert!(
            matches!(huge, Some(Value::Integer(value))
                if value.to_string() == format!("1{}", "0".repeat(400))),
            "{huge:?}"
        );
        let refusal = refused(case.evaluate(&worksheet_of(&RECORDING, &held), &held));
        assert!(
            refusal
                .sentence()
                .to_string()
                .contains("row detection evaluates to inf"),
            "{refusal}"
        );
    }

    fn the_inputs_file_supplies_measured_values_only(case) {
        let held = filled();
        let sheet = without_handoff(&held);
        let entry = |value: &str, samples: &str, censored: &str| {
            format!(
                r#"{{"statistic": "p99", "cell": "x", "value": {value}, "samples": {samples}, "censored": {censored}}}"#
            )
        };
        let one = entry("1.0", "2000", "0");
        let positive = "the values of detection are not one positive value";
        for (name, entries, message) in [
            ("volume_bandwidth", vec![one.clone()], "volume_bandwidth, which is no measured input"),
            (
                "store_request_headroom",
                vec![one.clone()],
                "store_request_headroom, which is no measured input",
            ),
            ("io_unit", vec![one.clone()], "io_unit, which is no measured input"),
            ("recovery_ops", vec![one.clone()], "recovery_ops, which is no measured input"),
            (
                "detection",
                vec![one.clone(), one.clone()],
                "the values of detection are not one positive value per quantile",
            ),
            ("detection", vec![entry("0", "2000", "0")], positive),
            ("detection", vec![entry("1.0", "0", "0")], positive),
            ("detection", vec![entry("1.0", "2000.0", "0")], positive),
            ("detection", vec![entry("1.0", "2000", "2001")], positive),
        ] {
            let expected = format!("{{\"{name}\": [{}]}}", entries.join(", "));
            assert_eq!(supplied(case), expected, "{message}");
            let refusal = refused(case.evaluate(&sheet, &held));
            assert!(
                refusal.sentence().to_string().contains(message),
                "{message}: {refusal}"
            );
        }
        let keys: Vec<String> = case.document().iter().map(|(key, _)| key.to_string()).collect();
        assert_eq!(keys, ["receipt", "values", "probability"]);
        // The replay holds this refusal's sentence to the recorded one.
        refused(case.evaluate(&worksheet_of(&RECORDING, &held), &held));
    }
}

mod new {
    use super::*;

    #[test]
    fn the_recording_holds_each_case_of_the_file_and_the_evaluations_fills() {
        let recorded_cases = members(FIXTURE.get("cases").expect("the recorded cases"));
        let names: Vec<String> = recorded_cases
            .iter()
            .map(|(name, _)| name.to_string())
            .collect();
        assert_eq!(names, CARRIED);
        let calls: usize = recorded_cases
            .iter()
            .map(|(_, calls)| items(calls).len())
            .sum();
        assert_eq!(calls, 68);
        assert_eq!(
            FIXTURE.get("fills").expect("the recorded fills"),
            recorded("fills")
        );
    }
}
