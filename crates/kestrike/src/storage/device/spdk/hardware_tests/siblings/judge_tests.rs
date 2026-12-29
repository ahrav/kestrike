//! The three identical pairs for each of `hits-1000-rate` and `hits-4096-rate` make `mean`, `lower`, and
//! `upper` equal to the same owner-to-raw ratio.

use std::ffi::OsString;
use std::io::{self, Write};

use serde_json::{Value, json};

use super::count::ROWS;
use super::judge::{PAIRS, command, entered, judged};
use super::owners_tests::OwnedDir;
use super::pairs::Bound;

fn pair(row: &str, raw: u64, owners: &[(u64, u64)]) -> Value {
    let arms: Vec<Value> = owners.iter().map(|arm| json!([arm.0, arm.1])).collect();
    json!({ "row": row, "raw": [raw, raw], "owners": arms })
}

fn table() -> Value {
    let mut pairs = Vec::new();
    for _ in 0..3 {
        let small = [(1, 500_000), (2, 900_000), (3, 909_000)];
        pairs.push(pair("hits-1000-rate", 1_000_000, &small));
        let page = [(1, 600_000), (2, 1_152_000), (3, 1_163_520)];
        pairs.push(pair("hits-4096-rate", 1_200_000, &page));
    }
    let states = [1_320_000, 1_100_000];
    pairs.push(json!({ "row": "hits-4096-rate", "raw": states, "owners": [[2, 1]] }));
    for (name, bound) in ROWS {
        let (raw, arms) = match bound {
            Bound::RateOfOne => (1000, [(1, 1000), (2, 995)]),
            _ => (90, [(1, 100), (2, 101)]),
        };
        pairs.extend([pair(name, raw, &arms), pair(name, raw, &arms)]);
    }
    json!({ "first": 2, "places_an_owner": 72, "pairs": pairs })
}

fn read(table: &Value) -> Result<Value, String> {
    judged(table.to_string().as_bytes())
}

fn row<'j>(judgement: &'j Value, name: &str, owners: u64) -> &'j Value {
    let rows = judgement["rows"].as_array().unwrap();
    let named = |row: &&Value| row["row"] == name && row["owners"] == owners;
    rows.iter().find(named).unwrap()
}

fn close(read: &Value, expected: f64) -> bool {
    (read.as_f64().unwrap() - expected).abs() < 1e-9
}

#[test]
fn a_table_of_pairs_gives_each_share_of_raw_its_voids_and_the_count() {
    let judgement = read(&table()).unwrap();
    let lands = json!({ "lands": 2, "next_unread": false });
    assert_eq!(judgement["count"], lands);
    let places = json!({ "an_owner": 72, "all": 144, "reaches": false, "an_owner_needs": 144 });
    assert_eq!(judgement["places"], places);
    let why = "void: the raw runs part by 20.0 percent";
    let void = json!([{ "pair": 6, "row": "hits-4096-rate", "why": why }]);
    assert_eq!(judgement["void"], void);
    assert_eq!(judgement["network"], "none");
    for (name, owners, pairs, share, bar) in [
        ("hits-1000-rate", 1, 3, 0.5, "missed"),
        ("hits-1000-rate", 2, 3, 0.9, "missed"),
        ("hits-4096-rate", 2, 3, 0.96, "met"),
        ("hits-4096-rate", 3, 3, 0.9696, "met"),
        ("hits-16384-rate", 2, 2, 0.995, "met"),
        ("fills-p99-half", 1, 2, 100.0 / 90.0, "missed"),
        ("mix-hits-p99-nine-tenths", 2, 2, 101.0 / 90.0, "missed"),
    ] {
        let read = row(&judgement, name, owners);
        assert_eq!(read["pairs"], pairs, "{read}");
        assert_eq!(read["bar"], bar, "{read}");
        for bound in ["mean", "lower", "upper"] {
            assert!(close(&read["of_raw"][bound], share), "{read}");
        }
    }
    let rows = judgement["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 6 + 2 * ROWS.len());
}

#[test]
fn a_row_read_once_has_no_share_and_the_count_waits_for_it() {
    let mut once = table();
    let last = once["pairs"].as_array_mut().unwrap().pop().unwrap();
    let judgement = read(&once).unwrap();
    let name = last["row"].as_str().unwrap();
    let read_once = row(&judgement, name, 2);
    assert_eq!(read_once["of_raw"], Value::Null);
    assert_eq!(read_once["pairs"], 1);
    assert_eq!(read_once["bar"], "unread");
    let what = format!("{name} of 2 owners beside one");
    assert_eq!(judgement["count"], json!({ "unread": what }));
    assert_eq!(judgement["places"], Value::Null);
}

type Change<'c> = &'c dyn Fn(&mut Value);

fn first(table: &mut Value) -> &mut Value {
    &mut table["pairs"][0]
}

#[test]
fn a_table_outside_its_form_is_refused_by_its_member() {
    let refused = |change: &dyn Fn(&mut Value)| {
        let mut table = table();
        change(&mut table);
        read(&table).unwrap_err()
    };
    let figure = "is not an integer from 1 to 9007199254740992";
    let cases: [(Change<'_>, String); 12] = [
        (
            &|table| table["first"] = json!(0),
            "first: is not an integer from 1 to 4".to_owned(),
        ),
        (
            &|table| table["places_an_owner"] = json!(0),
            "places_an_owner: is not an integer from 1 to 65535".to_owned(),
        ),
        (
            &|table| table["seed"] = json!(1),
            "seed: the key is unknown".to_owned(),
        ),
        (
            &|table| drop(table.as_object_mut().unwrap().remove("pairs")),
            "pairs: the key is missing".to_owned(),
        ),
        (
            &|table| first(table)["row"] = json!("hits-1000"),
            "pairs[0].row: is no row of the count's rule".to_owned(),
        ),
        (
            &|table| first(table)["raw"] = json!([1, 2, 3]),
            "pairs[0].raw: is not raw's figure before and behind".to_owned(),
        ),
        (
            &|table| first(table)["raw"] = json!([1, 0]),
            format!("pairs[0].raw[1]: {figure}"),
        ),
        (
            &|table| first(table)["owners"][0] = json!([5, 9]),
            "pairs[0].owners[0][0]: is not an integer from 1 to 4".to_owned(),
        ),
        (
            &|table| first(table)["owners"][1] = json!([1, 9]),
            "pairs[0].owners[1][0]: is a count the pair holds twice".to_owned(),
        ),
        (
            &|table| first(table)["owners"][0] = json!([1, 1.5]),
            format!("pairs[0].owners[0][1]: {figure}"),
        ),
        (
            &|table| first(table)["owners"][0] = json!([1]),
            "pairs[0].owners[0]: is not a count of owners and its figure".to_owned(),
        ),
        (
            &|table| first(table)["owners"] = json!([]),
            "pairs[0].owners: holds no count of owners".to_owned(),
        ),
    ];
    for (change, why) in cases {
        assert_eq!(refused(change), why);
    }
    let twice = "{\"first\":1,\"first\":2,\"places_an_owner\":72,\"pairs\":[]}";
    assert!(judged(twice.as_bytes()).is_err());
    let behind = format!("{} x", table());
    assert!(judged(behind.as_bytes()).is_err());
}

struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn named(path: Option<OsString>) -> impl Fn(&str) -> Option<OsString> {
    move |name| path.clone().filter(|_| name == PAIRS)
}

#[test]
fn the_command_exits_by_what_its_output_took() {
    let scratch = OwnedDir::new();
    let whole = scratch.path().join("pairs.json");
    let torn = scratch.path().join("torn.json");
    std::fs::write(&whole, table().to_string()).unwrap();
    std::fs::write(&torn, "{\"first\":2").unwrap();
    let mut out = Vec::new();
    assert_eq!(command(&named(Some(whole.clone().into())), &mut out), 0);
    let line = String::from_utf8(out).unwrap();
    let judgement = serde_json::from_str::<Value>(line.strip_suffix('\n').unwrap());
    assert_eq!(judgement.ok(), read(&table()).ok());
    assert_eq!(command(&named(Some(whole.into())), &mut Refusing), 1);
    let absent = scratch.path().join("absent");
    for unread in [None, Some(torn.into()), Some(absent.into())] {
        let mut out = Vec::new();
        assert_eq!(command(&named(unread), &mut out), 2);
        assert!(out.is_empty());
    }
}

#[test]
fn the_entry_takes_the_one_word_siblings() {
    let words = |words: &[&str]| entered(words.iter().map(OsString::from));
    assert!(words(&["kestrike-measure", "siblings"]));
    assert!(!words(&["kestrike-measure", "measure"]));
    assert!(!words(&["kestrike-measure", "siblings", "merge"]));
    assert!(!words(&["kestrike-measure"]));
    assert!(!words(&["siblings"]));
}
