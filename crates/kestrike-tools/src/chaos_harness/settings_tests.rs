use std::fs;

use super::*;
use crate::json;
use crate::paths::tests::Scratch;

const JUDGES: [Judge<'static>; 2] = [
    Judge {
        tool: "chaos-judge-validity",
        digest: "v",
    },
    Judge {
        tool: "chaos-judge-invariant",
        digest: "i",
    },
];

const LEDGER: &str = r#"{
  "fences": [{"id": "ks-fence"}],
  "invariants": [
    {"id": "ks-one", "judge": "chaos-judge-invariant ks-one"},
    {"id": "ks-two", "judge": "chaos-judge-invariant ks-two"}
  ],
  "scenarios": [
    {"id": "ks-upload", "judge": "chaos-judge-validity ks-upload",
     "load": {"reference": " upload , cluster-broad,upload; no figure, applies", "multiple": 1,
              "workers": 28, "batch_s": 30, "for_s": 120, "count_restarts": 3, "count_a_b": 0},
     "deadline_s": 3600, "invariants": ["ks-two", "ks-one"]}
  ]
}"#;

/// Returns [`LEDGER`] with `from` replaced by `to`. Panics unless `from` occurs exactly once in
/// [`LEDGER`].
fn changed(from: &str, to: &str) -> String {
    assert_eq!(
        LEDGER.matches(from).count(),
        1,
        "{from} stands once in the ledger"
    );
    LEDGER.replace(from, to)
}

fn read(ledger: &str, scenario: &str) -> Result<Settings, String> {
    let scratch = Scratch::new("chaos-harness-settings");
    fs::create_dir(scratch.0.join("chaos")).expect("the chaos directory");
    fs::write(scratch.0.join("chaos/ledger.json"), ledger).expect("the ledger");
    Settings::read(&scratch.0, &Text::from(scenario), &JUDGES)
        .map_err(|refusal| refusal.to_string())
}

fn refused(ledger: &str) -> String {
    read(ledger, "ks-upload").expect_err("the ledger is refused")
}

#[test]
fn a_run_takes_its_profiles_counts_numbers_and_judged_rows_from_the_scenario_row() {
    let settings = read(LEDGER, "ks-upload").expect("the settings");
    assert_eq!(settings.scenario, "ks-upload");
    assert_eq!(settings.profiles, ["upload", "cluster-broad", "upload"]);
    assert_eq!(
        json::text(&Value::Object(settings.counts.clone())),
        r#"{"restarts":3,"a_b":0}"#
    );
    let numbers = [
        &settings.workers,
        &settings.batch_s,
        &settings.for_s,
        &settings.deadline_s,
    ];
    assert_eq!(
        numbers.map(ToString::to_string),
        ["28", "30", "120", "3600"]
    );
    let judged: Vec<(&str, &str)> = settings
        .rows
        .iter()
        .map(|row| (row.id.as_str(), row.tool.as_str()))
        .collect();
    let expected = [
        ("ks-upload", "chaos-judge-validity"),
        ("ks-two", "chaos-judge-invariant"),
        ("ks-one", "chaos-judge-invariant"),
    ];
    assert_eq!(judged, expected);
    let payload = |at: usize| json::text(&Value::Object(settings.rows[at].row.clone()));
    assert_eq!(
        payload(1),
        r#"{"id":"ks-two","judge":"chaos-judge-invariant ks-two"}"#
    );
    assert_eq!(
        payload(2),
        r#"{"id":"ks-one","judge":"chaos-judge-invariant ks-one"}"#
    );
    assert!(
        payload(0)
            .starts_with(r#"{"id":"ks-upload","judge":"chaos-judge-validity ks-upload","load":{"#)
    );
    assert!(payload(0).ends_with(r#""deadline_s":3600,"invariants":["ks-two","ks-one"]}"#));
}

#[test]
fn a_section_is_read_as_its_items_and_the_first_failing_row_decides() {
    let empty = changed(r#"[{"id": "ks-fence"}]"#, "{}");
    assert!(
        read(&empty, "ks-upload").is_ok(),
        "an empty object holds no rows"
    );
    let empty = changed(r#"[{"id": "ks-fence"}]"#, r#""""#);
    assert!(
        read(&empty, "ks-upload").is_ok(),
        "an empty string holds no rows"
    );
    let head = "cannot read chaos/ledger.json: ";
    for section in [r#"{"a": 1}"#, r#""rows""#] {
        let items = changed(r#"[{"id": "ks-fence"}]"#, section);
        assert_eq!(
            refused(&items),
            format!("{head}TypeError: string indices must be integers")
        );
    }
    let first = changed(r#"[{"id": "ks-fence"}]"#, r#"[{"name": "x"}, 7]"#);
    assert_eq!(refused(&first), format!("{head}KeyError: 'id'"));
    let first = changed(r#"[{"id": "ks-fence"}]"#, r#"[7, {"name": "x"}]"#);
    assert_eq!(
        refused(&first),
        format!("{head}TypeError: 'int' object is not subscriptable")
    );
    for (row, words) in [
        ("[7]", "list indices must be integers or slices, not str"),
        ("null", "'NoneType' object is not subscriptable"),
        ("1.5", "'float' object is not subscriptable"),
        ("true", "'bool' object is not subscriptable"),
    ] {
        let first = changed(r#"{"id": "ks-fence"}"#, row);
        assert_eq!(
            refused(&first),
            format!("{head}TypeError: {words}"),
            "{row}"
        );
    }
    let none = r#"{"invariants": [], "scenarios": {}}"#;
    assert_eq!(
        refused(none),
        "no scenario 'ks-upload' in chaos/ledger.json"
    );
}

#[test]
fn a_number_of_a_run_is_read_at_any_width() {
    let wide = changed(r#""workers": 28"#, r#""workers": 18446744073709551616"#);
    let settings = read(&wide, "ks-upload").expect("a number past 64 bits");
    assert_eq!(settings.workers.to_string(), "18446744073709551616");
}

#[test]
fn a_scenario_whose_id_is_no_name_is_no_scenario_of_a_run() {
    let ledger = LEDGER.replace("ks-upload", "KS_UPLOAD");
    let refusal = read(&ledger, "KS_UPLOAD").expect_err("the id is no name");
    assert_eq!(refusal, "no scenario 'KS_UPLOAD' in chaos/ledger.json");
}

#[test]
fn a_ledger_that_cannot_be_read_is_refused_with_its_class() {
    let scratch = Scratch::new("chaos-harness-settings");
    let absent = Settings::read(&scratch.0, &Text::from("ks-upload"), &JUDGES);
    let path = scratch.0.join("chaos/ledger.json");
    assert_eq!(
        absent.expect_err("no ledger").to_string(),
        format!(
            "cannot read chaos/ledger.json: RunError: cannot read {}: it does not exist",
            path.display()
        )
    );
    let head = "cannot read chaos/ledger.json: ";
    assert!(refused("{").starts_with(&format!("{head}JSONDecodeError: ")));
    assert_eq!(
        refused("[]"),
        format!("{head}TypeError: the ledger is no JSON object")
    );
    let nested = |arrays: usize, inner: &str| {
        let (open, close) = ("[".repeat(arrays), "]".repeat(arrays));
        refused(&format!("{open}{inner}{close}"))
    };
    let deep = "RecursionError: maximum recursion depth exceeded while decoding a JSON";
    assert_eq!(
        nested(992, ""),
        format!("{head}TypeError: the ledger is no JSON object"),
        "the script reads 992 nested arrays at its ledger read"
    );
    assert_eq!(
        nested(993, ""),
        format!("{head}{deep} array from a unicode string")
    );
    assert_eq!(
        nested(992, r#"{"a": 1}"#),
        format!("{head}{deep} object from a unicode string")
    );
    assert_eq!(
        refused(r#"{"a": 1, "a": 2}"#),
        format!("{head}ValueError: the member 'a' stands twice in one object")
    );
    assert_eq!(
        refused(&changed(r#"[{"id": "ks-fence"}]"#, "7")),
        format!("{head}TypeError: 'int' object is not iterable")
    );
    assert_eq!(
        refused(&changed(r#"[{"id": "ks-fence"}]"#, "null")),
        format!("{head}TypeError: 'NoneType' object is not iterable")
    );
    assert_eq!(
        refused(&changed(r#"{"id": "ks-fence"}"#, r#""ks-fence""#)),
        format!("{head}TypeError: string indices must be integers")
    );
    assert_eq!(
        refused(&changed(r#"{"id": "ks-fence"}"#, r#"{"name": "ks-fence"}"#)),
        format!("{head}KeyError: 'id'")
    );
}

#[test]
fn an_id_two_rows_share_is_refused_across_the_three_sections() {
    let rule = "chaos/ledger.json gives the id 'ks-one' to more than one row";
    assert_eq!(refused(&changed("ks-fence", "ks-one")), rule);
    assert_eq!(
        refused(&changed(r#"{"id": "ks-two","#, r#"{"id": "ks-one","#)),
        rule
    );
    let numbers = changed(r#"[{"id": "ks-fence"}]"#, r#"[{"id": 1}, {"id": true}]"#);
    assert_eq!(
        refused(&numbers),
        "chaos/ledger.json gives the id '1' to more than one row"
    );
    let nans = changed(r#"[{"id": "ks-fence"}]"#, r#"[{"id": NaN}, {"id": NaN}]"#);
    assert_eq!(
        refused(&nans),
        "chaos/ledger.json gives the id 'nan' to more than one row"
    );
    let two = LEDGER.replace("ks-fence", "ks-upload");
    let two = two.replace(r#"{"id": "ks-two","#, r#"{"id": "ks-one","#);
    assert_eq!(
        refused(&two),
        "chaos/ledger.json gives the id 'ks-one' to more than one row",
        "the first shared id in code point order is named, whatever its section"
    );
}

#[test]
fn a_ledger_without_its_scenarios_or_invariants_and_an_id_that_is_a_list_fail_the_harness() {
    let head = "the harness failed: ";
    assert_eq!(
        refused(r#"{"invariants": []}"#),
        format!("{head}KeyError: 'scenarios'")
    );
    assert_eq!(
        refused(r#"{"scenarios": []}"#),
        format!("{head}KeyError: 'invariants'")
    );
    let list = changed(r#"{"id": "ks-two","#, r#"{"id": ["ks-two"],"#);
    assert_eq!(
        refused(&list),
        format!("{head}TypeError: unhashable type: 'list'")
    );
}

#[test]
fn a_scenario_the_ledger_lacks_is_refused_by_its_name() {
    for scenario in [
        "ks-other",
        "ks-one",
        "ks-fence",
        "KS-UPLOAD",
        "",
        "ks upload",
    ] {
        let refusal = read(LEDGER, scenario).expect_err("no such scenario");
        assert_eq!(
            refusal,
            format!("no scenario '{scenario}' in chaos/ledger.json")
        );
    }
}

#[test]
fn a_row_that_lacks_what_a_run_needs_is_refused_with_the_class_and_the_rule() {
    let head = "chaos/ledger.json lacks what a run of ks-upload needs: ";
    let lacks = |from: &str, to: &str, rest: &str| {
        assert_eq!(
            refused(&changed(from, to)),
            format!("{head}{rest}"),
            "{from} as {to}"
        );
    };
    lacks(r#""load": {"#, r#""lead": {"#, "KeyError: 'load'");
    lacks(
        r#""reference": "#,
        r#""preference": "#,
        "KeyError: 'reference'",
    );
    lacks(
        r#" upload , cluster-broad,upload;"#,
        " upload ,, cluster-broad;",
        "ValueError: load.reference names no profile set before its first `;`: ' upload ,, \
         cluster-broad; no figure, applies'",
    );
    lacks(
        r#" upload , cluster-broad,upload; no figure, applies"#,
        "Upload",
        "ValueError: load.reference names no profile set before its first `;`: 'Upload'",
    );
    let counts = " or count_<key> with a whole number of at least 0, under a key of lowercase \
                  letters, digits and underscores";
    let keys = ": a load parameter is one of batch_s, for_s, multiple, reference, workers";
    for (from, to, shown) in [
        (
            r#""count_restarts": 3"#,
            r#""counts_restarts": 3"#,
            "load.counts_restarts is 3",
        ),
        (
            r#""count_restarts": 3"#,
            r#""count_restarts": -1"#,
            "load.count_restarts is -1",
        ),
        (
            r#""count_restarts": 3"#,
            r#""count_restarts": 3.0"#,
            "load.count_restarts is 3.0",
        ),
        (
            r#""count_restarts": 3"#,
            r#""count_restarts": true"#,
            "load.count_restarts is True",
        ),
        (
            r#""count_restarts": 3"#,
            r#""count_Restarts": 3"#,
            "load.count_Restarts is 3",
        ),
        (
            r#""count_restarts": 3"#,
            r#""count_": 3"#,
            "load.count_ is 3",
        ),
        (
            r#""multiple": 1"#,
            r#""multiples": 1"#,
            "load.multiples is 1",
        ),
    ] {
        lacks(from, to, &format!("ValueError: {shown}{keys}{counts}"));
    }
    lacks(r#""workers": 28,"#, "", "KeyError: 'workers'");
    lacks(r#""deadline_s": 3600,"#, "", "KeyError: 'deadline_s'");
    lacks(
        r#""invariants": ["ks-two", "ks-one"]"#,
        r#""invariant": []"#,
        "KeyError: 'invariants'",
    );
    let listed = "ValueError: invariants lists row ids, each once, other than the scenario's own";
    for list in [
        r#"{"ks-two": 1}"#,
        r#"["ks-two", "ks-two"]"#,
        r#"["ks-upload"]"#,
        "[1]",
        r#"["Ks"]"#,
    ] {
        lacks(r#"["ks-two", "ks-one"]"#, list, listed);
    }
    lacks(
        r#"["ks-two", "ks-one"]"#,
        r#"["ks-two", ["ks-one"]]"#,
        "TypeError: unhashable type: 'list'",
    );
    lacks(
        r#"["ks-two", "ks-one"]"#,
        r#"["ks-two", "ks-none"]"#,
        "KeyError: 'ks-none'",
    );
    let tools = "; a judge is one of chaos-judge-validity, chaos-judge-invariant and its row id";
    for (from, to, shown) in [
        (
            "chaos-judge-invariant ks-one",
            "chaos/judges/core/invariant.py ks-one",
            "the judge of ks-one is 'chaos/judges/core/invariant.py ks-one'",
        ),
        (
            "chaos-judge-invariant ks-one",
            "chaos-judge-invariant ks-two",
            "the judge of ks-one is 'chaos-judge-invariant ks-two'",
        ),
        (
            "chaos-judge-validity ks-upload",
            "chaos-judge-validity ks-upload more",
            "the judge of ks-upload is 'chaos-judge-validity ks-upload more'",
        ),
        (
            "chaos-judge-validity ks-upload",
            "chaos-judge-validity",
            "the judge of ks-upload is 'chaos-judge-validity'",
        ),
    ] {
        lacks(from, to, &format!("ValueError: {shown}{tools}"));
    }
    lacks(
        r#""judge": "chaos-judge-invariant ks-one""#,
        r#""judge": 7"#,
        &format!("ValueError: the judge of ks-one is 7{tools}"),
    );
    lacks(
        r#", "judge": "chaos-judge-invariant ks-two""#,
        "",
        "KeyError: 'judge'",
    );
}

#[test]
fn the_four_numbers_of_a_run_are_positive_integers() {
    let rule = "the workers, batch_s, for_s and deadline_s of ks-upload are positive integers";
    for (from, to) in [
        (r#""workers": 28"#, r#""workers": 0"#),
        (r#""batch_s": 30"#, r#""batch_s": 30.0"#),
        (r#""for_s": 120"#, r#""for_s": "120""#),
        (r#""deadline_s": 3600"#, r#""deadline_s": true"#),
        (r#""deadline_s": 3600"#, r#""deadline_s": -1"#),
    ] {
        assert_eq!(refused(&changed(from, to)), rule, "{to}");
    }
}
