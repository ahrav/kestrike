use std::fs;

use super::check_support::command_support::{OneTree, one_tree_for};
use super::evaluate_support::number;
use super::{COUNTS, Constants, Judges, Lines, WORKSHEET, check, evaluate};
use crate::hit_gate::Refusal;
use crate::hit_gate::test_support::top;
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::{RecordKind, Records};
use crate::text::Text;

const LSN_LIMIT: f64 = 281_474_976_710_654.0;
const YEAR_S: u64 = 365 * 86_400;
const DELTA_BLOCKS: u64 = 1 << 20;
const STEP: u64 = 64;
const MARGIN: u64 = 32;
const PER_MUTATION: f64 = 0.68;

const NULL_OWNER_INPUTS: [(&str, &str); 7] = [
    ("delta_blocks", "fleet owners"),
    ("mutation_rate", "fleet owners"),
    ("lsns_per_mutation", "composition owner"),
    ("suffix_step", "composition owner"),
    ("suffix_margin", "composition owner"),
    ("tenure_changes", "fleet owners"),
    ("planned_service_life", "fleet owners"),
];

fn records() -> &'static Records {
    &committed().0
}

fn committed_sheet() -> Value {
    let text = fs::read_to_string(top().join(WORKSHEET)).expect("the committed worksheet reads");
    json::parse_unique(&text).expect("the committed worksheet is JSON")
}

fn table<'v>(sheet: &'v mut Value, name: &str) -> &'v mut Object {
    let Value::Object(sheet) = sheet else {
        panic!("the worksheet is an object");
    };
    match sheet.get_mut(name) {
        Some(Value::Object(table)) => table,
        other => panic!("the worksheet's {name} are an object, not {other:?}"),
    }
}

fn entry<'v>(sheet: &'v mut Value, of: &str, name: &str) -> &'v mut Object {
    match table(sheet, of).get_mut(name) {
        Some(Value::Object(entry)) => entry,
        other => panic!("{of} hold the object {name}, not {other:?}"),
    }
}

fn whole(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn filled(mutations_a_second: u64, tenure_changes_a_year: u64) -> Value {
    let mut sheet = committed_sheet();
    for (name, value) in [
        ("delta_blocks", DELTA_BLOCKS),
        ("mutation_rate", mutations_a_second),
        ("suffix_step", STEP),
        ("suffix_margin", MARGIN),
        ("tenure_changes", tenure_changes_a_year),
        ("planned_service_life", YEAR_S),
    ] {
        entry(&mut sheet, "inputs", name).insert("value", whole(value));
    }
    entry(&mut sheet, "inputs", "lsns_per_mutation").insert("value", Value::Float(PER_MUTATION));
    sheet
}

fn tree(sheet: &Value) -> OneTree {
    one_tree_for(records().get(RecordKind::Frame).document(), sheet)
}

/// A missing receipt makes `evaluate` treat every measured and calibrated input as missing, so the
/// journal row scores from its owner and structural inputs alone.
fn row(sheet: &Value) -> Object {
    let tree = tree(sheet);
    let receipt = tree.root.join("no-such-receipt.json");
    let document = json::parse(&format!(
        "{{\"receipt\": {{\"path\": \"{}\", \"sha256\": \"{}\"}}, \"values\": {{}}}}",
        receipt.to_str().expect("a scratch path is UTF-8"),
        "0".repeat(64)
    ))
    .expect("the inputs document is JSON");
    let digest = |digit: &str| Text::from(digit.repeat(64));
    let out = evaluate(
        sheet,
        &Lines::new(),
        records(),
        &document,
        &digest("1"),
        &digest("2"),
        &digest("3"),
        Judges {
            frame: &digest("4"),
            worksheet: &digest("5"),
        },
        &mut tree.sources(),
        &mut Constants::new(),
        &COUNTS,
    )
    .unwrap_or_else(|refusal| panic!("the worksheet evaluates: {refusal}"));
    let scenario = members(members(&out).get("scenarios").expect("scenarios"))
        .get("standby-takeover")
        .expect("the takeover scenario");
    let rows = members(scenario).get("rows").expect("the scenario's rows");
    members(members(rows).get("journal_life").expect("the journal row")).clone()
}

fn word(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn status(row: &Object) -> &Value {
    row.get("status").expect("a row holds its status")
}

fn ratio(row: &Object) -> f64 {
    number(row.get("value").expect("a scored row holds its value"))
}

fn life_days(row: &Object) -> f64 {
    number(row.get("life_days").expect("a scored row holds its life"))
}

/// `journal_life` reserves one `suffix_margin` for blocks the last tenure can leave unused.
fn sized(margin: u64) -> f64 {
    LSN_LIMIT - margin as f64
}

fn expected_days(mutations_a_second: f64, tenure_changes_a_year: f64) -> f64 {
    let (year, step) = (YEAR_S as f64, STEP as f64);
    let sealed = year * mutations_a_second * PER_MUTATION;
    let rolled = sealed * (1.0 + MARGIN as f64 / (DELTA_BLOCKS - MARGIN) as f64);
    let consumed = rolled + tenure_changes_a_year * step;
    year / (consumed / sized(MARGIN)) / 86_400.0
}

fn close(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= expected.abs() * 1e-9
}

fn checked(sheet: &Value) -> Result<Vec<Text>, Refusal> {
    let tree = tree(sheet);
    check(
        sheet,
        records(),
        &mut tree.sources(),
        &mut Constants::new(),
        &COUNTS,
    )
}

#[test]
fn the_journal_lasts_about_4_790_754_days_at_1000_mutations_a_second_and_479_075_at_10000_with_no_tenure_change()
 {
    for (rate, about, within) in [(1_000_u64, 4_790_754.1, 0.5), (10_000, 479_075.41, 0.05)] {
        let row = row(&filled(rate, 0));
        assert_eq!(status(&row), &word("conditional"), "{rate}");
        let days = life_days(&row);
        assert!((days - about).abs() < within, "{rate}: {days} days");
        assert!(
            close(days, expected_days(rate as f64, 0.0)),
            "{rate}: {days}"
        );
        assert!(close(ratio(&row), 365.0 / days), "{rate}: {}", ratio(&row));
        assert_eq!(row.get("fits"), Some(&Value::Bool(true)), "{rate}");
    }
}

#[test]
fn a_scored_journal_row_carries_its_four_assumptions_and_the_measured_consumption() {
    let sheet = filled(1_000, 0);
    let row = row(&sheet);
    let conditions = items(row.get("conditions").expect("a scored row's conditions"));
    let assumptions = members(members(&sheet).get("assumptions").expect("assumptions"));
    for name in [
        "journal-composition",
        "journal-abandoned-reservation",
        "journal-handoff-margin",
        "journal-limit",
    ] {
        let text = assumptions.get(name).expect("the worksheet names it");
        assert!(conditions.contains(text), "{name}");
    }
    let measured = word("owner input lsns_per_mutation = 0.68 (composition owner)");
    assert!(conditions.contains(&measured), "{conditions:?}");
}

#[test]
fn a_null_owner_input_reads_a_null_life_and_names_the_input() {
    for (name, owner) in NULL_OWNER_INPUTS {
        let mut sheet = filled(1_000, 0);
        entry(&mut sheet, "inputs", name).insert("value", Value::Null);
        let row = row(&sheet);
        assert_eq!(status(&row), &word("unscored"), "{name}");
        assert_eq!(row.get("life_days"), Some(&Value::Null), "{name}");
        assert_eq!(row.get("value"), None, "{name}");
        let missing = word(&format!("owner input {name} is unrecorded ({owner})"));
        assert_eq!(items(row.get("missing").expect("missing")), [missing]);
    }
}

#[test]
fn each_tenure_change_shortens_the_life_by_the_step_it_abandons() {
    let changes = 1_000_000_u64;
    let still = row(&filled(1_000, 0));
    let churned = row(&filled(1_000, changes));
    let abandoned = (ratio(&churned) - ratio(&still)) * sized(MARGIN);
    assert!(
        close(abandoned, changes as f64 * STEP as f64),
        "{abandoned}"
    );
    assert!(life_days(&churned) < life_days(&still));
    assert!(close(
        life_days(&churned),
        expected_days(1_000.0, changes as f64)
    ));
}

#[test]
fn a_journal_that_consumes_nothing_reads_an_unbounded_life_and_fits() {
    let row = row(&filled(0, 0));
    assert_eq!(status(&row), &word("conditional"));
    assert_eq!(row.get("life_days"), Some(&word("unbounded")));
    assert_eq!(row.get("fits"), Some(&Value::Bool(true)));
}

#[test]
fn a_margin_of_the_whole_delta_region_reads_an_unbounded_row_with_a_null_life() {
    let mut sheet = filled(1_000, 0);
    entry(&mut sheet, "inputs", "suffix_margin").insert("value", whole(DELTA_BLOCKS));
    let row = row(&sheet);
    assert_eq!(status(&row), &word("unbounded"));
    assert_eq!(row.get("life_days"), Some(&Value::Null));
    assert_eq!(row.get("fits"), Some(&Value::Bool(false)));
}

#[test]
fn the_committed_worksheet_passes_its_check_and_lists_the_journal_row_s_null_inputs() {
    checked(&committed_sheet()).expect("the committed worksheet passes");
    let mut sheet = committed_sheet();
    for (name, _) in NULL_OWNER_INPUTS {
        entry(&mut sheet, "inputs", name).insert("value", Value::Null);
    }
    let open = checked(&sheet).expect("the worksheet with its journal inputs null passes");
    for (name, owner) in NULL_OWNER_INPUTS {
        let item = Text::from(format!("owner input {name} is unrecorded ({owner})"));
        assert!(open.contains(&item), "{name}");
    }
}

#[test]
fn a_life_that_is_no_owner_duration_the_ratio_reads_is_refused() {
    let refused = |row: &str| {
        format!(
            "malformed sizing worksheet: row {row} names as its life no owner input in s that \
             its ratio reads"
        )
    };
    for life in [
        word("mutation_rate"),
        word("store_burst_window"),
        word("lsn_limit"),
        word("no_such_input"),
        Value::Null,
    ] {
        let mut sheet = committed_sheet();
        entry(&mut sheet, "rows", "journal_life").insert("life", life.clone());
        let refusal = checked(&sheet).expect_err("the life is refused");
        assert_eq!(refusal.sentence().to_string(), refused("journal_life"));
    }
    let mut sheet = committed_sheet();
    let timed = entry(&mut sheet, "rows", "detection");
    timed.insert("value", word("detection + planned_service_life"));
    timed.insert("life", word("planned_service_life"));
    let refusal = checked(&sheet).expect_err("a time row holds no life");
    assert_eq!(refusal.sentence().to_string(), refused("detection"));
}

#[test]
fn a_scored_or_unbounded_journal_row_shows_its_inputs_and_an_unscored_one_shows_none() {
    let scored = row(&filled(1_000, 0));
    let shown = members(scored.get("inputs").expect("a scored row's inputs"));
    let names: Vec<String> = shown.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(
        names,
        [
            "delta_blocks",
            "lsn_limit",
            "lsns_per_mutation",
            "mutation_rate",
            "planned_service_life",
            "suffix_margin",
            "suffix_step",
            "tenure_changes"
        ]
    );
    let limit = members(shown.get("lsn_limit").expect("the limit"));
    assert_eq!(limit.get("kind"), Some(&word("structural")));
    assert_eq!(limit.get("unit"), Some(&word("lsn")));
    assert_eq!(number(limit.get("value").expect("its value")), LSN_LIMIT);
    let mut sheet = filled(1_000, 0);
    entry(&mut sheet, "inputs", "suffix_margin").insert("value", whole(DELTA_BLOCKS));
    let unbounded = row(&sheet);
    let margin = members(unbounded.get("inputs").expect("an unbounded row's inputs"))
        .get("suffix_margin")
        .expect("the margin");
    assert_eq!(members(margin).get("value"), Some(&whole(DELTA_BLOCKS)));
    entry(&mut sheet, "inputs", "suffix_margin").insert("value", Value::Null);
    assert_eq!(row(&sheet).get("inputs"), None);
}

fn valued(sheet: &mut Value, values: &[(&str, Value)]) {
    for (name, value) in values {
        entry(sheet, "inputs", name).insert("value", value.clone());
    }
}

#[test]
fn a_recorded_life_of_zero_is_refused_whatever_the_tenure_changes() {
    let refused = "malformed sizing worksheet: row journal_life names a life whose recorded value \
                   is not above zero";
    for changes in [0, 5] {
        let mut sheet = filled(1_000, changes);
        for zero in [whole(0), Value::Float(0.0), Value::Float(-0.0)] {
            valued(&mut sheet, &[("planned_service_life", zero.clone())]);
            let refusal = checked(&sheet).expect_err("a zero life is refused");
            assert_eq!(
                refusal.sentence().to_string(),
                refused,
                "{changes}: {zero:?}"
            );
        }
        for above in [whole(1), Value::Float(0.5), Value::Float(5e-324)] {
            valued(&mut sheet, &[("planned_service_life", above.clone())]);
            assert_eq!(
                status(&row(&sheet)),
                &word("conditional"),
                "{changes}: {above:?}"
            );
        }
        valued(&mut sheet, &[("planned_service_life", Value::Null)]);
        assert_eq!(row(&sheet).get("life_days"), Some(&Value::Null));
    }
    let mut sheet = filled(1_000, 0);
    valued(
        &mut sheet,
        &[("planned_service_life", Value::Float(5e-324))],
    );
    let rounded = row(&sheet);
    assert_eq!(
        ratio(&rounded),
        0.0,
        "680 blocks a second over 5e-324 s against the limit round to a ratio of zero"
    );
    assert_eq!(rounded.get("life_days"), Some(&word("unbounded")));
}

#[test]
fn a_roll_at_the_suffix_bound_is_charged_its_margin_and_not_its_step() {
    let mut sheet = filled(1_000, 0);
    valued(
        &mut sheet,
        &[
            ("suffix_step", whole(DELTA_BLOCKS)),
            ("suffix_margin", whole(0)),
        ],
    );
    let sealed = YEAR_S as f64 * 1_000.0 * PER_MUTATION;
    assert!(close(ratio(&row(&sheet)), sealed / LSN_LIMIT));
    let mut sheet = filled(1, 0);
    valued(
        &mut sheet,
        &[
            ("lsns_per_mutation", Value::Float(1.0)),
            ("delta_blocks", whole(80)),
            ("suffix_margin", whole(16)),
            ("suffix_step", whole(64)),
        ],
    );
    let counted = row(&sheet);
    let blocks_a_second = (64.0 + 16.0) / 64.0;
    assert!(close(
        ratio(&counted),
        YEAR_S as f64 * blocks_a_second / sized(16)
    ));
    assert!(close(
        life_days(&counted),
        sized(16) / blocks_a_second / 86_400.0
    ));
}

#[test]
fn a_plan_past_the_last_full_tenure_does_not_fit_where_the_limit_clips_the_last_bound() {
    let (region, margin, a_second) = (1_222_000_u64, 200_000_u64, 1_000_u64);
    let tenures = 281_474_976_710_654_u64 / region;
    let left = 281_474_976_710_654_u64 - tenures * region;
    assert!(
        left < margin,
        "behind {tenures} whole tenures the limit leaves {left} blocks, fewer than the margin"
    );
    let held = tenures * (region - margin);
    let planned = |seconds: u64| {
        let mut sheet = filled(a_second, 0);
        valued(
            &mut sheet,
            &[
                ("lsns_per_mutation", Value::Float(1.0)),
                ("delta_blocks", whole(region)),
                ("suffix_margin", whole(margin)),
                ("suffix_step", whole(400_000)),
                ("planned_service_life", whole(seconds)),
            ],
        );
        row(&sheet)
    };
    let past = held / a_second + 100;
    let charged = (past * a_second) as f64 * (region as f64 / (region - margin) as f64);
    assert!(
        charged / LSN_LIMIT < 1.0,
        "the charge of the rolls alone stands below the limit for a plan of {past} s, which seals \
         more than the {held} blocks the journal takes"
    );
    let row_past = planned(past);
    assert!(close(ratio(&row_past), charged / sized(margin)));
    assert!(ratio(&row_past) > 1.0, "{}", ratio(&row_past));
    assert_eq!(row_past.get("fits"), Some(&Value::Bool(false)));
    let within = planned(held / a_second - 100);
    assert!(ratio(&within) < 1.0, "{}", ratio(&within));
    assert_eq!(within.get("fits"), Some(&Value::Bool(true)));
}

#[test]
fn a_roll_a_capture_refusal_sets_is_a_tenure_change_that_adds_one_step() {
    let none = row(&filled(1_000, 0));
    let one = row(&filled(1_000, 1));
    let added = (ratio(&one) - ratio(&none)) * sized(MARGIN);
    assert!((added - STEP as f64).abs() < 1e-3, "{added}");
    assert!(life_days(&one) < life_days(&none));
    let conditions = items(one.get("conditions").expect("a scored row's conditions"));
    let named = |words: &str| {
        conditions
            .iter()
            .any(|condition| matches!(condition, Value::String(text) if text.to_string().contains(words)))
    };
    assert!(named("a capture start with no free checkpoint slot"));
    assert!(named("a stage refused for placement"));
    assert!(named("leaves at most suffix_margin blocks unused"));
}

#[test]
fn a_ratio_of_exactly_1_fits_with_a_life_equal_to_the_planned_life() {
    let mut sheet = filled(0, 140_737_488_355_311);
    valued(&mut sheet, &[("suffix_step", whole(2))]);
    let row = row(&sheet);
    assert_eq!(2.0 * 140_737_488_355_311.0, sized(MARGIN));
    assert_eq!(ratio(&row), 1.0);
    assert_eq!(life_days(&row), 365.0);
    assert_eq!(row.get("fits"), Some(&Value::Bool(true)));
    let meaning = match row.get("meaning") {
        Some(Value::String(meaning)) => meaning.to_string(),
        other => panic!("the row's meaning is a text, not {other:?}"),
    };
    assert!(
        meaning.contains("which a ratio below 1 states"),
        "{meaning}"
    );
}
