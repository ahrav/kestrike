use serde_json::{Value, json};

use super::cell::phases::End;
use super::input::Composed;
use super::input_tests::{TAPE, WORKLOAD};
use super::measure::{LOADED_MISSES, mixed};
use super::run_tests::phased;
use super::standing_tests::{NEW, POPULATION, TURN, YOUNG, ran_under};
use super::tape::Taped;

fn stating(young: &str) -> String {
    let last = "\"attach_budget_bytes\": 268435456";
    assert_eq!(WORKLOAD.matches(last).count(), 1);
    WORKLOAD.replace(last, &format!("{last},\n    \"young_keys\": {young}"))
}

fn young_tape(young: u64) -> String {
    let rows = |line: &str| -> Option<Vec<String>> {
        let row = line.strip_prefix('[')?.strip_suffix(']')?;
        Some(row.split(',').map(str::to_owned).collect())
    };
    let load: Vec<String> = (TAPE.lines().skip(2))
        .map_while(rows)
        .map(|row| row[3].clone())
        .collect();
    assert_eq!(load.len(), 8);
    let mut section = 0;
    let mut text = String::new();
    for line in TAPE.lines() {
        section += usize::from(line.starts_with("{\"section\":"));
        let asked = rows(line).filter(|_| section > 1);
        let key = asked.as_ref().and_then(|row| row[2].parse::<u64>().ok());
        match (asked, key.filter(|&key| key < 8)) {
            (Some(row), Some(key)) => {
                let key = 8 - young + key % young;
                let class = &load[key as usize];
                let (offset, word, version) = (&row[0], &row[1], &row[4]);
                text.push_str(&format!("[{offset},{word},{key},{class},{version}]\n"));
            }
            _ => text.push_str(&format!("{line}\n")),
        }
    }
    text
}

#[test]
fn the_member_takes_young_keys_from_one_to_the_population_and_refuses_each_other_value_by_name() {
    let stated =
        |young: &str| Composed::parse(stating(young).as_bytes()).map(|file| file.young_keys());
    let absent = Composed::parse(WORKLOAD.as_bytes()).map(|file| file.young_keys());
    assert_eq!(absent, Ok(None));
    assert_eq!((stated("1"), stated("8")), (Ok(Some(1)), Ok(Some(8))));
    let range = "composition.young_keys: is not an integer from 1 to 4294967296";
    for young in ["0", "4294967297", "0.5", "\"3\"", "null", "[3]"] {
        assert_eq!(stated(young), Err(range.to_owned()), "{young}");
    }
    let above = "composition.young_keys: 9 keys are more than the 8 of sizes.population_objects";
    assert_eq!(stated("9"), Err(above.to_owned()));
}

#[test]
fn the_check_behind_the_tape_holds_each_row_of_a_loaded_key_to_the_young_keys_the_file_states() {
    let sized = |young: &str, tape: &str| {
        let composed = Composed::parse(stating(young).as_bytes()).unwrap();
        let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
        let tape = Taped::read(tape, None).unwrap();
        composed.sized(&plan, &tape).map(|sized| sized.shape.keys)
    };
    assert_eq!(sized("8", TAPE), Ok(11), "the whole population");
    assert_eq!(
        sized("3", TAPE),
        Err("the tape: open row 0 asks key 0, below the last 3 keys of the load that composition.young_keys states".to_owned())
    );
    let young = young_tape(3);
    assert_ne!(young, TAPE);
    assert_eq!(sized("3", &young), Ok(11));
    assert_eq!(sized("8", &young), Ok(11));
    let refused = sized("2", &young).unwrap_err();
    let named = " asks key 5, below the last 2 keys of the load that composition.young_keys states";
    assert!(refused.ends_with(named), "{refused}");
    let last = young.trim_end().rsplit('\n').next().unwrap();
    let class = TAPE
        .lines()
        .nth(2 + 4)
        .and_then(|row| row.split(',').nth(3));
    let ahead = young.strip_suffix(&format!("{last}\n")).unwrap();
    let older = format!("{ahead}[null,\"get\",4,{},1]\n", class.unwrap());
    let refused = sized("3", &older).unwrap_err();
    let rows = Taped::read(&older, None).unwrap().saturation().len();
    assert_eq!(
        refused,
        format!(
            "the tape: saturation row {} asks key 4, below the last 3 keys of the load that composition.young_keys states",
            rows - 1
        )
    );
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| panic!("a count: {value}"))
}

#[test]
fn a_run_counts_each_paced_phase_s_gets_of_loaded_keys_that_missed_apart_from_the_misses_of_new_keys()
 {
    let (_, young) = ran_under(Some(TURN), End::Refill, YOUNG);
    assert_eq!(young.missed, [("steady", 0), ("restart", 0)]);
    let steady = phased(&young, "steady");
    assert_eq!(count(&steady["ended"]["get"]["miss"]), NEW, "{steady}");

    let (_, whole) = ran_under(Some(TURN), End::Saturation, POPULATION);
    assert_eq!(whole.cell.cut, None);
    let steady = phased(&whole, "steady");
    let misses = count(&steady["ended"]["get"]["miss"]);
    assert!(misses > NEW, "premise: gets of evicted keys miss: {steady}");
    assert_eq!(whole.missed, [("steady", misses - NEW)]);

    let record = mixed(Some(YOUNG), &whole.missed);
    assert_eq!(record, [json!(YOUNG), json!({"steady": misses - NEW})]);
    assert_eq!(mixed(None, &[]), [Value::Null, json!({})]);
    assert_eq!(LOADED_MISSES, "loaded_misses");
    let written = "(ended.record[YOUNG_KEYS], ended.record[LOADED_MISSES]) = (young, misses);";
    assert_eq!(include_str!("measure.rs").matches(written).count(), 1);
}
