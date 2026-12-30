//! When both ranges match, a level row fires once for the volume; a delta row fires once per range.

use serde_json::{Value, json};

use super::{
    Deltas, Fired, Input, SECOND_OWNERS, catalog, controls, evaluate, row, scope_of, view_of_entry,
};

const FOLLOWING: u32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Leading,
    Following,
    Both,
    Neither,
}

impl On {
    fn leading(self) -> bool {
        matches!(self, Self::Leading | Self::Both)
    }

    fn following(self) -> bool {
        matches!(self, Self::Following | Self::Both)
    }
}

fn healthy(entry: &Value) -> Value {
    let mut healthy = view_of_entry("a healthy owner", controls::owner());
    healthy["volume"] = entry["volume"].clone();
    healthy["shard"] = entry["shard"].clone();
    healthy
}

fn split(input: &Input, on: On) -> Input {
    let mut input = input.clone();
    let Input::Record { view, .. } = &mut input else {
        return input;
    };
    let entries = view["entries"].as_array().unwrap().clone();
    let reads = |entry: &Value, kept: bool| if kept { entry.clone() } else { healthy(entry) };
    let second = |(at, entry): (usize, &Value)| {
        let mut reading = reads(entry, on.following());
        reading["shard"] = json!(FOLLOWING);
        json!({ "entry": at, "ranges": 2, "index": 1, "reading": reading })
    };
    view["entries"] = entries
        .iter()
        .map(|entry| reads(entry, on.leading()))
        .collect();
    view[SECOND_OWNERS] = entries.iter().enumerate().map(second).collect();
    input
}

fn control(row: &Value) -> Vec<Input> {
    let steps = controls::history(row, row["control"].as_str().unwrap());
    let (inputs, refused) = controls::sealed(&steps);
    assert_eq!(refused, [], "{}", row["id"]);
    inputs
}

fn ranges(fired: &[Fired]) -> Vec<Option<u64>> {
    fired.iter().map(|fired| fired.range).collect()
}

#[test]
fn each_level_row_fires_once_a_split_volume_and_each_rise_row_once_a_range_that_counts() {
    let catalog = catalog();
    let (mut levels, mut rises) = (0, 0);
    for row in catalog["rows"].as_array().unwrap() {
        if scope_of(row["signal"].as_str().unwrap()) != Some("entries") {
            continue;
        }
        let id = row["id"].as_str().unwrap();
        let inputs = control(row);
        let over = |on: Option<On>| {
            let split = |input: &Input| on.map_or_else(|| input.clone(), |on| split(input, on));
            let inputs: Vec<Input> = inputs.iter().map(split).collect();
            evaluate(row, &inputs, Deltas::ResetAware)
        };
        let whole = over(None);
        assert!(!whole.is_empty(), "{id}: the control fires");
        assert_eq!(ranges(&whole), vec![None; whole.len()], "{id}");
        assert_eq!(over(Some(On::Neither)), [], "{id}: healthy ranges");
        for (on, range) in [(On::Leading, 0), (On::Following, 1)] {
            let fired = over(Some(on));
            assert_eq!(
                ranges(&fired),
                vec![Some(range); whole.len()],
                "{id}: {on:?}"
            );
            let named = format!("/{FOLLOWING}/");
            let follows = fired.iter().all(|fired| fired.series.contains(&named));
            assert_eq!(follows, on == On::Following, "{id}: the series' shard");
        }
        let both = ranges(&over(Some(On::Both)));
        match row["condition"]["op"] == "delta" {
            true => {
                rises += 1;
                let each = vec![[Some(0), Some(1)]; whole.len()].concat();
                assert_eq!(both, each, "{id}: both count");
            }
            false => {
                levels += 1;
                assert_eq!(both, vec![Some(0); whole.len()], "{id}: both stand");
            }
        }
    }
    assert_eq!((levels, rises), (44, 11));
}

#[test]
fn a_level_that_passes_from_one_range_to_the_other_fires_once_until_it_ends_on_both() {
    let near = row(&catalog(), "coverage-page-near-cap");
    let first = control(&near)[0].clone();
    let fired = |history: &[On]| {
        let inputs: Vec<Input> = (history.iter().zip(1..))
            .map(|(on, sequence)| {
                let mut input = split(&first, *on);
                if let Input::Record { at_us, view, .. } = &mut input {
                    *at_us += sequence;
                    view["sequence"] = json!(sequence);
                }
                input
            })
            .collect();
        ranges(&evaluate(&near, &inputs, Deltas::ResetAware))
    };
    use On::{Both, Following, Leading, Neither};
    assert_eq!(fired(&[Following, Both, Leading, Leading]), [Some(1)]);
    assert_eq!(fired(&[Leading, Following, Leading]), [Some(0)]);
    assert_eq!(fired(&[Both, Neither, Following]), [Some(0), Some(1)]);
    assert_eq!(fired(&[Neither, Neither]), []);
}

#[test]
fn a_level_on_one_split_volume_raises_its_own_firing_beside_another_volume_s() {
    let near = row(&catalog(), "coverage-page-near-cap");
    let mut input = split(&control(&near)[0], On::Following);
    if let Input::Record { view, .. } = &mut input {
        let another = |reading: &mut Value| {
            reading["volume"] = json!("vol-0b");
            reading["shard"] = json!(reading["shard"].as_u64().unwrap() + 1);
        };
        let mut entry = view["entries"][0].clone();
        let mut second = view[SECOND_OWNERS][0].clone();
        another(&mut entry);
        another(&mut second["reading"]);
        second["entry"] = json!(1);
        view["entries"].as_array_mut().unwrap().push(entry);
        view[SECOND_OWNERS].as_array_mut().unwrap().push(second);
    }
    let fired = evaluate(&near, &[input], Deltas::ResetAware);
    let series: Vec<_> = fired.iter().map(|fired| fired.series.as_str()).collect();
    assert_eq!(series, ["1/9/\"vol-0a\"", "1/10/\"vol-0b\""]);
    assert_eq!(ranges(&fired), [Some(1), Some(1)]);
}
